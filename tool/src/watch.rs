//! Continuous post-rollout re-judging (`kinship watch`).
//! Withdraws any active improvement immediately if a fresh call differs.

use std::collections::BTreeMap;
use std::fs;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::json;
use virtax_host_module::Control;

use crate::apply;
use crate::capture;
use crate::host::{self, WATCH_STATE};
use crate::library::Card;
use crate::output;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct WatchEntry {
    pub last: String,
    pub rounds: u64,
    pub calls: u64,
}

fn load_watch_state() -> BTreeMap<String, WatchEntry> {
    fs::read_to_string(WATCH_STATE)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_watch_state(state: &BTreeMap<String, WatchEntry>) {
    let _ = fs::create_dir_all(host::STATE_DIR);
    if let Ok(bytes) = serde_json::to_vec_pretty(state) {
        let _ = fs::write(WATCH_STATE, bytes);
    }
}

fn now_secs() -> String {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
        .to_string()
}

/// Run one watch round over all active improvements (or those listed in `ids`).
/// Returns exit code: 0 (all ok), 1 (at least one withdrawn), 3 (could not judge).
pub async fn watch_once(
    control: &Control,
    ids: &[String],
    calls: usize,
) -> anyhow::Result<i32> {
    let records = apply::load_all_records()?;
    let active: Vec<_> = records
        .iter()
        .filter(|r| r.share > 0)
        .filter(|r| ids.is_empty() || ids.iter().any(|i| i == &r.id))
        .collect();

    if active.is_empty() {
        return Ok(output::EXIT_OK);
    }

    let machines = host::machines()?;
    let machine_ids: Vec<String> = machines.keys().cloned().collect();
    let mut state = load_watch_state();
    let mut exit_code = output::EXIT_OK;

    for (idx, rec) in active.iter().enumerate() {
        let dir = apply::improvement_dir(&rec.id);
        let card_path = dir.join("card.json");
        let bin_path = dir.join("new.bin");
        if !card_path.is_file() || !bin_path.is_file() {
            eprintln!("watch {}: missing archived card.json or new.bin, skipping", rec.id);
            exit_code = exit_code.max(output::EXIT_CANNOT_JUDGE);
            continue;
        }
        let card = Card::load(&card_path)?;
        let from_machine = machine_ids.get(idx % machine_ids.len().max(1)).map(String::as_str);

        let verdict = capture::judge_with_scout(
            control,
            &card,
            &records,
            Some(&bin_path),
            Some(rec),
            calls,
            0,
            None,
            from_machine,
        )
        .await;

        match verdict {
            Ok(v) if v.accepted => {
                let entry = state.entry(rec.id.clone()).or_default();
                entry.last = now_secs();
                entry.rounds += 1;
                entry.calls += v.judged as u64;
                let _ = apply::append_log(
                    &rec.id,
                    &json!({
                        "when": entry.last,
                        "by": "watch",
                        "id": rec.id,
                        "what": "judged",
                        "calls": v.judged,
                        "accepted": true
                    }),
                );
                eprintln!("watch {}: ok ({} calls, total {})", rec.id, v.judged, entry.calls);
            }
            Ok(v) if !v.different.is_empty() || !v.not_finished.is_empty() => {
                let why = v
                    .different
                    .first()
                    .or_else(|| v.not_finished.first())
                    .map(|issue| format!("differs in call {} (size {:?}): {}", issue.call, issue.size, issue.why))
                    .unwrap_or_else(|| "difference detected".into());
                let _ = apply::withdraw(control, &rec.id).await;
                let _ = apply::append_log(
                    &rec.id,
                    &json!({
                        "when": now_secs(),
                        "by": "watch",
                        "id": rec.id,
                        "what": "withdrawn",
                        "why": why
                    }),
                );
                eprintln!("watch {}: WITHDRAWN — {why}", rec.id);
                exit_code = output::EXIT_FAIL;
            }
            Ok(v) => {
                let _ = apply::append_log(
                    &rec.id,
                    &json!({
                        "when": now_secs(),
                        "by": "watch",
                        "id": rec.id,
                        "what": "judged",
                        "calls": v.judged,
                        "accepted": false
                    }),
                );
                eprintln!("watch {}: cannot be judged ({} of {} judged)", rec.id, v.judged, v.calls);
                if exit_code == output::EXIT_OK {
                    exit_code = output::EXIT_CANNOT_JUDGE;
                }
            }
            Err(err) => {
                eprintln!("watch {}: cannot be judged: {err}", rec.id);
                if exit_code == output::EXIT_OK {
                    exit_code = output::EXIT_CANNOT_JUDGE;
                }
            }
        }
    }

    save_watch_state(&state);
    Ok(exit_code)
}

/// Continuously run watch rounds every `interval`.
pub async fn watch_loop(
    control: &Control,
    ids: &[String],
    calls: usize,
    interval: Duration,
) -> anyhow::Result<i32> {
    loop {
        let _ = watch_once(control, ids, calls).await;
        tokio::time::sleep(interval).await;
    }
}
