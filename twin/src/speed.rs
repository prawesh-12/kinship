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

use std::time::{Duration, Instant};

use anyhow::bail;
use kvm_ioctls::Kvm;

use crate::machine::{self, Limits, Stop};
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

/// Build the `State` modified to start at `loop_va` for `iterations` repetitions.
fn loop_state(base: &State, loop_va: u64, iterations: u64) -> anyhow::Result<State> {
    let orig = base.regs()?;
    let mut regs = orig;
    regs.r12 = orig.rdi;
    regs.r13 = orig.rsi;
    regs.r14 = orig.rdx;
    regs.r15 = orig.rcx;
    regs.rbx = orig.r8;
    regs.rbp = iterations;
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

fn run_iterations(
    kvm: &Kvm,
    base_state: &State,
    mem_size: u64,
    loop_va: u64,
    iterations: u64,
    tape: &mut Tape<'_>,
    puts: &[Put],
    limits: &Limits,
) -> anyhow::Result<Duration> {
    let state = loop_state(base_state, loop_va, iterations)?;
    let bp = loop_va + LOOP_STUB_LEN as u64;
    let mut mem = OnDemand::new(mem_size)?;
    let start = Instant::now();
    let ran = machine::run_on_demand(kvm, &mut mem, &state, bp, tape, puts, limits)?;
    let elapsed = start.elapsed();
    if !matches!(ran.stop, Stop::Returned) {
        bail!("speed run did not return: {:?}", ran.stop);
    }
    Ok(elapsed)
}

/// Measure nanoseconds per call of a single version in a fresh twin using on-demand memory.
///
/// Requires a `repeatable` function with at most 5 integer/pointer arguments.
/// Inserts the 25-byte loop stub at `(loop_pfn, loop_off)` corresponding to `loop_va`.
#[allow(clippy::too_many_arguments)]
pub fn measure_ns(
    kvm: &Kvm,
    base_state: &State,
    mem_size: u64,
    entry_va: u64,
    loop_va: u64,
    loop_pfn: u64,
    loop_off: usize,
    tape: &mut Tape<'_>,
    base_puts: &[Put],
    limits: &Limits,
) -> anyhow::Result<f64> {
    if loop_off + LOOP_STUB_LEN > PAGE_SIZE {
        bail!("loop stub at offset {loop_off} crosses page boundary");
    }
    let stub = assemble_loop_stub(loop_va, entry_va)?;
    let mut puts = base_puts.to_vec();
    puts.push(Put {
        page: loop_pfn,
        offset: loop_off,
        bytes: stub.to_vec(),
    });

    // Warm-up run (1 call) brings all required pages onto the tape.
    let one = run_iterations(kvm, base_state, mem_size, loop_va, 1, tape, &puts, limits)?;
    let one_ns = one.as_nanos().max(1) as f64;

    // Pick iteration count targeting ~0.5 ms per run.
    let target_ns = 500_000.0;
    let iters = ((target_ns / one_ns).clamp(4.0, 200_000.0)) as u64;

    let mut best_one = one;
    let mut best_many = Duration::MAX;
    for _ in 0..7 {
        let d = run_iterations(kvm, base_state, mem_size, loop_va, iters, tape, &puts, limits)?;
        if d < best_many {
            best_many = d;
        }
    }
    for _ in 0..2 {
        let d = run_iterations(kvm, base_state, mem_size, loop_va, 1, tape, &puts, limits)?;
        if d < best_one {
            best_one = d;
        }
    }

    let net_ns = best_many.saturating_sub(best_one).as_nanos() as f64;
    Ok(net_ns / (iters - 1) as f64)
}
