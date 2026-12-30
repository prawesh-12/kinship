//! ELF library inspection and function card definitions.

use std::collections::BTreeSet;

use anyhow::{Context, bail, ensure};
use iced_x86::{Code, Decoder, DecoderOptions};
use kinship_plan::door;
use object::{Object, ObjectSection, ObjectSegment, ObjectSymbol, SegmentFlags, SymbolKind};
use serde::{Deserialize, Serialize};

/// Function metadata card (`kinship/functions/<lib>/<fn>/card.json`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Card {
    pub file: String,
    pub name: String,
    pub signature: String,
    pub arguments: usize,
    #[serde(default)]
    pub size_argument: Option<usize>,
    pub returns: String,
    /// Whether a second call does the same thing once `changes` is restored. Only then can the function be timed.
    pub repeatable: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub changes: Vec<Changes>,
    pub about: String,
    /// The build ID that this card is valid for. Required for a function without a name, because it is identified by
    /// its offset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build_id: Option<String>,
}

/// Bytes that a call both reads and changes, so that the next call would behave differently.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Changes {
    /// The bytes are in the memory that this argument points to,
    pub argument: usize,
    /// or in the memory that a pointer at this offset of that memory points to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pointer_at: Option<u64>,
    pub bytes: usize,
}

impl Card {
    pub fn load(path: &std::path::Path) -> anyhow::Result<Self> {
        let raw = std::fs::read_to_string(path)
            .with_context(|| format!("reading card {}", path.display()))?;
        let card: Self = serde_json::from_str(&raw)
            .with_context(|| format!("cannot parse the card {}. Is every \"?\" filled in?", path.display()))?;
        ensure!(
            card.build_id.is_some() || !card.name.starts_with(UNNAMED),
            "card {}: {} is an offset in one build of the library, so the card needs a build_id",
            path.display(),
            card.name
        );
        Ok(card)
    }

    /// The same function in another copy of the file. A machine can have the same program at two paths, as with git.
    pub fn is_about(&self, function: &kinship_plan::record::Function) -> bool {
        self.name == function.name && self.file == function.file
    }

    /// Whether `path`, as mapped by a running program, is this card's library. Programs show the file behind the link
    /// `libz.so.1`, which is `libz.so.1.3.1`.
    pub fn is_file(&self, path: &str) -> bool {
        is_library(&self.file, path)
    }
}

pub fn is_library(named: &str, path: &str) -> bool {
    path.strip_prefix(named).is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
}

/// Prefix for a function without a name in the library. The offset of its entry in the file follows.
pub const UNNAMED: &str = "at_";

#[derive(Debug, Clone)]
pub struct Segment {
    pub file: u64,
    pub address: u64,
    pub size: u64,
}

#[derive(Debug, Clone)]
pub struct Function {
    pub name: String,
    pub address: u64,
    pub size: u64,
}

/// Parsed ELF shared library: executable segment, build ID, and text symbols.
pub struct Library {
    pub bytes: Vec<u8>,
    pub code: Segment,
    pub build_id: String,
    pub functions: Vec<Function>,
}

fn strip_symbol_version(name: &str) -> &str {
    name.split('@').next().unwrap_or(name)
}

/// The start and length of each function, from the table for stack unwinding (`.eh_frame_hdr`). It also covers the many
/// functions that have no name in a shipped library. Empty if the table is not in the format that GCC and Clang write.
fn unwound(file: &object::File<'_>) -> Vec<(u64, u64)> {
    let section = |name: &str| {
        let found = file.section_by_name(name)?;
        Some((found.address(), found.data().ok()?))
    };
    let (Some((at, table)), Some((frames_at, frames))) = (section(".eh_frame_hdr"), section(".eh_frame")) else {
        return Vec::new();
    };
    let word = |bytes: &[u8], at: usize| Some(i32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?));
    // Version 1. Each address is 4 bytes, relative to the table. The number of entries is 4 bytes.
    if table.get(..4) != Some(&[1, 0x1b, 0x03, 0x3b]) {
        return Vec::new();
    }
    let count = word(table, 8).unwrap_or(0).max(0) as usize;
    let entry = |number: usize| {
        let begins = at.checked_add_signed(i64::from(word(table, 12 + number * 8)?))?;
        let frame = at.checked_add_signed(i64::from(word(table, 16 + number * 8)?))?.checked_sub(frames_at)? as usize;
        // Length, offset of the common entry, start of the function, and its size.
        Some((begins, word(frames, frame + 12)? as u32 as u64))
    };
    (0..count).map_while(entry).collect()
}

