//! Applying, sharing, and withdrawing recorded kinship improvements.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, anyhow, bail, ensure};
use kinship_plan::plan;
use kinship_plan::record::{self, Record};
use serde::Serialize;
use sha2::{Digest, Sha256};
use virtax_host_module::Control;

use crate::capture::{SAVED, is_door};
use crate::edits;
use crate::gate;
use crate::host::{self, IMPROVEMENTS, RECORDS};
use crate::layers;
use crate::library::Card;
use crate::lock::Lock;
use crate::output;
use crate::scout;
use crate::status::{self, RecordStatus};
use crate::whereis::{self, Place};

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

/// Appends one JSON line to `/var/lib/kinship/improvements/<id>/log.txt` with the time, the user, the improvement,
/// `what`, and `more`. Returns the line.
pub fn log(id: &str, by: &str, what: &str, more: serde_json::Value) -> anyhow::Result<serde_json::Value> {
    use std::io::Write;
    let mut line = serde_json::json!({ "when": output::now(), "by": by, "id": id, "what": what });
    if let (Some(line), serde_json::Value::Object(more)) = (line.as_object_mut(), more) {
        line.extend(more);
    }
    let dir = improvement_dir(id);
    fs::create_dir_all(&dir)?;
    let mut file = fs::OpenOptions::new().create(true).append(true).open(dir.join("log.txt"))?;
    writeln!(file, "{line}")?;
    Ok(line)
}

/// Load all records from `/var/lib/virtax/worker/kinship`.
/// Fails if any JSON file in the directory cannot be parsed.
pub fn load_all_records() -> anyhow::Result<Vec<Record>> {
    fs::create_dir_all(RECORDS)?;
    let (records, broken) = record::all(Path::new(RECORDS))?;
    if !broken.is_empty() {
        bail!("cannot read these record files: {}", broken.join(", "));
    }
    Ok(records)
}

/// How often to repair the machines that a delivery left out. A repair fails if the machine's memory changes meanwhile.
const REPAIRS: usize = 3;

