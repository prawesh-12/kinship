//! `kinship rollout`: gives a version to more and more machines (5, 25, then 100% by default), and checks machine
//! health and judges new calls at every step.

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

/// The number of judged calls a version needs before every machine gets it, including those of its first verdict. This
/// catches a version that is wrong in 1 of 330 calls with 95% certainty. `wrong-final` is wrong in 1 of 190 calls. 300
/// calls miss it once in 5 times, and 1,000 calls once in 200 times.
const BEFORE_ALL: usize = 1000;

pub struct Plan<'a> {
    pub steps: &'a [u8],
    pub minutes: u64,
    /// Command to run inside every machine that has the version. It must exit with 0.
    pub check: Option<&'a str>,
    pub calls: usize,
    /// Rolls out code that has no passing verdict. Used only to test that the rollout stops a wrong version.
    pub unjudged: bool,
    /// The family machine to start from. Defaults to the current family.
    pub machine: Option<&'a str>,
}

/// Rolls out the code in `dir` (`new.bin` and `verdict.json`) step by step. If anything fails on the way, the version
/// is withdrawn and the error says so.
pub async fn rollout(control: &Control, card: &Card, dir: &Path, plan: &Plan<'_>) -> anyhow::Result<String> {
    ensure!(!plan.steps.is_empty(), "a rollout needs at least one step");
    let verdict = dir.join("verdict.json");
    let mut judged = 0;
    if !plan.unjudged {
        let raw = std::fs::read(&verdict).with_context(|| format!("reading {}", verdict.display()))?;
        let found: Verdict = serde_json::from_slice(&raw).with_context(|| format!("parsing {}", verdict.display()))?;
        if let Err(why) = found.gain() {
            bail!("this version is not worth rolling out: {why}");
        }
        judged = found.judged;
    }
    let author = std::fs::read_to_string(dir.join("author.txt")).unwrap_or_else(|_| "unknown".into());
    let verdict = (!plan.unjudged).then_some(verdict.as_path());
    // Starts at share 0. The new ID is needed to know which machines are selected at each step.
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

/// How many running machines of the family get it at this share.
fn reached(records: &[Record], record: &Record, relatives: &[String], share: u8) -> usize {
    let tried = Record { share, ..record.clone() };
    relatives.iter().filter(|machine| status::should_have(records, &tried, machine)).count()
}

/// The smallest share, starting at `least`, that reaches at least one running machine.
fn reaching(records: &[Record], record: &Record, relatives: &[String], least: u8) -> u8 {
    (least..100).find(|share| reached(records, record, relatives, *share) > 0).unwrap_or(100)
}

async fn steps(control: &Control, card: &Card, id: &str, plan: &Plan<'_>, mut judged: usize) -> anyhow::Result<()> {
    let mut last = None;
    let mut had = 0;
    let mut had_share = 0;
    for (number, step) in plan.steps.iter().enumerate() {
        let records = apply::load_all_records()?;
        let record = records.iter().find(|one| one.id == id).context("the record of this improvement was removed")?;
        let relatives = scout::relatives(&record.parent)?;
        let used = reaching(&records, record, &relatives, *step);
        let now = reached(&records, record, &relatives, used);
        // A step that reaches no new machine tells nothing, so it is skipped. The last step always runs, because it
        // also covers machines that are asleep.
        if now == had && number + 1 < plan.steps.len() {
            continue;
        }
        had = now;
        if used == 100 && judged < BEFORE_ALL {
            eprintln!("{id}: {judged} calls judged so far. {BEFORE_ALL} are needed before every machine gets it");
            let (verdict, from) = judge_again(control, card, &records, record, (BEFORE_ALL - judged).max(capture::LEAST_CALLS), last.as_deref()).await?;
            last = from;
            judged += passed(id, had_share, &verdict)?;
        }
        let mut before = Before::new(&record.parent)?;

        let (has_it, running, seconds) = apply::set_share(control, id, used).await?;
        apply::log(id, "rollout", "share", json!({ "share": step, "used": used }))?;
        eprintln!("{id}: at {used}%, {has_it} of {running} running machines have it, after {seconds:.1} s");
        ensure!(has_it > 0, "no machine has it, although the share is {used}%. To see why, run: kinship status {id}");

        let records = apply::load_all_records()?;
        let record = records.iter().find(|one| one.id == id).context("the record of this improvement was removed")?;
        let until = Instant::now() + Duration::from_secs(plan.minutes * 60);
        loop {
            let bad = before.compare(control, &records, id, plan.check)?;
            if !bad.is_empty() || Instant::now() >= until {
                apply::log(id, "rollout", "health", json!({ "bad": bad }))?;
                ensure!(bad.is_empty(), "at {used}%: {}", bad.join("; "));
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

/// Saves and logs the verdict at `share`. Returns the number of judged calls, or the reason to stop the rollout.
fn passed(id: &str, share: u8, verdict: &Verdict) -> anyhow::Result<usize> {
    let file = apply::improvement_dir(id).join(format!("verdict-{share}.json"));
    std::fs::write(&file, serde_json::to_vec_pretty(verdict)?)?;
    apply::log(id, "rollout", "judged", json!({ "verdict": file, "accepted": verdict.accepted, "calls": verdict.judged }))?;
    eprintln!("{}", verdict.text());
    if verdict.is_refused() {
        bail!("at {share}%: {}", verdict.smallest_issue().map(|issue| issue.text()).unwrap_or_default());
    }
    if !verdict.accepted {
        let told = format!("at {share}%: only {} of {} calls could be judged", verdict.judged, verdict.calls);
        return Err(CannotJudge(told).into());
    }
    Ok(verdict.judged)
}

/// Judges the rolled-out version on new calls. The scout is forked from a family machine other than `not`, which is
/// returned.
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
