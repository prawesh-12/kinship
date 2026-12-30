//! Twin runner: executes one call in two side-by-side copies (old vs new)
//! and verifies whether observable registers and user-space memory match.

pub mod callfile;
pub mod compare;
pub mod machine;
pub mod memory;
pub mod pages;
pub mod speed;
pub mod state;
pub mod walk;

use std::collections::BTreeSet;
use std::time::Duration;

use kvm_ioctls::Kvm;
use serde::{Deserialize, Serialize};

pub use compare::{Diff, Returns};
pub use machine::{Limits, Ran, Stop};
pub use memory::{Mapped, Memory, OnDemand};
pub use pages::{PAGE_SIZE, Page, Put, RamFile, Source, Tape, apply_puts};
pub use state::{State, Vector};

/// A single captured function call ready to be judged.
#[derive(Debug, Clone)]
pub struct Call {
    pub state: State,
    pub memory: u64,
    pub number: u32,
}

/// One candidate version of a function, represented as bytes to patch into guest pages.
#[derive(Debug, Clone)]
pub struct Version {
    pub name: String,
    pub puts: Vec<Put>,
    /// Offset of the version from the function's entry. It is 0 unless callers jump directly to the new code.
    pub begins: i64,
}

/// Outcome of comparing one candidate version against the original on a single call.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Outcome {
    Same,
    Different {
        register: Option<String>,
        bytes: u64,
        first: Option<u64>,
    },
    NotFinished {
        why: String,
    },
    CannotJudge {
        why: String,
    },
}

/// Why a call cannot be judged when two runs of the original disagree. One such call makes the whole verdict unusable.
pub const OLD_DIFFERS: &str = "two runs of the original differ";

fn describe_stop(stop: &Stop) -> String {
    match stop {
        Stop::Returned => "returned".into(),
        Stop::Time => "time limit exceeded".into(),
        Stop::Device(w) => format!("it used a device: {w}"),
        Stop::Missing(p) => format!("page {p} is missing"),
        Stop::Crashed(w) => format!("crashed: {w}"),
    }
}

/// Run `old` twice (confirming determinism) and each version in `new` once on `call`
/// using `OnDemand` memory backed by `source` (requires root / CAP_SYS_PTRACE for userfaultfd).
pub fn judge(
    call: &Call,
    source: &mut dyn Source,
    old: &Version,
    new: &[Version],
    limits: &Limits,
) -> anyhow::Result<Vec<Outcome>> {
    judge_with_returns(call, source, old, new, limits, Returns::Integer)
}

/// Like [`judge`], but with an explicit return-value comparison mode.
pub fn judge_with_returns(
    call: &Call,
    source: &mut dyn Source,
    old: &Version,
    new: &[Version],
    limits: &Limits,
    returns: Returns,
) -> anyhow::Result<Vec<Outcome>> {
    judge_on_tape(call, &mut Tape::new(source), old, new, limits, returns)
}