impl Library {
    pub fn parse(bytes: Vec<u8>) -> anyhow::Result<Self> {
        let file = object::File::parse(bytes.as_slice()).context("parsing ELF library")?;

        let code_seg = file
            .segments()
            .find(|seg| matches!(seg.flags(), SegmentFlags::Elf { p_flags, .. } if p_flags.0 & 1 != 0))
            .context("the library has no executable segment")?;

        let (file_off, _file_len) = code_seg.file_range();
        let code = Segment {
            file: file_off,
            address: code_seg.address(),
            size: code_seg.size(),
        };

        let build_id = file
            .build_id()?
            .map(|id| id.iter().map(|b| format!("{b:02x}")).collect::<String>())
            .unwrap_or_default();

        let code_end = code.address + code.size;
        let mut functions = Vec::new();
        for sym in file.dynamic_symbols().chain(file.symbols()) {
            if sym.kind() != SymbolKind::Text || sym.size() == 0 {
                continue;
            }
            let addr = sym.address();
            if addr < code.address || addr >= code_end {
                continue;
            }
            let Ok(raw_name) = sym.name() else { continue };
            let name = strip_symbol_version(raw_name).to_string();
            if name.is_empty() {
                continue;
            }
            functions.push(Function {
                name,
                address: addr,
                size: sym.size(),
            });
        }
        for (address, size) in unwound(&file) {
            let inside = (code.address..code_end).contains(&address);
            if inside && size > 0 && !functions.iter().any(|named| named.address == address) {
                functions.push(Function { name: format!("{UNNAMED}{:x}", address - code.address + code.file), address, size });
            }
        }
        functions.sort_by(|a, b| a.address.cmp(&b.address).then(a.name.cmp(&b.name)));
        functions.dedup_by(|a, b| a.address == b.address && a.name == b.name);

        Ok(Self {
            bytes,
            code,
            build_id,
            functions,
        })
    }

    /// Look up a function by exact name. On failure, suggest nearby names.
    pub fn function(&self, name: &str) -> anyhow::Result<&Function> {
        if let Some(f) = self.functions.iter().find(|f| f.name == name) {
            return Ok(f);
        }
        let mut hints: Vec<&str> = self
            .functions
            .iter()
            .filter(|f| f.name.contains(name) || name.contains(&f.name))
            .map(|f| f.name.as_str())
            .take(5)
            .collect();
        if hints.is_empty() {
            hints = self.functions.iter().map(|f| f.name.as_str()).take(5).collect();
        }
        bail!("there is no function '{name}'. Similar names: {}", hints.join(", "))
    }

    /// Find the function containing `file_offset`, if any.
    pub fn function_at_offset(&self, file_offset: u64) -> Option<&Function> {
        if file_offset < self.code.file {
            return None;
        }
        let addr = file_offset - self.code.file + self.code.address;
        self.functions
            .iter()
            .find(|f| addr >= f.address && addr < f.address + f.size)
    }

    /// The offsets of all plain calls and jumps to `function`. Each function is decoded from its start, so data is
    /// never mistaken for a call.
    pub fn calls_to(&self, function: &Function) -> anyhow::Result<Vec<usize>> {
        let code = self.segment_bytes()?;
        let mut calls = BTreeSet::new();
        for one in &self.functions {
            let from = (one.address - self.code.address) as usize;
            let Some(bytes) = code.get(from..from + one.size as usize) else { continue };
            let mut decoder = Decoder::with_ip(64, bytes, one.address, DecoderOptions::NONE);
            for found in &mut decoder {
                let plain = matches!(found.code(), Code::Call_rel32_64 | Code::Jmp_rel32_64) && found.len() == 5;
                let at = (found.ip() - self.code.address) as usize;
                if plain && found.near_branch_target() == function.address && door::fits_a_page(at, 5) {
                    calls.insert(at);
                }
            }
        }
        Ok(calls.into_iter().collect())
    }

    /// Convert a virtual address within the executable segment into a file offset.
    pub fn file_offset(&self, address: u64) -> u64 {
        address - self.code.address + self.code.file
    }

    /// Copy of the executable segment rounded up to the next 4 KiB page boundary.
    pub fn segment_bytes(&self) -> anyhow::Result<Vec<u8>> {
        let start = self.code.file as usize;
        ensure!(start <= self.bytes.len(), "the code segment starts after the end of the file");
        let len = (self.code.size as usize).div_ceil(4096) * 4096;
        let mut out = vec![0u8; len];
        let avail = (self.bytes.len() - start).min(len);
        out[..avail].copy_from_slice(&self.bytes[start..start + avail]);
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::{Library, UNNAMED, is_library};

    #[test]
    fn functions_without_a_name_are_found_by_the_table_for_unwinding() {
        // Every library on this computer should contain both kinds.
        let Ok(bytes) = std::fs::read("/usr/lib/x86_64-linux-gnu/libz.so.1") else { return };
        let library = Library::parse(bytes).unwrap();
        let unnamed: Vec<_> = library.functions.iter().filter(|one| one.name.starts_with(UNNAMED)).collect();
        assert!(!unnamed.is_empty());
        for one in unnamed {
            let offset = library.file_offset(one.address);
            assert_eq!(one.name, format!("{UNNAMED}{offset:x}"));
            assert_eq!(library.function_at_offset(offset + one.size - 1).unwrap().name, one.name);
        }
    }

    #[test]
    fn a_library_is_known_by_the_file_its_link_leads_to() {
        assert!(is_library("/usr/lib/libz.so.1", "/usr/lib/libz.so.1"));
        assert!(is_library("/usr/lib/libz.so.1", "/usr/lib/libz.so.1.3.1"));
        assert!(!is_library("/usr/lib/libz.so.1", "/usr/lib/libz.so.12"));
        assert!(!is_library("/usr/lib/libz.so.1", "/usr/lib/libzstd.so.1"));
    }
}