/// Waits up to `timeout` until the running machines are in a state that is `good`. Returns their last state, also after
/// a timeout, so the caller must check it.
fn wait_until(
    control: &Control,
    id: &str,
    timeout: Duration,
    good: impl Fn(&RecordStatus) -> bool,
) -> anyhow::Result<RecordStatus> {
    let start = Instant::now();
    loop {
        let found = status::inspect(control, &load_all_records()?, Some(id))?;
        let found = found.into_iter().next().with_context(|| format!("unknown improvement id: {id}"))?;
        if good(&found) || start.elapsed() >= timeout {
            return Ok(found);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Waits until every running machine matches the record of `id`, and repairs machines whose own copy of a page hides
/// it. Returns their state and the seconds it took. If a machine is left out, this is an error. The share stays as it
/// is then, and the caller decides whether to withdraw.
async fn deliver(control: &Control, id: &str) -> anyhow::Result<(RecordStatus, f64)> {
    // `watch` can run at the same time. If the scouts cannot be listed, no machine is excused.
    let mut scouts = scout::list().unwrap_or_default();
    let start = Instant::now();
    // Waiting does not help a machine with its own copy of the page.
    let worker_is_done = |found: &RecordStatus| found.left_out(&scouts).iter().all(|one| one.state == "own_copy");
    let mut found = wait_until(control, id, Duration::from_secs(60), worker_is_done)?;
    for _ in 0..REPAIRS {
        if found.left_out(&scouts).is_empty() {
            break;
        }
        scouts = scout::list().unwrap_or_default();
        status::fix(control, &load_all_records()?, id).await?;
        found = wait_until(control, id, Duration::from_secs(5), |found| found.left_out(&scouts).is_empty())?;
    }
    let left: Vec<String> = found.left_out(&scouts).iter().map(|one| format!("{} ({})", one.id, one.state)).collect();
    let seconds = start.elapsed().as_secs_f64();
    ensure!(
        left.is_empty(),
        "{id} is at {}%, but after {seconds:.0} s these machines do not match that: {}. The worker keeps trying until {id} is withdrawn",
        found.share,
        left.join(", ")
    );
    Ok((found, seconds))
}

/// Reads a verdict and checks that it accepts the code with this SHA-256.
fn vouched(verdict: &Path, sha256: &str) -> anyhow::Result<String> {
    let raw = fs::read_to_string(verdict).with_context(|| format!("reading verdict {}", verdict.display()))?;
    let found: serde_json::Value =
        serde_json::from_str(&raw).with_context(|| format!("parsing {}", verdict.display()))?;
    ensure!(found["accepted"] == true, "the verdict {} did not accept the code", verdict.display());
    ensure!(found["sha256"] == sha256, "the verdict {} is for different code", verdict.display());
    ensure!(found["scout"] != SAVED, "the verdict {} is based on saved calls. Judge live calls instead", verdict.display());
    Ok(raw)
}

/// Applies a compiled `new.bin` for `card` to the family of `machine`, or to the current family:
/// 1. Validates the verdict (unless `--unjudged` is given).
/// 2. Writes a record with share 0 to reserve the layer names.
/// 3. Builds the code layer and the door layer above the parent.
/// 4. Sets the requested share in the record and waits until the machines match it.
///
/// `share` is not limited by the number of judged calls. Only `rollout` checks that.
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
    machine: Option<&str>,
) -> anyhow::Result<ApplyResult> {
    let _lock = Lock::acquire(Duration::from_secs(60))?;
    let new_code = fs::read(code_bin)
        .with_context(|| format!("reading code binary {}", code_bin.display()))?;

    let needs = gate::needs(code_bin)?;

    let verdict_raw = if let Some(vp) = verdict_path {
        Some(vouched(vp, &sha256_hex(&new_code))?)
    } else if unjudged {
        None
    } else {
        bail!("this code has no verdict. Pass --verdict FILE, or --unjudged for a test");
    };

    let records = load_all_records()?;
    let next_num = records
        .iter()
        .filter(|r| r.function.name == card.name)
        .filter_map(|r| r.id.rsplit('-').next()?.parse::<u64>().ok())
        .max()
        .unwrap_or(0)
        + 1;
    let id = edits::short_id(&card.name, next_num);

    let place: Place = whereis::find(control, card, &records, replaces_opt, machine).await?;
    let replaces = place.replaces.clone();

    let parent_records: Vec<Record> = records
        .iter()
        .filter(|r| r.parent == place.parent)
        .cloned()
        .collect();
    let same: Vec<&Record> = parent_records
        .iter()
        .filter(|one| one.function == place.function)
        .filter(|one| fs::read(improvement_dir(&one.id).join("new.bin")).is_ok_and(|code| code == new_code))
        .collect();
    if let Some(live) = same.iter().find(|one| one.share > 0) {
        bail!("{} already uses this exact code, at share {}", live.id, live.share);
    }
    // This code was rolled out and withdrawn before, so its layers still exist.
    if let Some(before) = same.first().copied().filter(|one| hides(&records, one).is_none()) {
        if let Some(raw) = verdict_raw {
            fs::write(improvement_dir(&before.id).join("verdict.json"), raw)?;
        }
        let mut now = records.clone();
        let at = now.iter().position(|one| one.id == before.id).context("the record of this improvement was removed")?;
        if share > 0 {
            for other in restore(control, &mut now, &before.id, true)?.into_iter().filter(|other| *other != at) {
                record::keep(Path::new(RECORDS), &now[other])?;
            }
        }
        let again = Record { share: share.min(100), author: author.to_string(), ..now[at].clone() };
        record::keep(Path::new(RECORDS), &again)?;
        let (found, seconds) = deliver(control, &again.id).await?;
        let (has_it, running) = (found.counts.has_it, found.running);
        let Record { id, share, parent, order, rests_on, .. } = again;
        return Ok(ApplyResult { id, share, parent, order, rests_on, has_it, running, seconds });
    }
    ensure!(
        parent_records.len() < 6,
        "the layer {} already has 6 improvements, which is the maximum",
        place.parent
    );

    let edits::Edits { code: code_edit, stones, doors: door_edits, .. } = edits::edits(&place, &new_code, &id)?;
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
        stones,
        needs,
        author: author.to_string(),
    };
    let lacks = rec.lacks(record::processor());
    ensure!(lacks.is_empty(), "the code needs {}, and this server's CPU does not have it", lacks.join(", "));

    // 1. Reserve names with share 0 before building layers.
    let records_dir = Path::new(RECORDS);
    record::keep(records_dir, &rec)?;

    // 2. Build code layer, then door layer above it.
    let mut with_code = place.family.clone();
    with_code.push(code_layer.clone());
    let door_refs: Vec<_> = door_edits.iter().collect();

    let code_refs: Vec<_> = rec.stones.iter().chain([&code_edit]).collect();
    let build_res = layers::build(control, place.size, &place.family, &code_layer, &code_refs)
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

    // 3. Save the files that `watch` and `cycle` need. Code that cannot be judged again must never be rolled out.
    host::make_state_dir()?;
    let dir = improvement_dir(&id);
    fs::create_dir_all(&dir)?;
    fs::write(dir.join("new.bin"), &new_code)?;
    fs::copy(code_bin.with_file_name("gate.json"), dir.join("gate.json"))?;
    fs::write(dir.join("card.json"), serde_json::to_vec_pretty(card)?)?;
    fs::write(dir.join("author.txt"), format!("{author}\n"))?;
    if let Some(raw) = verdict_raw {
        fs::write(dir.join("verdict.json"), raw)?;
    }

    // 4. Set the requested share.
    rec.share = share.min(100);
    record::keep(records_dir, &rec)?;

    let (found, seconds) = deliver(control, &id).await?;

    Ok(ApplyResult {
        id,
        share: rec.share,
        parent: rec.parent,
        order: rec.order,
        rests_on,
        has_it: found.counts.has_it,
        running: found.running,
        seconds,
    })
}

/// Finds an improvement of a different function that sits above `record` in the same page and was built without its
/// door. Opening the door again would then have no effect, because the higher layer hides it.
fn hides<'a>(records: &'a [Record], record: &Record) -> Option<&'a Record> {
    let doors: Vec<u64> = record.edits.iter().filter(|edit| is_door(edit)).map(|edit| edit.page).collect();
    records.iter().find(|one| {
        one.parent == record.parent
            && one.order > record.order
            && one.share > 0
            && one.function != record.function
            && !one.rests_on.contains(&record.id)
            && one.edits.iter().any(|edit| doors.contains(&edit.page))
    })
}

