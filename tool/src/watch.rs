//! `kinship watch`: keeps judging improvements after they reach 100%, and withdraws one at the first call that differs.
//! With `--withdraw-after`, it also withdraws one that could not be judged for that many rounds in a row.

use std::collections::BTreeMap;
use std::fs;
use std::time::Duration;

use anyhow::Context;
use kinship_plan::record::Record;
use serde::{Deserialize, Serialize};
use serde_json::json;
use virtax_host_module::Control;

use crate::apply;
use crate::capture::{self, Candidate, Verdict};
use crate::host::{self, WATCH_STATE};
use crate::library::Card;
use crate::output;
use crate::scout::{self, Scout};
use crate::whereis;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Watched {
    pub last: String,
    pub rounds: u64,
    pub calls: u64,
    /// Consecutive rounds that produced no usable verdict.
    pub unjudged: u32,
    /// The family machine that the last scout was forked from.
    pub from: Option<String>,
}

impl Watched {
    /// Notes a round with a usable verdict that found no difference.
    fn passed(&mut self, calls: usize) {
        self.last = output::now();
        self.rounds += 1;
        self.calls += calls as u64;
        self.unjudged = 0;
    }

    /// Notes a round without a usable verdict. Returns whether that was the last one that `withdraw_after` allows.
    fn not_judged(&mut self, withdraw_after: Option<u32>) -> bool {
        self.unjudged = self.unjudged.saturating_add(1);
        withdraw_after.is_some_and(|most| self.unjudged >= most)
    }
}

fn load() -> BTreeMap<String, Watched> {
    fs::read(WATCH_STATE).ok().and_then(|raw| serde_json::from_slice(&raw).ok()).unwrap_or_default()
}

fn save(state: &BTreeMap<String, Watched>) -> anyhow::Result<()> {
    host::make_state_dir()?;
    let made = format!("{WATCH_STATE}.new");
    fs::write(&made, serde_json::to_vec_pretty(state)?)?;
    fs::rename(made, WATCH_STATE).with_context(|| format!("writing {WATCH_STATE}"))
}

/// Judges every active improvement, or only the given ones, on a new scout of each family. Withdraws one that differs,
/// and one that could not be judged in `withdraw_after` rounds in a row, if that is given. Returns the exit code. 0: no
/// differences. 1: an improvement was withdrawn. 3: an improvement could not be judged.
pub async fn once(
    control: &Control,
    ids: &[String],
    calls: usize,
    withdraw_after: Option<u32>,
    json: bool,
) -> anyhow::Result<i32> {
    for record in apply::load_all_records()?.iter().filter(|one| one.share > 0 && (ids.is_empty() || ids.contains(&one.id))) {
        // If the layers cannot be rebuilt, machines simply run without this improvement. The others must still be
        // judged.
        if let Err(why) = apply::mend_layers(control, &record.id) {
            eprintln!("{}: {why:#}", record.id);
        }
    }
    let records = apply::load_all_records()?;
    let mut by_parent: BTreeMap<&str, Vec<&Record>> = BTreeMap::new();
    for record in records.iter().filter(|one| one.share > 0 && (ids.is_empty() || ids.contains(&one.id))) {
        by_parent.entry(&record.parent).or_default().push(record);
    }
    let mut state = load();
    // An improvement that someone withdraws and turns on again starts from zero.
    for record in records.iter().filter(|one| one.share == 0) {
        if let Some(watched) = state.get_mut(&record.id) {
            watched.unjudged = 0;
        }
    }
    save(&state)?;
    let mut codes = Vec::new();
    for (parent, open) in by_parent {
        let last = open.iter().find_map(|one| state.get(&one.id)?.from.clone());
        let scout = scout::fresh(parent, last.as_deref()).await;
        for record in open {
            let watched = state.entry(record.id.clone()).or_default();
            let judged = match &scout {
                Ok((scout, from, skip)) => {
                    watched.from.clone_from(from);
                    judge(control, &records, record, scout, calls, *skip).await
                }
                Err(why) => Err(anyhow::anyhow!("cannot create a scout: {why:#}")),
            };
            codes.push(settle(control, record, watched, judged, withdraw_after, json).await?);
        }
        save(&state)?;
    }
    Ok([output::EXIT_FAIL, output::EXIT_CANNOT_JUDGE].into_iter().find(|code| codes.contains(code)).unwrap_or(0))
}

