//! Page sources, patching (`Put`), and memoizing `Tape` so all twins see identical memory.

use std::collections::BTreeMap;
use std::fs::File;
use std::os::unix::fs::FileExt;
use std::path::Path;

use anyhow::Context;

pub const PAGE_SIZE: usize = 4096;
pub type Page = Box<[u8; PAGE_SIZE]>;

/// Source of 4 KiB guest physical pages. `Ok(None)` means the source lacks that page.
pub trait Source {
    fn page(&mut self, number: u64) -> anyhow::Result<Option<Page>>;
}

/// Bytes to overwrite inside a single physical page before a twin executes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Put {
    pub page: u64,
    pub offset: usize,
    pub bytes: Vec<u8>,
}

/// Apply all `puts` targeting `number` into `page`.
pub fn apply_puts(number: u64, page: &mut Page, puts: &[Put]) {
    for put in puts {
        if put.page == number {
            let end = put.offset + put.bytes.len();
            if end <= PAGE_SIZE {
                page[put.offset..end].copy_from_slice(&put.bytes);
            }
        }
    }
}

/// A machine's physical memory stored in a flat file (page `n` at offset `n * 4096`).
pub struct RamFile {
    file: File,
    len: u64,
}

impl RamFile {
    pub fn open(path: impl AsRef<Path>) -> anyhow::Result<Self> {
        let path = path.as_ref();
        let file = File::open(path).with_context(|| format!("opening RAM file {}", path.display()))?;
        let len = file.metadata()?.len();
        Ok(Self { file, len })
    }

    pub fn size(&self) -> u64 {
        self.len
    }

    pub fn file(&self) -> &File {
        &self.file
    }
}

impl Source for RamFile {
    fn page(&mut self, number: u64) -> anyhow::Result<Option<Page>> {
        let offset = number.saturating_mul(PAGE_SIZE as u64);
        if offset.saturating_add(PAGE_SIZE as u64) > self.len {
            return Ok(None);
        }
        let mut page = Box::new([0u8; PAGE_SIZE]);
        self.file.read_exact_at(page.as_mut(), offset)?;
        Ok(Some(page))
    }
}

/// Memoizes every page read from a `Source` so all twins of one call observe identical bytes.
pub struct Tape<'a> {
    source: &'a mut dyn Source,
    pages: BTreeMap<u64, Option<Page>>,
}

impl<'a> Tape<'a> {
    pub fn new(source: &'a mut dyn Source) -> Self {
        Self {
            source,
            pages: BTreeMap::new(),
        }
    }

    /// Return page `number` from cache, or fetch and store it (including `None`).
    pub fn page(&mut self, number: u64) -> anyhow::Result<Option<&Page>> {
        if !self.pages.contains_key(&number) {
            let fetched = self.source.page(number)?;
            self.pages.insert(number, fetched);
        }
        Ok(self.pages.get(&number).and_then(Option::as_ref))
    }

    /// Clone a page from the tape if present.
    pub fn copy_page(&mut self, number: u64) -> anyhow::Result<Option<Page>> {
        Ok(self.page(number)?.cloned())
    }

    /// All cached pages that were present in the source.
    pub fn recorded(&self) -> impl Iterator<Item = (u64, &Page)> {
        self.pages
            .iter()
            .filter_map(|(num, page)| page.as_ref().map(|p| (*num, p)))
    }

    pub fn len(&self) -> usize {
        self.pages.len()
    }

    pub fn is_empty(&self) -> bool {
        self.pages.is_empty()
    }
}
