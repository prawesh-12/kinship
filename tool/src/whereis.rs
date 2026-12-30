//! Locate a function's physical entry page, free room page, and shared parent layer.

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::{Context, bail, ensure};
use kinship_plan::{door, plan};
use kinship_plan::record::{Function as RecFunction, Record};
use serde::Serialize;
use virtax_host_module::{Control, NoSuchLayer};

use crate::apply;
use crate::atlas;
use crate::capture::is_door;
use crate::cycle;
use crate::host;
use crate::layers;
use crate::library::{Card, Library};
use crate::scout;
use crate::vx;

#[derive(Debug, Clone, Serialize)]
pub struct Place {
    pub function: RecFunction,
    /// The family machine that was looked at.
    pub machine: String,
    pub entry_page: u64,
    pub free_page: u64,
    /// Each page of the code that the function or a door of it is in: which one of the code, and of the memory.
    pub pages: BTreeMap<usize, u64>,
    /// Where the door goes when it cannot be at the entry: the calls to the function.
    pub calls: Vec<usize>,
    /// The function's first bytes, as the library has them.
    pub first_bytes: [u8; 4],
    pub base: String,
    pub parent: String,
    /// The layers a new improvement is built over.
    pub family: Vec<String>,
    pub size: u64,
    /// The library's code as those layers have it.
    #[serde(skip_serializing)]
    pub code: Vec<u8>,
    pub entry: usize,
    /// Where the library's code ends, and that of every improvement so far.
    pub end: usize,
    pub family_count: usize,
    /// The improvement of this function that a new one takes the place of here.
    pub replaces: Option<String>,
    /// Whether no improvement has changed the entry's page yet.
    pub first: bool,
    /// The entries in that page of all functions with a card: those that may get a door one day.
    #[serde(skip_serializing)]
    pub doorable: Vec<usize>,
}

impl Place {
    /// How far behind the function's entry new code begins, for a twin: 0 when the door at the entry leads there.
    pub fn begins(&self, new_code: usize) -> i64 {
        if self.calls.is_empty() { 0 } else { new_code as i64 - self.entry as i64 }
    }

    /// Where the page of the free place begins in `code`.
    pub fn free_start(&self) -> usize {
        self.end.saturating_sub(1) / 4096 * 4096
    }
}

/// The machine wrote to one of the pages itself, so it says nothing about its family.
#[derive(Debug)]
struct OwnCopy(String);

impl std::fmt::Display for OwnCopy {
    fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(to, "machine {} has a copy of its own of the page: take another machine", self.0)
    }
}

impl std::error::Error for OwnCopy {}

/// The improvement of a function that is given out now over one parent: a new one takes its place, and is built without
/// its door.
fn newest_open<'a>(of_parent: &[&'a Record], card: &Card) -> Option<&'a str> {
    let open = of_parent.iter().filter(|one| card.is_about(&one.function) && one.share > 0);
    open.max_by_key(|one| one.order).map(|one| one.id.as_str())
}

/// Where the function of `card` is in the family's memory, and what a new version of it is built over: everything but
/// the door of the one it `replaces`, which is the one given out there now when not said. Looks at `machine`, or at the family's machines until one has no copy of its own.
/// Only reads machines, and makes code layers again that a restart lost.
pub async fn find(
    control: &Control,
    card: &Card,
    records: &[Record],
    replaces: Option<&str>,
    machine: Option<&str>,
) -> anyhow::Result<Place> {
    let family = match machine {
        Some(machine) => vec![machine.to_string()],
        None => scout::family()?,
    };
    let mut last = None;
    for machine in &family {
        match find_in(control, card, machine, records, replaces).await {
            Err(why) if why.is::<OwnCopy>() => last = Some(why),
            done => return done,
        }
    }
    Err(last.context("the family has no running machine")?)
}

/// The place of an improvement that is given out, in a machine of its own family.
pub async fn of(control: &Control, card: &Card, records: &[Record], record: &Record) -> anyhow::Result<Place> {
    let mut last = None;
    for machine in scout::relatives(&record.parent)? {
        match find_in(control, card, &machine, records, Some(&record.id)).await {
            Err(why) if why.is::<OwnCopy>() => last = Some(why),
            done => return done,
        }
    }
    Err(last.with_context(|| format!("no running machine has {}", record.parent))?)
}

/// The worker merges a machine's own layers now and then, and its file says so a moment later: by the disk, up to half a
/// minute. Until then the file names layers that are gone.
const MERGE_IS_WRITTEN: Duration = Duration::from_secs(60);

