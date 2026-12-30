//! Stops a scout at real calls through the `Catch`, `Caught`, and `LetOn` requests of its vmm, and judges new code on
//! each call.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, bail, ensure};
use kinship_plan::record::{PageEdit, Record};
use kinship_twin::callfile::{CallFile, CallHeader, write_call_file};
use kinship_twin::pages::{Page, Put, Source, Tape};
use kinship_twin::speed::{self, Kept, LoopPlace};
use kinship_twin::walk;
use kinship_twin::state::{State, Vector};
use kinship_twin::{Call, Outcome, Returns, Version};
use serde::{Deserialize, Serialize};
use virtax_host_module::Control;
use virtax_vmm::{CatchRequest, CaughtRequest, LetOnRequest, Trap, caught_answer};

use crate::apply::sha256_hex;
use crate::edits;
use crate::host;
use crate::library::{Card, Changes};
use crate::output;
use crate::scout::Scout;
use crate::whereis::Place;

/// A verdict needs at least this many judged calls.
pub const LEAST_CALLS: usize = 100;
/// How many stops to make per judged call, so that rare sizes are included too.
const MOST_STOPS_FOR_A_CALL: usize = 50;
/// For a function without a size argument, one in this many calls is judged, chosen at random. Consecutive calls are
/// too similar, for example when they all come from the start of one file.
const ONE_IN: usize = 20;
/// How long to wait for a call. An agent may be busy with other work for a while.
const NEXT_CALL: Duration = Duration::from_secs(60);
const LONGEST: Duration = Duration::from_secs(600);
/// Number of calls of each kind to time.
const TIMED: usize = 3;
/// The same for functions without a size argument, where one call can take ten times as long as another.
const TIMED_WITHOUT_SIZE: usize = 30;
/// Allowed slowdown per call in nanoseconds. The jump through the door costs about one, whatever the new code does.
const DOOR_COST: f64 = 2.0;

/// Where the calls to a function arrive in one scout.
#[derive(Debug, Clone, Copy)]
struct Arrival {
    page: u64,
    offset: usize,
    /// The original bytes at that address, which the vmm's breakpoint replaces.
    first_bytes: [u8; 4],
    /// Offset of that address from the original's entry. In a scout forked from an improved machine, calls go to the
    /// new code.
    behind: i64,
}

impl Arrival {
    fn of(control: &Control, scout: &Scout, place: &Place) -> anyhow::Result<Self> {
        let entry = Self {
            page: place.entry_page,
            offset: place.entry % 4096,
            first_bytes: place.first_bytes,
            behind: 0,
        };
        let Some(call) = place.calls.first() else { return Ok(entry) };
        let page = place.pages.get(&(call / 4096)).context("a call is in a page that was not inspected")?;
        let there = host::page(control, &scout.region.name, *page)?;
        let far = there[call % 4096 + 1..].first_chunk().map_or(0, |far| i32::from_le_bytes(*far));
        let leads = call + 5;
        let behind = leads as i64 + i64::from(far) - place.entry as i64;
        if behind == 0 {
            return Ok(entry);
        }
        let to = place.entry as i64 + behind;
        ensure!(to / 4096 == place.free_start() as i64 / 4096, "the scout's calls go neither to the original function nor to a version of it");
        let offset = (to % 4096) as usize;
        let new = host::page(control, &scout.region.name, place.free_page)?;
        let first_bytes = *new[offset..].first_chunk().context("a version starts too close to the end of a page")?;
        Ok(Self { page: place.free_page, offset, first_bytes, behind })
    }
}

/// Reads the memory of a stopped scout directly through its layers.
struct ScoutSource<'a> {
    control: &'a Control,
    region: &'a str,
    size: u64,
    arrival: Arrival,
}

impl Source for ScoutSource<'_> {
    fn page(&mut self, number: u64) -> anyhow::Result<Option<Page>> {
        if number.saturating_mul(4096) >= self.size {
            return Ok(None);
        }
        let mut page = host::page(self.control, self.region, number)?;
        let Arrival { offset, first_bytes, .. } = self.arrival;
        if number == self.arrival.page {
            page[offset..offset + first_bytes.len()].copy_from_slice(&first_bytes);
        }
        Ok(Some(page))
    }
}

