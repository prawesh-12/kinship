//! `kinship status`: reads each machine's memory to see which improvements it has, and repairs machines with their own
//! copy of a page through `Mend`.

use anyhow::Context;
use kinship_plan::plan;
use kinship_plan::record::{self, PageEdit, Record};
use serde::Serialize;
use virtax_host_module::Control;
use virtax_vmm::{MendRequest, mend_request};

use crate::capture::is_door;
use crate::scout::ScoutInfo;
use crate::{host, layers, vx};

#[derive(Debug, Clone, Serialize)]
pub struct MachineState {
    pub id: String,
    pub state: String,
    /// Whether the machine should have the improvement ([`should_have`]).
    pub wanted: bool,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct StatusCounts {
    pub has_it: usize,
    pub going_out: usize,
    pub waiting: usize,
    pub own_copy: usize,
    pub not_chosen: usize,
    pub not_known: usize,
    pub has_other: usize,
    pub asleep: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct RecordStatus {
    pub id: String,
    pub share: u8,
    pub parent: String,
    pub author: String,
    pub replaces: Option<String>,
    pub rests_on: Vec<String>,
    pub machines: Vec<MachineState>,
    pub counts: StatusCounts,
    pub running: usize,
    pub adds_up: bool,
    pub watch_calls: u64,
}

impl RecordStatus {
    /// The running machines that do not match the record yet, except `scouts`. A breakpoint in a scout changes the same
    /// page. A machine with a newer version of the same function does match, because that version hides this one on
    /// purpose.
    pub fn left_out(&self, scouts: &[ScoutInfo]) -> Vec<&MachineState> {
        let left_out = |one: &&MachineState| match one.state.as_str() {
            "has_it" | "not_chosen" | "has_other" => false,
            "not_known" | "not_read" => one.wanted,
            _ => true,
        };
        self.machines.iter().filter(left_out).filter(|one| scouts.iter().all(|scout| scout.id != one.id)).collect()
    }
}

/// The number of sleeping machines of all families. Virtax does not report which layers a sleeping machine has.
pub fn count_asleep() -> anyhow::Result<usize> {
    let machines = vx::list(&["machine", "list"], "machines")?;
    Ok(machines.iter().filter(|one| one["phase"] == "hibernated").count())
}

fn read_watch_calls(id: &str) -> u64 {
    let Ok(raw) = std::fs::read_to_string(host::WATCH_STATE) else {
        return 0;
    };
    let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return 0;
    };
    val.get(id)
        .and_then(|e| e.get("calls"))
        .and_then(|c| c.as_u64())
        .unwrap_or(0)
}

/// The bytes that the machine sees at `edit`.
fn now(control: &Control, region: &str, edit: &PageEdit) -> anyhow::Result<Vec<u8>> {
    let page = host::page(control, region, edit.page)?;
    let start = edit.offset as usize;
    Ok(page.get(start..start + edit.new.len()).context("an edit crosses the end of its page")?.to_vec())
}

fn has_new<'a>(control: &Control, region: &str, edits: impl IntoIterator<Item = &'a PageEdit>) -> anyhow::Result<bool> {
    for edit in edits {
        if now(control, region, edit)? != edit.new {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The bytes that may be at `edit` when it is not active: the bytes it was built on, or the library's own bytes in a
/// machine that does not even have the stepping stone.
fn without<'a>(records: &'a [Record], record: &Record, edit: &'a PageEdit) -> impl Iterator<Item = &'a Vec<u8>> {
    let parent = record.parent.clone();
    let stones = records.iter().filter(move |one| one.parent == parent).flat_map(|one| &one.stones);
    let there = stones.filter(|stone| (stone.page, stone.offset) == (edit.page, edit.offset)).map(|stone| &stone.old);
    [&edit.old].into_iter().chain(there)
}

fn doors(record: &Record) -> impl Iterator<Item = &PageEdit> {
    record.edits.iter().filter(|edit| is_door(edit))
}

/// Whether `machine` should have `record`. It must be selected for this improvement and for everything it rests on, and
/// this server's CPU must be able to run the code.
pub fn should_have(records: &[Record], record: &Record, machine: &str) -> bool {
    plan::chosen(&record.clone().into(), machine)
        && record.lacks(record::processor()).is_empty()
        && record.rests_on.iter().all(|id| {
            records.iter().find(|one| one.id == *id).is_some_and(|lower| should_have(records, lower, machine))
        })
}

/// The state of `record` according to the machine's memory. Returns one of the keys of [`StatusCounts`].
fn state(
    control: &Control,
    records: &[Record],
    record: &Record,
    machine: &str,
    region: &host::Region,
) -> anyhow::Result<&'static str> {
    let wanted = should_have(records, record, machine);
    if has_new(control, &region.name, &record.edits)? {
        return Ok(if wanted { "has_it" } else { "going_out" });
    }
    let same_function = records
        .iter()
        .filter(|one| one.id != record.id && one.parent == record.parent && one.function == record.function);
    let mut has_earlier = false;
    for other in same_function {
        if has_new(control, &region.name, doors(other))? {
            if other.order > record.order {
                return Ok("has_other");
            }
            has_earlier = true;
        }
    }
    // Without this improvement, a machine has the original bytes at the door, or those of the version that this one
    // replaced.
    for edit in doors(record).filter(|_| !has_earlier) {
        let there = now(control, &region.name, edit)?;
        if !without(records, record, edit).any(|old| *old == there) {
            return Ok("not_known");
        }
    }
    Ok(match wanted {
        true if hides(control, record, region)? => "own_copy",
        true => "waiting",
        false => "not_chosen",
    })
}

/// Whether the machine has its own copy of a page of `record`'s door, above the shared layers. This asks the host
/// module, because the worker's state file is updated a moment after the memory. Writing into a machine that is only
/// waiting for its layer would hide every later improvement from it.
fn hides(control: &Control, record: &Record, region: &host::Region) -> anyhow::Result<bool> {
    let regions = control.regions()?.context("this kernel module cannot list its regions")?;
    let own = regions.iter().find(|one| one.region.to_string() == region.name).map(|one| one.own.to_string());
    let its_own = region.under.iter().skip_while(|layer| **layer != record.parent).skip(1);
    for layer in its_own.filter(|layer| !layer.starts_with("kin-")).cloned().chain(own) {
        // The layer was merged or renamed in the meantime. The next look will find it.
        let Ok(runs) = control.holds(&layers::layer_name(&layer)?)? else { continue };
        let has = |page: u64| runs.iter().any(|run| (run.from.0..run.from.0 + run.size.0).contains(&(page * 4096)));
        if doors(record).any(|edit| has(edit.page)) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Reads the memory of every running family machine and reports the state of each record, or only of `only`. `records`
/// must contain all records.
pub fn inspect(control: &Control, records: &[Record], only: Option<&str>) -> anyhow::Result<Vec<RecordStatus>> {
    let machines = host::machines()?;
    let mut sorted: Vec<&Record> = records.iter().filter(|one| only.is_none_or(|id| one.id == id)).collect();
    sorted.sort_by_key(|one| (one.order, one.id.clone()));

    let mut out = Vec::new();
    for rec in sorted {
        let mut counts = StatusCounts::default();
        let mut states = Vec::new();
        for (id, region) in &machines {
            if !region.under.contains(&rec.parent) {
                continue;
            }
            let wanted = should_have(records, rec, id);
            // A machine that stops during the check has no memory to read. It is in no count.
            let Ok(mut state) = state(control, records, rec, id, region) else {
                states.push(MachineState { id: id.clone(), state: "not_read".into(), wanted });
                continue;
            };
            // The bytes are read one after another. If a door opens in between, half of it is missing.
            if state == "not_known" {
                std::thread::sleep(std::time::Duration::from_millis(50));
                state = self::state(control, records, rec, id, region).unwrap_or(state);
            }
            match state {
                "has_it" => counts.has_it += 1,
                "going_out" => counts.going_out += 1,
                "waiting" => counts.waiting += 1,
                "own_copy" => counts.own_copy += 1,
                "not_chosen" => counts.not_chosen += 1,
                "has_other" => counts.has_other += 1,
                _ => counts.not_known += 1,
            }
            states.push(MachineState { id: id.clone(), state: state.to_string(), wanted });
        }
        let running = machines.values().filter(|region| region.under.contains(&rec.parent)).count();

        let sum = counts.has_it
            + counts.going_out
            + counts.waiting
            + counts.own_copy
            + counts.not_chosen
            + counts.not_known
            + counts.has_other;

        out.push(RecordStatus {
            id: rec.id.clone(),
            share: rec.share,
            parent: rec.parent.clone(),
            author: rec.author.clone(),
            replaces: rec.replaces.clone(),
            rests_on: rec.rests_on.clone(),
            machines: states,
            counts,
            running,
            adds_up: sum == running,
            watch_calls: read_watch_calls(&rec.id),
        });
    }

    Ok(out)
}

/// Format a human-readable summary of status entries.
pub fn format(entries: &[RecordStatus]) -> String {
    let mut lines = Vec::new();
    for s in entries {
        lines.push(format!(
            "{}   share {}%   parent {}   written by {}",
            s.id,
            s.share,
            &s.parent[..s.parent.len().min(12)],
            s.author
        ));
        lines.push(format!(
            "  active {}   being removed {}   waiting {}   own copy {}   not selected {}   other version {}   unknown {}   asleep {} (all families)",
            s.counts.has_it,
            s.counts.going_out,
            s.counts.waiting,
            s.counts.own_copy,
            s.counts.not_chosen,
            s.counts.has_other,
            s.counts.not_known,
            s.counts.asleep
        ));
        if !s.adds_up {
            lines.push(format!("  WARNING: these numbers do not add up to {} running machines", s.running));
        }
        if s.watch_calls > 0 {
            lines.push(format!("  watch: judged {} calls since it reached 100%", s.watch_calls));
        }
        let own_ids: Vec<&str> = s
            .machines
            .iter()
            .filter(|m| m.state == "own_copy")
            .map(|m| m.id.as_str())
            .collect();
        if !own_ids.is_empty() {
            lines.push(format!("  own copy: {}   (kinship status {} --fix)", own_ids.join(", "), s.id));
        }
    }
    lines.join("\n")
}

/// Repairs running machines whose own copy of a page hides the layers. The `Mend` request of the vmm checks every old
/// byte before it writes. Returns each machine and whether it was repaired.
pub async fn fix(control: &Control, records: &[Record], id: &str) -> anyhow::Result<Vec<(String, bool)>> {
    let record = records.iter().find(|one| one.id == id).with_context(|| format!("unknown improvement id: {id}"))?;
    let found = inspect(control, records, Some(id))?;
    let machines = host::machines()?;
    let sockets = host::sockets().await?;
    let mut results = Vec::new();

    for machine in found.iter().flat_map(|one| &one.machines) {
        let (Some(region), Some(socket)) = (machines.get(&machine.id), sockets.get(&machine.id)) else { continue };
        // If the door is in a shared layer, the worker has to remove it.
        let new = match machine.state.as_str() {
            "own_copy" => true,
            "going_out" if hides(control, record, region)? => false,
            _ => continue,
        };
        let mut changes = Vec::new();
        for edit in record.edits.iter().filter(|edit| new || is_door(edit)) {
            let there = now(control, &region.name, edit)?;
            let wanted = if new { &edit.new } else { &edit.old };
            // The vmm changes the bytes only if the old ones match.
            let known = if new { without(records, record, edit).find(|old| **old == there) } else { Some(&edit.new) };
            if there != *wanted {
                changes.push(mend_request::Change {
                    at: edit.page * 4096 + u64::from(edit.offset),
                    old: known.unwrap_or(&edit.old).clone(),
                    new: wanted.clone(),
                });
            }
        }
        let answer = host::orders(socket)
            .mend(MendRequest { changes })
            .await
            .with_context(|| format!("mending {}", machine.id))?;
        results.push((machine.id.clone(), answer.into_inner().done));
    }
    Ok(results)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(machines: &[(&str, bool)]) -> RecordStatus {
        let machine = |(at, (state, wanted)): (usize, &(&str, bool))| MachineState {
            id: format!("mch_{at}"),
            state: state.to_string(),
            wanted: *wanted,
        };
        RecordStatus {
            id: "adler-1".into(),
            share: 50,
            parent: "base".into(),
            author: String::new(),
            replaces: None,
            rests_on: vec![],
            machines: machines.iter().enumerate().map(machine).collect(),
            counts: StatusCounts::default(),
            running: machines.len(),
            adds_up: true,
            watch_calls: 0,
        }
    }

    #[test]
    fn a_delivery_is_complete_only_if_every_machine_matches_the_record() {
        assert!(found(&[("has_it", true), ("not_chosen", false), ("has_other", true)]).left_out(&[]).is_empty());
        // Nobody asked for the improvement in these machines, so they cannot miss it.
        assert!(found(&[("not_known", false), ("not_read", false)]).left_out(&[]).is_empty());
        for (state, wanted) in [("waiting", true), ("own_copy", true), ("not_known", true), ("not_read", true), ("going_out", false)] {
            let found = found(&[("has_it", true), (state, wanted)]);
            assert_eq!(found.left_out(&[]).iter().map(|one| one.id.as_str()).collect::<Vec<_>>(), ["mch_1"], "{state}");
            let scout = ScoutInfo { id: "mch_1".into(), name: String::new(), phase: String::new() };
            assert!(found.left_out(&[scout]).is_empty(), "{state}");
        }
    }
}
