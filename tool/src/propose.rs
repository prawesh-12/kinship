//! Proposer loop: task -> external command -> static gate -> two-stage live judge -> is it faster?

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, bail, ensure};
use kinship_plan::door;
use virtax_host_module::Control;

use crate::apply;
use crate::capture::{self, Candidate, Verdict};
use crate::edits;
use crate::gate;
use crate::host::{self, TRIES};
use crate::library::Card;
use crate::output::CannotJudge;
use crate::scout::{self, Origin, Scout};
use crate::vx;
use crate::whereis::{self, Place};

const TASK_TEMPLATE: &str = include_str!("task.txt");
/// Calls that every version is tried on first: most wrong ones fail here already.
const FIRST_CALLS: usize = 40;
/// Earlier tries that the task text tells of.
const TOLD: usize = 4;

pub struct Asked<'a> {
    pub command: &'a str,
    /// Who the record names as the author; the command itself when not said.
    pub author: Option<&'a str>,
    pub tries: usize,
    pub calls: usize,
    /// Go on after the first accepted version, and take the fastest.
    pub best: bool,
    /// The most bytes a version may have, so that other functions of the library find room too.
    pub room: usize,
    /// Tell of the last tries of an earlier command, too.
    pub go_on: bool,
}

/// The first block between lines of three backticks, else all of it.
fn code_in(answer: &str) -> String {
    let mut lines = answer.lines().skip_while(|line| !line.trim_start().starts_with("```"));
    if lines.next().is_none() {
        return answer.to_string();
    }
    lines.take_while(|line| !line.trim_start().starts_with("```")).map(|line| format!("{line}\n")).collect()
}

/// What the family's processors can do, as the machines' Linux says it.
fn cpu_flags(scout: &Scout) -> anyhow::Result<BTreeSet<String>> {
    let answer = vx::inside(&scout.machine, &["grep", "-m1", "^flags", "/proc/cpuinfo"])?;
    let answer = String::from_utf8_lossy(&answer);
    let (_, flags) = answer.split_once(':').context("the scout's /proc/cpuinfo has no flags")?;
    Ok(flags.split_whitespace().map(String::from).collect())
}

fn sizes(seen: &BTreeMap<String, usize>) -> String {
    let all = seen.values().sum::<usize>().max(1) as f64;
    let mut kinds: Vec<_> = seen.iter().collect();
    kinds.sort_by_key(|(kind, _)| kind.split('-').next().and_then(|from| from.parse::<u64>().ok()));
    let line = |(kind, count): (&String, &usize)| format!("  {kind:<10} {:.0}%", *count as f64 / all * 100.0);
    kinds.into_iter().map(line).collect::<Vec<_>>().join("\n")
}

fn ask(command: &str, task: &str) -> anyhow::Result<String> {
    let mut child = Command::new("timeout")
        .args(["1800", "sh", "-c", command])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("the proposer does not start")?;
    let mut stdin = child.stdin.take().context("the proposer has no standard input")?;
    let task = task.to_string();
    // A proposer that does not read its task, such as `cat mine.c`, is fine.
    let writing = std::thread::spawn(move || stdin.write_all(task.as_bytes()));
    let done = child.wait_with_output()?;
    let _ = writing.join();
    match done.status.code() {
        Some(0) => Ok(code_in(&String::from_utf8_lossy(&done.stdout))),
        Some(124) => bail!("the proposer gave no answer within 30 minutes"),
        _ => bail!("the proposer failed ({}): {}", done.status, String::from_utf8_lossy(&done.stderr).trim()),
    }
}

/// Why a try was refused, for the next task text: sizes and the kind of difference, never an address, a register's
/// value or memory.
fn refusal(verdict: &Verdict) -> String {
    let wrong = verdict.different.len() + verdict.not_finished.len();
    let mut text = format!("behaved differently on {wrong} of {} real calls.", verdict.judged);
    if let Some(issue) = verdict.smallest_issue() {
        if let Some(size) = issue.size {
            text += &format!(" The smallest: size {size}.");
        }
        text += &format!(" What was wrong: {}.", issue.what);
    }
    if let Some(size) = verdict.same_up_to {
        text += &format!(" Sizes up to {size} were all right.");
    }
    text
}