fn state_of(processor: &virtax_vmm::proto::saved::Processor) -> State {
    State {
        regs: processor.regs.clone(),
        sregs: processor.sregs.clone(),
        vector: Vector::Xsave(processor.xsave.clone()),
        xcrs: processor.xcrs.clone(),
        cpuid: processor.cpuid.clone(),
        msrs: processor.msrs.iter().map(|msr| (msr.index, msr.data)).collect(),
    }
}

/// The one kind that all calls of a function without a size argument have.
const ANY: &str = "any";

/// The kind of a call, based on its size. A verdict must cover small and large calls alike.
pub fn kind(size: Option<u64>) -> &'static str {
    match size {
        None => ANY,
        Some(0) => "0",
        Some(1..=15) => "1-15",
        Some(16..=255) => "16-255",
        Some(256..=4095) => "256-4095",
        Some(4096..=65535) => "4096-65535",
        Some(_) => "65536-",
    }
}

fn argument(state: &State, index: usize) -> anyhow::Result<u64> {
    let regs = state.regs()?;
    [regs.rdi, regs.rsi, regs.rdx, regs.rcx, regs.r8, regs.r9]
        .get(index)
        .copied()
        .with_context(|| format!("the card names argument {index}, but only arguments 0 to 5 are passed in registers"))
}

fn returns(card: &Card) -> anyhow::Result<Returns> {
    match card.returns.as_str() {
        "integer" => Ok(Returns::Integer),
        "integer32" => Ok(Returns::Integer32),
        "nothing" => Ok(Returns::Nothing),
        other => bail!("a function that returns \"{other}\" cannot be judged"),
    }
}

async fn next_stop(orders: &mut host::Orders) -> anyhow::Result<Option<caught_answer::Held>> {
    let start = Instant::now();
    while start.elapsed() < NEXT_CALL {
        if let Some(held) = orders.caught(CaughtRequest {}).await?.into_inner().held {
            return Ok(Some(held));
        }
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    Ok(None)
}

/// Stops the scout at each call to the function and passes the state to `each`, until `each` has enough. Afterwards the
/// scout runs freely again, even after an error.
async fn each_stop(
    scout: &Scout,
    place: &Place,
    arrival: Arrival,
    skip: usize,
    mut each: impl FnMut(State) -> anyhow::Result<bool>,
) -> anyhow::Result<()> {
    let mut orders = scout.orders();
    let trap = Trap { page: arrival.page, offset: arrival.offset as u32 };
    orders.catch(CatchRequest { trap: Some(trap) }).await.context("the scout cannot be stopped: is the vmm of the kinship branch running")?;
    let start = Instant::now();
    let done = async {
        for number in 0.. {
            let Some(held) = next_stop(&mut orders).await? else {
                ensure!(number > 0, "no program called {} within {} s", place.function.name, NEXT_CALL.as_secs());
                return Ok(());
            };
            let mut enough = start.elapsed() > LONGEST;
            if number >= skip {
                let state = state_of(&held.processor.context("the vmm returned no state for the caught processor")?);
                let mut regs = state.regs()?;
                let rip = regs.rip;
                ensure!(rip % 4096 == arrival.offset as u64, "the scout stopped at {rip:#x}, which is not the function");
                // From here on, treat it as a call to the original, wherever this scout's calls actually go.
                regs.rip = rip.wrapping_add_signed(-arrival.behind);
                let state = state.with_regs(&regs);
                // Judging blocks this thread. Requests about the scout run at the same time.
                enough |= tokio::task::block_in_place(|| each(state))?;
            }
            if enough {
                return Ok(());
            }
            orders.let_on(LetOnRequest {}).await?;
        }
        Ok(())
    }
    .await;
    let freed = orders.catch(CatchRequest { trap: None }).await;
    done?;
    freed.context("the scout could not be resumed")?;
    Ok(())
}

/// One version to judge, given as the bytes it changes in the original.
#[derive(Debug, Clone)]
pub struct Candidate {
    name: String,
    sha256: String,
    puts: Vec<Put>,
    /// Offset from the original's entry where the version starts.
    begins: i64,
}

fn puts<'a>(edits: impl IntoIterator<Item = &'a PageEdit>) -> Vec<Put> {
    edits
        .into_iter()
        .map(|edit| Put { page: edit.page, offset: edit.offset as usize, bytes: edit.new.clone() })
        .collect()
}

