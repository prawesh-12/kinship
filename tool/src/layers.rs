//! Shared layer creation and temporary views via the host kernel module.

use std::collections::BTreeMap;

use anyhow::{Context, ensure};
use kinship_plan::record::PageEdit;
use virtax_host_module::{Control, MemoryLayerName, PAGE, RegionName};
use virtax_machine::Bytes;

pub fn layer_name(layer: &str) -> anyhow::Result<MemoryLayerName> {
    Ok(MemoryLayerName::try_from(layer)?)
}

/// Execute `work` on a temporary region stacked over `over`, then remove the region.
fn over<T>(
    control: &Control,
    size: u64,
    over_layers: &[String],
    own: &str,
    work: impl FnOnce(&RegionName) -> anyhow::Result<T>,
) -> anyhow::Result<T> {
    let under = over_layers
        .iter()
        .map(|l| layer_name(l))
        .collect::<anyhow::Result<Vec<_>>>()?;
    let region = control.create(Bytes(size), &under, &layer_name(own)?)??;
    let done = work(&region.name);
    control
        .remove(&region.name)?
        .context("temporary region stayed behind after layer operation")?;
    done
}

/// Read the requested physical pages as seen through `layers`.
pub fn view(
    control: &Control,
    size: u64,
    layers: &[String],
    wanted: &[u64],
) -> anyhow::Result<Vec<Box<[u8; 4096]>>> {
    let temp_name = format!("kin-view-{}", std::process::id());
    over(control, size, layers, &temp_name, |region| {
        wanted
            .iter()
            .map(|p| crate::host::page(control, region.as_str(), *p))
            .collect()
    })
}

/// Build a frozen shared layer `made` over `layers` containing `edits`.
/// Refuses if any target page does not match `edit.old`.
pub fn build(
    control: &Control,
    size: u64,
    layers: &[String],
    made: &str,
    edits: &[&PageEdit],
) -> anyhow::Result<()> {
    let mut by_page: BTreeMap<u64, Vec<&PageEdit>> = BTreeMap::new();
    for edit in edits {
        by_page.entry(edit.page).or_default().push(edit);
    }
    over(control, size, layers, made, |region| {
        for (page, page_edits) in by_page {
            let mut bytes = crate::host::page(control, region.as_str(), page)?;
            for edit in page_edits {
                let start = edit.offset as usize;
                let end = start
                    .checked_add(edit.old.len())
                    .context("edit offset overflow")?;
                ensure!(
                    end <= 4096 && edit.old.len() == edit.new.len() && bytes[start..end] == edit.old[..],
                    "page {page} offset {start} does not match expected original bytes"
                );
                bytes[start..end].copy_from_slice(&edit.new);
            }
            control.write(region, Bytes(page * PAGE), &bytes[..])??;
        }
        control.freeze(region, &layer_name(&format!("{made}.top"))?)??;
        Ok(())
    })
}