/// The number of the last try there is for this function: no try is ever written over.
fn last_try(dir: &Path) -> usize {
    let entries = fs::read_dir(dir).into_iter().flatten().flatten();
    entries.filter_map(|entry| entry.file_name().to_str()?.parse().ok()).max().unwrap_or(0)
}

/// What the task text tells of the last tries before number `first`, from their folders.
fn told_before(all: &Path, first: usize) -> Vec<String> {
    let told = |number: usize| {
        let read = |name: &str| fs::read_to_string(all.join(number.to_string()).join(name)).ok();
        Some(format!("Try {number}: {}\nIts code:\n{}", read("reason.txt")?.trim(), read("new.c")?))
    };
    (first.saturating_sub(TOLD)..first).filter_map(told).collect()
}

struct Loop<'a> {
    control: &'a Control,
    card: &'a Card,
    place: Place,
    records: Vec<kinship_plan::record::Record>,
    scout: Scout,
    flags: BTreeSet<String>,
    room: usize,
    own_check: Option<PathBuf>,
}

enum Tried {
    /// How many times faster it is at best.
    Accepted(f64),
    Refused(String),
}

impl Loop<'_> {
    async fn judge(&self, new: &Path, calls: usize) -> anyhow::Result<Verdict> {
        let candidates = [Candidate::new(&self.place, new)?];
        let verdicts = capture::judge(
            self.control, self.card, &self.place, &self.records, &self.scout, &candidates, calls, 0,
        );
        verdicts.await?.into_iter().next().context("no verdict")
    }

    /// Gate, a few calls, all calls, speed. Every file of the try is in `dir`.
    async fn attempt(&self, dir: &Path, calls: usize) -> anyhow::Result<Tried> {
        let new = dir.join("new.bin");
        let mut gate = gate::check(&dir.join("new.c"), dir, 4096, Some(&self.flags), self.own_check.as_deref())?;
        // Code that was given out before lies there still, and needs no more room.
        if gate.passed && gate.bytes > self.room && !edits::lies_there(&self.place, &fs::read(&new)?) {
            gate.passed = false;
            gate.reasons.push(format!("{} bytes, only {} are free", gate.bytes, self.room));
        }
        if !gate.passed {
            return Ok(Tried::Refused(format!("was refused by the gate: {}.", gate.reasons.join("; "))));
        }
        let mut verdict = self.judge(&new, FIRST_CALLS.min(calls)).await?;
        if !verdict.is_refused() {
            verdict = self.judge(&new, calls).await?;
        }
        fs::write(dir.join("verdict.json"), serde_json::to_vec_pretty(&verdict)?)?;
        eprintln!("  {} bytes   {}", gate.bytes, verdict.text());
        if verdict.old_against_old_different > 0 {
            return Err(CannotJudge(format!("two runs of the original {} differ", self.card.name)).into());
        }
        if verdict.is_refused() {
            return Ok(Tried::Refused(refusal(&verdict)));
        }
        if !verdict.accepted {
            let told = format!("only {} of {} calls could be judged", verdict.judged, verdict.calls);
            return Err(CannotJudge(told).into());
        }
        Ok(match verdict.gain() {
            Ok(()) => Tried::Accepted(verdict.faster.map_or(1.0, |faster| faster.best)),
            Err(why) => Tried::Refused(format!("behaved the same, but {why}.")),
        })
    }
}

