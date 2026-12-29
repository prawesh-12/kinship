//! How long one call takes: a loop inside a fresh twin, in a page of the library that the call never touches.
//!
//! The loop puts back what a call changes, sets the arguments, calls, and counts:
//!   mov rdi, <where>; mov rax, [rip + kept]; mov [rdi + n], rax ...
//!   mov rdi, r12; mov rsi, r13; mov rdx, r14; mov rcx, r15; mov r8, rbx
//!   call entry; dec rbp; jnz loop
//!   <- breakpoint

use anyhow::{Context, ensure};
use kvm_ioctls::Kvm;

use crate::machine::{self, Limits};
use crate::memory::OnDemand;
use crate::pages::{PAGE_SIZE, Put, Tape};
use crate::state::State;
use crate::walk;

/// Bytes that a call changes, at an address of the program, and what they were before it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kept {
    pub address: u64,
    pub bytes: Vec<u8>,
}

/// `length` bytes of the program's memory.
pub fn read(tape: &mut Tape<'_>, state: &State, address: u64, length: usize) -> anyhow::Result<Vec<u8>> {
    let sregs = state.sregs()?;
    let mut bytes = Vec::with_capacity(length);
    while bytes.len() < length {
        let at = address.wrapping_add(bytes.len() as u64);
        let offset = (at % PAGE_SIZE as u64) as usize;
        let page = walk::translate(|page| tape.copy_page(page).ok().flatten(), sregs.cr3, sregs.cr4, at);
        let page = tape.copy_page(page.context("what the card says a call changes is not in memory")?)?;
        let page = page.context("what the card says a call changes is not in memory")?;
        bytes.extend_from_slice(&page[offset..PAGE_SIZE.min(offset + length - bytes.len())]);
    }
    Ok(bytes)
}

/// The page of the loop, which begins at its start, and where in it the breakpoint belongs.
pub fn assemble(loop_va: u64, entry_va: u64, kept: &[Kept]) -> anyhow::Result<(Vec<u8>, usize)> {
    let mut code = Vec::new();
    // Where the code reads a value: filled in when it is known where the values lie.
    let mut reads = Vec::new();
    let mut values = Vec::new();
    for one in kept {
        ensure!(one.bytes.len() % 4 == 0, "a card's changes come in steps of 4 bytes");
        code.extend_from_slice(&[0x48, 0xbf]); // mov rdi, imm64
        code.extend_from_slice(&one.address.to_le_bytes());
        for (number, value) in one.bytes.chunks(8).enumerate() {
            let wide: &[u8] = if value.len() == 8 { &[0x48] } else { &[] };
            code.extend_from_slice(wide);
            code.extend_from_slice(&[0x8b, 0x05]); // mov rax, [rip + disp32]
            reads.push((code.len(), values.len()));
            code.extend_from_slice(&[0; 4]);
            code.extend_from_slice(wide);
            code.extend_from_slice(&[0x89, 0x87]); // mov [rdi + disp32], rax
            code.extend_from_slice(&(number as u32 * 8).to_le_bytes());
            values.extend_from_slice(value);
        }
    }
    code.extend_from_slice(&[0x4c, 0x89, 0xe7]); // mov rdi, r12
    code.extend_from_slice(&[0x4c, 0x89, 0xee]); // mov rsi, r13
    code.extend_from_slice(&[0x4c, 0x89, 0xf2]); // mov rdx, r14
    code.extend_from_slice(&[0x4c, 0x89, 0xf9]); // mov rcx, r15
    code.extend_from_slice(&[0x49, 0x89, 0xd8]); // mov r8, rbx
    code.push(0xe8); // call rel32
    let far = entry_va as i128 - (loop_va + code.len() as u64 + 4) as i128;
    let far = i32::try_from(far).with_context(|| format!("entry {entry_va:#x} is too far from the loop at {loop_va:#x}"))?;
    code.extend_from_slice(&far.to_le_bytes());
    code.extend_from_slice(&[0x48, 0xff, 0xcd]); // dec rbp
    code.extend_from_slice(&[0x0f, 0x85]); // jnz loop
    let back = -(code.len() as i32 + 4);
    code.extend_from_slice(&back.to_le_bytes());
    let end = code.len();
    let from = PAGE_SIZE - values.len().min(PAGE_SIZE);
    ensure!(end < from, "a call changes more than the timing loop has room for");
    for (at, value) in reads {
        code[at..at + 4].copy_from_slice(&((from + value - at - 4) as i32).to_le_bytes());
    }
    code.resize(from, 0xcc);
    code.extend_from_slice(&values);
    Ok((code, end))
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

    Ok(base.with_regs(&regs))
}

/// Where the loop goes, and what it calls.
#[derive(Debug, Clone, Copy)]
pub struct LoopPlace {
    pub entry_va: u64,
    /// The beginning of a page.
    pub loop_va: u64,
    /// The same page in the machine's memory. Nothing in it may be needed by the call.
    pub page: u64,
}

/// Nanoseconds per call of each of `versions`, given with how far behind the entry each begins. They take turns, so
/// that a slow moment of the computer hits all.
///
/// Only for a function that does the same when it is called again after `kept` is put back, with at most five integer or
/// pointer arguments.
pub fn measure(
    state: &State,
    memory: u64,
    place: LoopPlace,
    tape: &mut Tape<'_>,
    versions: &[(Vec<Put>, i64)],
    kept: &[Kept],
    limits: &Limits,
) -> anyhow::Result<Vec<f64>> {
    let mut end = 0;
    let versions: Vec<Vec<Put>> = versions
        .iter()
        .map(|(puts, begins)| {
            let (page, stop) = assemble(place.loop_va, place.entry_va.wrapping_add_signed(*begins), kept)?;
            end = place.loop_va + stop as u64;
            let mut puts = puts.clone();
            puts.push(Put { page: place.page, offset: 0, bytes: page });
            Ok(puts)
        })
        .collect::<anyhow::Result<_>>()?;
    let kvm = Kvm::new()?;
    let state = loop_state(state, place.loop_va)?;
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
