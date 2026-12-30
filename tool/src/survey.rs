//! Library coverage survey (`kinship survey FILE...`).
//! Estimates how many exported functions in ELF libraries qualify for a door,
//! have free room, look judgeable (no syscall/indirect call), and have a loop.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use iced_x86::{Decoder, DecoderOptions, FlowControl, Mnemonic};
use kinship_plan::door;
use serde::Serialize;

use crate::library::{Library, UNNAMED};

#[derive(Debug, Clone, Serialize)]
pub struct LibrarySurvey {
    pub file: String,
    pub total_functions: usize,
    pub can_have_door: usize,
    pub judgeable_estimate: usize,
    pub worth_it: usize,
    pub room_bytes: usize,
}

/// What one function does, judged by its instructions alone.
struct Seen {
    /// The function has nothing that a twin cannot run: no system calls, and no jumps or calls to addresses that are
    /// known only at run time.
    simple: bool,
    has_loop: bool,
    /// The addresses it calls or jumps to.
    leads_to: Vec<u64>,
}

fn look(code: &[u8], address: u64) -> Seen {
    let mut decoder = Decoder::with_ip(64, code, address, DecoderOptions::NONE);
    let mut seen = Seen { simple: true, has_loop: false, leads_to: Vec::new() };
    let own = address..address + code.len() as u64;
    while decoder.can_decode() {
        let instr = decoder.decode();
        let forbidden = matches!(
            instr.mnemonic(),
            Mnemonic::INVALID
                | Mnemonic::Syscall
                | Mnemonic::Sysenter
                | Mnemonic::Int
                | Mnemonic::Cpuid
                | Mnemonic::Rdtsc
                | Mnemonic::Rdtscp
                | Mnemonic::In
                | Mnemonic::Out
        );
        seen.simple &= !forbidden && !instr.is_privileged();
        match instr.flow_control() {
            FlowControl::IndirectBranch | FlowControl::IndirectCall => seen.simple = false,
            FlowControl::ConditionalBranch | FlowControl::UnconditionalBranch | FlowControl::Call => {
                let target = instr.near_branch_target();
                if !own.contains(&target) {
                    seen.leads_to.push(target);
                } else if target < instr.ip() && instr.flow_control() != FlowControl::Call {
                    seen.has_loop = true;
                }
            }
            _ => {}
        }
    }
    seen
}

/// Whether the function at `address` and everything it calls, up to `deep` levels, can run in a twin. A call to an
/// address that is not a named function, such as an entry of the table for other libraries, cannot be followed.
fn can_be_judged(seen: &BTreeMap<u64, Seen>, address: u64, deep: usize) -> bool {
    let Some(one) = seen.get(&address) else { return false };
    one.simple && (one.leads_to.is_empty() || deep > 0 && one.leads_to.iter().all(|to| can_be_judged(seen, *to, deep - 1)))
}

/// Analyze one ELF shared library file.
pub fn survey_file(path: &Path) -> anyhow::Result<LibrarySurvey> {
    let bytes = fs::read(path)?;
    let lib = Library::parse(bytes)?;
    let seg = lib.segment_bytes()?;
    let end = lib.code.size as usize;

    let room_bytes = door::room(&seg, end, 1)
        .map(|off| 4096 - (off % 4096))
        .unwrap_or(0);
    let dummy = [0xc3u8; 64];

    let mut can_have_door = 0usize;
    let mut judgeable_estimate = 0usize;
    let mut worth_it = 0usize;

    // Two names for one address are one function.
    let mut functions: BTreeMap<u64, &[u8]> = BTreeMap::new();
    for func in lib.functions.iter().filter(|one| !one.name.starts_with(UNNAMED)) {
        let entry = (func.address - lib.code.address) as usize;
        if let Some(code) = seg.get(entry..entry + func.size as usize) {
            functions.insert(func.address, code);
        }
    }
    let seen: BTreeMap<u64, Seen> = functions.iter().map(|(address, code)| (*address, look(code, *address))).collect();
    let free = door::room(&seg, end, dummy.len());
    for (address, code) in &functions {
        let entry = (address - lib.code.address) as usize;
        if !free.is_some_and(|free| door::redirect(&door::with(&seg, &door::stones(&seg, &[entry])), entry, free, &dummy).is_ok()) {
            continue;
        }
        can_have_door += 1;
        if can_be_judged(&seen, *address, 5) {
            judgeable_estimate += 1;
            worth_it += usize::from((64..=4096).contains(&code.len()) && seen[address].has_loop);
        }
    }

    Ok(LibrarySurvey {
        file: path.display().to_string(),
        total_functions: functions.len(),
        can_have_door,
        judgeable_estimate,
        worth_it,
        room_bytes,
    })
}

pub fn format(results: &[LibrarySurvey]) -> String {
    let mut lines = vec![format!(
        "{:<34} {:>6} {:>6} {:>9} {:>6} {:>6}",
        "library", "total", "door", "judgeable", "worth", "room"
    )];
    for r in results {
        let short = Path::new(&r.file)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(&r.file);
        lines.push(format!(
            "{:<34} {:>6} {:>6} {:>9} {:>6} {:>5}B",
            short, r.total_functions, r.can_have_door, r.judgeable_estimate, r.worth_it, r.room_bytes
        ));
    }
    lines.push("judgeable is an estimate from the instructions: no system calls and no indirect jumps, up to five calls deep".into());
    lines.join("\n")
}
