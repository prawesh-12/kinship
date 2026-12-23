//! Stopping a scout at live function calls via VMM `Catch`/`Caught`/`LetOn`
//! and converting captured virtax processor state into `kinship_twin::State`.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::{Context, bail};
use kinship_plan::record::Record;
use kinship_twin::callfile::{CallHeader, write_call_file};
use kinship_twin::pages::{Page, Put, Source, Tape};
use kinship_twin::state::{State, Vector};
use kinship_twin::{Call, Outcome, Returns, Version};
use serde::{Deserialize, Serialize};
use virtax_host_module::Control;
use virtax_vmm::{CatchRequest, CaughtRequest, LetOnRequest, SampleRequest, Trap};

use crate::atlas;
use crate::edits;
use crate::host;
use crate::library::Card;
use crate::scout::{self, Scout};
use crate::whereis::Place;

/// Reads guest physical pages directly from a held scout via `virtax_host`.
pub struct ScoutSource<'a> {
    pub control: &'a Control,
    pub region: &'a str,
    pub size: u64,
}

impl Source for ScoutSource<'_> {
    fn page(&mut self, number: u64) -> anyhow::Result<Option<Page>> {
        if number.saturating_mul(4096) >= self.size {
            return Ok(None);
        }
        host::page(self.control, self.region, number).map(Some)
    }
}

/// Convert a virtax `Processor` protobuf snapshot into `kinship_twin::State`.
pub fn processor_to_state(proc_state: &virtax_vmm::proto::saved::Processor) -> State {
    let msrs = proc_state
        .msrs
        .iter()
        .map(|m| (m.index, m.data))
        .collect();
    State {
        regs: proc_state.regs.clone(),
        sregs: proc_state.sregs.clone(),
        vector: Vector::Xsave(proc_state.xsave.clone()),
        xcrs: proc_state.xcrs.clone(),
        cpuid: proc_state.cpuid.clone(),
        msrs,
    }
}

/// Size bucket label for call stratification (architecture section 5.3).
pub fn size_bucket(size: u64) -> &'static str {
    match size {
        0 => "0",
        1..=15 => "1-15",
        16..=255 => "16-255",
        256..=4095 => "256-4095",
        4096..=65535 => "4096-65535",
        _ => "65536-",
    }
}

/// Extract the n-th integer argument from raw x86-64 `kvm_regs` bytes (SysV ABI).
pub fn integer_arg(regs_bytes: &[u8], index: usize) -> Option<u64> {
    // Field offsets in struct kvm_regs:
    // rdi=104, rsi=96, rdx=16, rcx=24, r8=32, r9=40 (all u64 LE)
    let off = match index {
        0 => 104, // rdi
        1 => 96,  // rsi
        2 => 16,  // rdx
        3 => 24,  // rcx
        4 => 32,  // r8
        5 => 40,  // r9
        _ => return None,
    };
    let slice = regs_bytes.get(off..off + 8)?;
    Some(u64::from_le_bytes(slice.try_into().ok()?))
}

pub fn returns_from_card(card: &Card) -> anyhow::Result<Returns> {
    match card.returns.as_str() {
        "integer" => Ok(Returns::Integer),
        "integer32" => Ok(Returns::Integer32),
        "nothing" => Ok(Returns::Nothing),
        "float" => bail!("returns: \"float\" is not supported by the twin judge"),
        other => bail!("unknown card.returns value: {other}"),
    }
}