/// Rebuilds layers of `id` that this server's module no longer has. The record contains every byte that is needed. The
/// pool drops a layer that no machine has, and a restart clears the module, so the record can be the only copy left. A
/// rebuilt door gets a new name, and so does the door of `id` when it `opens`. Returns the records that changed, which
/// the caller must save.
fn restore(control: &Control, records: &mut [Record], id: &str, opens: bool) -> anyhow::Result<Vec<usize>> {
    let record = records.iter().find(|one| one.id == id).with_context(|| format!("unknown improvement id: {id}"))?.clone();
    let machines = host::machines()?;
    let Some(relative) = machines.values().find(|region| region.under.contains(&record.parent)) else {
        // No machine here needs these layers now, and the layers to build them on are missing too.
        return Ok(Vec::new());
    };
    let mut below: Vec<String> = relative.under.iter().filter(|layer| !layer.starts_with("kin-")).cloned().collect();
    below.truncate(below.iter().position(|layer| *layer == record.parent).map_or(0, |at| at + 1));
    let mut lower: Vec<usize> =
        (0..records.len()).filter(|at| records[*at].parent == record.parent && records[*at].order <= record.order).collect();
    lower.sort_by_key(|at| records[*at].order);
    let mut changed = Vec::new();
    for at in lower {
        // A lower improvement always contributes its code. Its door is included only if this improvement was built on
        // it.
        let one = &mut records[at];
        let has_door = one.id == record.id || record.rests_on.contains(&one.id);
        for number in 0..if has_door { 2 } else { 1 } {
            let old = one.layers[number].clone();
            let is_gone = control.holds(&layers::layer_name(&old)?)?.is_err();
            let is_door = number == 1;
            if is_gone || (is_door && opens && one.id == record.id) {
                let new = if is_door { plan::next_door(&old) } else { old.clone() };
                for edit in one.edits.iter_mut().filter(|edit| edit.layer == old) {
                    edit.layer.clone_from(&new);
                }
                one.layers[number].clone_from(&new);
                let edits: Vec<_> = one.stones.iter().chain(&one.edits).filter(|edit| edit.layer == new).collect();
                layers::build(control, record.size, &below, &new, &edits).with_context(|| format!("rebuilding the layer {new}"))?;
                if is_gone {
                    eprintln!("{old} was missing on this server and was rebuilt from its record");
                }
                if is_door {
                    changed.push(at);
                }
            }
            below.push(one.layers[number].clone());
        }
    }
    Ok(changed)
}

/// Rebuilds the code layers in `chain` that this server's module no longer has. The code layer of a withdrawn
/// improvement stays part of every later chain, but after a restart there may be no running machine that has it.
pub fn make_lost_code(control: &Control, of_parent: &[&Record], chain: &[String]) -> anyhow::Result<()> {
    for (at, layer) in chain.iter().enumerate() {
        let Some(record) = of_parent.iter().find(|one| one.layers[0] == *layer) else { continue };
        if control.holds(&layers::layer_name(layer)?)?.is_ok() {
            continue;
        }
        let edits: Vec<_> = record.stones.iter().chain(&record.edits).filter(|edit| edit.layer == *layer).collect();
        layers::build(control, record.size, &chain[..at], layer, &edits).with_context(|| format!("rebuilding the layer {layer}"))?;
        eprintln!("{layer} was missing on this server and was rebuilt from its record");
    }
    Ok(())
}

/// Rebuilds the missing layers of the active improvement `id`. Without them, machines run without the improvement.
pub fn mend_layers(control: &Control, id: &str) -> anyhow::Result<()> {
    let _lock = Lock::acquire(Duration::from_secs(60))?;
    let mut records = load_all_records()?;
    for at in restore(control, &mut records, id, false)? {
        record::keep(Path::new(RECORDS), &records[at])?;
    }
    Ok(())
}

