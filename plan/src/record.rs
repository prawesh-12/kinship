//! The record of one improvement: a small JSON file that the `kinship` tool writes and the worker reads.
use std::{collections::BTreeSet, fs, io, path::Path, sync::OnceLock};

use serde::{Deserialize, Serialize};

use crate::plan::Improvement;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    pub id: String,
    pub function: Function,
    /// The shared layer it goes above: the highest that holds a page it changes.
    pub parent: String,
    /// The size in bytes of the memory region the layers were made for.
    pub size: u64,
    /// The layers to put above the parent, lowest first: the new code, then the door.
    pub layers: Vec<String>,
    /// How many of a hundred machines should have it: 0 withdraws it.
    pub share: u8,
    /// Its place among the improvements of one parent: one more than the highest there is.
    pub order: u64,
    /// Improvements whose doors are in the pages of this one too ([`rests_on`]).
    #[serde(default)]
    pub rests_on: Vec<String>,
    /// The improvement of the same function that this one takes the place of.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replaces: Option<String>,
    /// Every changed byte, for the machines that have a copy of the page of their own.
    pub edits: Vec<PageEdit>,
    /// The stepping stones in its code layer, for its own door and later ones ([`crate::door::stones`]). They change
    /// nothing for a program.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stones: Vec<PageEdit>,
    /// What the new code needs of a processor, by Linux's names. A server that lacks one gives it to no machine.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub needs: Vec<String>,
    /// Who wrote the new code: a model's name or a person's word for themselves.
    #[serde(default)]
    pub author: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Function {
    pub file: String,
    pub name: String,
    /// The file's GNU build id, as `readelf -n` prints it.
    pub build_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageEdit {
    /// Which of the record's layers has this edit.
    pub layer: String,
    pub page: u64,
    pub offset: u32,
    pub old: Vec<u8>,
    pub new: Vec<u8>,
}

impl Record {
    /// What the new code needs and `processor` does not have.
    pub fn lacks(&self, processor: &BTreeSet<String>) -> Vec<&str> {
        self.needs.iter().filter(|need| !processor.contains(*need)).map(String::as_str).collect()
    }
}

/// What every processor of this server has, as Linux names it. Nothing, when that cannot be read: then only code that
/// needs nothing is given out.
pub fn processor() -> &'static BTreeSet<String> {
    static HERE: OnceLock<BTreeSet<String>> = OnceLock::new();
    HERE.get_or_init(|| in_all(&fs::read_to_string("/proc/cpuinfo").unwrap_or_default()))
}

fn in_all(cpuinfo: &str) -> BTreeSet<String> {
    let flags = cpuinfo.lines().filter(|line| line.starts_with("flags")).filter_map(|line| line.split_once(':'));
    let each = flags.map(|(_, flags)| flags.split_whitespace().map(String::from).collect::<BTreeSet<_>>());
    each.reduce(|all, one| all.intersection(&one).cloned().collect()).unwrap_or_default()
}

impl From<Record> for Improvement {
    fn from(record: Record) -> Self {
        let Record { id, parent, layers, share, order, rests_on, .. } = record;
        Self { id, parent, layers, share, order, rests_on }
    }
}

/// The improvements among `there` whose doors lie in one of `pages`: one that changes these pages rests on them, but
/// for the one it replaces.
pub fn rests_on(there: &[Record], pages: &[u64], replaces: Option<&str>) -> Vec<String> {
    there
        .iter()
        .filter(|one| one.share > 0 && Some(one.id.as_str()) != replaces)
        .filter(|one| one.edits.iter().any(|edit| Some(&edit.layer) == one.layers.last() && pages.contains(&edit.page)))
        .map(|one| one.id.clone())
        .collect()
}

/// Every record in `directory`, by file name, and each file that cannot be read, with why. No directory is no records.
pub fn all(directory: &Path) -> io::Result<(Vec<Record>, Vec<String>)> {
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Default::default()),
        Err(error) => return Err(error),
    };
    let mut files = entries.map(|entry| Ok(entry?.path())).collect::<io::Result<Vec<_>>>()?;
    files.retain(|file| file.extension().is_some_and(|extension| extension == "json"));
    files.sort();
    let (mut records, mut bad) = (Vec::new(), Vec::new());
    for file in files {
        match fs::read(&file).map_err(|error| error.to_string()).and_then(|bytes| serde_json::from_slice(&bytes).map_err(|error| error.to_string())) {
            Ok(record) => records.push(record),
            Err(why) => bad.push(format!("{}: {why}", file.display())),
        }
    }
    Ok((records, bad))
}

/// Writes the record whole or not at all: a reader never sees half of it.
pub fn keep(directory: &Path, record: &Record) -> io::Result<()> {
    fs::create_dir_all(directory)?;
    let made = directory.join(format!("{}.new", record.id));
    fs::write(&made, serde_json::to_vec_pretty(record)?)?;
    fs::File::open(&made)?.sync_all()?;
    fs::rename(made, directory.join(format!("{}.json", record.id)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_every_processor_has_counts() {
        let cpuinfo = "flags\t\t: fpu avx2 sha_ni\nvmx flags\t: avx2 other\n\nflags\t\t: fpu avx2\n";
        assert_eq!(in_all(cpuinfo).into_iter().collect::<Vec<_>>(), ["avx2", "fpu"]);
        assert!(in_all("").is_empty());
    }

    #[test]
    fn a_kept_record_is_read_back_and_a_broken_one_is_told_not_fatal() {
        let directory = std::env::temp_dir().join(format!("kinship-records-{}", std::process::id()));
        assert_eq!(all(&directory).unwrap(), (vec![], vec![]));
        let record = Record {
            id: "adler-1".into(),
            function: Function { file: "/usr/lib/libz.so.1".into(), name: "adler32_z".into(), build_id: "ab12".into() },
            parent: "base".into(),
            size: 1 << 30,
            layers: vec!["code".into(), "door".into()],
            share: 5,
            order: 1,
            rests_on: vec![],
            replaces: None,
            edits: vec![PageEdit { layer: "door".into(), page: 7, offset: 16, old: vec![0xf3, 0x0f], new: vec![0xeb, 0x10] }],
            stones: vec![],
            needs: vec!["avx2".into()],
            author: "a person".into(),
        };
        assert_eq!(rests_on(std::slice::from_ref(&record), &[7, 9], None), ["adler-1"]);
        assert!(rests_on(std::slice::from_ref(&record), &[7], Some("adler-1")).is_empty());
        assert!(rests_on(std::slice::from_ref(&record), &[8], None).is_empty());
        keep(&directory, &record).unwrap();
        fs::write(directory.join("broken.json"), "{").unwrap();
        let (records, bad) = all(&directory).unwrap();
        fs::remove_dir_all(&directory).unwrap();
        assert_eq!(records, vec![record]);
        assert!(bad.len() == 1 && bad[0].contains("broken.json"), "{bad:?}");
    }
}
