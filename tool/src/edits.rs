//! Single source of truth converting `door::redirect` edits into `PageEdit`s.
//! Used by `apply`, `judge`, and `watch` so what is judged is exactly what is shipped.

use anyhow::{Context, anyhow, ensure};
use kinship_plan::door;
use kinship_plan::record::PageEdit;

use crate::capture::LOOP_ROOM;
use crate::whereis::Place;

/// Truncate function name to fit the host module's 63-byte layer name limit.
pub fn short_id(function: &str, number: u64) -> String {
    let prefix: String = function.chars().take(40).collect();
    format!("{prefix}-{number}")
}

/// Produce `(code_edit, door_edits)` targeting `kin-<id>.code` and `kin-<id>.door`.
pub fn edits(place: &Place, new_code: &[u8], id: &str) -> anyhow::Result<(PageEdit, Vec<PageEdit>)> {
    let length = new_code.len();
    let free = door::room(&place.code, place.end, length + LOOP_ROOM).with_context(|| {
        let from = door::room(&place.code, place.end, 1).unwrap_or(place.code.len());
        let left = (place.code.len() - from).saturating_sub(LOOP_ROOM);
        format!("the new code has {length} bytes, and only {left} are free after the library's code")
    })?;

    ensure!(
        place.entry / 4096 != free / 4096 || place.entry_page == place.free_page,
        "entry and free place share an offset page unexpectedly"
    );

    let (code_ed, door_eds) =
        door::redirect(&place.code, place.entry, free, new_code).map_err(|why| anyhow!("{why:?}"))?;

    let to_page = |at: usize| -> u64 {
        if at / 4096 == place.entry / 4096 {
            place.entry_page
        } else {
            place.free_page
        }
    };

    let code_layer = format!("kin-{id}.code");
    let door_layer = format!("kin-{id}.door");

    let code_page_edit = PageEdit {
        layer: code_layer,
        page: to_page(code_ed.at),
        offset: (code_ed.at % 4096) as u32,
        old: code_ed.old,
        new: code_ed.new,
    };

    let door_page_edits = door_eds
        .into_iter()
        .map(|d| PageEdit {
            layer: door_layer.clone(),
            page: to_page(d.at),
            offset: (d.at % 4096) as u32,
            old: d.old,
            new: d.new,
        })
        .collect();

    Ok((code_page_edit, door_page_edits))
}
