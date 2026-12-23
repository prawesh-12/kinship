//! Applying, sharing, and withdrawing recorded kinship improvements.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, bail, ensure};
use kinship_plan::plan;
use kinship_plan::record::{self, Record};
use serde::Serialize;
use sha2::{Digest, Sha256};
use virtax_host_module::Control;

use crate::edits;
use crate::host::{IMPROVEMENTS, RECORDS};
use crate::layers;
use crate::library::Card;
use crate::lock::Lock;
use crate::status;
use crate::whereis;

#[derive(Debug, Clone, Serialize)]
pub struct ApplyResult {
    pub id: String,
    pub share: u8,
    pub parent: String,
    pub order: u64,
    pub rests_on: Vec<String>,
    pub has_it: usize,
    pub running: usize,
    pub seconds: f64,
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub fn improvement_dir(id: &str) -> PathBuf {
    PathBuf::from(IMPROVEMENTS).join(id)
}

/// Append one JSON line to `/var/lib/kinship/improvements/<id>/log.txt`.
pub fn append_log(id: &str, entry: &serde_json::Value) -> anyhow::Result<()> {
    let dir = improvement_dir(id);
    fs::create_dir_all(&dir)?;
    let path = dir.join("log.txt");
    use std::io::Write;
    let mut file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    writeln!(file, "{}", serde_json::to_string(entry)?)?;
    Ok(())
}

/// Load all records from `/var/lib/virtax/worker/kinship`.
/// Fails if any JSON file in the directory cannot be parsed.
pub fn load_all_records() -> anyhow::Result<Vec<Record>> {
    fs::create_dir_all(RECORDS)?;
    let (records, broken) = record::all(Path::new(RECORDS))?;
    if !broken.is_empty() {
        bail!("broken record file(s): {}", broken.join(", "));
    }
    Ok(records)
}

/// Wait up to `timeout` for all running relatives to match the desired share.
pub fn wait_settled(
    control: &Control,
    record: &Record,
    timeout: Duration,
) -> anyhow::Result<(usize, usize, f64)> {
    let start = Instant::now();
    let deadline = start + timeout;
    loop {
        let statuses = status::inspect(control, std::slice::from_ref(record), Some(&record.id))?;
        if let Some(st) = statuses.first() {
            let pending = st.counts.waiting + st.counts.going_out;
            if pending == 0 || Instant::now() >= deadline {
                return Ok((st.counts.has_it, st.running, start.elapsed().as_secs_f64()));
            }
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

/// Apply a compiled `new.bin` for `card` to the family:
/// 1. Validates verdict (unless `--unjudged`).
/// 2. Writes record with share 0 to reserve layer names.
/// 3. Builds code and door layers over the parent chain.
/// 4. Updates record to target share and waits for convergence.
#[allow(clippy::too_many_arguments)]
pub async fn apply(
    control: &Control,
    card: &Card,
    code_bin: &Path,
    share: u8,
    replaces_opt: Option<&str>,
    author: &str,
    verdict_path: Option<&Path>,
    unjudged: bool,
) -> anyhow::Result<ApplyResult> {
    let _lock = Lock::acquire(Duration::from_secs(60))?;
    let new_code = fs::read(code_bin)
        .with_context(|| format!("reading code binary {}", code_bin.display()))?;
    let bin_sha = sha256_hex(&new_code);

    let verdict_raw = if let Some(vp) = verdict_path {
        let raw = fs::read_to_string(vp)
            .with_context(|| format!("reading verdict {}", vp.display()))?;
        let val: serde_json::Value =
            serde_json::from_str(&raw).with_context(|| format!("parsing {}", vp.display()))?;
        ensure!(
            val.get("accepted").and_then(|v| v.as_bool()) == Some(true),
            "verdict {} does not say accepted: true",
            vp.display()
        );
        let vsha = val
            .get("sha256")
            .and_then(|v| v.as_str())
            .with_context(|| format!("verdict {} is missing sha256 field", vp.display()))?;
        ensure!(
            vsha == bin_sha,
            "verdict sha256 ({vsha}) does not match {} ({bin_sha})",
            code_bin.display()
        );
        Some(raw)
    } else if unjudged {
        None
    } else {
        bail!("refusing to apply without --verdict FILE (or explicit --unjudged)");
    };

    let records = load_all_records()?;
    let machines = crate::host::machines()?;
    let machine = machines
        .keys()
        .next()
        .context("no running machines in held.json: wake one machine of the family first")?
        .clone();

    let next_num = records
        .iter()
        .filter(|r| r.function.name == card.name)
        .filter_map(|r| r.id.rsplit('-').next()?.parse::<u64>().ok())
        .max()
        .unwrap_or(0)
        + 1;
    let id = edits::short_id(&card.name, next_num);

    let replaces = replaces_opt.map(String::from).or_else(|| {
        records
            .iter()
            .filter(|r| r.function.name == card.name && r.share > 0)
            .max_by_key(|r| r.order)
            .map(|r| r.id.clone())
    });

    let place = whereis::find(control, card, &machine, &records, replaces.as_deref()).await?;

    let parent_records: Vec<Record> = records
        .iter()
        .filter(|r| r.parent == place.parent)
        .cloned()
        .collect();
    ensure!(
        parent_records.len() < 6,
        "parent {} already has 6 improvements (limit reached)",
        place.parent
    );

    let (code_edit, door_edits) = edits::edits(&place, &new_code, &id)?;
    let order = parent_records.iter().map(|r| r.order).max().unwrap_or(0) + 1;
    let mut all_edits = vec![code_edit.clone()];
    all_edits.extend(door_edits.iter().cloned());
    let changed_pages: Vec<u64> = all_edits.iter().map(|e| e.page).collect();
    let rests_on = record::rests_on(&parent_records, &changed_pages, replaces.as_deref());

    let code_layer = format!("kin-{id}.code");
    let door_layer = format!("kin-{id}.door");
    let mut rec = Record {
        id: id.clone(),
        function: place.function.clone(),
        parent: place.parent.clone(),
        size: place.size,
        layers: vec![code_layer.clone(), door_layer.clone()],
        share: 0,
        order,
        replaces,
        rests_on: rests_on.clone(),
        edits: all_edits,
        author: author.to_string(),
    };

    // 1. Reserve names with share 0 before building layers.
    let records_dir = Path::new(RECORDS);
    record::keep(records_dir, &rec)?;

    // 2. Build code layer, then door layer above it.
    let mut with_code = place.family.clone();
    with_code.push(code_layer.clone());
    let door_refs: Vec<_> = door_edits.iter().collect();

    let build_res = layers::build(control, place.size, &place.family, &code_layer, &[&code_edit])
        .and_then(|()| layers::build(control, place.size, &with_code, &door_layer, &door_refs));

    if let Err(err) = build_res {
        let _ = fs::remove_file(records_dir.join(format!("{id}.json")));
        if let Ok(n) = layers::layer_name(&door_layer) {
            let _ = control.forget(&n);
        }
        if let Ok(n) = layers::layer_name(&code_layer) {
            let _ = control.forget(&n);
        }
        return Err(err);
    }

    // 3. Publish requested share.
    rec.share = share.min(100);
    record::keep(records_dir, &rec)?;

    // 4. Archive artifacts for `watch` and `cycle`.
    let dir = improvement_dir(&id);
    fs::create_dir_all(&dir)?;
    fs::write(dir.join("new.bin"), &new_code)?;
    fs::write(dir.join("card.json"), serde_json::to_vec_pretty(card)?)?;
    fs::write(dir.join("author.txt"), format!("{author}\n"))?;
    if let Some(raw) = verdict_raw {
        fs::write(dir.join("verdict.json"), raw)?;
    }

    let (has_it, running, seconds) = wait_settled(control, &rec, Duration::from_secs(60))?;

    Ok(ApplyResult {
        id,
        share: rec.share,
        parent: rec.parent,
        order: rec.order,
        rests_on,
        has_it,
        running,
        seconds,
    })
}

/// Update an existing record's share (0–100) and wait for relatives to converge.
pub fn set_share(control: &Control, id: &str, share: u8) -> anyhow::Result<(usize, usize, f64)> {
    let _lock = Lock::acquire(Duration::from_secs(60))?;
    let mut records = load_all_records()?;
    let Some(rec) = records.iter_mut().find(|r| r.id == id) else {
        bail!("unknown improvement id: {id}");
    };
    rec.share = share.min(100);
    record::keep(Path::new(RECORDS), rec)?;
    wait_settled(control, rec, Duration::from_secs(60))
}

/// Withdraw an improvement and every improvement that rests on it.
pub async fn withdraw(control: &Control, id: &str) -> anyhow::Result<Vec<String>> {
    let _lock = Lock::acquire(Duration::from_secs(60))?;
    let mut records = load_all_records()?;
    if !records.iter().any(|r| r.id == id) {
        bail!("unknown improvement id: {id}");
    }

    let mut to_withdraw = vec![id.to_string()];
    let mut idx = 0;
    while idx < to_withdraw.len() {
        let cur = to_withdraw[idx].clone();
        idx += 1;
        for r in &records {
            if r.rests_on.iter().any(|d| d == &cur) && !to_withdraw.contains(&r.id) {
                to_withdraw.push(r.id.clone());
            }
        }
    }

    let records_dir = Path::new(RECORDS);
    for wid in &to_withdraw {
        if let Some(rec) = records.iter_mut().find(|r| &r.id == wid) {
            rec.share = 0;
            record::keep(records_dir, rec)?;
            // Give the worker a moment to drop the door layer before mending any private copies.
            let _ = wait_settled(control, rec, Duration::from_secs(10));
            let _ = status::fix(control, rec, true).await;
            let _ = wait_settled(control, rec, Duration::from_secs(60));
        }
    }

    Ok(to_withdraw)
}

/// Return the smallest share >= `min_share` that selects at least one running machine.
pub fn smallest_nonzero_share(id: &str, min_share: u8, machine_ids: &[String]) -> u8 {
    for s in min_share..=100 {
        let imp = plan::Improvement {
            id: id.to_string(),
            parent: String::new(),
            layers: Vec::new(),
            share: s,
            order: 0,
            rests_on: Vec::new(),
        };
        if machine_ids.iter().any(|m| plan::chosen(&imp, m)) {
            return s;
        }
    }
    100
}
