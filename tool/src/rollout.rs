//! `kinship rollout`: gives a version to more and more machines (5, 25, then 100% by default), and checks machine
//! health and judges new calls at every step. No step reaches every running machine before [`BEFORE_ALL`] calls were
//! equal. `spread` and `cycle` use this too, but `apply` and `share` do what a person asks and do not count calls.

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

/// The number of equal live calls a version needs before a rollout gives it to every running machine, including those
/// of its first verdict. This catches a version that is wrong in 1 of 330 calls with 95% certainty. `wrong-final` is
/// wrong in 1 of 200 calls. 300 calls miss it about once in 5 times, and 1,000 calls once in 150 times.
const BEFORE_ALL: usize = 1000;
/// How many verdicts to ask for, at most, to reach [`BEFORE_ALL`].
const TRIES: usize = 3;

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
        judged = found.same;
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

/// Whether no running machine that may have it is left without it at this share. In a small family, that can happen far
/// below 100%. At 100%, sleeping and future machines get it too.
fn reaches_all(records: &[Record], record: &Record, relatives: &[String], share: u8) -> bool {
    share >= 100 || reached(records, record, relatives, share) == reached(records, record, relatives, 100)
}

/// Judges more calls with `judge` until [`BEFORE_ALL`] are equal, and returns their number. `judge` gets the number of
/// calls to judge and returns how many were equal. That can be fewer, because a verdict accepts a few calls that could
/// not be judged, and a scout can run out of calls.
async fn enough(mut judged: usize, mut judge: impl AsyncFnMut(usize) -> anyhow::Result<usize>) -> anyhow::Result<usize> {
    for _ in 0..TRIES {
        if judged >= BEFORE_ALL {
            break;
        }
        // With no more than the minimum, a single call that cannot be judged would fail the verdict.
        judged += judge((BEFORE_ALL - judged).max(2 * capture::LEAST_CALLS)).await?;
    }
    if judged < BEFORE_ALL {
        let told = format!("only {judged} equal calls after {TRIES} more verdicts, but every machine gets it only after {BEFORE_ALL}");
        return Err(CannotJudge(told).into());
    }
    Ok(judged)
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
        let mut before = Before::new(&record.parent)?;
        // Ask again which machines run, because one may have gone to sleep since.
        if judged < BEFORE_ALL && reaches_all(&records, record, &scout::relatives(&record.parent)?, used) {
            eprintln!("{id}: {judged} calls judged so far. {BEFORE_ALL} are needed before every machine gets it");
            judged = enough(judged, async |calls| {
                let (verdict, from) = judge_again(control, card, &records, record, calls, last.as_deref()).await?;
                last = from;
                passed(id, had_share, &verdict)
            })
            .await?;
            before = Before::new(&record.parent)?;
        }

        let (found, seconds) = apply::set_share(control, id, used).await?;
        let (has_it, running) = (found.counts.has_it, found.running);
        apply::log(id, "rollout", "share", json!({ "share": step, "used": used }))?;
        eprintln!("{id}: at {used}%, {has_it} of {running} running machines have it, after {seconds:.1} s");
        ensure!(has_it > 0, "no machine has it, although the share is {used}%. To see why, run: kinship status {id}");
        ensure!(found.counts.has_other == 0, "{} running machines have a newer version of the function, which hides {id}", found.counts.has_other);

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

/// Saves and logs the verdict at `share`. Returns the number of equal calls, or the reason to stop the rollout.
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
    Ok(verdict.same)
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

#[cfg(test)]
mod tests {
    use kinship_plan::record::Function;

    use super::*;

    fn record(id: &str) -> Record {
        Record {
            id: id.into(),
            function: Function { file: "/usr/lib/libz.so.1".into(), name: "adler32_z".into(), build_id: "ab12".into() },
            parent: "base".into(),
            size: 1 << 30,
            layers: vec!["code".into(), "door".into()],
            share: 0,
            order: 1,
            rests_on: vec![],
            replaces: None,
            edits: vec![],
            stones: vec![],
            needs: vec![],
            author: String::new(),
        }
    }

    fn machines(ids: &[u8]) -> Vec<String> {
        ids.iter().map(|id| format!("mch_{id}")).collect()
    }

    #[test]
    fn the_first_step_of_a_family_of_one_reaches_everyone_and_that_of_two_is_a_canary() {
        let record = record("adler-1");
        let records = [record.clone()];
        let one = machines(&[0]);
        let share = reaching(&records, &record, &one, 5);
        assert!(share < 100, "the old check looked only for 100%");
        assert!(reaches_all(&records, &record, &one, share));

        let two = machines(&[0, 1]);
        let share = reaching(&records, &record, &two, 5);
        assert_eq!(reached(&records, &record, &two, share), 1);
        assert!(!reaches_all(&records, &record, &two, share));
        // The second machine is in at 65%, long before the last step.
        assert!(!reaches_all(&records, &record, &two, 64));
        assert!(reaches_all(&records, &record, &two, 65));
    }

    #[test]
    fn a_large_family_has_canaries_at_5_and_25_and_sleeping_machines_count_at_100() {
        let record = record("adler-1");
        let records = [record.clone()];
        let many: Vec<String> = (0..200).map(|id| format!("mch_{id}")).collect();
        for share in [5, 25] {
            assert!(reached(&records, &record, &many, share) > 0);
            assert!(!reaches_all(&records, &record, &many, share));
        }
        assert!(reaches_all(&records, &record, &many, 100));
        assert!(reaches_all(&records, &record, &[], 100));
    }

    #[test]
    fn only_machines_that_may_have_it_count_as_all() {
        // Of the two machines, only mch_1 has the improvement below at 21%.
        let lower = Record { share: 21, ..record("adler-1") };
        let higher = Record { order: 2, rests_on: vec!["adler-1".into()], ..record("crc-1") };
        let records = [lower, higher.clone()];
        let two = machines(&[0, 1]);
        assert_eq!(reached(&records, &higher, &two, 100), 1);
        assert!(!reaches_all(&records, &higher, &two, 62));
        assert!(reaches_all(&records, &higher, &two, 63));

        let impossible = Record { needs: vec!["no_such_feature".into()], ..record("adler-1") };
        assert!(reaches_all(std::slice::from_ref(&impossible), &impossible, &two, 5));
    }

    #[tokio::test]
    async fn calls_count_only_when_they_were_equal_and_the_tries_are_limited() {
        // The first verdict accepts 98% of the calls that were asked for, so it takes a second one.
        let mut asked = Vec::new();
        let judged = enough(100, async |calls| {
            asked.push(calls);
            Ok(calls * 98 / 100)
        });
        assert_eq!(judged.await.unwrap(), 100 + 882 + 196);
        assert_eq!(asked, [900, 200]);

        let mut tries = 0;
        let judged = enough(100, async |_| {
            tries += 1;
            Ok(100)
        });
        let why = judged.await.unwrap_err();
        assert!(why.is::<CannotJudge>(), "{why}");
        assert_eq!(tries, TRIES);

        let judged = enough(BEFORE_ALL, async |_| anyhow::bail!("nothing is left to judge"));
        assert_eq!(judged.await.unwrap(), BEFORE_ALL);
        let judged = enough(999, async |_| anyhow::bail!("a call differs"));
        assert_eq!(judged.await.unwrap_err().to_string(), "a call differs");
    }
}
