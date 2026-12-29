//! Single source of truth converting `door::redirect` edits into `PageEdit`s.
//! Used by `apply`, `judge`, and `watch` so what is judged is exactly what is shipped.

use anyhow::{Context, anyhow, ensure};
use kinship_plan::door;
use kinship_plan::record::PageEdit;

use crate::whereis::Place;

/// Truncate function name to fit the host module's 63-byte layer name limit.
pub fn short_id(function: &str, number: u64) -> String {
    let prefix: String = function.chars().take(40).collect();
    format!("{prefix}-{number}")
}

/// All bytes that a new version changes, by layer.
pub struct Edits {
    /// How far behind the original's entry a twin begins: see [`Place::begins`].
    pub begins: i64,
    /// The new code, in the layer `kin-<id>.code`.
    pub code: PageEdit,
    /// The stepping stones, in the same layer: laid with the first improvement of the entry's page.
    pub stones: Vec<PageEdit>,
    /// The door, in the layer `kin-<id>.door`.
    pub doors: Vec<PageEdit>,
}

/// Whether this very code lies in the library already, from an earlier improvement.
pub fn lies_there(place: &Place, new_code: &[u8]) -> bool {
    door::lies_at(&place.code, new_code, place.entry, place.calls.is_empty()).is_some()
}

/// The edits that put `new_code` into use at `place`.
pub fn edits(place: &Place, new_code: &[u8], id: &str) -> anyhow::Result<Edits> {
    let length = new_code.len();
    let at_the_entry = place.calls.is_empty();
    let there = door::lies_at(&place.code, new_code, place.entry, at_the_entry);
    let free = there.or_else(|| door::room(&place.code, place.end, length)).with_context(|| {
        let from = door::room(&place.code, place.end, 1).unwrap_or(place.code.len());
        let left = place.code.len() - from;
        format!("the new code has {length} bytes, and only {left} are free after the library's code")
    })?;

    ensure!(
        place.entry / 4096 != free / 4096 || place.entry_page == place.free_page,
        "entry and free place share an offset page unexpectedly"
    );

    let stones = if place.first && at_the_entry { door::stones(&place.code, &place.doorable) } else { Vec::new() };
    let laid = door::with(&place.code, &stones);
    let (code, doors) = match at_the_entry {
        true => door::redirect(&laid, place.entry, free, new_code),
        false => door::redirect_calls(&laid, &place.calls, place.entry, free, new_code),
    }
    .map_err(|why| anyhow!("{why:?}"))?;
    let page = |at: usize| place.pages.get(&(at / 4096)).copied().context("an edit lies in a page nobody looked at");

    let in_layer = |edit: door::Edit, kind: &str| {
        anyhow::Ok(PageEdit {
            layer: format!("kin-{id}.{kind}"),
            page: page(edit.at)?,
            offset: (edit.at % 4096) as u32,
            old: edit.old,
            new: edit.new,
        })
    };
    Ok(Edits {
        begins: place.begins(code.at),
        code: in_layer(code, "code")?,
        stones: stones.into_iter().map(|stone| in_layer(stone, "code")).collect::<anyhow::Result<_>>()?,
        doors: doors.into_iter().map(|door| in_layer(door, "door")).collect::<anyhow::Result<_>>()?,
    })
}
