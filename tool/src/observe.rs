//! `kinship top`: a profiler for a whole family, based on regular `Sample` requests to each machine's vmm.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, ensure};
use kinship_plan::door;
use kinship_plan::record::Record;
use serde::{Serialize, Serializer};
use virtax_host_module::Control;
use virtax_vmm::SampleRequest;

use crate::capture::is_door;
use crate::host::{self, ATLAS_CACHE, FILES_CACHE};
use crate::library::{Function, Library, is_library, UNNAMED};
use crate::scout::{self, Origin, Scout};
use crate::{apply, atlas, cycle, status, vx};

/// Whether the function on a line of the table can be improved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Improve {
    CanHaveADoor,
    NoDoor(String),
    Improved,
}

impl std::fmt::Display for Improve {
    fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::CanHaveADoor => to.write_str("can_have_a_door"),
            Self::NoDoor(why) => write!(to, "no_door:{why}"),
            Self::Improved => to.write_str("improved"),
        }
    }
}

impl Serialize for Improve {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        to.collect_str(self)
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct TopLine {
    pub share: f64,
    pub file: String,
    pub build_id: String,
    pub function: Option<String>,
    pub offset: u64,
    /// The current size of the function in bytes.
    pub size: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub program: Option<String>,
    pub improve: Improve,
    pub improved_by: Option<String>,
    /// How many of the running family machines have the improvement.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub improved_in: Option<(usize, usize)>,
    /// The page differs between family machines, but not because of an improvement. The function name may be wrong.
    pub suspect: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct TopReport {
    pub machines: usize,
    pub seconds: u64,
    pub answers: usize,
    pub parent: String,
    pub lines: Vec<TopLine>,
    pub kernel_or_idle: f64,
    pub not_known: f64,
}

pub struct Asked<'a> {
    pub seconds: u64,
    /// Samples per second for each processor.
    pub rate: u64,
    /// A layer of the family to profile. Defaults to the current family.
    pub family: Option<&'a str>,
    pub by_program: bool,
}

/// Where processors were found: the memory page, and the address in the program.
type Counts = BTreeMap<(u64, u64), usize>;

/// Samples one machine for `seconds`. Also returns the number of answers, and how many were not from a program.
async fn sample(socket: PathBuf, seconds: u64, rate: u64) -> (Counts, usize, usize) {
    let mut orders = host::orders(&socket);
    let mut tick = tokio::time::interval(Duration::from_micros(1_000_000 / rate.clamp(1, 1000)));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let (mut counts, mut answers, mut kernel) = (Counts::new(), 0, 0);
    let end = tokio::time::Instant::now() + Duration::from_secs(seconds);
    while tokio::time::Instant::now() < end {
        tick.tick().await;
        let Ok(answer) = orders.sample(SampleRequest {}).await else { continue };
        for at in answer.into_inner().places {
            answers += 1;
            match at.page.filter(|_| at.user) {
                Some(page) => *counts.entry((page, at.address)).or_default() += 1,
                None => kernel += 1,
            }
        }
    }
    (counts, answers, kernel)
}

/// The family's library files. Each is read once, from a scout.
struct Files {
    base: String,
    machine: String,
    /// Build ID by file path, cached next to the atlas.
    known: BTreeMap<String, String>,
    scout: Option<Scout>,
    open: BTreeMap<String, Option<Library>>,
}

impl Files {
    fn index(base: &str) -> PathBuf {
        PathBuf::from(ATLAS_CACHE).join(format!("{base}.files"))
    }

    fn new(base: &str, machine: &str) -> Self {
        let known = fs::read(Self::index(base)).ok().and_then(|raw| serde_json::from_slice(&raw).ok());
        Self {
            base: base.into(),
            machine: machine.into(),
            known: known.unwrap_or_default(),
            scout: None,
            open: BTreeMap::new(),
        }
    }

