//! Gradual rollout (e.g. 5 -> 25 -> 100%) with health monitoring and fresh re-judgement.

use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::{Context, bail};
use kinship_plan::record::Record;
use serde_json::json;
use virtax_host_module::Control;

use crate::apply;
use crate::capture;
use crate::host;
use crate::library::Card;
use crate::status;
use crate::vx;

fn utc_now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

/// Check health of machines that have `record` against machines that do not.
/// Returns a list of bad machine IDs / reasons (empty means healthy).
pub fn health(
    control: &Control,
    record: &Record,
    check_cmd: Option<&str>,
) -> anyhow::Result<Vec<String>> {
    let statuses = status::inspect(control, std::slice::from_ref(record), Some(&record.id))?;
    let Some(st) = statuses.first() else {
        return Ok(Vec::new());
    };

    let mut bad = Vec::new();
    if st.counts.not_known > 0 {
        bad.push(format!("{} machines in not_known state", st.counts.not_known));
    }

    let with_it: Vec<&str> = st
        .machines
        .iter()
        .filter(|m| m.state == "has_it")
        .map(|m| m.id.as_str())
        .collect();

    for m in with_it {
        if vx::inside(m, &["true"]).is_err() {
            bad.push(format!("{m}: did not answer exec true"));
            continue;
        }
        if let Some(cmd) = check_cmd
            && vx::inside(m, &["sh", "-c", cmd]).is_err()
        {
            bad.push(format!("{m}: --check command failed"));
        }
    }

    Ok(bad)
}

/// Roll out an accepted try directory (`new.bin` + `verdict.json`) across `steps`.
#[allow(clippy::too_many_arguments)]
pub async fn rollout(
    control: &Control,
    card: &Card,
    dir: &Path,
    steps: &[u8],
    minutes: u64,
    check_cmd: Option<&str>,
    calls: usize,
) -> anyhow::Result<String> {
    let new_bin = dir.join("new.bin");
    let verdict = dir.join("verdict.json");
    let author = std::fs::read_to_string(dir.join("author.txt"))
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|_| "unknown".into());

    let records_before = apply::load_all_records()?;
    let next_num = records_before
        .iter()
        .filter(|r| r.function.name == card.name)
        .filter_map(|r| r.id.rsplit('-').next()?.parse::<u64>().ok())
        .max()
        .unwrap_or(0)
        + 1;
    let predicted_id = crate::edits::short_id(&card.name, next_num);

    let machines = host::machines()?;
    let ids: Vec<String> = machines.keys().cloned().collect();
    let first_step = steps.first().copied().unwrap_or(5);
    let first_used = apply::smallest_nonzero_share(&predicted_id, first_step, &ids);

    let applied = apply::apply(
        control,
        card,
        &new_bin,
        first_used,
        None,
        &author,
        Some(&verdict),
        false,
    )
    .await?;
    let id = applied.id.clone();

    for (idx, &step) in steps.iter().enumerate() {
        let used = if idx == 0 {
            first_used
        } else {
            apply::smallest_nonzero_share(&id, step, &ids)
        };
        if idx > 0 {
            apply::set_share(control, &id, used)?;
        }

        let _ = apply::append_log(
            &id,
            &json!({
                "when": utc_now_secs().to_string(),
                "by": "rollout",
                "id": id,
                "what": "share",
                "share": step,
                "used": used
            }),
        );
        eprintln!("rollout {id}: share {step}% (used {used}%)");

        let records = apply::load_all_records()?;
        let rec = records
            .iter()
            .find(|r| r.id == id)
            .context("record disappeared during rollout")?;

        // Wait `minutes` checking health every 15 seconds.
        let watch_until = Instant::now() + Duration::from_secs(minutes * 60);
        loop {
            let bad = health(control, rec, check_cmd)?;
            let _ = apply::append_log(
                &id,
                &json!({
                    "when": utc_now_secs().to_string(),
                    "by": "rollout",
                    "id": id,
                    "what": "health",
                    "bad": bad
                }),
            );
            if !bad.is_empty() {
                let _ = apply::withdraw(control, &id).await;
                bail!("rollout {id} withdrawn at {used}% due to health check: {}", bad.join("; "));
            }
            if Instant::now() >= watch_until {
                break;
            }
            tokio::time::sleep(Duration::from_secs(15)).await;
        }

        // Re-judge on a fresh scout before advancing.
        let from_machine = ids.get(idx % ids.len().max(1)).map(String::as_str);
        let re_verdict = match capture::judge_with_scout(
            control,
            card,
            &records,
            Some(&new_bin),
            Some(rec),
            calls,
            0,
            None,
            from_machine,
        )
        .await
        {
            Ok(v) => v,
            Err(_) => {
                // Fallback to family point with random-ish skip.
                let skip = (utc_now_secs() % 2000) as usize;
                capture::judge_with_scout(
                    control,
                    card,
                    &records,
                    Some(&new_bin),
                    Some(rec),
                    calls,
                    skip,
                    None,
                    None,
                )
                .await?
            }
        };

        let verdict_file = apply::improvement_dir(&id).join(format!("verdict-{used}.json"));
        let _ = std::fs::write(&verdict_file, serde_json::to_vec_pretty(&re_verdict)?);
        let _ = apply::append_log(
            &id,
            &json!({
                "when": utc_now_secs().to_string(),
                "by": "rollout",
                "id": id,
                "what": "judged",
                "verdict": verdict_file.display().to_string(),
                "accepted": re_verdict.accepted
            }),
        );

        if !re_verdict.accepted {
            let _ = apply::withdraw(control, &id).await;
            bail!(
                "rollout {id} withdrawn at {used}%: re-judgement failed ({} different, {} not finished)",
                re_verdict.different.len(),
                re_verdict.not_finished.len()
            );
        }
    }

    Ok(id)
}