/// Like [`judge_with_returns`], but with a tape that the caller keeps, so the same call can be timed or saved later.
pub fn judge_on_tape(
    call: &Call,
    tape: &mut Tape<'_>,
    old: &Version,
    new: &[Version],
    limits: &Limits,
    returns: Returns,
) -> anyhow::Result<Vec<Outcome>> {
    let kvm = Kvm::new()?;
    let sregs = call.state.sregs()?;
    let regs = call.state.regs()?;

    let Some(ret_addr) = machine::read_return_address(regs.rsp, sregs.cr3, sregs.cr4, |pfn| {
        tape.copy_page(pfn).ok().flatten()
    }) else {
        return Ok(new
            .iter()
            .map(|_| Outcome::CannotJudge {
                why: "cannot read the return address".into(),
            })
            .collect());
    };

    let (old_ran1, old_touched1, old_mem1) =
        run_once_on_demand(&kvm, call, ret_addr, tape, old, limits)?;
    if !matches!(old_ran1.stop, Stop::Returned) {
        let why = format!("the original did not finish: {}", describe_stop(&old_ran1.stop));
        return Ok(new
            .iter()
            .map(|_| Outcome::CannotJudge { why: why.clone() })
            .collect());
    }

    let (old_ran2, old_touched2, old_mem2) =
        run_once_on_demand(&kvm, call, ret_addr, tape, old, limits)?;
    if !matches!(old_ran2.stop, Stop::Returned) {
        let why = format!(
            "the original did not finish the second time: {}",
            describe_stop(&old_ran2.stop)
        );
        return Ok(new
            .iter()
            .map(|_| Outcome::CannotJudge { why: why.clone() })
            .collect());
    }

    let read_from = |mem: &OnDemand, touched: &BTreeSet<u64>, puts: &[Put], tape: &mut Tape<'_>| {
        // Snapshot touched pages first so the closure borrows only immutable data.
        let mut owned = std::collections::BTreeMap::new();
        for &pfn in touched {
            owned.insert(pfn, Box::new(mem.read_page(pfn)));
        }
        let mut base = std::collections::BTreeMap::new();
        for (pfn, page) in tape.recorded() {
            base.insert(pfn, page.clone());
        }
        let puts_owned = puts.to_vec();
        move |pfn: u64| -> Option<Page> {
            if let Some(p) = owned.get(&pfn) {
                return Some(p.clone());
            }
            let mut p = base.get(&pfn)?.clone();
            apply_puts(pfn, &mut p, &puts_owned);
            Some(p)
        }
    };

    let o1_reader = read_from(&old_mem1, &old_touched1, &old.puts, tape);
    let o2_reader = read_from(&old_mem2, &old_touched2, &old.puts, tape);
    let self_diff = compare::compare(
        sregs.cr3,
        sregs.cr4,
        &old_ran1.regs,
        old_ran1.control,
        &old_ran2.regs,
        old_ran2.control,
        returns,
        &old_touched1,
        &old_touched2,
        o1_reader,
        o2_reader,
        |pfn| tape.copy_page(pfn).ok().flatten(),
        &old.puts,
    );
    if !self_diff.is_same() {
        return Ok(new
            .iter()
            .map(|_| Outcome::CannotJudge {
                why: OLD_DIFFERS.into(),
            })
            .collect());
    }

    let mut outcomes = Vec::with_capacity(new.len());
    for candidate in new {
        let (cand_ran, cand_touched, cand_mem) =
            run_once_on_demand(&kvm, call, ret_addr, tape, candidate, limits)?;
        if !matches!(cand_ran.stop, Stop::Returned) {
            outcomes.push(Outcome::NotFinished {
                why: describe_stop(&cand_ran.stop),
            });
            continue;
        }

        let mut ignore_puts = old.puts.clone();
        ignore_puts.extend_from_slice(&candidate.puts);

        let o_reader = read_from(&old_mem1, &old_touched1, &old.puts, tape);
        let n_reader = read_from(&cand_mem, &cand_touched, &candidate.puts, tape);
        let diff = compare::compare(
            sregs.cr3,
            sregs.cr4,
            &old_ran1.regs,
            old_ran1.control,
            &cand_ran.regs,
            cand_ran.control,
            returns,
            &old_touched1,
            &cand_touched,
            o_reader,
            n_reader,
            |pfn| tape.copy_page(pfn).ok().flatten(),
            &ignore_puts,
        );
        if diff.is_same() {
            outcomes.push(Outcome::Same);
        } else {
            outcomes.push(Outcome::Different {
                register: diff.register,
                bytes: diff.bytes,
                first: diff.first,
            });
        }
    }

    Ok(outcomes)
}

fn run_once_on_demand(
    kvm: &Kvm,
    call: &Call,
    ret_addr: u64,
    tape: &mut Tape<'_>,
    version: &Version,
    limits: &Limits,
) -> anyhow::Result<(Ran, BTreeSet<u64>, OnDemand)> {
    let mut mem = OnDemand::new(call.memory)?;
    let mut regs = call.state.regs()?;
    regs.rip = regs.rip.wrapping_add_signed(version.begins);
    let state = call.state.with_regs(&regs);
    let ran = machine::run_on_demand(kvm, &mut mem, &state, ret_addr, tape, &version.puts, limits)?;
    let touched = mem.touched()?;
    Ok((ran, touched, mem))
}

/// Default execution limit for one twin call (2 seconds).
pub fn default_limits() -> Limits {
    Limits {
        time: Duration::from_secs(2),
    }
}