/// Asks for versions of the card's function until one is accepted. Gives its folder, or none.
pub async fn propose(
    control: &Control,
    card: &Card,
    card_path: &Path,
    asked: &Asked<'_>,
) -> anyhow::Result<Option<PathBuf>> {
    let records = apply::load_all_records()?;
    let place = whereis::find(control, card, &records, None, None).await?;
    let room = door::room(&place.code, place.end, 1).map_or(0, |free| (4096 - free % 4096).min(asked.room));

    let scout = scout::get(Origin::FamilyOf(&place.machine)).await?;
    let flags = cpu_flags(&scout)?;
    let own_check = gate::own_check(card_path);
    let trying = Loop { control, card, place, records, scout, flags, room, own_check };

    let old = capture::judge(control, card, &trying.place, &trying.records, &trying.scout, &[], 60, 0).await?;
    let old = old.into_iter().next().context("no verdict")?;
    if old.old_against_old_different > 0 || old.judged * 100 < old.calls * 95 {
        let told = format!("old against old: {} of {} calls judged, {} differ", old.judged, old.calls, old.old_against_old_different);
        return Err(CannotJudge(told).into());
    }

    let old_source = card_path.with_file_name("old.c");
    let old_source = fs::read_to_string(&old_source)
        .with_context(|| format!("the proposer needs the original's source in {}", old_source.display()))?;
    let features = gate::known_features()
        .filter(|(flag, _)| trying.flags.contains(*flag))
        .map(|(_, gcc)| gcc)
        .collect::<Vec<_>>()
        .join(", ");
    host::make_state_dir()?;
    let all = PathBuf::from(TRIES).join(&card.name);
    let first = last_try(&all) + 1;
    let mut earlier: Vec<String> = if asked.go_on { told_before(&all, first) } else { Vec::new() };
    let mut accepted: Option<(f64, PathBuf)> = None;

    for number in first..first + asked.tries {
        let dir = all.join(number.to_string());
        fs::create_dir_all(&dir)?;
        let task = TASK_TEMPLATE
            .replace("{file}", &card.file)
            .replace("{name}", &card.name)
            .replace("{about}", &card.about)
            .replace("{signature}", &card.signature)
            .replace("{old_source}", &old_source)
            .replace("{room}", &room.to_string())
            .replace("{features}", &features)
            .replace("{sizes}", &sizes(&old.sizes))
            .replace("{earlier}", &earlier[earlier.len().saturating_sub(TOLD)..].join("\n"));
        fs::write(dir.join("task.txt"), &task)?;

        eprintln!("try {number}");
        let code = match ask(asked.command, &task) {
            Ok(code) => code,
            Err(why) => {
                fs::write(dir.join("reason.txt"), format!("{why:#}\n"))?;
                eprintln!("  {why:#}");
                continue;
            }
        };
        fs::write(dir.join("new.c"), &code)?;
        fs::write(dir.join("author.txt"), format!("{}\n", asked.author.unwrap_or(asked.command)))?;
        match trying.attempt(&dir, asked.calls).await? {
            Tried::Accepted(times) => {
                fs::write(dir.join("reason.txt"), format!("accepted: at best {times:.2} times the speed\n"))?;
                eprintln!("  ACCEPTED");
                earlier.push(format!("Try {number} was right, and at best {times:.2} times as fast.\nIts code:\n{code}"));
                if accepted.as_ref().is_none_or(|(best, _)| times > *best) {
                    accepted = Some((times, dir));
                }
                if !asked.best {
                    break;
                }
            }
            Tried::Refused(why) => {
                fs::write(dir.join("reason.txt"), format!("{why}\n"))?;
                eprintln!("  REFUSED: it {why}");
                earlier.push(format!("Try {number} {why}\nIts code:\n{code}"));
            }
        }
    }
    ensure!(asked.tries > 0, "--tries must be at least 1");
    Ok(accepted.map(|(_, dir)| dir))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_block_of_an_answer_is_its_code() {
        assert_eq!(code_in("Here:\n```c\nint a;\nint b;\n```\nand\n```\nint c;\n```\n"), "int a;\nint b;\n");
        assert_eq!(code_in("int a;\n"), "int a;\n");
    }

    #[test]
    fn a_proposer_may_leave_its_task_unread() {
        let long = "x".repeat(1 << 20);
        assert_eq!(ask("echo 'int a;'", &long).unwrap(), "int a;\n");
        assert!(ask("exit 3", &long).is_err());
    }

    #[test]
    fn sizes_are_told_from_small_to_large() {
        let seen = BTreeMap::from([("0".into(), 1), ("16-255".into(), 2), ("1-15".into(), 1), ("65536-".into(), 0)]);
        let told = sizes(&seen);
        let at = |kind: &str| told.find(&format!("  {kind} ")).unwrap();
        assert!(at("0") < at("1-15") && at("1-15") < at("16-255") && at("16-255") < at("65536-"), "{told}");
    }
}
