//! Locate a function's physical entry page, free room page, and shared parent layer.

use anyhow::{Context, bail, ensure};
use kinship_plan::plan;
use kinship_plan::record::{Function as RecFunction, Record};
use serde::Serialize;
use virtax_host_module::Control;

use crate::atlas;
use crate::host;
use crate::layers;
use crate::library::{Card, Library};
use crate::scout;
use crate::vx;

#[derive(Debug, Clone, Serialize)]
pub struct Place {
    pub function: RecFunction,
    pub entry_page: u64,
    pub free_page: u64,
    pub base: String,
    pub parent: String,
    pub family: Vec<String>,
    pub size: u64,
    #[serde(skip_serializing)]
    pub code: Vec<u8>,
    pub entry: usize,
    pub end: usize,
    pub first_file_page: u64,
    pub family_count: usize,
}

/// Find the shared parent layer, memory pages, and current code view for `card`.
/// Never modifies or executes anything inside a family machine.
pub async fn find(
    control: &Control,
    card: &Card,
    machine: &str,
    records: &[Record],
    replaces: Option<&str>,
) -> anyhow::Result<Place> {
    let all_machines = host::machines()?;
    let region = all_machines
        .get(machine)
        .with_context(|| format!("machine {machine} is not held on this server"))?;

    let lib_bytes = vx::file(machine, &card.file)?;
    let lib = Library::parse(lib_bytes)?;
    let func = lib.function(&card.name)?;

    let entry_file_off = lib.file_offset(func.address);
    let entry_file_page = entry_file_off / 4096 * 4096;
    ensure!(
        entry_file_page >= lib.code.file,
        "entry file page {entry_file_page:#x} precedes code segment start {:#x}",
        lib.code.file
    );
    let last_code_off = lib.code.file + lib.code.size.saturating_sub(1);
    let last_file_page = last_code_off / 4096 * 4096;

    let base = host::base_layer(region)
        .context("machine has no base shared layer")?
        .to_string();
    let point = scout::point_of(machine)?;
    let lines = atlas::of_family(&base, &point).await?;

    let find_line = |file_off: u64| -> anyhow::Result<&atlas::Line> {
        let line = lines
            .iter()
            .find(|l| l.file == card.file && l.offset == file_off)
            .with_context(|| format!("page for {}+{file_off:#x} is not in memory", card.file))?;
        ensure!(
            line.pinned,
            "the machine may drop page {} ({}+{file_off:#x}): pin the library in the parent",
            line.page,
            card.file
        );
        Ok(line)
    };

    let entry_line = find_line(entry_file_page)?;
    let free_line = find_line(last_file_page)?;
    let entry_page = entry_line.page;
    let free_page = free_line.page;

    // Walk non-kinship layers top-down to find the owning parent layer for either page.
    let chain_no_kin: Vec<String> = region
        .under
        .iter()
        .filter(|l| !l.starts_with("kin-"))
        .cloned()
        .collect();
    let parent = find_parent(control, &chain_no_kin, entry_page, free_page)
        .unwrap_or_else(|| base.clone());

    let parent_idx = chain_no_kin
        .iter()
        .position(|l| l == &parent)
        .unwrap_or(0);
    let family_base: Vec<String> = chain_no_kin[..=parent_idx].to_vec();

    let parent_imps: Vec<plan::Improvement> = records
        .iter()
        .filter(|r| r.parent == parent)
        .cloned()
        .map(Into::into)
        .collect();
    let family = plan::below(&family_base, &parent_imps, replaces);

    let mut code = lib.segment_bytes()?;
    let first_file_page = lib.code.file / 4096;
    let entry_idx = (entry_file_off - lib.code.file) as usize;
    let end_idx = lib.code.size as usize;

    let pages = layers::view(control, region.size, &family, &[entry_page, free_page])?;
    let entry_slice_start = (entry_file_page - lib.code.file) as usize;
    let free_slice_start = (last_file_page - lib.code.file) as usize;

    // Step 5: verify unmodified bytes on the entry page match the library file on disk.
    let touched_by_records = |page: u64, off: usize| -> bool {
        records.iter().any(|r| {
            r.parent == parent
                && r.edits.iter().any(|e| {
                    e.page == page && off >= e.offset as usize && off < e.offset as usize + e.new.len()
                })
        })
    };
    if entry_slice_start + 4096 <= code.len() {
        for off in 0..4096usize {
            if !touched_by_records(entry_page, off) && pages[0][off] != code[entry_slice_start + off]
            {
                bail!("the pages found are not this library's (mismatch at entry page offset {off:#x})");
            }
        }
    }

    if entry_slice_start + 4096 <= code.len() {
        code[entry_slice_start..entry_slice_start + 4096].copy_from_slice(&pages[0][..]);
    }
    if free_slice_start + 4096 <= code.len() {
        code[free_slice_start..free_slice_start + 4096].copy_from_slice(&pages[1][..]);
    }

    let family_count = all_machines
        .values()
        .filter(|r| r.under.iter().any(|l| l == &parent))
        .count();

    if entry_idx >= code.len() {
        bail!("entry offset {entry_idx} outside code buffer ({})", code.len());
    }

    Ok(Place {
        function: RecFunction {
            file: card.file.clone(),
            name: card.name.clone(),
            build_id: lib.build_id,
        },
        entry_page,
        free_page,
        base,
        parent,
        family,
        size: region.size,
        code,
        entry: entry_idx,
        end: end_idx,
        first_file_page,
        family_count,
    })
}

fn find_parent(
    control: &Control,
    chain: &[String],
    entry_page: u64,
    free_page: u64,
) -> Option<String> {
    for layer in chain.iter().rev() {
        let Ok(name) = layers::layer_name(layer) else { continue };
        let Ok(Ok(runs)) = control.holds(&name) else { continue };
        for run in runs {
            let start = run.from.0 / 4096;
            let end = (run.from.0 + run.size.0) / 4096;
            if (entry_page >= start && entry_page < end) || (free_page >= start && free_page < end)
            {
                return Some(layer.clone());
            }
        }
    }
    None
}
