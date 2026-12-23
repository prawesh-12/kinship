//! Live status inspection (by reading guest bytes) and `Mend` repair for own copies.

use std::collections::BTreeMap;

use anyhow::Context;
use kinship_plan::plan;
use kinship_plan::record::Record;
use serde::Serialize;
use virtax_host_module::Control;
use virtax_vmm::{MendRequest, mend_request};

use crate::{host, vx};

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

fn count_asleep_for_parent() -> usize {
    let Ok(val) = vx::json(&["machine", "list"]) else {
        return 0;
    };
    val.as_array()
        .map(|arr| {
            arr.iter()
                .filter(|m| {
                    matches!(
                        m.get("phase").and_then(|p| p.as_str()),
                        Some("hibernated") | Some("stopped")
                    )
                })
                .count()
        })
        .unwrap_or(0)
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

fn matches_bytes(control: &Control, region: &str, record: &Record, use_new: bool, only_door: bool) -> anyhow::Result<bool> {
    for edit in &record.edits {
        if only_door && !edit.layer.ends_with(".door") {
            continue;
        }
        let page = host::page(control, region, edit.page)?;
        let expected = if use_new { &edit.new } else { &edit.old };
        let start = edit.offset as usize;
        let end = start + expected.len();
        if end > 4096 || &page[start..end] != expected.as_slice() {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Inspect the actual live byte state of every running relative for each record.
pub fn inspect(
    control: &Control,
    records: &[Record],
    filter_id: Option<&str>,
) -> anyhow::Result<Vec<RecordStatus>> {
    let machines = host::machines()?;
    let asleep = count_asleep_for_parent();

    let mut sorted: Vec<&Record> = records
        .iter()
        .filter(|r| filter_id.is_none_or(|id| r.id == id))
        .collect();
    sorted.sort_by_key(|r| (r.order, r.id.clone()));

    let mut out = Vec::new();
    for rec in sorted {
        let mut counts = StatusCounts {
            asleep,
            ..Default::default()
        };
        let mut states = Vec::new();
        let mut running = 0usize;

        for (machine_id, region) in &machines {
            if !region.under.iter().any(|l| l == &rec.parent) {
                continue;
            }
            running += 1;
            let imp = rec.clone().into();
            let chosen = plan::chosen(&imp, machine_id);
            let door_layer = format!("kin-{}.door", rec.id);
            let has_door_in_chain = region.under.iter().any(|l| l == &door_layer);

            let has_later_same_fn = records.iter().any(|other| {
                other.parent == rec.parent
                    && other.function.name == rec.function.name
                    && other.order > rec.order
                    && matches_bytes(control, &region.name, other, true, true).unwrap_or(false)
            });

            let state = if has_later_same_fn {
                counts.has_other += 1;
                "has_other"
            } else if matches_bytes(control, &region.name, rec, true, false).unwrap_or(false) {
                if chosen {
                    counts.has_it += 1;
                    "has_it"
                } else {
                    counts.going_out += 1;
                    "going_out"
                }
            } else if matches_bytes(control, &region.name, rec, false, true).unwrap_or(false) {
                if chosen {
                    if has_door_in_chain {
                        counts.own_copy += 1;
                        "own_copy"
                    } else {
                        counts.waiting += 1;
                        "waiting"
                    }
                } else {
                    counts.not_chosen += 1;
                    "not_chosen"
                }
            } else {
                counts.not_known += 1;
                "not_known"
            };

            states.push(MachineState {
                id: machine_id.clone(),
                state: state.to_string(),
            });
        }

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
            "  has it {}   going out {}   waiting {}   own copy {}   not chosen {}   has other {}   not known {}   asleep {}",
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

/// Repair running machines whose private copy shadows our layer, using VMM `Mend`.
/// When `revert` is true (after withdraw), restores original bytes on door edits.
pub async fn fix(
    control: &Control,
    record: &Record,
    revert: bool,
) -> anyhow::Result<Vec<(String, bool)>> {
    let statuses = inspect(control, std::slice::from_ref(record), Some(&record.id))?;
    let Some(st) = statuses.first() else {
        return Ok(Vec::new());
    };
    let machines = host::machines()?;
    let sockets: BTreeMap<String, std::path::PathBuf> = host::sockets().await?;
    let mut results = Vec::new();

    let targets: Vec<&MachineState> = st
        .machines
        .iter()
        .filter(|m| {
            if revert {
                m.state == "going_out" || m.state == "has_it"
            } else {
                m.state == "own_copy"
            }
        })
        .collect();

    for m in targets {
        let Some(region) = machines.get(&m.id) else { continue };
        let Some(sock) = sockets.get(&m.id) else { continue };

        let changes: Vec<mend_request::Change> = record
            .edits
            .iter()
            .filter(|e| !revert || e.layer.ends_with(".door"))
            .filter(|e| {
                let Ok(page) = host::page(control, &region.name, e.page) else {
                    return false;
                };
                let expected = if revert { &e.new } else { &e.old };
                let start = e.offset as usize;
                let end = start + expected.len();
                end <= 4096 && &page[start..end] == expected.as_slice()
            })
            .map(|e| mend_request::Change {
                at: e.page * 4096 + u64::from(e.offset),
                old: if revert { e.new.clone() } else { e.old.clone() },
                new: if revert { e.old.clone() } else { e.new.clone() },
            })
            .collect();

        if changes.is_empty() {
            continue;
        }

        let resp = host::orders(sock)
            .mend(MendRequest { changes })
            .await
            .with_context(|| format!("calling Mend on {}", m.id))?
            .into_inner();
        results.push((m.id.clone(), resp.done));
    }

    Ok(results)
}
