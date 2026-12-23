//! Throwaway egress-blocked scout forks used for `atlas`, capture, and judging.

use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, bail};
use serde::Serialize;

use crate::{host, vx};

pub const SCOUT_PREFIX: &str = "kinship-scout-";
pub const NOW_POINT_PREFIX: &str = "kinship-now-";

#[derive(Debug, Clone)]
pub struct Scout {
    pub machine: String,
    pub region: host::Region,
    pub socket: PathBuf,
    pub point: String,
    pub made_point: bool,
}

impl Scout {
    pub fn orders(&self) -> host::Orders {
        host::orders(&self.socket)
    }
}

/// Removes the scout (and its temporary point if created by `make_from`) on drop.
pub struct Guard(pub Option<Scout>);

impl Drop for Guard {
    fn drop(&mut self) {
        if let Some(scout) = self.0.take() {
            remove(&scout.machine);
            if scout.made_point {
                let _ = vx::bytes(&["point", "remove", &scout.point]);
            }
        }
    }
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn pick_boot_disk(point_json: &serde_json::Value) -> anyhow::Result<String> {
    let disks = point_json
        .get("disks")
        .and_then(|d| d.as_array())
        .context("point JSON missing disks array")?;
    let boot = disks
        .iter()
        .find(|d| d.get("name").and_then(|n| n.as_str()) == Some("boot"))
        .or_else(|| disks.first())
        .context("point has no disks")?;
    boot.get("disk")
        .and_then(|d| d.as_str())
        .map(String::from)
        .context("point disk missing id")
}

fn pick_network(point_json: &serde_json::Value) -> anyhow::Result<String> {
    if let Some(of) = point_json.get("of").and_then(|v| v.as_str())
        && let Ok(m) = vx::json(&["machine", "get", of])
        && let Some(net) = m
            .pointer("/networks/0/network")
            .or_else(|| m.pointer("/net/0/network"))
            .and_then(|v| v.as_str())
    {
        return Ok(net.to_string());
    }
    let nets = vx::json(&["network", "list"])?;
    nets.as_array()
        .and_then(|arr| arr.first())
        .and_then(|n| n.get("id"))
        .and_then(|v| v.as_str())
        .map(String::from)
        .context("could not determine network for scout fork")
}

/// Create a new egress-blocked scout fork from `point` and wait for its VMM socket.
pub async fn make(point: &str) -> anyhow::Result<Scout> {
    make_inner(point, false).await
}

async fn make_inner(point: &str, made_point: bool) -> anyhow::Result<Scout> {
    let pinfo = vx::json(&["point", "get", point])?;
    let frozen = pick_boot_disk(&pinfo)?;
    let net = pick_network(&pinfo)?;
    let name = format!("{SCOUT_PREFIX}{}-{}", unix_now(), std::process::id());

    let copy_json = vx::json(&["disk", "copy", &frozen, "--name", &name])?;
    let copy_id = copy_json
        .get("id")
        .and_then(|v| v.as_str())
        .context("disk copy returned no id")?
        .to_string();
    let _ = vx::bytes(&["disk", "wait", &copy_id])?;

    let net_arg = format!("eth0={net}");
    let created = vx::json(&[
        "machine",
        "create",
        &copy_id,
        "--point",
        point,
        "--name",
        &name,
        "--net",
        &net_arg,
        "--egress",
        "eth0=none",
        "--wait",
    ])?;
    let machine = created
        .get("id")
        .and_then(|v| v.as_str())
        .context("machine create returned no id")?
        .to_string();

    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if let Ok(machines) = host::machines()
            && let Some(region) = machines.get(&machine)
            && let Ok(sockets) = host::sockets().await
            && let Some(socket) = sockets.get(&machine)
        {
            return Ok(Scout {
                machine,
                region: region.clone(),
                socket: socket.clone(),
                point: point.to_string(),
                made_point,
            });
        }
        if Instant::now() >= deadline {
            remove(&machine);
            if made_point {
                let _ = vx::bytes(&["point", "remove", point]);
            }
            bail!("scout {machine} did not appear in held.json and VMM sockets within 30s");
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

/// Capture a fresh point of a running relative and launch a scout from it.
pub async fn make_from(machine: &str) -> anyhow::Result<Scout> {
    let point_name = format!("{NOW_POINT_PREFIX}{}-{}", unix_now(), std::process::id());
    let start = Instant::now();
    let captured = vx::json(&["machine", "capture", machine, "--name", &point_name])?;
    let point_id = captured
        .get("id")
        .and_then(|v| v.as_str())
        .context("machine capture returned no point id")?
        .to_string();
    let _ = vx::bytes(&["point", "wait", &point_id])?;
    let paused_ms = start.elapsed().as_millis();
    eprintln!("captured point {point_id} of {machine} in {paused_ms} ms");
    make_inner(&point_id, true).await
}

/// Determine the point ID a family machine was created from.
pub fn point_of(machine: &str) -> anyhow::Result<String> {
    if let Ok(info) = vx::json(&["machine", "get", machine])
        && let Some(point) = info
            .get("point")
            .or_else(|| info.get("from_point"))
            .and_then(|v| v.as_str())
        && !point.is_empty()
    {
        return Ok(point.to_string());
    }
    if let Some(sudo_user) = std::env::var("SUDO_USER").ok().filter(|s| !s.is_empty()) {
        let sudo_family = format!("/home/{sudo_user}/family.json");
        if let Ok(raw) = std::fs::read_to_string(&sudo_family)
            && let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw)
            && let Some(point) = val.get("point").and_then(|v| v.as_str())
        {
            return Ok(point.to_string());
        }
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| "/home/ubuntu".into());
    let family_path = format!("{home}/family.json");
    if let Ok(raw) = std::fs::read_to_string(&family_path)
        && let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw)
        && let Some(point) = val.get("point").and_then(|v| v.as_str())
    {
        return Ok(point.to_string());
    }
    let points = vx::json(&["point", "list"])?;
    points
        .as_array()
        .and_then(|arr| arr.last())
        .and_then(|p| p.get("id"))
        .and_then(|v| v.as_str())
        .map(String::from)
        .context("could not determine point for machine; pass --of POINT")
}

/// Stop and remove a scout machine and its disk. Never panics or errors loudly.
pub fn remove(machine: &str) {
    let _ = vx::bytes(&["machine", "stop", machine, "--wait"]);
    let _ = vx::bytes(&["machine", "remove", machine, "--disks", "all"]);
}

#[derive(Debug, Clone, Serialize)]
pub struct ScoutInfo {
    pub id: String,
    pub name: String,
    pub phase: String,
}

/// List all machines whose name begins with `kinship-scout-`.
pub fn list() -> anyhow::Result<Vec<ScoutInfo>> {
    let raw = vx::json(&["machine", "list"])?;
    let mut out = Vec::new();
    if let Some(arr) = raw.as_array() {
        for m in arr {
            let name = m.get("name").and_then(|v| v.as_str()).unwrap_or("");
            if name.starts_with(SCOUT_PREFIX) {
                out.push(ScoutInfo {
                    id: m.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                    name: name.to_string(),
                    phase: m.get("phase").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                });
            }
        }
    }
    Ok(out)
}

/// Remove all leftover scouts and temporary `kinship-now-*` points.
pub fn remove_all() -> anyhow::Result<usize> {
    let scouts = list()?;
    let count = scouts.len();
    for s in &scouts {
        remove(&s.id);
    }
    if let Ok(points) = vx::json(&["point", "list"])
        && let Some(arr) = points.as_array()
    {
        for p in arr {
            let name = p.get("name").and_then(|v| v.as_str()).unwrap_or("");
            if name.starts_with(NOW_POINT_PREFIX)
                && let Some(id) = p.get("id").and_then(|v| v.as_str())
            {
                let _ = vx::bytes(&["point", "remove", id]);
            }
        }
    }
    Ok(count)
}
