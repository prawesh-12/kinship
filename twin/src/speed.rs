//! Loop-based micro-benchmark inside a fresh twin VM.
//!
//! Inserts a 25-byte loop stub into the library's free room after the new code:
//!   mov rdi, r12
//!   mov rsi, r13
//!   mov rdx, r14
//!   mov rcx, r15
//!   mov r8,  rbx
//!   call entry
//!   dec rbp
//!   jnz loop
//!   <- breakpoint at loop + 25

use anyhow::{bail, ensure};
use kvm_ioctls::Kvm;

use crate::machine::{self, Limits};
use crate::memory::OnDemand;
use crate::pages::{PAGE_SIZE, Put, Tape};
use crate::state::State;

pub const LOOP_STUB_LEN: usize = 25;

/// Assemble the 25-byte loop stub calling `entry_va` from `loop_va`.
pub fn assemble_loop_stub(loop_va: u64, entry_va: u64) -> anyhow::Result<[u8; LOOP_STUB_LEN]> {
    let call_next = loop_va + 20;
    let rel = entry_va as i128 - call_next as i128;
    let disp = i32::try_from(rel)
        .map_err(|_| anyhow::anyhow!("entry {entry_va:#x} too far from loop {loop_va:#x}"))?;

    let mut code = [0u8; LOOP_STUB_LEN];
    code[0..3].copy_from_slice(&[0x4c, 0x89, 0xe7]); // mov rdi, r12
    code[3..6].copy_from_slice(&[0x4c, 0x89, 0xee]); // mov rsi, r13
    code[6..9].copy_from_slice(&[0x4c, 0x89, 0xf2]); // mov rdx, r14
    code[9..12].copy_from_slice(&[0x4c, 0x89, 0xf9]); // mov rcx, r15
    code[12..15].copy_from_slice(&[0x49, 0x89, 0xd8]); // mov r8, rbx
    code[15] = 0xe8; // call rel32
    code[16..20].copy_from_slice(&disp.to_le_bytes());
    code[20..23].copy_from_slice(&[0x48, 0xff, 0xcd]); // dec rbp
    code[23..25].copy_from_slice(&[0x75, 0xe7]); // jnz loop (-25)
    Ok(code)
}

/// `base` as the loop at `loop_va` begins: its arguments where the call does not change them.
fn loop_state(base: &State, loop_va: u64) -> anyhow::Result<State> {
    let orig = base.regs()?;
    let mut regs = orig;
    regs.r12 = orig.rdi;
    regs.r13 = orig.rsi;
    regs.r14 = orig.rdx;
    regs.r15 = orig.rcx;
    regs.rbx = orig.r8;
    regs.rip = loop_va;
    regs.rsp = orig.rsp.wrapping_add(8);

    // SAFETY: `kvm_regs` is a plain C struct copied to bytes.
    let regs_bytes = unsafe {
        std::slice::from_raw_parts(
            (&regs as *const kvm_bindings::kvm_regs).cast::<u8>(),
            size_of::<kvm_bindings::kvm_regs>(),
        )
        .to_vec()
    };

    let mut cloned = base.clone();
    cloned.regs = regs_bytes;
    Ok(cloned)
}

/// Where the loop goes, and what it calls.
#[derive(Debug, Clone, Copy)]
pub struct LoopPlace {
    pub entry_va: u64,
    pub loop_va: u64,
    /// The same place in the machine's memory.
    pub page: u64,
    pub offset: usize,
}

/// Nanoseconds per call of each of `versions`, which take turns, so that a slow moment of the computer hits all.
///
/// Only for a function that does the same when it is called again, with at most five integer or pointer arguments.
/// The [`LOOP_STUB_LEN`] bytes at `place` must be free in every version.
pub fn measure(
    state: &State,
    memory: u64,
    place: LoopPlace,
    tape: &mut Tape<'_>,
    versions: &[Vec<Put>],
    limits: &Limits,
) -> anyhow::Result<Vec<f64>> {
    // One byte more: the end of the loop is a breakpoint, and must lie in the same page.
    if place.offset + LOOP_STUB_LEN >= PAGE_SIZE {
        bail!("the timing loop at {} crosses its page", place.offset);
    }
    let stub = assemble_loop_stub(place.loop_va, place.entry_va)?;
    let versions: Vec<Vec<Put>> = versions
        .iter()
        .map(|puts| {
            let mut puts = puts.clone();
            puts.push(Put { page: place.page, offset: place.offset, bytes: stub.to_vec() });
            puts
        })
        .collect();
    let kvm = Kvm::new()?;
    let state = loop_state(state, place.loop_va)?;
    let end = place.loop_va + LOOP_STUB_LEN as u64;
    let mut best = vec![f64::INFINITY; versions.len()];
    for _ in 0..3 {
        for (puts, best) in versions.iter().zip(&mut best) {
            let mut mem = OnDemand::new(memory)?;
            let took = machine::time_loop_on_demand(&kvm, &mut mem, &state, end, tape, puts, limits)?;
            *best = best.min(took);
        }
    }
    ensure!(best.iter().all(|took| *took > 0.0), "a call is too short to be timed");
    Ok(best)
}
