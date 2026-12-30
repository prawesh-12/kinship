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
use crate::status;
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

/// Appends one JSON line to `/var/lib/kinship/improvements/<id>/log.txt`: when, who, which, `what`, and `more`.
/// Gives the line back.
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
        bail!("broken record file(s): {}", broken.join(", "));
    }
    Ok(records)
}

/// Waits up to `timeout` until every running relative is as the records want it. How many have `id`, of how many
/// that run, and the seconds it took.
pub fn wait_settled(control: &Control, id: &str, timeout: Duration) -> anyhow::Result<(usize, usize, f64)> {
    let start = Instant::now();
    loop {
        let records = load_all_records()?;
        let found = status::inspect(control, &records, Some(id))?;
        let found = found.first().with_context(|| format!("unknown improvement id: {id}"))?;
        let settled = found.counts.waiting + found.counts.going_out == 0;
        if settled || start.elapsed() >= timeout {
            return Ok((found.counts.has_it, found.running, start.elapsed().as_secs_f64()));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Reads a verdict that is to vouch for the code with this SHA-256, and refuses one that does not.
fn vouched(verdict: &Path, sha256: &str) -> anyhow::Result<String> {
    let raw = fs::read_to_string(verdict).with_context(|| format!("reading verdict {}", verdict.display()))?;
    let found: serde_json::Value =
        serde_json::from_str(&raw).with_context(|| format!("parsing {}", verdict.display()))?;
    ensure!(found["accepted"] == true, "the verdict {} did not accept the code", verdict.display());
    ensure!(found["sha256"] == sha256, "the verdict {} is about other code", verdict.display());
    ensure!(found["scout"] != SAVED, "the verdict {} is about saved calls: judge live ones", verdict.display());
    Ok(raw)
}

/// Apply a compiled `new.bin` for `card` to the family of `machine`, or to the one that is worked on:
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
        bail!("refusing to apply without --verdict FILE (or explicit --unjudged)");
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
        bail!("{} has this very code already, and is at share {}", live.id, live.share);
    }
    // It was given before, and withdrawn: its layers are here still.
    if let Some(before) = same.first().copied().filter(|one| hides(&records, one).is_none()) {
        if let Some(raw) = verdict_raw {
            fs::write(improvement_dir(&before.id).join("verdict.json"), raw)?;
        }
        let mut now = records.clone();
        let at = now.iter().position(|one| one.id == before.id).context("its record is gone")?;
        if share > 0 {
            for other in restore(control, &mut now, &before.id, true)?.into_iter().filter(|other| *other != at) {
                record::keep(Path::new(RECORDS), &now[other])?;
            }
        }
        let again = Record { share: share.min(100), author: author.to_string(), ..now[at].clone() };
        record::keep(Path::new(RECORDS), &again)?;
        let (has_it, running, seconds) = wait_settled(control, &again.id, Duration::from_secs(60))?;
        let Record { id, share, parent, order, rests_on, .. } = again;
        return Ok(ApplyResult { id, share, parent, order, rests_on, has_it, running, seconds });
    }
    ensure!(
        parent_records.len() < 6,
        "parent {} already has 6 improvements (limit reached)",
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
    ensure!(lacks.is_empty(), "this server's processor has no {}, which the code needs", lacks.join(", "));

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

    // 3. Archive artifacts for `watch` and `cycle`: nothing is given out that cannot be judged again.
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

    // 4. Publish requested share.
    rec.share = share.min(100);
    record::keep(records_dir, &rec)?;

    let (has_it, running, seconds) = wait_settled(control, &id, Duration::from_secs(60))?;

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

/// The improvement of another function that is over `record` in the same page and was made without its door: opening
/// the door again would change nothing, since the higher layer hides it.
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

/// Makes the layers of `id` again that this server's module does not have, from what the record says of every byte. The
/// pool drops a layer that no machine has, and a restart empties the module: then only the record is left. A door that is
/// made again gets a new name, and so does the one of `id` when it `opens`. Gives the records that changed, to be kept.
fn restore(control: &Control, records: &mut [Record], id: &str, opens: bool) -> anyhow::Result<Vec<usize>> {
    let record = records.iter().find(|one| one.id == id).with_context(|| format!("unknown improvement id: {id}"))?.clone();
    let machines = host::machines()?;
    let Some(relative) = machines.values().find(|region| region.under.contains(&record.parent)) else {
        // Nobody here needs them now, and there is nothing to make them over.
        return Ok(Vec::new());
    };
    let mut below: Vec<String> = relative.under.iter().filter(|layer| !layer.starts_with("kin-")).cloned().collect();
    below.truncate(below.iter().position(|layer| *layer == record.parent).map_or(0, |at| at + 1));
    let mut lower: Vec<usize> =
        (0..records.len()).filter(|at| records[*at].parent == record.parent && records[*at].order <= record.order).collect();
    lower.sort_by_key(|at| records[*at].order);
    let mut changed = Vec::new();
    for at in lower {
        // Of a lower one, the code always, and the door where this one was made over it.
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
                layers::build(control, record.size, &below, &new, &edits).with_context(|| format!("making {new}"))?;
                if is_gone {
                    eprintln!("{old} was nowhere on this server, and is made again from its record");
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

/// Makes the code layers in `chain` again that this server's module does not have. A withdrawn one stays in every chain
/// that is made later, but after a restart no machine that is awake may have it.
pub fn make_lost_code(control: &Control, of_parent: &[&Record], chain: &[String]) -> anyhow::Result<()> {
    for (at, layer) in chain.iter().enumerate() {
        let Some(record) = of_parent.iter().find(|one| one.layers[0] == *layer) else { continue };
        if control.holds(&layers::layer_name(layer)?)?.is_ok() {
            continue;
        }
        let edits: Vec<_> = record.stones.iter().chain(&record.edits).filter(|edit| edit.layer == *layer).collect();
        layers::build(control, record.size, &chain[..at], layer, &edits).with_context(|| format!("making {layer}"))?;
        eprintln!("{layer} was nowhere on this server, and is made again from its record");
    }
    Ok(())
}

/// Makes what is lost of `id`, which is given out, again. Without it the machines go on without the improvement.
pub fn mend_layers(control: &Control, id: &str) -> anyhow::Result<()> {
    let _lock = Lock::acquire(Duration::from_secs(60))?;
    let mut records = load_all_records()?;
    for at in restore(control, &mut records, id, false)? {
        record::keep(Path::new(RECORDS), &records[at])?;
    }
    Ok(())
}

/// Update an existing record's share (0–100) and wait for relatives to converge.
pub async fn set_share(control: &Control, id: &str, share: u8) -> anyhow::Result<(usize, usize, f64)> {
    if share == 0 {
        let start = Instant::now();
        withdraw(control, id).await?;
        return Ok((0, wait_settled(control, id, Duration::ZERO)?.1, start.elapsed().as_secs_f64()));
    }
    let _lock = Lock::acquire(Duration::from_secs(60))?;
    let mut records = load_all_records()?;
    let at = records.iter().position(|r| r.id == id).with_context(|| format!("unknown improvement id: {id}"))?;
    if let Some(higher) = hides(&records, &records[at]) {
        bail!("{} was made while {id} was withdrawn, and hides it: apply the code of {id} again", higher.id);
    }
    let opens = records[at].share == 0;
    let changed = restore(control, &mut records, id, opens)?;
    records[at].share = share.min(100);
    for other in changed.into_iter().filter(|other| *other != at) {
        record::keep(Path::new(RECORDS), &records[other])?;
    }
    record::keep(Path::new(RECORDS), &records[at])?;
    let mut settled = wait_settled(control, id, Duration::from_secs(60))?;
    // A machine that wrote to such a page itself sees no layer there.
    if !status::fix(control, &records, id).await?.is_empty() {
        settled = wait_settled(control, id, Duration::from_secs(5))?;
    }
    // What rests on it and is given out comes back with it.
    for higher in resting_on(&records, id).iter().skip(1) {
        wait_settled(control, higher, Duration::from_secs(60))?;
    }
    Ok(settled)
}

/// `id` and every improvement that rests on it, the highest last.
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

/// Waits until no running machine has a door of `ids`, and mends those that have a copy of their own. Gives what is open
/// still.
async fn close(control: &Control, records: &[Record], ids: &[String]) -> anyhow::Result<Vec<String>> {
    // The worker takes a door out in a moment. Where a machine has its own copy of the page only `fix` can.
    for id in ids {
        wait_settled(control, id, Duration::from_secs(1))?;
        status::fix(control, records, id).await?;
    }
    for id in ids {
        wait_settled(control, id, Duration::from_secs(30))?;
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

/// Withdraws an improvement and every one that rests on it, and waits until no running machine has a door of them.
/// Gives those that were open. An error means that a machine still has a door.
pub async fn withdraw(control: &Control, id: &str) -> anyhow::Result<Vec<String>> {
    let _lock = Lock::acquire(Duration::from_secs(60))?;
    let mut records = load_all_records()?;
    if !records.iter().any(|r| r.id == id) {
        bail!("unknown improvement id: {id}");
    }
    let all = resting_on(&records, id);
    let withdrawn = records.iter().filter(|one| all.contains(&one.id) && one.share > 0).map(|one| one.id.clone()).collect();
    // From here on the worker takes the doors out, whatever happens to this command.
    record::withdraw_now(Path::new(RECORDS), &all)?;
    for record in records.iter_mut().filter(|one| all.contains(&one.id)) {
        record.share = 0;
    }
    let kept: Vec<Record> = records.iter().filter(|one| all.contains(&one.id)).cloned().collect();
    // The disk may take its time meanwhile.
    let keeping = std::thread::spawn(move || kept.iter().try_for_each(|one| record::keep(Path::new(RECORDS), one)));
    let start = Instant::now();
    let closed = close(control, &records, &all).await;
    let took = start.elapsed();
    keeping.join().map_err(|_| anyhow!("writing the records panicked"))?.context("the doors close, but the records do not say so yet")?;
    if start.elapsed() > Duration::from_secs(1) {
        eprintln!("{id}: the doors were closed after {:.1} s, and the disk had it after {:.1} s", took.as_secs_f64(), start.elapsed().as_secs_f64());
    }
    let left = closed?;
    ensure!(left.is_empty(), "the share is 0, but a door is still open: {}. Does virtax-worker run?", left.join(", "));
    Ok(withdrawn)
}
