//! Gradual rollout (e.g. 5 -> 25 -> 100%) with health monitoring and fresh re-judgement.

use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::{Context, bail, ensure};
use kinship_plan::record::Record;
use serde_json::json;
use virtax_host_module::Control;

use crate::apply;
use crate::capture::{self, Candidate, Verdict};
use crate::health::Before;
use crate::library::Card;
use crate::output::CannotJudge;
use crate::scout;
use crate::status;
use crate::whereis;

/// Calls that a version is judged on before every machine gets it, with those of its first verdict. One that is wrong in
/// 1 call of 330 or more is caught with 95% certainty. Our `wrong-final` is wrong in 1 of 190: 300 calls miss it once in
/// 5 times, and 1,000 once in 200.
const BEFORE_ALL: usize = 1000;

pub struct Plan<'a> {
    pub steps: &'a [u8],
    pub minutes: u64,
    /// Run inside every machine that has it, and must end with 0.
    pub check: Option<&'a str>,
    pub calls: usize,
    /// Give out code without a verdict that vouches for it: only to see that the rollout stops it.
    pub unjudged: bool,
    /// A machine of the family to give it to: the family that is worked on when none.
    pub machine: Option<&'a str>,
}

/// Gives the code in `dir` (`new.bin`, `verdict.json`) to more and more machines. Whatever goes wrong on the way,
/// it is withdrawn, and the error says so.
pub async fn rollout(control: &Control, card: &Card, dir: &Path, plan: &Plan<'_>) -> anyhow::Result<String> {
    ensure!(!plan.steps.is_empty(), "a rollout needs at least one step");
    let verdict = dir.join("verdict.json");
    let mut judged = 0;
    if !plan.unjudged {
        let raw = std::fs::read(&verdict).with_context(|| format!("reading {}", verdict.display()))?;
        let found: Verdict = serde_json::from_slice(&raw).with_context(|| format!("parsing {}", verdict.display()))?;
        if let Err(why) = found.gain() {
            bail!("not worth giving out: {why}");
        }
        judged = found.judged;
    }
    let author = std::fs::read_to_string(dir.join("author.txt")).unwrap_or_else(|_| "unknown".into());
    let verdict = (!plan.unjudged).then_some(verdict.as_path());
    // Share 0: only its id says which machines are chosen.
    let new = dir.join("new.bin");
    let applied = apply::apply(control, card, &new, 0, None, author.trim(), verdict, plan.unjudged, plan.machine).await?;
    let id = applied.id;

    let Err(why) = steps(control, card, &id, plan, judged).await else { return Ok(id) };
    let what = why.to_string();
    match apply::withdraw(control, &id).await {
        Ok(_) => {
            apply::log(&id, "rollout", "withdrawn", json!({ "why": what }))?;
            Err(why.context(format!("{id} is withdrawn")))
        }
        Err(failed) => {
            apply::log(&id, "rollout", "stopped", json!({ "why": what, "withdraw": failed.to_string() }))?;
            Err(why.context(format!("{id} COULD NOT BE WITHDRAWN: {failed:#}")))
        }
    }
}

/// How many running relatives a share gives it to.
fn reached(records: &[Record], record: &Record, relatives: &[String], share: u8) -> usize {
    let tried = Record { share, ..record.clone() };
    relatives.iter().filter(|machine| status::should_have(records, &tried, machine)).count()
}

/// The smallest share from `least` up that gives it to one running relative.
fn reaching(records: &[Record], record: &Record, relatives: &[String], least: u8) -> u8 {
    (least..100).find(|share| reached(records, record, relatives, *share) > 0).unwrap_or(100)
}

async fn steps(control: &Control, card: &Card, id: &str, plan: &Plan<'_>, mut judged: usize) -> anyhow::Result<()> {
    let mut last = None;
    let mut had = 0;
    let mut had_share = 0;
    for (number, step) in plan.steps.iter().enumerate() {
        let records = apply::load_all_records()?;
        let record = records.iter().find(|one| one.id == id).context("its record is gone")?;
        let relatives = scout::relatives(&record.parent)?;
        let used = reaching(&records, record, &relatives, *step);
        let now = reached(&records, record, &relatives, used);
        // A step that reaches no other machine shows nothing new. The last one always comes: it is also for those asleep.
        if now == had && number + 1 < plan.steps.len() {
            continue;
        }
        had = now;
        if used == 100 && judged < BEFORE_ALL {
            eprintln!("{id}: {judged} calls judged so far, and {BEFORE_ALL} are needed before all get it");
            let (verdict, from) = judge_again(control, card, &records, record, (BEFORE_ALL - judged).max(capture::LEAST_CALLS), last.as_deref()).await?;
            last = from;
            judged += passed(id, had_share, &verdict)?;
        }
        let mut before = Before::new(&record.parent)?;

        let (has_it, running, seconds) = apply::set_share(control, id, used).await?;
        apply::log(id, "rollout", "share", json!({ "share": step, "used": used }))?;
        eprintln!("{id}: share {used}: {has_it} of {running} running machines, after {seconds:.1} s");
        ensure!(has_it > 0, "no machine has it, though {used} of 100 should: kinship status {id}");

        let records = apply::load_all_records()?;
        let record = records.iter().find(|one| one.id == id).context("its record is gone")?;
        let until = Instant::now() + Duration::from_secs(plan.minutes * 60);
        loop {
            let bad = before.compare(control, &records, id, plan.check)?;
            if !bad.is_empty() || Instant::now() >= until {
                apply::log(id, "rollout", "health", json!({ "bad": bad }))?;
                ensure!(bad.is_empty(), "at share {used}: {}", bad.join("; "));
                break;
            }
            tokio::time::sleep(Duration::from_secs(15)).await;
        }

        let (verdict, from) = judge_again(control, card, &records, record, plan.calls, last.as_deref()).await?;
        last = from;
        judged += passed(id, used, &verdict)?;
        had_share = used;
    }
    Ok(())
}

/// Keeps and logs a verdict at `share`. Gives how many calls it judged, or why the rollout ends here.
fn passed(id: &str, share: u8, verdict: &Verdict) -> anyhow::Result<usize> {
    let file = apply::improvement_dir(id).join(format!("verdict-{share}.json"));
    std::fs::write(&file, serde_json::to_vec_pretty(verdict)?)?;
    apply::log(id, "rollout", "judged", json!({ "verdict": file, "accepted": verdict.accepted, "calls": verdict.judged }))?;
    eprintln!("{}", verdict.text());
    if verdict.is_refused() {
        bail!("at share {share}: {}", verdict.smallest_issue().map(|issue| issue.text()).unwrap_or_default());
    }
    if !verdict.accepted {
        let told = format!("at share {share}: only {} of {} calls were judged", verdict.judged, verdict.calls);
        return Err(CannotJudge(told).into());
    }
    Ok(verdict.judged)
}

/// Judges what was given out on fresh calls of a new scout, from a relative that is not `not`. Gives that relative.
async fn judge_again(
    control: &Control,
    card: &Card,
    records: &[Record],
    record: &Record,
    calls: usize,
    not: Option<&str>,
) -> anyhow::Result<(Verdict, Option<String>)> {
    let (scout, from, skip) = scout::fresh(&record.parent, not).await?;
    let place = whereis::of(control, card, records, record).await?;
    let shipped = [Candidate::shipped(record, &place)];
    let verdicts = capture::judge(control, card, &place, records, &scout, &shipped, calls, skip).await?;
    Ok((verdicts.into_iter().next().context("no verdict")?, from))
}