async fn find_in(
    control: &Control,
    card: &Card,
    machine: &str,
    records: &[Record],
    replaces: Option<&str>,
) -> anyhow::Result<Place> {
    let until = Instant::now() + MERGE_IS_WRITTEN;
    loop {
        match look_in(control, card, machine, records, replaces).await {
            Err(why) if why.is::<NoSuchLayer>() && Instant::now() < until => {
                eprintln!("{machine}: its layers were merged just now, looking again");
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
            done => return done,
        }
    }
}

async fn look_in(
    control: &Control,
    card: &Card,
    machine: &str,
    records: &[Record],
    replaces: Option<&str>,
) -> anyhow::Result<Place> {
    let machines = host::machines()?;
    let region = machines.get(machine).with_context(|| format!("machine {machine} does not run on this server"))?;

    let base = host::base_layer(region).context("the machine stands on no shared layer: it is no fork")?.to_string();
    let lines = atlas::of_family(&base, machine).await?;
    let theirs: Vec<&Record> = records.iter().filter(|one| region.under.contains(&one.parent)).collect();
    let lib = Library::parse(as_shipped(vx::file(machine, &card.file)?, card, &lines, &theirs))?;
    ensure!(
        card.build_id.as_ref().is_none_or(|wanted| *wanted == lib.build_id),
        "the card of {} is about another build of {}, and not {}",
        card.name,
        card.file,
        lib.build_id
    );
    let function = lib.function(&card.name)?;
    ensure!(lib.code.file % 4096 == 0, "the code of {} does not begin at a page", card.file);
    let entry = (function.address - lib.code.address) as usize;
    let end = lib.code.size as usize;
    let (entry_start, free_start) = (entry / 4096 * 4096, end.saturating_sub(1) / 4096 * 4096);

    let page_of = |start: usize| -> anyhow::Result<u64> {
        let offset = lib.code.file + start as u64;
        let line = lines
            .iter()
            .find(|line| card.is_file(&line.file) && line.offset == offset)
            .with_context(|| format!("no program of the family has {} at {offset:#x} in memory", card.file))?;
        ensure!(
            line.pinned,
            "the machine may drop page {} ({} at {offset:#x}): pin the library in the parent",
            line.page,
            card.file
        );
        Ok(line.page)
    };
    let (entry_page, free_page) = (page_of(entry_start)?, page_of(free_start)?);
    let whole = lib.segment_bytes()?;
    let first_bytes: [u8; 4] = whole.get(entry..entry + 4).and_then(|bytes| bytes.try_into().ok()).unwrap_or_default();
    let calls = if first_bytes == door::ENDBR64 { Vec::new() } else { lib.calls_to(function)? };
    ensure!(
        first_bytes == door::ENDBR64 || !calls.is_empty(),
        "{} begins with real work, and no plain call to it is known: it can have no door",
        card.name
    );
    let mut pages = BTreeMap::from([(entry_start / 4096, entry_page), (free_start / 4096, free_page)]);
    for call in &calls {
        if let Entry::Vacant(new) = pages.entry(call / 4096) {
            new.insert(page_of(call / 4096 * 4096)?);
        }
    }

    let layers: Vec<String> = region.under.iter().filter(|layer| !layer.starts_with("kin-")).cloned().collect();
    let at = parent(control, &layers, &pages.values().copied().collect::<Vec<_>>())?;
    let parent = layers[at].clone();
    let of_parent: Vec<&Record> = records.iter().filter(|one| one.parent == parent).collect();
    let replaces = replaces.or_else(|| newest_open(&of_parent, card));
    let improvements: Vec<plan::Improvement> = of_parent.iter().map(|one| (*one).clone().into()).collect();
    let family = plan::below(&layers[..=at], &improvements, replaces);

    // Where no improvement changed anything, the pages must be the library's, and the machine's own what its family has.
    let changed = |page: u64, offset: usize| {
        of_parent.iter().flat_map(|one| one.edits.iter().chain(&one.stones)).any(|edit| {
            let start = edit.offset as usize;
            edit.page == page && (start..start + edit.new.len()).contains(&offset)
        })
    };
    let mut code = whole;
    let numbers: Vec<u64> = pages.values().copied().collect();
    apply::make_lost_code(control, &of_parent, &family)?;
    let seen = layers::view(control, region.size, &family, &numbers)?;
    for ((start, page), seen) in pages.iter().map(|(of_code, page)| (of_code * 4096, *page)).zip(&seen) {
        let own = host::page(control, &region.name, page)?;
        for offset in (0..4096).filter(|offset| !changed(page, *offset)) {
            if seen[offset] != code[start + offset] {
                bail!("page {page} is not this library's: it differs from the file at {offset:#x}");
            }
            if own[offset] != seen[offset] {
                return Err(OwnCopy(machine.to_string()).into());
            }
        }
        code[start..start + 4096].copy_from_slice(&seen[..]);
    }

    // Said by the records, not by the bytes: new code may end in constants that are zero.
    let end = of_parent
        .iter()
        .flat_map(|one| &one.edits)
        .filter(|edit| edit.page == free_page && !is_door(edit))
        .map(|edit| free_start + edit.offset as usize + edit.new.len())
        .fold(end, usize::max);

    let same_page = |other: &usize| other / 4096 == entry / 4096;
    let doorable = cards(card)?
        .iter()
        .filter_map(|name| lib.function(name).ok())
        .map(|function| (function.address - lib.code.address) as usize)
        .filter(same_page)
        .collect();
    Ok(Place {
        replaces: replaces.map(String::from),
        first: !of_parent.iter().flat_map(|one| &one.edits).any(|edit| edit.page == entry_page),
        doorable,
        function: RecFunction { file: card.file.clone(), name: card.name.clone(), build_id: lib.build_id },
        machine: machine.to_string(),
        entry_page,
        free_page,
        pages,
        calls,
        first_bytes,
        base,
        family_count: scout::relatives(&parent)?.len(),
        parent,
        family,
        size: region.size,
        code,
        entry,
        end,
    })
}

/// The library file as it was shipped. A machine reads its files out of the memory that improvements change, so what it
/// gives has their doors in it.
fn as_shipped(mut file: Vec<u8>, card: &Card, lines: &[atlas::Line], records: &[&Record]) -> Vec<u8> {
    let mut newest_first = records.to_vec();
    newest_first.sort_by_key(|one| std::cmp::Reverse(one.order));
    for edit in newest_first.iter().flat_map(|one| one.edits.iter().chain(&one.stones)) {
        let line = lines.iter().find(|line| line.page == edit.page && card.is_file(&line.file));
        let at = line.map(|line| line.offset as usize + edit.offset as usize);
        if let Some(there) = at.and_then(|at| file.get_mut(at..at + edit.new.len()))
            && *there == edit.new[..]
        {
            there.copy_from_slice(&edit.old);
        }
    }
    file
}

/// The names of all functions that have a card for the library of `card`, and its own.
fn cards(card: &Card) -> anyhow::Result<BTreeSet<String>> {
    let mut names = BTreeSet::from([card.name.clone()]);
    for (_, other) in cycle::all_cards()? {
        // A copy of the file, such as git's second one, has the same functions.
        if Path::new(&other.file).file_name() == Path::new(&card.file).file_name() {
            names.insert(other.name);
        }
    }
    Ok(names)
}

/// The place in `chain` of the highest layer that has one of `pages`.
fn parent(control: &Control, chain: &[String], pages: &[u64]) -> anyhow::Result<usize> {
    for (at, layer) in chain.iter().enumerate().rev() {
        let runs = control.holds(&layers::layer_name(layer)?)?.with_context(|| format!("layer {layer}"))?;
        let has = |page: &u64| {
            let from = page * 4096;
            runs.iter().any(|run| (run.from.0..run.from.0 + run.size.0).contains(&from))
        };
        if pages.iter().any(has) {
            return Ok(at);
        }
    }
    bail!("no shared layer has the library's pages: this machine shares them with no other")
}

#[cfg(test)]
mod tests {
    use kinship_plan::record::PageEdit;

    use super::*;

    #[test]
    fn a_layer_that_was_merged_away_is_known_under_what_we_say_about_it() {
        let gone: Result<(), _> = Err(NoSuchLayer { layer: layers::layer_name("mch_1.18f6").unwrap() });
        assert!(gone.with_context(|| "layer mch_1.18f6").unwrap_err().is::<NoSuchLayer>());
    }

    #[test]
    fn a_file_read_from_an_improved_machine_is_brought_back_to_what_was_shipped() {
        let card: Card = serde_json::from_value(serde_json::json!({
            "file": "/lib/a.so.1", "name": "f", "signature": "", "arguments": 0, "returns": "nothing", "repeatable": true, "about": "",
        }))
        .unwrap();
        let lines = atlas::parse("70 4096 1 0x1000 pinned /lib/a.so.1.2\n71 4096 1 0x9000 pinned /lib/b.so\n");
        let edit = |page, offset, old: &[u8], new: &[u8]| PageEdit { layer: "l.door".into(), page, offset, old: old.into(), new: new.into() };
        let record = |order, edits| Record {
            id: format!("f-{order}"),
            function: RecFunction { file: "/lib/a.so.1".into(), name: "f".into(), build_id: String::new() },
            parent: "p".into(),
            size: 0,
            layers: vec![],
            share: 100,
            order,
            rests_on: vec![],
            replaces: None,
            edits,
            stones: vec![],
            needs: Vec::new(),
            author: String::new(),
        };
        // The second lies over the first, and one of another library has the same place in its page.
        let first = record(1, vec![edit(70, 5, b"abc", b"ABC"), edit(71, 5, b"---", b"!!!")]);
        let second = record(2, vec![edit(70, 6, b"BC", b"xy")]);
        let mut file = vec![0; 2 * 4096];
        file[4096 + 5..4096 + 8].copy_from_slice(b"Axy");
        let shipped = as_shipped(file, &card, &lines, &[&first, &second]);
        assert_eq!(&shipped[4096 + 5..4096 + 8], b"abc");
    }
}