async fn judge(
    control: &Control,
    records: &[Record],
    record: &Record,
    scout: &Scout,
    calls: usize,
    skip: usize,
) -> anyhow::Result<Verdict> {
    let card = Card::load(&apply::improvement_dir(&record.id).join("card.json"))?;
    let place = whereis::of(control, &card, records, record).await?;
    let shipped = [Candidate::shipped(record, &place)];
    let verdicts = capture::judge(control, &card, &place, records, scout, &shipped, calls, skip).await?;
    verdicts.into_iter().next().context("no verdict")
}

fn tell(json: bool, line: &serde_json::Value) {
    if json { println!("{line}") } else { eprintln!("{line}") }
}

/// Withdraws `id` and logs why. Returns the exit code.
async fn withdraw(control: &Control, id: &str, watched: &mut Watched, why: String, json: bool) -> anyhow::Result<i32> {
    let line = match apply::withdraw(control, id).await {
        Ok(_) => {
            watched.unjudged = 0;
            apply::log(id, "watch", "withdrawn", json!({ "why": why }))?
        }
        // If the share is still above 0, the next round tries again.
        Err(failed) => apply::log(id, "watch", "stopped", json!({ "why": why, "withdraw": format!("{failed:#}") }))?,
    };
    tell(json, &line);
    Ok(output::EXIT_FAIL)
}

/// Acts on one verdict and logs it.
async fn settle(
    control: &Control,
    record: &Record,
    watched: &mut Watched,
    judged: anyhow::Result<Verdict>,
    withdraw_after: Option<u32>,
    json: bool,
) -> anyhow::Result<i32> {
    let id = &record.id;
    let calls = judged.as_ref().map_or(0, |verdict| verdict.judged);
    let refused = judged.as_ref().ok().filter(|verdict| verdict.is_refused() && verdict.old_against_old_different == 0);
    if let Some(verdict) = refused {
        let why = format!("differs in {}", verdict.smallest_issue().map(|issue| issue.text()).unwrap_or_default());
        return withdraw(control, id, watched, why, json).await;
    }
    if judged.as_ref().is_ok_and(|verdict| verdict.accepted) {
        watched.passed(calls);
        tell(json, &apply::log(id, "watch", "judged", json!({ "calls": calls, "accepted": true }))?);
        return Ok(output::EXIT_OK);
    }
    let why = match judged {
        Ok(verdict) => format!("{} of {} calls could be judged", verdict.judged, verdict.calls),
        Err(why) => format!("{why:#}"),
    };
    let is_last = watched.not_judged(withdraw_after);
    let more = json!({ "calls": calls, "accepted": false, "cannot_be_judged": true, "why": why });
    tell(json, &apply::log(id, "watch", "judged", more)?);
    if is_last {
        let why = format!("could not be judged {} times in a row. The last time: {why}", watched.unjudged);
        return withdraw(control, id, watched, why, json).await;
    }
    if watched.unjudged >= 3 {
        eprintln!("WARNING: {id} could not be judged {} times in a row. Decide yourself whether to keep it", watched.unjudged);
    }
    Ok(output::EXIT_CANNOT_JUDGE)
}

/// Repeats rounds until the command is stopped. A failed round is reported and does not end the loop.
pub async fn forever(
    control: &Control,
    ids: &[String],
    calls: usize,
    every: Duration,
    withdraw_after: Option<u32>,
    json: bool,
) -> anyhow::Result<i32> {
    loop {
        if let Err(why) = once(control, ids, calls, withdraw_after, json).await {
            eprintln!("this round failed: {why:#}");
        }
        tokio::time::sleep(every).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_rounds_in_a_row_without_a_verdict_lead_to_a_withdrawal() {
        let mut watched = Watched::default();
        assert!(!watched.not_judged(Some(3)));
        assert!(!watched.not_judged(Some(3)));
        watched.passed(300);
        assert_eq!((watched.unjudged, watched.rounds, watched.calls), (0, 1, 300));
        assert!(!watched.not_judged(Some(3)));
        assert!(!watched.not_judged(Some(3)));
        assert!(watched.not_judged(Some(3)));
        // A failed withdrawal is tried again in the next round.
        assert!(watched.not_judged(Some(3)));
        assert!(Watched::default().not_judged(Some(1)));
    }

    #[test]
    fn without_the_option_nothing_is_withdrawn_for_a_missing_verdict() {
        let mut watched = Watched::default();
        assert!((0..100).all(|_| !watched.not_judged(None)));
        assert_eq!(watched.unjudged, 100);
    }
}
