//! Proposer loop: task -> external command -> static gate -> two-stage live judge.

use std::collections::BTreeSet;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, bail};
use kinship_plan::door;
use virtax_host_module::Control;

use crate::apply;
use crate::capture;
use crate::gate;
use crate::host::{self, TRIES};
use crate::library::Card;
use crate::scout;
use crate::whereis;

const TASK_TEMPLATE: &str = include_str!("task.txt");

fn extract_c_code(response: &str) -> String {
    let mut in_block = false;
    let mut block = Vec::new();
    for line in response.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("```") {
            if in_block {
                return block.join("\n") + "\n";
            }
            in_block = true;
            continue;
        }
        if in_block {
            block.push(line);
        }
    }
    response.to_string()
}

fn read_guest_cpu_flags(scout: &scout::Scout) -> Option<BTreeSet<String>> {
    let out = crate::vx::inside(&scout.machine, &["grep", "-m1", "^flags", "/proc/cpuinfo"]).ok()?;
    let text = String::from_utf8_lossy(&out);
    let flags_str = text.split(':').nth(1)?;
    Some(
        flags_str
            .split_whitespace()
            .map(String::from)
            .collect(),
    )
}

fn format_sizes(sizes: &std::collections::BTreeMap<String, usize>) -> String {
    let total: usize = sizes.values().sum();
    if total == 0 {
        return "(no size distribution recorded)".into();
    }
    sizes
        .iter()
        .map(|(bucket, count)| {
            let pct = (*count as f64 / total as f64) * 100.0;
            format!("  {bucket:10s}: {count:4} calls ({pct:.1}%)")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn ask_proposer(command: &str, task: &str) -> anyhow::Result<String> {
    let mut child = Command::new("sh")
        .args(["-c", command])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("spawning proposer command: {command}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(task.as_bytes())?;
    }
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(600);
    loop {
        if let Some(_status) = child.try_wait()? {
            let out = child.wait_with_output()?;
            if !out.status.success() {
                bail!(
                    "proposer failed ({}): {}",
                    out.status,
                    String::from_utf8_lossy(&out.stderr).trim()
                );
            }
            return Ok(extract_c_code(&String::from_utf8_lossy(&out.stdout)));
        }
        if std::time::Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            bail!("proposer command timed out after 600s");
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

/// Run the full propose loop for `card`. Returns the accepted try directory, if any.
pub async fn propose(
    control: &Control,
    card: &Card,
    card_path: &Path,
    command: &str,
    tries: usize,
    calls: usize,
    best: bool,
) -> anyhow::Result<Option<PathBuf>> {
    let records = apply::load_all_records()?;
    let machines = host::machines()?;
    let ref_machine = machines
        .keys()
        .next()
        .context("no running machines in held.json")?
        .clone();

    let place = whereis::find(control, card, &ref_machine, &records, None).await?;
    let total_room = door::room(&place.code, place.end, 1)
        .map(|free| 4096 - (free % 4096))
        .unwrap_or(1900)
        .saturating_sub(26); // leave room for timing loop stub

    let point = scout::point_of(&ref_machine)?;
    let scout = scout::make(&point).await?;
    let _guard = scout::Guard(Some(scout.clone()));

    let cpu_flags = read_guest_cpu_flags(&scout);
    let features = cpu_flags
        .as_ref()
        .map(|set| {
            ["pni", "ssse3", "sse4_1", "sse4_2", "popcnt", "pclmulqdq", "aes", "avx", "avx2", "fma", "bmi1", "bmi2"]
                .iter()
                .filter(|f| set.contains(**f))
                .copied()
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_else(|| "ssse3, pclmulqdq".into());

    // Baseline old-vs-old check (60 calls) to confirm determinism and gather size distribution.
    let baseline = capture::judge_live(control, card, &place, &records, &scout, None, None, 60, 0).await?;
    if baseline.old_against_old_different > 0 {
        bail!("cannot propose for {}: old against old differed on baseline", card.name);
    }

    let old_source = card_path
        .parent()
        .map(|d| d.join("old.c"))
        .filter(|p| p.is_file())
        .and_then(|p| fs::read_to_string(p).ok())
        .unwrap_or_else(|| "// (old.c not provided)".into());

    let sizes_text = format_sizes(&baseline.sizes);
    let mut earlier: Vec<String> = Vec::new();
    let mut accepted_dir: Option<PathBuf> = None;

    for try_num in 1..=tries {
        let dir = PathBuf::from(TRIES).join(&card.name).join(try_num.to_string());
        fs::create_dir_all(&dir)?;

        let earlier_text = if earlier.is_empty() {
            String::new()
        } else {
            earlier
                .iter()
                .rev()
                .take(4)
                .rev()
                .cloned()
                .collect::<Vec<_>>()
                .join("\n\n")
        };

        let task = TASK_TEMPLATE
            .replace("{file}", &card.file)
            .replace("{name}", &card.name)
            .replace("{about}", &card.about)
            .replace("{signature}", &card.signature)
            .replace("{old_source}", &old_source)
            .replace("{room}", &total_room.to_string())
            .replace("{features}", &features)
            .replace("{sizes}", &sizes_text)
            .replace("{earlier}", &earlier_text);
        fs::write(dir.join("task.txt"), &task)?;

        let code = ask_proposer(command, &task)?;
        let new_c = dir.join("new.c");
        fs::write(&new_c, &code)?;

        let gate_report = gate::check(&new_c, &dir, total_room, cpu_flags.as_ref())?;
        if !gate_report.passed {
            let reason = format!(
                "Try {try_num} was refused by the gate: {}",
                gate_report.reasons.join("; ")
            );
            fs::write(dir.join("reason.txt"), format!("{reason}\n"))?;
            eprintln!("try {try_num}   gate REFUSED: {}", gate_report.reasons.join("; "));
            earlier.push(format!("{reason}\nIts code:\n{code}"));
            continue;
        }

        let new_bin = dir.join("new.bin");
        // Stage 1: fast 40-call filter.
        let fast = capture::judge_live(control, card, &place, &records, &scout, Some(&new_bin), None, 40.min(calls), 0).await?;
        if !fast.different.is_empty() || !fast.not_finished.is_empty() {
            let total_bad = fast.different.len() + fast.not_finished.len();
            let first = fast
                .different
                .first()
                .or_else(|| fast.not_finished.first());
            let detail = first
                .map(|f| format!("smallest/first size {:?}: {}", f.size, f.why))
                .unwrap_or_default();
            let reason = format!(
                "Try {try_num} behaved differently on {total_bad} of {} real calls. {detail}",
                fast.calls
            );
            fs::write(dir.join("verdict.json"), serde_json::to_vec_pretty(&fast)?)?;
            fs::write(dir.join("reason.txt"), format!("{reason}\n"))?;
            eprintln!(
                "try {try_num}   {} bytes   gate ok   REFUSED after {} calls: {total_bad} differ",
                gate_report.bytes, fast.calls
            );
            earlier.push(format!("{reason}\nIts code:\n{code}"));
            continue;
        }

        // Stage 2: full verification.
        let full = capture::judge_live(control, card, &place, &records, &scout, Some(&new_bin), None, calls, 40).await?;
        fs::write(dir.join("verdict.json"), serde_json::to_vec_pretty(&full)?)?;
        if full.accepted {
            let author = command.split_whitespace().next().unwrap_or("proposer");
            let _ = fs::write(dir.join("author.txt"), format!("{author}\n"));
            eprintln!(
                "try {try_num}   {} bytes   gate ok   {} of {} the same   ACCEPTED",
                gate_report.bytes, full.same, full.judged
            );
            accepted_dir = Some(dir);
            if !best {
                break;
            }
        } else {
            let total_bad = full.different.len() + full.not_finished.len();
            let first = full
                .different
                .first()
                .or_else(|| full.not_finished.first());
            let detail = first
                .map(|f| format!("first size {:?}: {}", f.size, f.why))
                .unwrap_or_default();
            let reason = format!(
                "Try {try_num} failed full check ({total_bad} of {} calls). {detail}",
                full.calls
            );
            fs::write(dir.join("reason.txt"), format!("{reason}\n"))?;
            eprintln!(
                "try {try_num}   {} bytes   gate ok   REFUSED after {} calls: {total_bad} differ",
                gate_report.bytes, full.calls
            );
            earlier.push(format!("{reason}\nIts code:\n{code}"));
        }
    }

    Ok(accepted_dir)
}
