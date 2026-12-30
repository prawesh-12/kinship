//! Measures how long one call takes, with a loop inside a fresh twin. The loop is in a library page that the call never
//! uses.
//!
//! Each pass restores what the call changed, sets the arguments, calls the function, and counts down:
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

/// Bytes that a call changes, at an address in the program, with their values from before the call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kept {
    pub address: u64,
    pub bytes: Vec<u8>,
}

/// Reads `length` bytes of the program's memory.
pub fn read(tape: &mut Tape<'_>, state: &State, address: u64, length: usize) -> anyhow::Result<Vec<u8>> {
    let sregs = state.sregs()?;
    let mut bytes = Vec::with_capacity(length);
    while bytes.len() < length {
        let at = address.wrapping_add(bytes.len() as u64);
        let offset = (at % PAGE_SIZE as u64) as usize;
        let page = walk::translate(|page| tape.copy_page(page).ok().flatten(), sregs.cr3, sregs.cr4, at);
        let page = tape.copy_page(page.context("the data listed under \"changes\" in the card is not in memory")?)?;
        let page = page.context("the data listed under \"changes\" in the card is not in memory")?;
        bytes.extend_from_slice(&page[offset..PAGE_SIZE.min(offset + length - bytes.len())]);
    }
    Ok(bytes)
}

/// Builds the page that holds the loop, and returns it with the offset of the breakpoint. The loop starts at the
/// beginning of the page.
pub fn assemble(loop_va: u64, entry_va: u64, kept: &[Kept]) -> anyhow::Result<(Vec<u8>, usize)> {
    let mut code = Vec::new();
    // The places where the code loads a value. They are filled in once the addresses of the values are known.
    let mut reads = Vec::new();
    let mut values = Vec::new();
    for one in kept {
        ensure!(one.bytes.len() % 4 == 0, "the size of each entry under \"changes\" in the card must be a multiple of 4 bytes");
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
    ensure!(end < from, "the data listed under \"changes\" in the card is too large for the timing loop");
    for (at, value) in reads {
        code[at..at + 4].copy_from_slice(&((from + value - at - 4) as i32).to_le_bytes());
    }
    code.resize(from, 0xcc);
    code.extend_from_slice(&values);
    Ok((code, end))
}

/// `base` with the registers set for the start of the loop at `loop_va`. The arguments are kept in registers that a
/// call preserves.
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

/// Where the loop goes and what it calls.
#[derive(Debug, Clone, Copy)]
pub struct LoopPlace {
    pub entry_va: u64,
    /// Address of the start of a page.
    pub loop_va: u64,
    /// The same page in the machine's memory. The call must not need anything in it.
    pub page: u64,
}

/// Measures each of `versions` in nanoseconds per call. Each version is given by its offset from the function's entry.
/// The versions take turns, so a slow moment of the computer affects all of them.
///
/// This works only for a function that does the same thing again once `kept` is restored, and that has at most five
/// integer or pointer arguments.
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
    ensure!(best.iter().all(|took| *took > 0.0), "the call is too short to be timed");
    Ok(best)
}
