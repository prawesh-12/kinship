//! One improvement for many families: each other family here with the same library gets its own two layers, after a
//! live check on calls of its own. The first verdict saves the writing, and never stands in for that check.

use std::fs;
use std::path::PathBuf;

use anyhow::{Context, bail, ensure};
use kinship_plan::record::Record;
use serde::Serialize;
use virtax_host_module::Control;

use crate::apply;
use crate::capture::{self, Candidate};
use crate::host::{self, SPREAD};
use crate::library::Card;
use crate::output;
use crate::rollout::{self, Plan};
use crate::scout::{self, Origin};
use crate::whereis;

/// What came of one family.
#[derive(Debug, Clone, Serialize)]
pub struct Family {
    /// Its lowest layer, which no other family has.
    pub base: String,
    pub machines: usize,
    /// The improvement it has now, when it got one.
    pub id: Option<String>,
    /// Whether it could not be said if the code is right there: not a refusal.
    pub not_judged: bool,
    pub result: String,
}

/// Gives the code of `id` to every other running family that has the same build of the library.
pub async fn spread(control: &Control, id: &str, plan: &Plan<'_>) -> anyhow::Result<Vec<Family>> {
    let records = apply::load_all_records()?;
    let record = records.iter().find(|one| one.id == id).with_context(|| format!("unknown improvement id: {id}"))?;
    ensure!(record.share == 100, "{id} is at share {}: spread what its own family has in full", record.share);
    let mut found = Vec::new();
    for (base, ids) in scout::families()? {
        let machines = host::machines()?;
        if ids.iter().filter_map(|id| machines.get(id)).any(|region| region.under.contains(&record.parent)) {
            continue;
        }
        let Some(machine) = ids.first() else { continue };
        eprintln!("{base}: {} machines", ids.len());
        let mut family = Family { base, machines: ids.len(), id: None, not_judged: false, result: String::new() };
        match give(control, record, plan, machine, &family.base).await {
            Ok(Given::Now(new)) => {
                family.result = format!("{new} is at 100");
                family.id = Some(new);
            }
            Ok(Given::Before(old)) => {
                family.result = format!("has the same code already, as {old}");
                family.id = Some(old);
            }
            Err(why) => {
                family.not_judged = output::exit_code(&why) == output::EXIT_CANNOT_JUDGE;
                family.result = format!("left out: {why:#}");
            }
        }
        eprintln!("  {}", family.result);
        found.push(family);
    }
    Ok(found)
}

enum Given {
    Now(String),
    Before(String),
}

async fn give(control: &Control, record: &Record, plan: &Plan<'_>, machine: &str, base: &str) -> anyhow::Result<Given> {
    let from = apply::improvement_dir(&record.id);
    let card = Card::load(&from.join("card.json"))?;
    let records = apply::load_all_records()?;
    let place = whereis::find(control, &card, &records, None, Some(machine)).await?;
    ensure!(
        place.function.build_id == record.function.build_id,
        "its {} is another build: {}",
        card.file,
        place.function.build_id
    );
    let code = |one: &Record| one.edits.iter().find(|edit| !capture::is_door(edit)).map(|edit| edit.new.clone());
    if let Some(same) = records.iter().find(|one| Some(&one.id) == place.replaces.as_ref() && code(one) == code(record)) {
        return Ok(Given::Before(same.id.clone()));
    }

    let dir = PathBuf::from(SPREAD).join(&record.id).join(base);
    host::make_state_dir()?;
    fs::create_dir_all(&dir)?;
    for name in ["new.bin", "author.txt"] {
        fs::copy(from.join(name), dir.join(name)).with_context(|| format!("copying {name} of {}", record.id))?;
    }
    let scout = scout::get(Origin::FamilyOf(machine)).await?;
    let candidates = [Candidate::new(&place, &dir.join("new.bin"))?];
    let verdicts = capture::judge(control, &card, &place, &records, &scout, &candidates, plan.calls, 0).await;
    drop(scout);
    // A family that never calls it cannot be judged. That is no refusal.
    let verdict = verdicts.map_err(|why| output::CannotJudge(format!("{why:#}")))?;
    let verdict = verdict.into_iter().next().context("no verdict")?;
    eprintln!("  {}", verdict.text());
    fs::write(dir.join("verdict.json"), serde_json::to_vec_pretty(&verdict)?)?;
    if verdict.is_refused() {
        bail!("REFUSED there: {}", verdict.smallest_issue().map(|issue| issue.text()).unwrap_or_default());
    }
    if !verdict.accepted {
        let told = format!("{} of {} calls could be judged", verdict.judged, verdict.calls);
        return Err(output::CannotJudge(told).into());
    }
    let here = Plan { machine: Some(machine), ..*plan };
    let new = rollout::rollout(control, &card, &dir, &here).await?;
    apply::log(&new, "spread", "given", serde_json::json!({ "from": record.id }))?;
    Ok(Given::Now(new))
}

pub fn format(families: &[Family]) -> String {
    if families.is_empty() {
        return "no other family runs here".into();
    }
    let line = |one: &Family| format!("{}  {} machines  {}", one.base, one.machines, one.result);
    families.iter().map(line).collect::<Vec<_>>().join("\n")
}

/// 0: every other family has it. 3: one could not be judged. 1: one was left out for another reason.
pub fn exit_code(families: &[Family]) -> i32 {
    let out = |one: &&Family| one.id.is_none();
    match families.iter().filter(out).map(|one| one.not_judged).reduce(|all, one| all && one) {
        None => output::EXIT_OK,
        Some(true) => output::EXIT_CANNOT_JUDGE,
        Some(false) => output::EXIT_FAIL,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_family_left_out_is_never_an_ok() {
        let family = |id: Option<&str>, not_judged| Family {
            base: "b".into(),
            machines: 1,
            id: id.map(String::from),
            not_judged,
            result: String::new(),
        };
        assert_eq!(exit_code(&[]), output::EXIT_OK);
        assert_eq!(exit_code(&[family(Some("crc32_z-3"), false)]), output::EXIT_OK);
        assert_eq!(exit_code(&[family(Some("crc32_z-3"), false), family(None, true)]), output::EXIT_CANNOT_JUDGE);
        assert_eq!(exit_code(&[family(None, true), family(None, false)]), output::EXIT_FAIL);
    }
}
