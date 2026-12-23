//! Library coverage survey (`kinship survey FILE...`).
//! Estimates how many exported functions in ELF libraries qualify for a door,
//! have free room, look judgeable (no syscall/indirect call), and have a loop.

use std::fs;
use std::path::Path;

use iced_x86::{Decoder, DecoderOptions, FlowControl, Mnemonic};
use kinship_plan::door;
use serde::Serialize;

use crate::library::Library;

#[derive(Debug, Clone, Serialize)]
pub struct LibrarySurvey {
    pub file: String,
    pub total_functions: usize,
    pub can_have_door: usize,
    pub judgeable_estimate: usize,
    pub worth_it: usize,
    pub room_bytes: usize,
}

fn inspect_code(code: &[u8]) -> (bool, bool) {
    let mut decoder = Decoder::with_ip(64, code, 0, DecoderOptions::NONE);
    let mut judgeable = true;
    let mut has_loop = false;

    while decoder.can_decode() {
        let instr = decoder.decode();
        let m = instr.mnemonic();
        if matches!(
            m,
            Mnemonic::Syscall
                | Mnemonic::Sysenter
                | Mnemonic::Int
                | Mnemonic::Cpuid
                | Mnemonic::Rdtsc
                | Mnemonic::Rdtscp
                | Mnemonic::In
                | Mnemonic::Out
        ) || instr.is_privileged()
        {
            judgeable = false;
        }
        match instr.flow_control() {
            FlowControl::IndirectBranch | FlowControl::IndirectCall => {
                judgeable = false;
            }
            FlowControl::ConditionalBranch | FlowControl::UnconditionalBranch => {
                if instr.near_branch_target() < instr.ip() {
                    has_loop = true;
                }
            }
            _ => {}
        }
    }

    (judgeable, has_loop)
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

    for func in &lib.functions {
        let entry = (func.address - lib.code.address) as usize;
        let f_end = (entry + func.size as usize).min(seg.len());
        if entry >= seg.len() {
            continue;
        }

        let has_door = door::room(&seg, end, dummy.len())
            .is_some_and(|free| door::redirect(&seg, entry, free, &dummy).is_ok());
        if has_door {
            can_have_door += 1;
        }

        let (judgeable, has_loop) = inspect_code(&seg[entry..f_end]);
        if has_door && judgeable {
            judgeable_estimate += 1;
        }
        if has_door && judgeable && has_loop && func.size >= 64 && func.size <= 4096 {
            worth_it += 1;
        }
    }

    Ok(LibrarySurvey {
        file: path.display().to_string(),
        total_functions: lib.functions.len(),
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
    lines.push("note: judgeable is a static estimate (no indirect calls/syscalls inside function body)".into());
    lines.join("\n")
}
