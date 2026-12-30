//! Local host state: machines held by this worker, their VMM sockets, and direct page reads.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::Context;
use serde::{Deserialize, Serialize};
use virtax_host_module::{Control, PAGE, Pages, RegionName};
use virtax_machine::Bytes;
use virtax_vmm::vmm_client::VmmClient;
use virtax_vmm::{HoldingRequest, holding_answer};

pub const HELD: &str = "/var/lib/virtax/worker/held.json";
pub const RECORDS: &str = "/var/lib/virtax/worker/kinship";
pub const VMMS: &str = "/run/virtax/vmm";
pub const STATE_DIR: &str = "/var/lib/kinship";
pub const IMPROVEMENTS: &str = "/var/lib/kinship/improvements";
pub const TRIES: &str = "/var/lib/kinship/tries";
pub const SPREAD: &str = "/var/lib/kinship/spread";
pub const CALLS: &str = "/var/lib/kinship/calls";
pub const ATLAS_CACHE: &str = "/var/lib/kinship/atlas";
pub const FILES_CACHE: &str = "/var/lib/kinship/files";
pub const WATCH_STATE: &str = "/var/lib/kinship/watch.json";
pub const LOCK_FILE: &str = "/var/lib/kinship/lock";

pub type Orders = VmmClient<tonic::transport::Channel>;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Region {
    pub name: String,
    pub at: u64,
    pub size: u64,
    pub under: Vec<String>,
    pub own: String,
}

#[derive(Debug, Clone, Deserialize)]
struct Held {
    regions: Vec<Region>,
}

/// Machines whose memory is currently held on this worker, keyed by machine ID,
/// returning each machine's primary region (starting at guest physical address 0).
pub fn machines() -> anyhow::Result<BTreeMap<String, Region>> {
    let raw = std::fs::read(HELD)
        .with_context(|| format!("{HELD} not found (is virtax-worker running on this host?)"))?;
    let held: BTreeMap<String, Held> =
        serde_json::from_slice(&raw).context("held.json does not have the expected format")?;
    Ok(held
        .into_iter()
        .filter_map(|(id, h)| Some((id, h.regions.into_iter().find(|r| r.at == 0)?)))
        .collect())
}

/// The name of this server in the cluster.
pub fn node() -> anyhow::Result<String> {
    const STORAGE: &str = "/etc/virtax/storage.toml";
    let raw = std::fs::read_to_string(STORAGE).with_context(|| format!("reading {STORAGE}"))?;
    let name = raw.lines().find_map(|line| line.strip_prefix("node = \"")?.strip_suffix('"'));
    Ok(name.with_context(|| format!("{STORAGE} contains no node name"))?.to_string())
}

/// Open a gRPC client to a VMM Unix domain socket.
pub fn orders(socket: &Path) -> Orders {
    VmmClient::new(virtax_program::unix_channel(socket))
}

/// Discover the VMM Unix socket for every running machine held on this server.
pub async fn sockets() -> anyhow::Result<BTreeMap<String, PathBuf>> {
    let mut found = BTreeMap::new();
    let entries = match std::fs::read_dir(VMMS) {
        Ok(e) => e,
        Err(_) => return Ok(found),
    };
    for entry in entries {
        let socket = entry?.path();
        let Ok(answer) = orders(&socket)
            .holding(HoldingRequest { msrs: false })
            .await
        else {
            continue;
        };
        if let Some(holding_answer::Holding::Busy(busy)) = answer.into_inner().holding
            && let Some(machine) = busy.holding
        {
            found.insert(machine.id, socket);
        }
    }
    Ok(found)
}

/// Read physical page `number` directly from `region` through all its layers.
pub fn page(control: &Control, region: &str, number: u64) -> anyhow::Result<Box<[u8; 4096]>> {
    let mut bytes = Box::new([0u8; 4096]);
    let at = Pages {
        from: Bytes(number * PAGE),
        size: Bytes(PAGE),
    };
    control.read(&RegionName::try_from(region)?, at, &mut bytes[..])??;
    Ok(bytes)
}

/// A pseudo-random number below `most`.
pub fn random(most: usize) -> usize {
    use std::hash::{BuildHasher, RandomState};
    (RandomState::new().hash_one(0) % most.max(1) as u64) as usize
}

/// Creates the state directory with access for root only. Verdicts and saved calls come from real machines.
pub fn make_state_dir() -> anyhow::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(STATE_DIR)
        .with_context(|| format!("creating {STATE_DIR}"))
}

/// Return the lowest (base) shared layer in a machine's chain.
pub fn base_layer(region: &Region) -> Option<&str> {
    region.under.first().map(String::as_str)
}
