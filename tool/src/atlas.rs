//! File-offset to guest-physical-page mapping using the static `atlas` helper inside scouts.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use anyhow::Context;

use crate::host::ATLAS_CACHE;
use crate::scout::{self, Scout};
use crate::vx;

const ATLAS_BIN: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/atlas"));

#[derive(Debug, Clone)]
pub struct Line {
    pub page: u64,
    pub offset: u64,
    pub pid: Option<u32>,
    pub address: Option<u64>,
    pub pinned: bool,
    pub file: String,
}

pub fn parse(raw: &str) -> Vec<Line> {
    let mut lines = Vec::new();
    for line in raw.lines() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() < 6 {
            continue;
        }
        let Ok(page) = parts[0].parse::<u64>() else { continue };
        let Ok(offset) = parts[1].parse::<u64>() else { continue };
        let pid = if parts[2] == "-" {
            None
        } else {
            parts[2].parse::<u32>().ok()
        };
        let address = if parts[3] == "-" {
            None
        } else {
            parts[3].parse::<u64>().ok()
        };
        let pinned = parts[4] == "pinned";
        let file = parts[5..].join(" ");
        lines.push(Line {
            page,
            offset,
            pid,
            address,
            pinned,
            file,
        });
    }
    lines
}

fn cache_path(parent: &str) -> PathBuf {
    PathBuf::from(ATLAS_CACHE).join(format!("{parent}.txt"))
}

fn comm_cache_path(parent: &str) -> PathBuf {
    PathBuf::from(ATLAS_CACHE).join(format!("{parent}.comm"))
}

/// Run `atlas` with arguments inside an existing scout (no cache).
pub async fn in_scout(scout: &Scout, words: &[&str]) -> anyhow::Result<Vec<Line>> {
    vx::put(&scout.machine, ATLAS_BIN, "/tmp/kinship-atlas")?;
    let _ = vx::inside(&scout.machine, &["chmod", "+x", "/tmp/kinship-atlas"])?;
    let mut cmd = vec!["/tmp/kinship-atlas"];
    cmd.extend_from_slice(words);
    let out = vx::inside(&scout.machine, &cmd)?;
    Ok(parse(&String::from_utf8_lossy(&out)))
}

/// Fetch process comm names from a scout (`pid comm`).
pub fn read_comms(scout: &Scout) -> BTreeMap<u32, String> {
    let mut map = BTreeMap::new();
    let Ok(out) = vx::inside(
        &scout.machine,
        &["sh", "-c", "for p in /proc/[0-9]*; do echo \"${p#/proc/} $(cat $p/comm 2>/dev/null)\"; done"],
    ) else {
        return map;
    };
    for line in String::from_utf8_lossy(&out).lines() {
        let mut parts = line.splitn(2, ' ');
        if let (Some(pid_s), Some(comm)) = (parts.next(), parts.next())
            && let Ok(pid) = pid_s.trim().parse::<u32>()
        {
            map.insert(pid, comm.trim().to_string());
        }
    }
    map
}

/// Cached `atlas` map for a family identified by its base/parent layer.
/// Never runs `atlas` inside a family machine — always spawns a temporary scout.
pub async fn of_family(parent: &str, point: &str) -> anyhow::Result<Vec<Line>> {
    let path = cache_path(parent);
    if path.is_file() {
        let raw = fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
        return Ok(parse(&raw));
    }

    fs::create_dir_all(ATLAS_CACHE)?;
    let scout = scout::make(point).await?;
    let _guard = scout::Guard(Some(scout.clone()));

    vx::put(&scout.machine, ATLAS_BIN, "/tmp/kinship-atlas")?;
    let _ = vx::inside(&scout.machine, &["chmod", "+x", "/tmp/kinship-atlas"])?;
    let out = vx::inside(&scout.machine, &["/tmp/kinship-atlas"])?;
    let raw = String::from_utf8_lossy(&out).into_owned();
    fs::write(&path, &raw)?;

    let comms = read_comms(&scout);
    let comm_text: String = comms
        .iter()
        .map(|(pid, name)| format!("{pid} {name}\n"))
        .collect();
    let _ = fs::write(comm_cache_path(parent), comm_text);

    Ok(parse(&raw))
}

/// Load cached program names (`pid -> comm`) for a family if available.
pub fn family_comms(parent: &str) -> BTreeMap<u32, String> {
    let mut map = BTreeMap::new();
    let Ok(raw) = fs::read_to_string(comm_cache_path(parent)) else {
        return map;
    };
    for line in raw.lines() {
        let mut parts = line.splitn(2, ' ');
        if let (Some(pid_s), Some(comm)) = (parts.next(), parts.next())
            && let Ok(pid) = pid_s.parse::<u32>()
        {
            map.insert(pid, comm.to_string());
        }
    }
    map
}