impl Candidate {
    /// New code from a file, placed where `apply` would put it.
    pub fn new(place: &Place, file: &Path) -> anyhow::Result<Self> {
        let code = std::fs::read(file).with_context(|| format!("reading {}", file.display()))?;
        let all = edits::edits(place, &code, "judged")?;
        Ok(Self {
            // The gate calls every version new.bin, so the folder's name identifies it.
            name: file
                .parent()
                .filter(|_| file.ends_with("new.bin"))
                .and_then(Path::file_name)
                .or(file.file_name())
                .map_or_else(|| "new.bin".into(), |name| name.to_string_lossy().into_owned()),
            sha256: sha256_hex(&code),
            puts: puts(all.stones.iter().chain(&all.doors).chain([&all.code])),
            begins: all.begins,
        })
    }

    /// Exactly the bytes that were rolled out.
    pub fn shipped(record: &Record, place: &Place) -> Self {
        let code = record.edits.iter().find(|edit| !is_door(edit));
        Self {
            name: record.id.clone(),
            sha256: code.map(|edit| sha256_hex(&edit.new)).unwrap_or_default(),
            puts: puts(record.stones.iter().chain(&record.edits)),
            begins: code.map_or(0, |edit| place.begins(place.free_start() + edit.offset as usize)),
        }
    }
}

pub fn is_door(edit: &PageEdit) -> bool {
    edit.layer.contains(".door")
}

