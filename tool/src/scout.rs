//! Scouts: temporary forks without network access, used to build the atlas, capture calls, and judge code.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, bail};
use serde::Serialize;
use serde_json::Value;

use crate::{host, vx};

pub const SCOUT_PREFIX: &str = "kinship-scout-";
pub const NOW_POINT_PREFIX: &str = "kinship-now-";

/// A fork that can be stopped and inspected. When dropped, it is removed together with the point made for it, unless it
/// existed before.
#[derive(Debug)]
pub struct Scout {
    pub machine: String,
    pub region: host::Region,
    pub socket: PathBuf,
    pub point: String,
    made_point: bool,
    keep: bool,
}

impl Scout {
    pub fn orders(&self) -> host::Orders {
        host::orders(&self.socket)
    }

    /// Where its calls come from, as written in a verdict.
    pub fn described(&self) -> String {
        format!("{} ({})", self.machine, self.point)
    }
}

impl Drop for Scout {
    fn drop(&mut self) {
        if self.keep {
            return;
        }
        remove(&self.machine);
        if self.made_point {
            remove_point(&self.point);
        }
    }
}

/// Which machine to inspect.
#[derive(Debug, Clone, Copy)]
pub enum Origin<'a> {
    /// A fork of this point.
    Point(&'a str),
    /// A fork of this running family machine in its current state.
    Relative(&'a str),
    /// An existing scout, which is not removed afterwards.
    Existing(&'a str),
    /// A fork of the point that this family machine was created from.
    FamilyOf(&'a str),
}

pub async fn get(origin: Origin<'_>) -> anyhow::Result<Scout> {
    match origin {
        Origin::Point(point) => make(point).await,
        Origin::Relative(machine) => make_from(machine).await,
        Origin::Existing(machine) => existing(machine).await,
        Origin::FamilyOf(machine) => make(&point_of(machine)?).await,
    }
}

/// A name that no other scout or point has, including those of this process.
fn fresh_name(prefix: &str) -> String {
    static MADE: AtomicU32 = AtomicU32::new(0);
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
    let number = MADE.fetch_add(1, Ordering::Relaxed);
    format!("{prefix}{now}-{}-{number}", std::process::id())
}

fn id_of(made: &Value, what: &str) -> anyhow::Result<String> {
    let id = made.get("id").and_then(Value::as_str);
    id.map(String::from).with_context(|| format!("vx returned no ID for the {what}"))
}

fn boot_disk(point: &Value) -> anyhow::Result<&str> {
    let disks = point.get("disks").and_then(Value::as_array).context("the point has no list of disks")?;
    disks
        .iter()
        .find(|disk| disk.get("name").and_then(Value::as_str) == Some("boot"))
        .or_else(|| disks.first())
        .and_then(|disk| disk.get("disk")?.as_str())
        .context("the point has no disk")
}

/// The network of the first network device in the `shape` of a machine or a point.
fn network(described: &Value) -> Option<&str> {
    let devices = described.pointer("/shape/devices")?.as_array()?;
    devices
        .iter()
        .find(|device| device.get("kind").and_then(Value::as_str) == Some("net"))
        .and_then(|net| net.get("network")?.as_str())
}

/// Create a new egress-blocked scout fork from `point` and wait for its VMM socket.
pub async fn make(point: &str) -> anyhow::Result<Scout> {
    let info = vx::json(&["point", "get", point])?;
    let net = format!("eth0={}", network(&info).context("the point has no network")?);
    let name = fresh_name(SCOUT_PREFIX);

    let copy = id_of(&vx::json(&["disk", "copy", boot_disk(&info)?, "--name", &name])?, "copied disk")?;
    let created = vx::bytes(&["disk", "wait", &copy]).and_then(|_| {
        // Only memory on this server can be inspected.
        let here = host::node()?;
        vx::json(&[
            "machine", "create", &copy, "--point", point, "--name", &name, "--net", &net, "--egress", "eth0=none",
            "--on", &here, "--wait",
        ])
    });
    let machine = match created.and_then(|made| id_of(&made, "scout")) {
        Ok(machine) => machine,
        Err(why) => {
            // The machine may exist even though it did not start.
            for left in list()?.iter().filter(|left| left.name == name) {
                remove(&left.id);
            }
            let _ = vx::bytes(&["disk", "remove", &copy]);
            return Err(why.context("no scout could be created"));
        }
    };
    match held(&machine).await {
        Ok((region, socket)) => {
            let scout = Scout { machine, region, socket, point: point.to_string(), made_point: false, keep: false };
            begin(&scout)?;
            Ok(scout)
        }
        Err(why) => {
            remove(&machine);
            Err(why)
        }
    }
}

/// Makes the scout do the work that the family's file describes in `begin`. A counter is available in `$n`. This is for
/// a family whose point only waits for work, such as the image of a training task.
fn begin(scout: &Scout) -> anyhow::Result<()> {
    let machines = host::machines()?;
    let base = host::base_layer(&scout.region);
    let of_it = |family: &Value| {
        family.get("point").and_then(Value::as_str) == Some(&scout.point)
            || forks(family).iter().any(|fork| machines.get(*fork).and_then(host::base_layer) == base)
    };
    let Some(family) = family_files().into_iter().find(of_it) else { return Ok(()) };
    if let Some(command) = family.get("begin").and_then(Value::as_str) {
        let for_ever = format!("(n=0; while :; do {command}; n=$((n + 1)); done) > /dev/null 2>&1 < /dev/null &");
        vx::inside(&scout.machine, &["sh", "-c", &for_ever]).context("the scout did not start its work")?;
    }
    Ok(())
}

/// Takes a new point of a running family machine and starts a scout from it.
pub async fn make_from(machine: &str) -> anyhow::Result<Scout> {
    let start = Instant::now();
    let name = fresh_name(NOW_POINT_PREFIX);
    let point = id_of(&vx::json(&["machine", "capture", machine, "--name", &name])?, "point")?;
    let taken = start.elapsed().as_millis();
    let made = match vx::bytes(&["point", "wait", &point]) {
        Ok(_) => make(&point).await,
        Err(why) => Err(why),
    };
    match made {
        Ok(mut scout) => {
            eprintln!("took a point of {machine} in {taken} ms");
            scout.made_point = true;
            Ok(scout)
        }
        Err(why) => {
            remove_point(&point);
            Err(why)
        }
    }
}

async fn existing(machine: &str) -> anyhow::Result<Scout> {
    if !list()?.iter().any(|scout| scout.id == machine) {
        bail!("{machine} is not a scout, and kinship only stops scouts. To list them, run: kinship scouts");
    }
    let (region, socket) = held(machine).await?;
    Ok(Scout {
        machine: machine.to_string(),
        region,
        socket,
        point: "an existing scout".into(),
        made_point: false,
        keep: true,
    })
}

/// Waits until this server has the machine's memory and its vmm's socket.
async fn held(machine: &str) -> anyhow::Result<(host::Region, PathBuf)> {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if let Some(region) = host::machines()?.remove(machine)
            && let Some(socket) = host::sockets().await?.remove(machine)
        {
            return Ok((region, socket));
        }
        if Instant::now() >= deadline {
            bail!("machine {machine} did not start on this server within 30 s");
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

/// Reads the files that `family.sh` wrote for the user who called sudo: `family.json` first, then each
/// `family-<name>.json`.
fn family_files() -> Vec<Value> {
    let homes = [
        std::env::var("SUDO_USER").ok().map(|user| format!("/home/{user}")),
        std::env::var("HOME").ok(),
    ];
    let named = std::env::var("KINSHIP_FAMILY").ok().filter(|name| !name.is_empty()).map(|name| format!("family-{name}.json"));
    let mut found: Vec<(bool, String, Value)> = Vec::new();
    for home in homes.into_iter().flatten() {
        for file in std::fs::read_dir(home).into_iter().flatten().flatten() {
            let name = file.file_name().to_string_lossy().into_owned();
            if name.starts_with("family")
                && name.ends_with(".json")
                && !found.iter().any(|(_, known, _)| *known == name)
                && let Some(family) = std::fs::read(file.path()).ok().and_then(|raw| serde_json::from_slice(&raw).ok())
            {
                found.push((named.as_ref() != Some(&name), name, family));
            }
        }
    }
    // The family named by KINSHIP_FAMILY comes first, and `family.json` comes before `family-...`.
    found.sort_by(|a, b| (a.0, a.1.replace(".json", "")).cmp(&(b.0, b.1.replace(".json", ""))));
    found.into_iter().map(|(_, _, family)| family).collect()
}

/// Whether `layer` belongs to a machine of the family named by `KINSHIP_FAMILY`. Without that variable, every layer
/// matches.
pub fn is_in_the_named_family(layer: &str) -> bool {
    if std::env::var("KINSHIP_FAMILY").unwrap_or_default().is_empty() {
        return true;
    }
    let machine = layer.split('.').next().unwrap_or_default();
    let files = family_files();
    let Some(family) = files.first() else { return true };
    family.get("parent").and_then(Value::as_str) == Some(machine) || forks(family).contains(&machine)
}

fn forks(family: &Value) -> Vec<&str> {
    let forks = family.get("forks").and_then(Value::as_array);
    forks.into_iter().flatten().filter_map(Value::as_str).collect()
}

/// The point that a family machine was created from. Virtax does not report it, so it comes from the files of
/// `family.sh`, for a machine with the same lowest layer as one listed there, or from `KINSHIP_POINT`.
pub fn point_of(machine: &str) -> anyhow::Result<String> {
    let machines = host::machines()?;
    let base = |id: &str| machines.get(id).and_then(host::base_layer);
    family_files()
        .into_iter()
        .find(|family| {
            let forks = forks(family);
            forks.contains(&machine) || forks.iter().any(|fork| base(fork).is_some() && base(fork) == base(machine))
        })
        .and_then(|family| Some(family.get("point")?.as_str()?.to_string()))
        .or_else(|| std::env::var("KINSHIP_POINT").ok().filter(|point| !point.is_empty()))
        .with_context(|| format!("cannot find the point that {machine} was created from. Set KINSHIP_POINT to its ID"))
}

/// The running machines on this server except scouts, grouped by the lowest layer they share.
pub fn families() -> anyhow::Result<BTreeMap<String, Vec<String>>> {
    let scouts = list()?;
    let mut families: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (id, region) in host::machines()? {
        if let Some(base) = host::base_layer(&region)
            && !scouts.iter().any(|scout| scout.id == id)
        {
            families.entry(base.to_string()).or_default().push(id);
        }
    }
    Ok(families)
}

/// The machines of the current family. That is the one named by `KINSHIP_FAMILY`, otherwise the one in `family.json`,
/// otherwise the largest on this server.
pub fn family() -> anyhow::Result<Vec<String>> {
    let families = families()?;
    let named = family_files().first().and_then(|file| {
        let forks = forks(file);
        families.values().find(|ids| ids.iter().any(|id| forks.contains(&id.as_str()))).cloned()
    });
    named
        .or_else(|| families.into_values().max_by_key(Vec::len))
        .context("no machine is running on this server. Wake a machine of the family first")
}

/// The running machines that have the layer `parent`, except scouts.
pub fn relatives(parent: &str) -> anyhow::Result<Vec<String>> {
    let machines = host::machines()?;
    let has = |id: &String| machines.get(id).is_some_and(|region| region.under.iter().any(|layer| layer == parent));
    Ok(families()?.into_values().flatten().filter(has).collect())
}

/// Creates a scout at a different point of the work: from a random family machine other than `not`, or else from the
/// family's point. Returns that machine, and how many calls to skip. Calls are skipped only for the family's point,
/// because all its forks start with the same calls.
pub async fn fresh(parent: &str, not: Option<&str>) -> anyhow::Result<(Scout, Option<String>, usize)> {
    let mut all = relatives(parent)?;
    if all.len() > 1 {
        all.retain(|id| Some(id.as_str()) != not);
    }
    let Some(machine) = all.get(host::random(all.len())).cloned() else {
        bail!("no running machine has the layer {parent}. Wake a machine of the family first");
    };
    match make_from(&machine).await {
        Ok(scout) => Ok((scout, Some(machine), 0)),
        Err(why) => {
            eprintln!("cannot create a scout from the current state of {machine} ({why:#}). Using the family's point instead");
            Ok((get(Origin::FamilyOf(&machine)).await?, None, host::random(2000)))
        }
    }
}

/// Stops and removes a scout and its disk. It never returns an error, because it runs on every exit path.
pub fn remove(machine: &str) {
    let _ = vx::bytes(&["machine", "stop", machine, "--force", "--wait"]);
    if let Err(why) = vx::bytes(&["machine", "remove", machine, "--disks", "all"]) {
        eprintln!("could not remove the scout {machine}: {why:#}. To remove it later, run: kinship scouts --remove");
    }
}

fn remove_point(point: &str) {
    if let Err(why) = vx::bytes(&["point", "remove", point]) {
        eprintln!("could not remove the point {point}: {why:#}. To remove it later, run: kinship scouts --remove");
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ScoutInfo {
    pub id: String,
    pub name: String,
    pub phase: String,
}

fn text(of: &Value, key: &str) -> String {
    of.get(key).and_then(Value::as_str).unwrap_or_default().to_string()
}

/// List all machines whose name begins with `kinship-scout-`.
pub fn list() -> anyhow::Result<Vec<ScoutInfo>> {
    Ok(vx::list(&["machine", "list"], "machines")?
        .iter()
        .map(|one| ScoutInfo { id: text(one, "id"), name: text(one, "name"), phase: text(one, "phase") })
        .filter(|one| one.name.starts_with(SCOUT_PREFIX))
        .collect())
}

/// Remove all leftover scouts and temporary `kinship-now-*` points.
pub fn remove_all() -> anyhow::Result<usize> {
    let scouts = list()?;
    for scout in &scouts {
        remove(&scout.id);
    }
    for point in vx::list(&["point", "list"], "points")? {
        if text(&point, "name").starts_with(NOW_POINT_PREFIX) {
            remove_point(&text(&point, "id"));
        }
    }
    Ok(scouts.len())
}

/// The CPU features of the family's machines, as reported by their Linux.
pub fn cpu_flags(scout: &Scout) -> anyhow::Result<BTreeSet<String>> {
    let answer = vx::inside(&scout.machine, &["grep", "-m1", "^flags", "/proc/cpuinfo"])?;
    let answer = String::from_utf8_lossy(&answer);
    let (_, flags) = answer.split_once(':').context("the scout's /proc/cpuinfo has no flags")?;
    Ok(flags.split_whitespace().map(String::from).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_net_and_a_boot_disk_are_found_as_vx_writes_them() {
        let point = serde_json::json!({
            "id": "pnt-1",
            "shape": { "devices": [
                { "kind": "block", "name": "boot", "disk": "dsk-0" },
                { "kind": "net", "name": "eth0", "network": "net-1", "egress": true },
            ] },
            "disks": [{ "name": "data", "disk": "dsk-1" }, { "name": "boot", "disk": "dsk-2" }],
        });
        assert_eq!(network(&point), Some("net-1"));
        assert_eq!(boot_disk(&point).unwrap(), "dsk-2");
    }
}
