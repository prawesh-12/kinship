//! Live status inspection (by reading guest bytes) and `Mend` repair for own copies.

use anyhow::Context;
use kinship_plan::plan;
use kinship_plan::record::{self, PageEdit, Record};
use serde::Serialize;
use virtax_host_module::Control;
use virtax_vmm::{MendRequest, mend_request};

use crate::capture::is_door;
use crate::{host, layers, vx};

#[derive(Debug, Clone, Serialize)]
pub struct MachineState {
    pub id: String,
    pub state: String,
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

/// Machines that sleep, of every family: what lies under a sleeping one, virtax does not say.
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

/// What the machine reads where `edit` is.
fn now(control: &Control, region: &str, edit: &PageEdit) -> anyhow::Result<Vec<u8>> {
    let page = host::page(control, region, edit.page)?;
    let start = edit.offset as usize;
    Ok(page.get(start..start + edit.new.len()).context("an edit runs over its page")?.to_vec())
}

fn has_new<'a>(control: &Control, region: &str, edits: impl IntoIterator<Item = &'a PageEdit>) -> anyhow::Result<bool> {
    for edit in edits {
        if now(control, region, edit)? != edit.new {
            return Ok(false);
        }
    }
    Ok(true)
}

/// What may be where `edit` is without it: what it was made over, and the library's own bytes in a machine that has
/// not even the stepping stone there.
fn without<'a>(records: &'a [Record], record: &Record, edit: &'a PageEdit) -> impl Iterator<Item = &'a Vec<u8>> {
    let parent = record.parent.clone();
    let stones = records.iter().filter(move |one| one.parent == parent).flat_map(|one| &one.stones);
    let there = stones.filter(|stone| (stone.page, stone.offset) == (edit.page, edit.offset)).map(|stone| &stone.old);
    [&edit.old].into_iter().chain(there)
}

fn doors(record: &Record) -> impl Iterator<Item = &PageEdit> {
    record.edits.iter().filter(|edit| is_door(edit))
}

/// Whether `machine` should have `record`: it is chosen, for all that this one rests on, too, and this server's
/// processor can run the code.
pub fn should_have(records: &[Record], record: &Record, machine: &str) -> bool {
    plan::chosen(&record.clone().into(), machine)
        && record.lacks(record::processor()).is_empty()
        && record.rests_on.iter().all(|id| {
            records.iter().find(|one| one.id == *id).is_some_and(|lower| should_have(records, lower, machine))
        })
}

/// What the machine's bytes say of `record`: the keys of [`StatusCounts`].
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
    // Without this one a machine has the original's door bytes, or those of the version this one replaces.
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

/// Whether the machine itself has a page of `record`'s door, above the shared layers. Asked of the host module: the
/// worker's file says a moment later than the memory which layers a machine has, and to write into a machine that only
/// waits for its layer would hide every later improvement from it.
fn hides(control: &Control, record: &Record, region: &host::Region) -> anyhow::Result<bool> {
    let regions = control.regions()?.context("this host module cannot list its regions")?;
    let own = regions.iter().find(|one| one.region.to_string() == region.name).map(|one| one.own.to_string());
    let its_own = region.under.iter().skip_while(|layer| **layer != record.parent).skip(1);
    for layer in its_own.filter(|layer| !layer.starts_with("kin-")).cloned().chain(own) {
        // Merged or frozen under another name meanwhile: then the next look says it.
        let Ok(runs) = control.holds(&layers::layer_name(&layer)?)? else { continue };
        let has = |page: u64| runs.iter().any(|run| (run.from.0..run.from.0 + run.size.0).contains(&(page * 4096)));
        if doors(record).any(|edit| has(edit.page)) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Reads from every running relative's memory what it has of each record, or of the one with `only`. `records` must be
/// all there are.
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
            // A machine that ends while it is looked at has no bytes to read.
            let Ok(mut state) = state(control, records, rec, id, region) else { continue };
            // Its bytes are read one after the other. A door that opens in between is half there.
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
            states.push(MachineState { id: id.clone(), state: state.to_string() });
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
            "{}   share {}   parent {}   by {}",
            s.id,
            s.share,
            &s.parent[..s.parent.len().min(12)],
            s.author
        ));
        lines.push(format!(
            "  has it {}   going out {}   waiting {}   own copy {}   not chosen {}   has other {}   not known {}   asleep {} (of any family)",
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
            lines.push(format!("  WARNING: counts do not add up to {} running machines", s.running));
        }
        if s.watch_calls > 0 {
            lines.push(format!("  watch: judged {} calls since 100%", s.watch_calls));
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

/// Brings running machines whose own copy of a page hides the layers to what the records want, through `Mend` of their
/// vmm, which checks every old byte first. Gives each machine, and whether it was done.
pub async fn fix(control: &Control, records: &[Record], id: &str) -> anyhow::Result<Vec<(String, bool)>> {
    let record = records.iter().find(|one| one.id == id).with_context(|| format!("unknown improvement id: {id}"))?;
    let found = inspect(control, records, Some(id))?;
    let machines = host::machines()?;
    let sockets = host::sockets().await?;
    let mut results = Vec::new();

    for machine in found.iter().flat_map(|one| &one.machines) {
        let (Some(region), Some(socket)) = (machines.get(&machine.id), sockets.get(&machine.id)) else { continue };
        // A door that is in a shared layer is the worker's to take out.
        let new = match machine.state.as_str() {
            "own_copy" => true,
            "going_out" if hides(control, record, region)? => false,
            _ => continue,
        };
        let mut changes = Vec::new();
        for edit in record.edits.iter().filter(|edit| new || is_door(edit)) {
            let there = now(control, &region.name, edit)?;
            let wanted = if new { &edit.new } else { &edit.old };
            // The vmm changes only what it finds as said here.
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