/// Resolve the virtual breakpoint address for `place.entry_page` inside a scout.
pub async fn resolve_breakpoint(
    scout: &Scout,
    place: &Place,
    pid_override: Option<u32>,
) -> anyhow::Result<u64> {
    let lines = atlas::of_family(&place.base, &scout.point).await?;
    let candidates: Vec<&atlas::Line> = lines
        .iter()
        .filter(|l| l.page == place.entry_page && l.address.is_some())
        .filter(|l| pid_override.is_none_or(|pid| l.pid == Some(pid)))
        .collect();

    if candidates.is_empty() {
        bail!(
            "no mapped virtual address found for entry page {} in atlas",
            place.entry_page
        );
    }

    let chosen = if candidates.len() == 1 || pid_override.is_some() {
        candidates[0]
    } else {
        // Sample briefly to pick the address that is actually executing most often.
        let mut orders = scout.orders();
        let mut hits: BTreeMap<u64, usize> = BTreeMap::new();
        for _ in 0..50 {
            if let Ok(resp) = orders.sample(SampleRequest {}).await {
                for p in resp.into_inner().places {
                    if p.user && p.page == Some(place.entry_page) {
                        *hits.entry(p.address & !4095).or_default() += 1;
                    }
                }
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        candidates
            .iter()
            .copied()
            .max_by_key(|l| hits.get(&l.address.unwrap_or(0)).copied().unwrap_or(0))
            .unwrap_or(candidates[0])
    };

    let base_va = chosen.address.context("atlas line missing virtual address")?;
    Ok(base_va + (place.entry % 4096) as u64)
}

/// Build `undo` `Put`s reverting any active door edits of the same function in the scout.
pub fn undo_puts(control: &Control, region: &str, records: &[Record], fn_name: &str) -> Vec<Put> {
    let mut puts = Vec::new();
    for rec in records {
        if rec.function.name != fn_name {
            continue;
        }
        for edit in &rec.edits {
            if !edit.layer.ends_with(".door") {
                continue;
            }
            let Ok(page) = host::page(control, region, edit.page) else {
                continue;
            };
            let start = edit.offset as usize;
            let end = start + edit.new.len();
            if end <= 4096 && &page[start..end] == edit.new.as_slice() {
                puts.push(Put {
                    page: edit.page,
                    offset: start,
                    bytes: edit.old.clone(),
                });
            }
        }
    }
    puts
}

/// Capture `calls` live stops without judging (used by `capture --check` and `--keep`).
pub async fn capture(
    control: &Control,
    card: &Card,
    place: &Place,
    scout: &Scout,
    calls: usize,
    skip: usize,
    pid_override: Option<u32>,
    keep_dir: Option<&Path>,
) -> anyhow::Result<Vec<f64>> {
    let address = resolve_breakpoint(scout, place, pid_override).await?;
    let mut orders = scout.orders();
    orders
        .catch(CatchRequest {
            trap: Some(Trap {
                address,
                page: place.entry_page,
            }),
        })
        .await
        .context("Catch RPC failed")?;

    let mut stop_ms = Vec::with_capacity(calls);
    let mut skipped = 0usize;
    let mut captured = 0usize;
    let deadline = Instant::now() + Duration::from_secs(600);

    let result: anyhow::Result<()> = async {
        while captured < calls {
            if Instant::now() >= deadline {
                bail!("capture timed out after {captured}/{calls} calls");
            }
            let wait_start = Instant::now();
            let held = loop {
                if let Some(h) = orders.caught(CaughtRequest {}).await?.into_inner().held {
                    break h;
                }
                if wait_start.elapsed() >= Duration::from_secs(10) {
                    bail!("nobody called {} within 10s", card.name);
                }
                tokio::time::sleep(Duration::from_millis(1)).await;
            };

            if skipped < skip {
                skipped += 1;
                orders.let_on(LetOnRequest {}).await?;
                continue;
            }

            let hold_start = Instant::now();
            if let Some(dir) = keep_dir
                && let Some(proc_state) = held.processor.as_ref()
            {
                std::fs::create_dir_all(dir)?;
                let state = processor_to_state(proc_state);
                let args: Vec<u64> = (0..card.arguments)
                    .filter_map(|i| integer_arg(&state.regs, i))
                    .collect();
                let mut src = ScoutSource {
                    control,
                    region: &scout.region.name,
                    size: place.size,
                };
                let mut tape = Tape::new(&mut src);
                let header = CallHeader {
                    state,
                    memory: place.size,
                    function: card.name.clone(),
                    build_id: place.function.build_id.clone(),
                    number: captured as u32,
                    args,
                };
                let path = dir.join(format!("{captured}.call"));
                write_call_file(&path, &header, &mut tape)?;
            }

            stop_ms.push(hold_start.elapsed().as_secs_f64() * 1000.0);
            orders.let_on(LetOnRequest {}).await?;
            captured += 1;
        }
        Ok(())
    }
    .await;

    let _ = orders.catch(CatchRequest { trap: None }).await;
    result?;
    Ok(stop_ms)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CallIssue {
    pub call: usize,
    pub size: Option<u64>,
    pub why: String,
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
    pub sizes: BTreeMap<String, usize>,
    pub accepted: bool,
    pub sha256: String,
    pub scout: String,
    pub when: String,
    pub median_stop_ms: f64,
    pub max_stop_ms: f64,
}

fn utc_now_iso() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    format!("{secs}")
}

/// Judge a single candidate binary (or old-against-old when `code_bin` is `None`)
/// against live calls caught in `scout`. When `existing_record` is supplied,
/// its exact shipped `edits` are tested instead of allocating a new free slot.
#[allow(clippy::too_many_arguments)]
pub async fn judge_live(
    control: &Control,
    card: &Card,
    place: &Place,
    records: &[Record],
    scout: &Scout,
    code_bin: Option<&Path>,
    existing_record: Option<&Record>,
    calls_wanted: usize,
    skip: usize,
) -> anyhow::Result<Verdict> {
    let returns = returns_from_card(card)?;
    let undo = undo_puts(control, &scout.region.name, records, &card.name);
    let old_version = Version {
        name: "old".into(),
        puts: undo.clone(),
    };

    let (version_name, sha256, candidates) = if let Some(rec) = existing_record {
        let sha = code_bin
            .and_then(|p| std::fs::read(p).ok())
            .map(|b| crate::apply::sha256_hex(&b))
            .unwrap_or_default();
        let mut puts = undo.clone();
        for edit in &rec.edits {
            puts.push(Put {
                page: edit.page,
                offset: edit.offset as usize,
                bytes: edit.new.clone(),
            });
        }
        (rec.id.clone(), sha, vec![Version { name: rec.id.clone(), puts }])
    } else if let Some(bin_path) = code_bin {
        let bin = std::fs::read(bin_path)
            .with_context(|| format!("reading candidate {}", bin_path.display()))?;
        let sha = crate::apply::sha256_hex(&bin);
        let temp_id = edits::short_id(&card.name, 999);
        let (code_ed, door_eds) = edits::edits(place, &bin, &temp_id)?;
        let mut puts = undo.clone();
        puts.push(Put {
            page: code_ed.page,
            offset: code_ed.offset as usize,
            bytes: code_ed.new,
        });
        for d in door_eds {
            puts.push(Put {
                page: d.page,
                offset: d.offset as usize,
                bytes: d.new,
            });
        }
        let name = bin_path
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "new.bin".into());
        (name, sha, vec![Version { name: "new".into(), puts }])
    } else {
        ("old-vs-old".into(), String::new(), vec![old_version.clone()])
    };

    let address = resolve_breakpoint(scout, place, None).await?;
    let mut orders = scout.orders();
    orders
        .catch(CatchRequest {
            trap: Some(Trap {
                address,
                page: place.entry_page,
            }),
        })
        .await?;

    let mut judged = 0usize;
    let mut same = 0usize;
    let mut old_diff = 0usize;
    let mut different = Vec::new();
    let mut not_finished = Vec::new();
    let mut cannot_be_judged = Vec::new();
    let mut sizes: BTreeMap<String, usize> = BTreeMap::new();
    let mut stop_ms = Vec::new();
    let mut skipped = 0usize;
    let mut call_num = 0usize;
    let deadline = Instant::now() + Duration::from_secs(600);

    let loop_res: anyhow::Result<()> = async {
        while call_num < calls_wanted {
            if Instant::now() >= deadline {
                break;
            }
            let wait_start = Instant::now();
            let held = loop {
                if let Some(h) = orders.caught(CaughtRequest {}).await?.into_inner().held {
                    break h;
                }
                if wait_start.elapsed() >= Duration::from_secs(10) {
                    bail!("nobody called {} within 10s", card.name);
                }
                tokio::time::sleep(Duration::from_millis(1)).await;
            };

            if skipped < skip {
                skipped += 1;
                orders.let_on(LetOnRequest {}).await?;
                continue;
            }

            let hold_start = Instant::now();
            let Some(proc_state) = held.processor.as_ref() else {
                orders.let_on(LetOnRequest {}).await?;
                continue;
            };
            let state = processor_to_state(proc_state);
            let call_size = card
                .size_argument
                .and_then(|idx| integer_arg(&state.regs, idx));
            if let Some(sz) = call_size {
                *sizes.entry(size_bucket(sz).to_string()).or_default() += 1;
            }

            let call = Call {
                state,
                memory: place.size,
                number: call_num as u32,
            };
            let mut src = ScoutSource {
                control,
                region: &scout.region.name,
                size: place.size,
            };
            let limits = kinship_twin::default_limits();
            let outcomes =
                kinship_twin::judge_with_returns(&call, &mut src, &old_version, &candidates, &limits, returns)?;

            stop_ms.push(hold_start.elapsed().as_secs_f64() * 1000.0);
            orders.let_on(LetOnRequest {}).await?;

            match outcomes.into_iter().next() {
                Some(Outcome::Same) => {
                    judged += 1;
                    same += 1;
                }
                Some(Outcome::Different {
                    register,
                    bytes,
                    first,
                }) => {
                    judged += 1;
                    let why = match (register, first) {
                        (Some(r), _) => format!("register {r} differs"),
                        (None, Some(addr)) => format!("{bytes} bytes differ (first at {addr:#x})"),
                        _ => format!("{bytes} bytes differ"),
                    };
                    if code_bin.is_none() {
                        old_diff += 1;
                    }
                    different.push(CallIssue {
                        call: call_num,
                        size: call_size,
                        why,
                    });
                }
                Some(Outcome::NotFinished { why }) => {
                    judged += 1;
                    not_finished.push(CallIssue {
                        call: call_num,
                        size: call_size,
                        why,
                    });
                }
                Some(Outcome::CannotJudge { why }) => {
                    cannot_be_judged.push(CallIssue {
                        call: call_num,
                        size: call_size,
                        why,
                    });
                }
                None => {}
            }
            call_num += 1;
        }
        Ok(())
    }
    .await;

    let _ = orders.catch(CatchRequest { trap: None }).await;
    loop_res?;

    stop_ms.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let median_stop_ms = stop_ms.get(stop_ms.len() / 2).copied().unwrap_or(0.0);
    let max_stop_ms = stop_ms.last().copied().unwrap_or(0.0);

    let accepted = old_diff == 0
        && different.is_empty()
        && not_finished.is_empty()
        && judged >= calls_wanted.min(100)
        && (call_num == 0 || judged * 100 >= call_num * 95);

    Ok(Verdict {
        function: card.name.clone(),
        version: version_name,
        calls: call_num,
        judged,
        same,
        different,
        not_finished,
        cannot_be_judged,
        old_against_old_different: old_diff,
        sizes,
        accepted,
        sha256,
        scout: format!("{} ({})", scout.machine, scout.point),
        when: utc_now_iso(),
        median_stop_ms,
        max_stop_ms,
    })
}

/// Judge a candidate on a freshly created scout (either `--of POINT` or `--from MACHINE`).
#[allow(clippy::too_many_arguments)]
pub async fn judge_with_scout(
    control: &Control,
    card: &Card,
    records: &[Record],
    code_bin: Option<&Path>,
    existing_record: Option<&Record>,
    calls: usize,
    skip: usize,
    of_point: Option<&str>,
    from_machine: Option<&str>,
) -> anyhow::Result<Verdict> {
    let machines = host::machines()?;
    let ref_machine = machines
        .keys()
        .next()
        .context("no running machines in held.json")?
        .clone();
    let place = crate::whereis::find(control, card, &ref_machine, records, None).await?;

    let scout = if let Some(m) = from_machine {
        scout::make_from(m).await?
    } else if let Some(p) = of_point {
        scout::make(p).await?
    } else {
        let pt = scout::point_of(&ref_machine)?;
        scout::make(&pt).await?
    };
    let _guard = scout::Guard(Some(scout.clone()));

    judge_live(control, card, &place, records, &scout, code_bin, existing_record, calls, skip).await
}