    async fn get(&mut self, path: &str) -> anyhow::Result<Option<&Library>> {
        if !self.open.contains_key(path) {
            let library = match self.kept(path) {
                Some(library) => Some(library),
                None => self.fetch(path).await?,
            };
            self.open.insert(path.to_string(), library);
        }
        Ok(self.open.get(path).and_then(Option::as_ref))
    }

    fn kept(&self, path: &str) -> Option<Library> {
        Library::parse(fs::read(Path::new(FILES_CACHE).join(self.known.get(path)?)).ok()?).ok()
    }

    async fn fetch(&mut self, path: &str) -> anyhow::Result<Option<Library>> {
        if self.scout.is_none() {
            self.scout = Some(scout::get(Origin::FamilyOf(&self.machine)).await?);
        }
        let Some(scout) = &self.scout else { return Ok(None) };
        // The file may be gone, or not be a library. Then its functions have no names.
        let Ok(library) = vx::file(&scout.machine, path).and_then(Library::parse) else { return Ok(None) };
        if !library.build_id.is_empty() {
            fs::create_dir_all(FILES_CACHE)?;
            fs::write(Path::new(FILES_CACHE).join(&library.build_id), &library.bytes)?;
            self.known.insert(path.into(), library.build_id.clone());
            fs::write(Self::index(&self.base), serde_json::to_vec_pretty(&self.known)?)?;
        }
        Ok(Some(library))
    }
}

fn door_for(library: &Library, function: &Function) -> Improve {
    let Ok(code) = library.segment_bytes() else { return Improve::NoDoor("its code cannot be read".into()) };
    let Some(free) = door::room(&code, library.code.size as usize, 64) else { return Improve::NoDoor("NoRoom".into()) };
    let entry = (function.address - library.code.address) as usize;
    let laid = door::with(&code, &door::stones(&code, &[entry]));
    let found = match code.get(entry..entry + 4) == Some(&door::ENDBR64[..]) {
        true => door::redirect(&laid, entry, free, &[0xc3; 64]),
        false => door::redirect_calls(&code, &library.calls_to(function).unwrap_or_default(), entry, free, &[0xc3; 64]),
    };
    match found {
        Ok(_) => Improve::CanHaveADoor,
        Err(why) => Improve::NoDoor(format!("{why:?}")),
    }
}

/// The record whose new code is at this address. Time spent there belongs to the improved function.
fn new_code_at(records: &[Record], page: u64, offset: u64) -> Option<&Record> {
    records.iter().find(|one| {
        one.edits.iter().filter(|edit| !is_door(edit)).any(|edit| {
            let start = u64::from(edit.offset);
            edit.page == page && (start..start + edit.new.len() as u64).contains(&offset)
        })
    })
}

/// Of the ten hottest pages, the ones that differ between three family machines although no improvement changed them.
fn suspects(control: &Control, regions: &[String], records: &[Record], hits: &BTreeMap<u64, usize>) -> BTreeSet<u64> {
    let mut hottest: Vec<_> = hits.iter().map(|(page, count)| (*count, *page)).collect();
    hottest.sort_unstable_by(|a, b| b.cmp(a));
    let changed = |page: u64| records.iter().flat_map(|one| &one.edits).any(|edit| edit.page == page);
    let differs = |page: u64| {
        let mut seen = regions.iter().take(3).filter_map(|region| host::page(control, region, page).ok());
        seen.next().is_some_and(|first| seen.any(|other| other != first))
    };
    hottest.into_iter().take(10).map(|(_, page)| page).filter(|page| !changed(*page) && differs(*page)).collect()
}

/// Samples all running machines of a family and assigns the time to library functions.
pub async fn top(control: &Control, asked: &Asked<'_>) -> anyhow::Result<TopReport> {
    let ids = match asked.family {
        Some(layer) => scout::relatives(layer)?,
        None => scout::family()?,
    };
    let machine = ids.first().context("no machine of this family is running on this server")?.clone();
    let regions = host::machines()?;
    let base = regions.get(&machine).and_then(host::base_layer).context("the machine is not a fork")?.to_string();
    // Do this before sampling. Otherwise the work of creating a scout would show up in the samples.
    let lines = atlas::of_family(&base, &machine).await?;

    let sockets = host::sockets().await?;
    let mut asking = tokio::task::JoinSet::new();
    for id in &ids {
        if let Some(socket) = sockets.get(id) {
            asking.spawn(sample(socket.clone(), asked.seconds, asked.rate));
        }
    }
    let machines = asking.len();
    let (mut counts, mut answers, mut kernel) = (Counts::new(), 0, 0);
    while let Some(done) = asking.join_next().await {
        let (more, asked, idle) = done?;
        answers += asked;
        kernel += idle;
        for (at, count) in more {
            *counts.entry(at).or_default() += count;
        }
    }
    ensure!(answers > 0, "no processor answered. Is the vmm of the kinship branch running?");

    let mut of_page: BTreeMap<u64, &atlas::Line> = BTreeMap::new();
    let mut pids: BTreeMap<(u64, u64), u32> = BTreeMap::new();
    for line in &lines {
        of_page.entry(line.page).or_insert(line);
        if let (Some(address), Some(pid)) = (line.address, line.pid) {
            pids.entry((line.page, address)).or_insert(pid);
        }
    }
    let programs = atlas::programs(&base);
    // Page numbers are only comparable within one family.
    let under = &regions.get(&machine).context("the machine no longer exists")?.under;
    let records: Vec<_> = apply::load_all_records()?.into_iter().filter(|one| under.contains(&one.parent)).collect();
    let mut hits: BTreeMap<u64, usize> = BTreeMap::new();
    for ((page, _), count) in &counts {
        *hits.entry(*page).or_default() += count;
    }
    let names: Vec<String> = ids.iter().filter_map(|id| Some(regions.get(id)?.name.clone())).collect();
    let suspects = suspects(control, &names, &records, &hits);

    let mut files = Files::new(&base, &machine);
    let mut found: BTreeMap<(String, Option<String>, u64, Option<String>), (usize, TopLine)> = BTreeMap::new();
    let mut not_known = 0;
    for ((page, address), count) in counts {
        let Some(line) = of_page.get(&page) else {
            not_known += count;
            continue;
        };
        let offset = line.offset + address % 4096;
        let library = files.get(&line.file).await?;
        let new_code = new_code_at(&records, page, address % 4096);
        let function = library.and_then(|library| match new_code {
            Some(record) => library.function(&record.function.name).ok(),
            None => library.function_at_offset(offset),
        });
        let name = function.map(|function| function.name.clone());
        let open = records
            .iter()
            .filter(|one| one.share > 0 && Some(&one.function.name) == name.as_ref() && is_library(&one.function.file, &line.file))
            .max_by_key(|one| one.order);
        let program = pids.get(&(page, address & !4095)).and_then(|pid| programs.get(pid)).cloned();
        let program = program.filter(|_| asked.by_program);
        let offset = match (library, function) {
            (Some(library), Some(function)) => library.file_offset(function.address),
            _ => offset,
        };
        let entry = found.entry((line.file.clone(), name.clone(), offset, program.clone())).or_insert_with(|| {
            let improve = match (library, function) {
                _ if open.is_some() => Improve::Improved,
                (Some(library), Some(function)) => door_for(library, function),
                _ => Improve::NoDoor("no name".into()),
            };
            let line = TopLine {
                share: 0.0,
                file: line.file.clone(),
                build_id: library.map(|library| library.build_id.clone()).unwrap_or_default(),
                function: name,
                offset,
                size: function.map_or(0, |function| function.size),
                program,
                improve,
                improved_by: open.map(|record| record.id.clone()),
                improved_in: None,
                suspect: false,
            };
            (0, line)
        });
        entry.0 += count;
        entry.1.suspect |= suspects.contains(&page);
    }

    let share = |count: usize| count as f64 / answers as f64;
    let mut lines: Vec<TopLine> = found.into_values().map(|(count, line)| TopLine { share: share(count), ..line }).collect();
    lines.sort_by(|a, b| b.share.total_cmp(&a.share));
    // Its scout must not count as a family machine.
    drop(files);
    for line in &mut lines {
        if let Some(id) = &line.improved_by {
            let found = status::inspect(control, &records, Some(id))?;
            line.improved_in = found.first().map(|one| (one.counts.has_it, one.running));
        }
    }
    Ok(TopReport {
        machines,
        seconds: asked.seconds,
        answers,
        parent: base,
        lines,
        kernel_or_idle: share(kernel),
        not_known: share(not_known),
    })
}

/// Number of lines that the table shows.
const SHOWN: usize = 15;

pub fn format(report: &TopReport, what_if: Option<f64>) -> String {
    let mut out = vec![
        format!("kinship top   {} machines, {} s, {} answers", report.machines, report.seconds, report.answers),
        format!("  {:>2} {:>6}  {:<28} {:<20} {}", "N", "share", "function", "library", "improve?"),
    ];
    for (number, line) in report.lines.iter().take(SHOWN).enumerate() {
        let name = |file: &str| Path::new(file).file_name().map_or_else(|| file.to_string(), |name| name.to_string_lossy().into_owned());
        // A machine can have the same program at two paths, as with git.
        let is_twice = report.lines.iter().any(|other| other.file != line.file && name(&other.file) == name(&line.file));
        let library = if is_twice { line.file.clone() } else { name(&line.file) };
        let mut name = line.function.clone().unwrap_or_else(|| format!("+{:#x}", line.offset));
        if line.suspect {
            name.push_str(" ?");
        }
        let mut text = match (&line.improve, &line.improved_by, line.improved_in) {
            (Improve::Improved, Some(id), Some((has, all))) => format!("improved: {id}, on {has} of {all} machines"),
            (Improve::CanHaveADoor, ..) => format!("can have a door ({} bytes)", line.size),
            (Improve::NoDoor(why), ..) => format!("no door: {why}"),
            (Improve::Improved, ..) => "improved".into(),
        };
        if let Some(times) = what_if.filter(|times| *times > 1.0 && line.improve == Improve::CanHaveADoor) {
            text += &format!("   {times} times as fast frees {:.1}%", line.share * (1.0 - 1.0 / times) * 100.0);
        }
        if let Some(program) = &line.program {
            text += &format!("   in {program}");
        }
        out.push(format!("  {:>2} {:>5.1}%  {name:<28} {library:<20} {text}", number + 1, line.share * 100.0));
    }
    let rest: f64 = report.lines.iter().skip(SHOWN).map(|line| line.share).sum();
    for (share, what) in [
        (rest, "in other functions"),
        (report.kernel_or_idle, "guest kernel, or idle"),
        (report.not_known, "unknown"),
    ] {
        out.push(format!("     {:>5.1}%  {what}", share * 100.0));
    }
    out.join("\n")
}

/// Writes a draft card for a line of the table. A compiled library does not contain argument types, so a person fills
/// in the rest.
pub fn begin_card(line: &TopLine) -> anyhow::Result<PathBuf> {
    let name = line.function.as_deref().context("this line has no function, so it cannot have a card")?;
    // Programs link to libz.so.1.3.1 as libz.so.1. The first number is the version of the interface.
    let file = match line.file.split_once(".so.") {
        Some((stem, version)) => format!("{stem}.so.{}", version.split('.').next().unwrap_or(version)),
        None => line.file.clone(),
    };
    let library = Path::new(&file).file_name().context("the line has no file")?;
    let dir = cycle::functions().join(library).join(name);
    let path = dir.join("card.json");
    ensure!(!path.exists(), "{} already exists", path.display());
    fs::create_dir_all(&dir)?;
    let card = serde_json::json!({
        "file": file, "name": name, "signature": "?", "arguments": "?", "size_argument": "?", "returns": "?",
        "repeatable": "?", "about": "?",
        // A function without a name is identified by its offset, which is valid for this build only.
        "build_id": name.starts_with(UNNAMED).then_some(&line.build_id),
    });
    fs::write(&path, serde_json::to_vec_pretty(&card)?)?;
    Ok(path)
}
