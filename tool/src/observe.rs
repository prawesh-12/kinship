//! Family-wide profiler (`kinship top`) via periodic VMM `Sample` RPCs.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::Context;
use kinship_plan::door;
use serde::Serialize;
use virtax_host_module::Control;
use virtax_vmm::SampleRequest;

use crate::apply;
use crate::atlas;
use crate::host::{self, FILES_CACHE};
use crate::library::Library;
use crate::scout;
use crate::vx;

#[derive(Debug, Clone, Serialize)]
pub struct TopLine {
    pub share: f64,
    pub file: String,
    pub build_id: String,
    pub function: Option<String>,
    pub offset: u64,
    pub improve: String,
    pub improved_by: Option<String>,
    pub suspect: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct TopReport {
    pub machines: usize,
    pub seconds: u64,
    pub answers: usize,
    pub parent: String,
    pub lines: Vec<TopLine>,
    pub kernel_or_idle: f64,
    pub not_known: f64,
}

fn load_cached_library(scout_machine: &str, file_path: &str) -> Option<Library> {
    let bytes = vx::file(scout_machine, file_path).ok()?;
    let lib = Library::parse(bytes).ok()?;
    if !lib.build_id.is_empty() {
        let _ = fs::create_dir_all(FILES_CACHE);
        let cache = PathBuf::from(FILES_CACHE).join(&lib.build_id);
        if !cache.exists() {
            let _ = fs::write(&cache, &lib.bytes);
        }
    }
    Some(lib)
}

fn classify_function(
    lib: &Library,
    func: Option<&crate::library::Function>,
    active_ids: &BTreeMap<String, String>,
) -> (String, Option<String>) {
    let Some(f) = func else {
        return ("no_door:no name".into(), None);
    };
    if let Some(id) = active_ids.get(&f.name) {
        return ("improved".into(), Some(id.clone()));
    }
    if f.size > 4096 {
        return ("too_large".into(), None);
    }
    let Ok(seg) = lib.segment_bytes() else {
        return ("no_door:segment read failed".into(), None);
    };
    let entry = (f.address - lib.code.address) as usize;
    let end = lib.code.size as usize;
    if let Some(free) = door::room(&seg, end, 64) {
        let dummy = [0xc3u8; 64];
        match door::redirect(&seg, entry, free, &dummy) {
            Ok(_) => ("can_have_a_door".into(), None),
            Err(why) => (format!("no_door:{why:?}"), None),
        }
    } else {
        ("no_door:no room".into(), None)
    }
}

/// Sample all running relatives in a family and attribute time to library functions.
pub async fn top(
    _control: &Control,
    seconds: u64,
    rate_hz: u64,
    family_filter: Option<&str>,
) -> anyhow::Result<TopReport> {
    let machines = host::machines()?;
    let sockets = host::sockets().await?;

    let ref_region = machines
        .values()
        .find(|r| {
            family_filter.is_none_or(|f| r.under.iter().any(|l| l == f))
        })
        .context("no running machines found for sampling")?;
    let parent = host::base_layer(ref_region)
        .context("machine has no base shared layer")?
        .to_string();
    let ref_id = machines
        .iter()
        .find(|(_, r)| r.name == ref_region.name)
        .map(|(id, _)| id.clone())
        .unwrap_or_default();

    let targets: Vec<(String, PathBuf)> = machines
        .iter()
        .filter(|(_, r)| r.under.iter().any(|l| l == &parent))
        .filter_map(|(id, _)| Some((id.clone(), sockets.get(id)?.clone())))
        .collect();

    let period = Duration::from_micros(1_000_000 / rate_hz.max(1));
    let deadline = Instant::now() + Duration::from_secs(seconds);

    let mut counts: BTreeMap<(u64, u64), usize> = BTreeMap::new();
    let mut kernel_idle = 0usize;
    let mut total_answers = 0usize;

    let mut clients: Vec<_> = targets
        .iter()
        .map(|(_, sock)| host::orders(sock))
        .collect();

    let mut ticker = tokio::time::interval(period);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    while Instant::now() < deadline {
        ticker.tick().await;
        for client in &mut clients {
            let Ok(resp) = client.sample(SampleRequest {}).await else {
                continue;
            };
            for proc_s in resp.into_inner().places {
                total_answers += 1;
                if !proc_s.user {
                    kernel_idle += 1;
                    continue;
                }
                if let Some(page) = proc_s.page {
                    *counts.entry((page, proc_s.address % 4096)).or_default() += 1;
                } else {
                    kernel_idle += 1;
                }
            }
        }
    }

    let point = scout::point_of(&ref_id)?;
    let atlas_lines = atlas::of_family(&parent, &point).await?;
    let mut page_map: BTreeMap<u64, &atlas::Line> = BTreeMap::new();
    for line in &atlas_lines {
        page_map.entry(line.page).or_insert(line);
    }

    let active_records = apply::load_all_records().unwrap_or_default();
    let mut active_ids: BTreeMap<String, String> = BTreeMap::new();
    for r in active_records {
        if r.share > 0 {
            active_ids.insert(r.function.name, r.id);
        }
    }

    // Aggregate counts by (file, function_name_or_offset).
    let mut lib_cache: BTreeMap<String, Option<Library>> = BTreeMap::new();
    let mut agg: BTreeMap<(String, Option<String>, u64), (usize, u64, String, String, Option<String>)> =
        BTreeMap::new();
    let mut not_known = 0usize;

    let mut scout_opt: Option<scout::Scout> = None;
    let mut scout_guard = scout::Guard(None);

    for ((page, page_off), hit_count) in counts {
        let Some(aline) = page_map.get(&page) else {
            not_known += hit_count;
            continue;
        };
        let file_off = aline.offset + page_off;

        if !lib_cache.contains_key(&aline.file) {
            if scout_opt.is_none()
                && let Ok(s) = scout::make(&point).await
            {
                scout_opt = Some(s.clone());
                scout_guard.0 = Some(s);
            }
            let lib = scout_opt
                .as_ref()
                .and_then(|s| load_cached_library(&s.machine, &aline.file));
            lib_cache.insert(aline.file.clone(), lib);
        }

        let (func_name, build_id, improve, improved_by) =
            if let Some(Some(lib)) = lib_cache.get(&aline.file) {
                let func = lib.function_at_offset(file_off);
                let (imp, by) = classify_function(lib, func, &active_ids);
                (
                    func.map(|f| f.name.clone()),
                    lib.build_id.clone(),
                    imp,
                    by,
                )
            } else {
                (None, String::new(), "no_door:unreadable".into(), None)
            };

        let bucket_off = if func_name.is_some() { 0 } else { file_off };
        let key = (aline.file.clone(), func_name, bucket_off);
        let entry = agg
            .entry(key)
            .or_insert((0, file_off, build_id, improve, improved_by));
        entry.0 += hit_count;
    }

    drop(scout_guard);

    let denom = total_answers.max(1) as f64;
    let mut lines: Vec<TopLine> = agg
        .into_iter()
        .map(|((file, function, _), (hits, offset, build_id, improve, improved_by))| TopLine {
            share: hits as f64 / denom,
            file,
            build_id,
            function,
            offset,
            improve,
            improved_by,
            suspect: false,
        })
        .collect();
    lines.sort_by(|a, b| b.share.partial_cmp(&a.share).unwrap_or(std::cmp::Ordering::Equal));

    Ok(TopReport {
        machines: targets.len(),
        seconds,
        answers: total_answers,
        parent,
        lines,
        kernel_or_idle: kernel_idle as f64 / denom,
        not_known: not_known as f64 / denom,
    })
}

pub fn format(report: &TopReport, what_if: Option<f64>) -> String {
    let mut out = vec![format!(
        "kinship top   {} machines, {} s, {} answers   (parent {})",
        report.machines,
        report.seconds,
        report.answers,
        &report.parent[..report.parent.len().min(12)]
    )];
    out.push(format!("  {:>6}  {:<28} {:<16} {}", "share", "function", "library", "improve?"));
    for l in report.lines.iter().take(15) {
        let lib_short = std::path::Path::new(&l.file)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(&l.file);
        let name = l
            .function
            .clone()
            .unwrap_or_else(|| format!("+{:#x}", l.offset));
        let mut status = if let Some(ref by) = l.improved_by {
            format!("improved: {by}")
        } else {
            l.improve.clone()
        };
        if let Some(factor) = what_if
            && factor > 1.0
            && l.improve == "can_have_a_door"
        {
            let saved = l.share * (1.0 - 1.0 / factor) * 100.0;
            status.push_str(&format!(" (saves {saved:.1}% at {factor:.1}x)"));
        }
        out.push(format!("  {:>5.1}%  {:<28} {:<16} {}", l.share * 100.0, name, lib_short, status));
    }
    out.push(format!("  {:>5.1}%  the machine's kernel, or idle", report.kernel_or_idle * 100.0));
    out.push(format!("  {:>5.1}%  not known", report.not_known * 100.0));
    out.join("\n")
}