/// Restores the original bytes wherever a door of the function at `place` is open, so that the old twin always runs the
/// original.
fn undo(records: &[Record], place: &Place, tape: &mut Tape<'_>) -> anyhow::Result<Vec<Put>> {
    let mut puts = Vec::new();
    // The same page number means a different page in another family.
    let of_it = records.iter().filter(|one| one.function == place.function && one.parent == place.parent);
    let doors = of_it.flat_map(|one| &one.edits);
    for edit in doors.filter(|edit| is_door(edit)) {
        let at = edit.offset as usize;
        if let Some(page) = tape.page(edit.page)?
            && page[at..at + edit.new.len()] == edit.new[..]
        {
            puts.push(Put { page: edit.page, offset: at, bytes: edit.old.clone() });
        }
    }
    Ok(puts)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CallIssue {
    pub call: usize,
    pub size: Option<u64>,
    /// What differed, in words that reveal nothing about the machine's memory.
    pub what: String,
    /// The full details. They never leave this server.
    pub why: String,
}

impl CallIssue {
    pub fn text(&self) -> String {
        match self.size {
            Some(size) => format!("call {} ({size} bytes): {}", self.call, self.what),
            None => format!("call {}: {}", self.call, self.what),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Nanoseconds {
    pub old: Vec<(u64, f64)>,
    pub new: Vec<(u64, f64)>,
}

/// Old time divided by new time.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Faster {
    pub best: f64,
    pub worst: f64,
    pub at_sizes_with_5_percent: Vec<(u64, f64)>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Verdict {
    pub function: String,
    pub version: String,
    pub calls: usize,
    pub judged: usize,
    pub same: usize,
    pub different: Vec<CallIssue>,
    pub not_finished: Vec<CallIssue>,
    pub cannot_be_judged: Vec<CallIssue>,
    pub old_against_old_different: usize,
    /// How many calls of each kind the scout made, judged or not. This shows how the program really uses the function.
    pub sizes: BTreeMap<String, usize>,
    /// Kinds of calls that occur but were rarely judged.
    pub thin: Vec<String>,
    /// The largest size that still behaved the same, below the smallest size that did not.
    pub same_up_to: Option<u64>,
    pub nanoseconds: Nanoseconds,
    pub faster: Option<Faster>,
    pub accepted: bool,
    pub sha256: String,
    pub scout: String,
    pub when: String,
    pub median_stop_ms: f64,
    pub max_stop_ms: f64,
}

impl Verdict {
    /// The smallest failing call, which shows the problem best.
    pub fn smallest_issue(&self) -> Option<&CallIssue> {
        self.different.iter().chain(&self.not_finished).min_by_key(|issue| issue.size)
    }

    pub fn is_refused(&self) -> bool {
        !self.different.is_empty() || !self.not_finished.is_empty()
    }

    /// Nanoseconds of the original and of this version, for whoever writes the next version.
    fn took(&self) -> String {
        let pairs = self.nanoseconds.old.iter().zip(&self.nanoseconds.new);
        let line = |((size, old), (_, new)): (&(u64, f64), &(u64, f64))| format!("size {size}: {old:.0} ns before, {new:.0} now");
        format!("One call takes, at {}", pairs.map(line).collect::<Vec<_>>().join(", at "))
    }

    /// Whether the version is worth rolling out: at least 1.1 times as fast at one size, and not slower at any common
    /// size.
    pub fn gain(&self) -> Result<(), String> {
        let Some(faster) = &self.faster else {
            return Err("its speed could not be measured".into());
        };
        let lost = |size: u64| {
            let at = |of: &[(u64, f64)]| of.iter().find(|one| one.0 == size).map_or(0.0, |one| one.1);
            at(&self.nanoseconds.new) - at(&self.nanoseconds.old)
        };
        let slow = faster.at_sizes_with_5_percent.iter().find(|(size, times)| *times < 0.97 && lost(*size) > DOOR_COST);
        match slow {
            Some((size, times)) => Err(format!("it is slower at size {size}: {times:.2} times the speed. {}", self.took())),
            None if faster.best < 1.1 => {
                Err(format!("it is not faster: at best {:.2} times the speed. {}", faster.best, self.took()))
            }
            None => Ok(()),
        }
    }

    pub fn exit_code(&self) -> i32 {
        match (self.accepted, self.is_refused() && self.old_against_old_different == 0) {
            (true, _) => output::EXIT_OK,
            (false, true) => output::EXIT_FAIL,
            (false, false) => output::EXIT_CANNOT_JUDGE,
        }
    }

    /// A one-line summary for people.
    pub fn text(&self) -> String {
        let end = if let Some(issue) = self.smallest_issue() {
            let count = self.different.len() + self.not_finished.len();
            format!("REFUSED    {count} of {} calls gave a wrong result. The smallest: {}", self.judged, issue.text())
        } else if self.accepted {
            let times = self.faster.iter().flat_map(|faster| &faster.at_sizes_with_5_percent);
            let has_sizes = !self.sizes.contains_key(ANY);
            let times: Vec<_> = times
                .map(|(size, times)| if has_sizes { format!("{size} B {times:.1}x") } else { format!("{times:.1} times as fast") })
                .collect();
            format!("accepted   {} of {} calls equal   {}", self.same, self.judged, times.join("   "))
        } else {
            format!(
                "CANNOT BE JUDGED    {} of {} calls judged (minimum {LEAST_CALLS}), original against itself: {} differ",
                self.judged, self.calls, self.old_against_old_different
            )
        };
        let thin = if self.thin.is_empty() {
            String::new()
        } else {
            format!("\n  only a few calls had size {}", self.thin.join(", "))
        };
        format!("{} {:<20} {end}{thin}", self.function, self.version)
    }
}

#[derive(Default)]
struct Found {
    same: Vec<Option<u64>>,
    different: Vec<CallIssue>,
    not_finished: Vec<CallIssue>,
    cannot: Vec<CallIssue>,
    /// Size, old time, and new time in nanoseconds of the timed calls, by kind.
    times: BTreeMap<&'static str, Vec<(u64, f64, f64)>>,
}

/// Judges calls one by one and adds up the results. Without a candidate, it compares the original with itself.
struct Judging<'a> {
    card: &'a Card,
    place: &'a Place,
    records: &'a [Record],
    candidates: &'a [Candidate],
    returns: Returns,
    wanted: usize,
    seen: BTreeMap<&'static str, usize>,
    taken: BTreeMap<&'static str, usize>,
    old_differ: usize,
    /// Why the last call could not be timed. Reported only when the reason changes.
    untimed: Option<String>,
    found: Vec<Found>,
    stop_ms: Vec<f64>,
}

impl<'a> Judging<'a> {
    fn new(
        card: &'a Card,
        place: &'a Place,
        records: &'a [Record],
        candidates: &'a [Candidate],
        wanted: usize,
    ) -> anyhow::Result<Self> {
        Ok(Self {
            card,
            place,
            records,
            candidates,
            returns: returns(card)?,
            wanted,
            seen: BTreeMap::new(),
            taken: BTreeMap::new(),
            old_differ: 0,
            untimed: None,
            found: (0..candidates.len().max(1)).map(|_| Found::default()).collect(),
            stop_ms: Vec::new(),
        })
    }

    fn calls(&self) -> usize {
        self.taken.values().sum()
    }

    fn quota(&self) -> usize {
        self.wanted.div_ceil(self.seen.len().max(1))
    }

    fn has_enough(&self) -> bool {
        self.calls() >= self.wanted || self.seen.values().sum::<usize>() >= self.wanted * MOST_STOPS_FOR_A_CALL
    }

    /// The size of this call if it should be judged. Every kind that occurs gets the same number of judged calls.
    fn take(&mut self, state: &State) -> anyhow::Result<Option<Option<u64>>> {
        let size = self.card.size_argument.map(|index| argument(state, index)).transpose()?;
        let kind = kind(size);
        *self.seen.entry(kind).or_default() += 1;
        if self.taken.get(kind).copied().unwrap_or(0) >= self.quota() {
            return Ok(None);
        }
        *self.taken.entry(kind).or_default() += 1;
        Ok(Some(size))
    }

    fn judge(&mut self, state: State, size: Option<u64>, source: &mut dyn Source) -> anyhow::Result<()> {
        let start = Instant::now();
        let number = self.calls();
        let call = Call { state, memory: self.place.size, number: number as u32 };
        let mut tape = Tape::new(source);
        let undo = undo(self.records, self.place, &mut tape)?;
        let version = |candidate: &Candidate| Version {
            name: candidate.name.clone(),
            puts: undo.iter().chain(&candidate.puts).cloned().collect(),
            begins: candidate.begins,
        };
        let old = Version { name: "old".into(), puts: undo.clone(), begins: 0 };
        let versions: Vec<Version> = match self.candidates {
            [] => vec![old.clone()],
            all => all.iter().map(version).collect(),
        };
        let limits = kinship_twin::default_limits();
        let outcomes = kinship_twin::judge_on_tape(&call, &mut tape, &old, &versions, &limits, self.returns)?;

        let mut old_differs = false;
        for (outcome, found) in outcomes.iter().zip(&mut self.found) {
            let issue = |what: &str, why: String| CallIssue { call: number, size, what: what.into(), why };
            match outcome {
                Outcome::Same => found.same.push(size),
                Outcome::Different { register, bytes, first } => {
                    let what = match register.as_deref() {
                        Some("rax" | "eax") => "the result",
                        Some(_) => "a register that the function must preserve",
                        None => "memory",
                    };
                    let why = format!("register {register:?}, {bytes} bytes of memory, first at {first:#x?}");
                    old_differs |= self.candidates.is_empty();
                    found.different.push(issue(what, why));
                }
                Outcome::NotFinished { why } => {
                    found.not_finished.push(issue("it did not return, or it used memory that the original does not use", why.clone()));
                }
                Outcome::CannotJudge { why } => {
                    old_differs |= why == kinship_twin::OLD_DIFFERS;
                    found.cannot.push(issue("this call cannot be judged", why.clone()));
                }
            }
        }
        self.old_differ += usize::from(old_differs);

        if outcomes.iter().all(|outcome| *outcome == Outcome::Same)
            && let Err(why) = self.time(&call, size, &old, &versions, &mut tape)
        {
            let why = format!("{why:#}");
            if self.untimed.as_ref() != Some(&why) {
                eprintln!("call {number} was judged, but could not be timed: {why}");
                self.untimed = Some(why);
            }
        }
        self.stop_ms.push(start.elapsed().as_secs_f64() * 1000.0);
        Ok(())
    }

    fn time(
        &mut self,
        call: &Call,
        size: Option<u64>,
        old: &Version,
        versions: &[Version],
        tape: &mut Tape<'_>,
    ) -> anyhow::Result<()> {
        let kind = kind(size);
        let timed = self.found[0].times.get(kind).map_or(0, Vec::len);
        let enough = if size.is_some() { TIMED } else { TIMED_WITHOUT_SIZE };
        if self.candidates.is_empty() || !self.card.repeatable || self.card.arguments > 5 || timed >= enough {
            return Ok(());
        }
        let kept = kept(self.card, &call.state, tape)?;
        let place = self.room_for_the_loop(&call.state, tape)?;
        let all: Vec<_> = [old].into_iter().chain(versions).map(|one| (one.puts.clone(), one.begins)).collect();
        let limits = kinship_twin::default_limits();
        let times = speed::measure(&call.state, call.memory, place, tape, &all, &kept, &limits)?;
        for (found, new) in self.found.iter_mut().zip(&times[1..]) {
            found.times.entry(kind).or_default().push((size.unwrap_or(0), times[0], *new));
        }
        Ok(())
    }

    /// A library page that no twin of this call used, so its bytes can be overwritten.
    fn room_for_the_loop(&self, state: &State, tape: &mut Tape<'_>) -> anyhow::Result<LoopPlace> {
        let touched: BTreeSet<u64> = tape.recorded().map(|(page, _)| page).collect();
        let (entry_va, sregs) = (state.regs()?.rip, state.sregs()?);
        let library = entry_va - self.place.entry as u64;
        let pages = (0..(self.place.code.len() / 4096) as u64).rev().map(|number| library + number * 4096);
        let mapped = pages.filter_map(|va| {
            let page = walk::translate(|page| tape.copy_page(page).ok().flatten(), sregs.cr3, sregs.cr4, va)?;
            Some(LoopPlace { entry_va, loop_va: va, page })
        });
        let mut free = mapped.filter(|place| !touched.contains(&place.page) && place.page != self.place.free_page);
        free.next().context("the call uses every page of the library that is in memory")
    }

    fn verdicts(mut self, scout: &str) -> Vec<Verdict> {
        self.stop_ms.sort_by(f64::total_cmp);
        let (calls, quota) = (self.calls(), self.quota());
        let all: usize = self.seen.values().sum();
        let few = |kind: &&&'static str| self.taken.get(**kind).copied().unwrap_or(0) * 2 < quota;
        let thin: Vec<String> = self.seen.keys().filter(few).map(ToString::to_string).collect();
        let mut names = self.candidates.iter().map(|one| (one.name.clone(), one.sha256.clone()));
        let found = std::mem::take(&mut self.found);
        found
            .into_iter()
            .map(|found| {
                let (version, sha256) = names.next().unwrap_or_else(|| ("original against itself".into(), String::new()));
                let judged = found.same.len() + found.different.len() + found.not_finished.len();
                let (nanoseconds, faster) = speeds(found.times, &self.seen, all);
                let mut verdict = Verdict {
                    function: self.card.name.clone(),
                    version,
                    calls,
                    judged,
                    same: found.same.len(),
                    different: found.different,
                    not_finished: found.not_finished,
                    cannot_be_judged: found.cannot,
                    old_against_old_different: self.old_differ,
                    sizes: self.seen.iter().map(|(kind, count)| (kind.to_string(), *count)).collect(),
                    thin: thin.clone(),
                    same_up_to: None,
                    nanoseconds,
                    faster,
                    accepted: false,
                    sha256,
                    scout: scout.to_string(),
                    when: output::now(),
                    median_stop_ms: self.stop_ms.get(self.stop_ms.len() / 2).copied().unwrap_or(0.0),
                    max_stop_ms: self.stop_ms.last().copied().unwrap_or(0.0),
                };
                let wrong = verdict.smallest_issue().and_then(|issue| issue.size);
                verdict.same_up_to = found.same.into_iter().flatten().filter(|size| Some(*size) < wrong).max();
                verdict.accepted = verdict.old_against_old_different == 0
                    && !verdict.is_refused()
                    && judged >= LEAST_CALLS
                    && judged * 100 >= calls * 95;
                verdict
            })
            .collect()
    }
}

/// The data that the card says a call changes, with its values from before this call.
fn kept(card: &Card, state: &State, tape: &mut Tape<'_>) -> anyhow::Result<Vec<Kept>> {
    let one = |changes: &Changes| {
        let mut address = argument(state, changes.argument)?;
        if let Some(at) = changes.pointer_at {
            let pointer = speed::read(tape, state, address.wrapping_add(at), 8)?;
            address = u64::from_le_bytes(pointer.try_into().ok().context("a pointer must have 8 bytes")?);
        }
        Ok(Kept { address, bytes: speed::read(tape, state, address, changes.bytes)? })
    };
    card.changes.iter().map(one).collect()
}

fn mean(calls: &[(u64, f64, f64)], of: impl Fn(&(u64, f64, f64)) -> f64) -> f64 {
    calls.iter().map(of).sum::<f64>() / calls.len() as f64
}

/// The typical time of each kind of call, and the best and worst speedup.
fn speeds(
    times: BTreeMap<&'static str, Vec<(u64, f64, f64)>>,
    seen: &BTreeMap<&'static str, usize>,
    all: usize,
) -> (Nanoseconds, Option<Faster>) {
    let mut nanoseconds = Nanoseconds::default();
    let mut ratios = Vec::new();
    for (kind, mut calls) in times {
        calls.sort_by(|a, b| (a.1 / a.2).total_cmp(&(b.1 / b.2)));
        let (size, old, new) = match kind {
            // Based on the total time of all calls, because a few long calls account for most of it.
            ANY => (0, mean(&calls, |call| call.1), mean(&calls, |call| call.2)),
            _ => calls[calls.len() / 2],
        };
        nanoseconds.old.push((size, old));
        nanoseconds.new.push((size, new));
        ratios.push((size, old / new, seen.get(kind).copied().unwrap_or(0) * 20 >= all));
    }
    let by_size = |a: &(u64, f64), b: &(u64, f64)| a.0.cmp(&b.0);
    nanoseconds.old.sort_by(by_size);
    nanoseconds.new.sort_by(by_size);
    let best = ratios.iter().map(|one| one.1).max_by(f64::total_cmp);
    let worst = ratios.iter().map(|one| one.1).min_by(f64::total_cmp);
    let mut often: Vec<_> = ratios.iter().filter(|one| one.2).map(|one| (one.0, one.1)).collect();
    often.sort_by(by_size);
    let faster = best.zip(worst).map(|(best, worst)| Faster { best, worst, at_sizes_with_5_percent: often });
    (nanoseconds, faster)
}

/// Judges `candidates` side by side on the same live calls of `scout`. Without candidates, it compares the original
/// with itself. The first `skip` calls are not judged.
#[allow(clippy::too_many_arguments)]
pub async fn judge(
    control: &Control,
    card: &Card,
    place: &Place,
    records: &[Record],
    scout: &Scout,
    candidates: &[Candidate],
    calls: usize,
    skip: usize,
) -> anyhow::Result<Vec<Verdict>> {
    let mut judging = Judging::new(card, place, records, candidates, calls)?;
    let arrival = Arrival::of(control, scout, place)?;
    each_stop(scout, place, arrival, skip, |state| {
        if card.size_argument.is_none() && host::random(ONE_IN) > 0 {
            return Ok(false);
        }
        if let Some(size) = judging.take(&state)? {
            let mut source = ScoutSource { control, region: &scout.region.name, size: place.size, arrival };
            judging.judge(state, size, &mut source)?;
        }
        Ok(judging.has_enough())
    })
    .await?;
    Ok(judging.verdicts(&scout.described()))
}

fn calls_dir(card: &Card) -> PathBuf {
    PathBuf::from(host::CALLS).join(&card.name)
}

/// Judges calls saved by `capture --keep`. Useful for a quick look only: `apply` accepts live verdicts and nothing
/// else.
pub fn judge_saved(
    card: &Card,
    place: &Place,
    records: &[Record],
    candidates: &[Candidate],
    calls: usize,
) -> anyhow::Result<Vec<Verdict>> {
    let dir = calls_dir(card);
    let files = std::fs::read_dir(&dir).with_context(|| format!("there are no saved calls in {}", dir.display()))?;
    let mut judging = Judging::new(card, place, records, candidates, calls)?;
    for file in files {
        let mut saved = CallFile::read(file?.path())?;
        ensure!(saved.header.build_id == place.function.build_id, "the saved calls are from a different build of {}", card.file);
        if judging.has_enough() {
            break;
        }
        let state = saved.header.state.clone();
        if let Some(size) = judging.take(&state)? {
            judging.judge(state, size, &mut saved)?;
        }
    }
    Ok(judging.verdicts(SAVED))
}

/// The `scout` value in a verdict that is based on saved calls.
pub const SAVED: &str = "saved";

/// Stops `scout` at `calls` calls and resumes it each time. Returns the milliseconds of each stop. With `keep`, each
/// call is run once and saved together with all memory it used.
#[allow(clippy::too_many_arguments)]
pub async fn capture(
    control: &Control,
    card: &Card,
    place: &Place,
    records: &[Record],
    scout: &Scout,
    calls: usize,
    skip: usize,
    keep: bool,
) -> anyhow::Result<Vec<f64>> {
    let dir = calls_dir(card);
    if keep {
        host::make_state_dir()?;
        std::fs::create_dir_all(&dir)?;
    }
    let returns = returns(card)?;
    let mut stop_ms = Vec::with_capacity(calls);
    if calls == 0 {
        return Ok(stop_ms);
    }
    let arrival = Arrival::of(control, scout, place)?;
    each_stop(scout, place, arrival, skip, |state| {
        let start = Instant::now();
        let number = stop_ms.len();
        if keep {
            let mut source = ScoutSource { control, region: &scout.region.name, size: place.size, arrival };
            let mut tape = Tape::new(&mut source);
            // A new version needs these two pages, although the original may not use the second one.
            tape.page(place.entry_page)?;
            tape.page(place.free_page)?;
            let old = Version { name: "old".into(), puts: undo(records, place, &mut tape)?, begins: 0 };
            let call = Call { state, memory: place.size, number: number as u32 };
            kinship_twin::judge_on_tape(&call, &mut tape, &old, &[], &kinship_twin::default_limits(), returns)?;
            let header = CallHeader {
                args: (0..card.arguments).map(|index| argument(&call.state, index)).collect::<anyhow::Result<_>>()?,
                state: call.state,
                memory: place.size,
                function: card.name.clone(),
                build_id: place.function.build_id.clone(),
                number: number as u32,
            };
            write_call_file(dir.join(format!("{number}.call")), &header, &mut tape)?;
        }
        stop_ms.push(start.elapsed().as_secs_f64() * 1000.0);
        Ok(stop_ms.len() >= calls)
    })
    .await?;
    Ok(stop_ms)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn verdict(faster: Option<Faster>) -> Verdict {
        Verdict {
            function: "f".into(),
            version: "new.bin".into(),
            calls: 300,
            judged: 300,
            same: 300,
            different: vec![],
            not_finished: vec![],
            cannot_be_judged: vec![],
            old_against_old_different: 0,
            sizes: BTreeMap::new(),
            thin: vec![],
            same_up_to: None,
            nanoseconds: Nanoseconds::default(),
            faster,
            accepted: true,
            sha256: String::new(),
            scout: String::new(),
            when: String::new(),
            median_stop_ms: 0.0,
            max_stop_ms: 0.0,
        }
    }

    #[test]
    fn a_version_must_be_faster_somewhere_and_slower_nowhere_that_counts() {
        let faster = |best, often: &[(u64, f64)]| {
            let mut one = verdict(Some(Faster { best, worst: 0.5, at_sizes_with_5_percent: often.to_vec() }));
            one.nanoseconds.old = vec![(5, 4.0), (16, 100.0)];
            one.nanoseconds.new = often.iter().zip([(5, 4.0), (16, 100.0)]).map(|(now, old)| (old.0, old.1 / now.1)).collect();
            one.gain()
        };
        assert!(faster(6.0, &[(5, 0.8), (16, 1.2)]).is_ok(), "one nanosecond is the door's");
        assert!(faster(6.0, &[(5, 1.0), (16, 0.98)]).is_ok());
        assert!(faster(6.0, &[(5, 1.0), (16, 0.9)]).is_err());
        assert!(faster(1.05, &[(5, 1.05)]).is_err());
        assert!(verdict(None).gain().is_err());
    }

    #[test]
    fn a_rare_kind_is_timed_but_does_not_count_as_often() {
        let times = BTreeMap::from([("0", vec![(0, 10.0, 20.0)]), ("16-255", vec![(16, 30.0, 10.0), (20, 30.0, 15.0), (30, 30.0, 5.0)])]);
        let seen = BTreeMap::from([("0", 1), ("16-255", 99)]);
        let (nanoseconds, faster) = speeds(times, &seen, 100);
        let faster = faster.unwrap();
        assert_eq!((faster.best, faster.worst), (3.0, 0.5));
        assert_eq!(faster.at_sizes_with_5_percent, vec![(16, 3.0)]);
        assert_eq!(nanoseconds.old, vec![(0, 10.0), (16, 30.0)]);
    }

    #[test]
    fn a_difference_is_a_refusal_and_too_few_calls_are_neither_yes_nor_no() {
        let mut one = verdict(None);
        assert_eq!(one.exit_code(), output::EXIT_OK);
        one.accepted = false;
        assert_eq!(one.exit_code(), output::EXIT_CANNOT_JUDGE);
        one.different.push(CallIssue { call: 3, size: Some(7), what: "the result".into(), why: String::new() });
        assert_eq!(one.exit_code(), output::EXIT_FAIL);
        one.old_against_old_different = 1;
        assert_eq!(one.exit_code(), output::EXIT_CANNOT_JUDGE);
    }
}
