//! Recorded call file format (`KINCALL1`) for replaying captured calls offline.

use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use anyhow::{Context, bail};
use serde::{Deserialize, Serialize};

use crate::pages::{PAGE_SIZE, Page, Source, Tape};
use crate::state::State;
use crate::walk;

const MAGIC: &[u8; 8] = b"KINCALL1";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CallHeader {
    pub state: State,
    pub memory: u64,
    pub function: String,
    pub build_id: String,
    pub number: u32,
    pub args: Vec<u64>,
}

/// Write a `KINCALL1` call file. Walks all page tables (both halves) onto `tape`
/// before serializing so speculative table walks succeed on replay.
pub fn write_call_file(
    path: impl AsRef<Path>,
    header: &CallHeader,
    tape: &mut Tape<'_>,
) -> anyhow::Result<()> {
    let sregs = header.state.sregs()?;
    walk::walk_tables(
        |pfn| tape.copy_page(pfn).ok().flatten(),
        sregs.cr3,
        sregs.cr4,
    );

    let header_json = serde_json::to_vec(header).context("serializing call header")?;
    let header_len: u32 = header_json
        .len()
        .try_into()
        .context("call header exceeds u32 length")?;

    // The file contains memory of a real machine.
    let mut file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .mode(0o600)
        .open(path.as_ref())
        .with_context(|| format!("creating call file {}", path.as_ref().display()))?;
    file.write_all(MAGIC)?;
    file.write_all(&header_len.to_le_bytes())?;
    file.write_all(&header_json)?;

    for (pfn, page) in tape.recorded() {
        file.write_all(&pfn.to_le_bytes())?;
        file.write_all(page.as_slice())?;
    }
    file.flush()?;
    Ok(())
}

/// In-memory `Source` loaded from a `KINCALL1` call file.
pub struct CallFile {
    pub header: CallHeader,
    pages: BTreeMap<u64, Page>,
}

impl CallFile {
    pub fn read(path: impl AsRef<Path>) -> anyhow::Result<Self> {
        let mut file = File::open(path.as_ref())
            .with_context(|| format!("opening call file {}", path.as_ref().display()))?;
        let mut magic = [0u8; 8];
        file.read_exact(&mut magic).context("reading KINCALL1 magic")?;
        if &magic != MAGIC {
            bail!("invalid call file magic: {magic:?}");
        }

        let mut len_buf = [0u8; 4];
        file.read_exact(&mut len_buf)
            .context("reading header length")?;
        let header_len = u32::from_le_bytes(len_buf) as usize;
        let mut header_json = vec![0u8; header_len];
        file.read_exact(&mut header_json)
            .context("reading call header JSON")?;
        let header: CallHeader =
            serde_json::from_slice(&header_json).context("parsing call header JSON")?;

        let mut pages = BTreeMap::new();
        let mut pfn_buf = [0u8; 8];
        loop {
            match file.read_exact(&mut pfn_buf) {
                Ok(()) => {}
                Err(err) if err.kind() == std::io::ErrorKind::UnexpectedEof => break,
                Err(err) => return Err(err).context("reading page number"),
            }
            let pfn = u64::from_le_bytes(pfn_buf);
            let mut page = Box::new([0u8; PAGE_SIZE]);
            file.read_exact(page.as_mut())
                .context("reading page data")?;
            pages.insert(pfn, page);
        }

        Ok(Self { header, pages })
    }

    pub fn page_count(&self) -> usize {
        self.pages.len()
    }
}

impl Source for CallFile {
    fn page(&mut self, number: u64) -> anyhow::Result<Option<Page>> {
        Ok(self.pages.get(&number).cloned())
    }
}