/// Changes the share (0 to 100) of an existing record and waits until the running machines match it. It is an error if
/// one of them does not. Returns their state and the seconds it took.
pub async fn set_share(control: &Control, id: &str, share: u8) -> anyhow::Result<(RecordStatus, f64)> {
    if share == 0 {
        let start = Instant::now();
        withdraw(control, id).await?;
        return Ok((wait_until(control, id, Duration::ZERO, |_| true)?, start.elapsed().as_secs_f64()));
    }
    let _lock = Lock::acquire(Duration::from_secs(60))?;
    let mut records = load_all_records()?;
    let at = records.iter().position(|r| r.id == id).with_context(|| format!("unknown improvement id: {id}"))?;
    if let Some(higher) = hides(&records, &records[at]) {
        bail!("{} was created while {id} was withdrawn, and now hides it. Apply the code of {id} again", higher.id);
    }
    let opens = records[at].share == 0;
    let changed = restore(control, &mut records, id, opens)?;
    records[at].share = share.min(100);
    for other in changed.into_iter().filter(|other| *other != at) {
        record::keep(Path::new(RECORDS), &records[other])?;
    }
    record::keep(Path::new(RECORDS), &records[at])?;
    let delivered = deliver(control, id).await?;
    // Improvements that rest on this one and are still active come back with it.
    for higher in resting_on(&records, id).iter().skip(1) {
        deliver(control, higher).await?;
    }
    Ok(delivered)
}

/// `id` and every improvement that rests on it, highest last.
pub fn resting_on(records: &[Record], id: &str) -> Vec<String> {
    let mut found = vec![id.to_string()];
    let mut next = 0;
    while let Some(lower) = found.get(next).cloned() {
        next += 1;
        for one in records {
            if one.rests_on.contains(&lower) && !found.contains(&one.id) {
                found.push(one.id.clone());
            }
        }
    }
    found
}

/// Waits until no running machine has a door of `ids`, and repairs machines that have their own copy of the page.
/// Returns the doors that are still open.
async fn close(control: &Control, records: &[Record], ids: &[String]) -> anyhow::Result<Vec<String>> {
    // These waits may time out, because the doors that are still open are counted at the end.
    let closed = |found: &RecordStatus| found.counts.going_out == 0;
    // The worker removes a door within moments. If a machine has its own copy of the page, only `fix` can remove it.
    for id in ids {
        wait_until(control, id, Duration::from_secs(1), closed)?;
        status::fix(control, records, id).await?;
    }
    for id in ids {
        wait_until(control, id, Duration::from_secs(30), closed)?;
    }
    let mut left = Vec::new();
    for id in ids {
        status::fix(control, records, id).await?;
        let found = status::inspect(control, records, Some(id))?;
        let open = found.iter().flat_map(|one| &one.machines).filter(|one| one.state == "going_out");
        left.extend(open.map(|machine| format!("{} on {}", id, machine.id)));
    }
    Ok(left)
}

/// Withdraws an improvement and everything that rests on it, and waits until no running machine has any of their doors.
/// Returns the improvements that were active. An error means that a machine still has a door.
pub async fn withdraw(control: &Control, id: &str) -> anyhow::Result<Vec<String>> {
    let _lock = Lock::acquire(Duration::from_secs(60))?;
    let mut records = load_all_records()?;
    if !records.iter().any(|r| r.id == id) {
        bail!("unknown improvement id: {id}");
    }
    let all = resting_on(&records, id);
    let withdrawn = records.iter().filter(|one| all.contains(&one.id) && one.share > 0).map(|one| one.id.clone()).collect();
    // From here on the worker removes the doors, even if this command is interrupted.
    record::withdraw_now(Path::new(RECORDS), &all)?;
    for record in records.iter_mut().filter(|one| all.contains(&one.id)) {
        record.share = 0;
    }
    let kept: Vec<Record> = records.iter().filter(|one| all.contains(&one.id)).cloned().collect();
    // The disk write may take longer than closing the doors.
    let keeping = std::thread::spawn(move || kept.iter().try_for_each(|one| record::keep(Path::new(RECORDS), one)));
    let start = Instant::now();
    let closed = close(control, &records, &all).await;
    let took = start.elapsed();
    keeping.join().map_err(|_| anyhow!("writing the records panicked"))?.context("the doors are closing, but the records are not updated yet")?;
    if start.elapsed() > Duration::from_secs(1) {
        eprintln!("{id}: the doors were closed after {:.1} s, and the records were on disk after {:.1} s", took.as_secs_f64(), start.elapsed().as_secs_f64());
    }
    let left = closed?;
    ensure!(left.is_empty(), "the share is 0, but these doors are still open: {}. Is virtax-worker running?", left.join(", "));
    Ok(withdrawn)
}
