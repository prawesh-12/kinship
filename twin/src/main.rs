//! CLI compatible with the C twin runner used by `kinship/twin/lab/lab.py`.
//!
//! Usage:
//!   kinship-twin [--on-demand] <ram_file> <state_file> <return_address> <candidate|- ...>

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;
use std::time::Instant;

use anyhow::{Context, bail};
use kvm_ioctls::Kvm;
use serde::Serialize;

use kinship_twin::compare::{self, Returns};
use kinship_twin::machine::{self, Limits, Stop};
use kinship_twin::memory::{Mapped, Memory, OnDemand};
use kinship_twin::pages::{PAGE_SIZE, Page, Put, RamFile, Source, Tape, apply_puts};
use kinship_twin::state::State;
use kinship_twin::walk;

#[derive(Serialize)]
struct RunReport {
    name: String,
    finished: bool,
    exits: [i32; 2],
    registers_differ: bool,
    live_bytes_differ: u64,
    first: String,
    dead_stack_bytes: u64,
    pages_compared: u64,
    physical_pages_differ: u64,
    own_pages: [usize; 2],
    new_us: f64,
    cold_us: f64,
    setup_us: f64,
    compare_us: f64,
}

#[derive(Serialize)]
struct Report {
    runs: Vec<RunReport>,
    old_us: f64,
    old_cold_us: f64,
}

fn stop_code(stop: &Stop) -> i32 {
    match stop {
        Stop::Returned => 5, // KVM_EXIT_DEBUG
        Stop::Time => -libc::EINTR,
        Stop::Device(_) => 6,
        Stop::Missing(_) => -libc::EFAULT,
        Stop::Crashed(_) => 8,
    }
}

fn build_lab_puts(entry_pfn: u64, entry_off: usize, candidate_path: &str) -> anyhow::Result<Vec<Put>> {
    if candidate_path == "-" {
        return Ok(Vec::new());
    }
    let bytes = fs::read(candidate_path)
        .with_context(|| format!("reading candidate {candidate_path}"))?;
    if bytes.is_empty() || bytes.len() > 1000 {
        bail!("candidate {candidate_path} has invalid size {}", bytes.len());
    }
    let disp = (0x800i32) - (entry_off as i32) - 5;
    let mut jmp = vec![0xe9u8];
    jmp.extend_from_slice(&disp.to_le_bytes());

    Ok(vec![
        Put {
            page: entry_pfn,
            offset: 0x800,
            bytes,
        },
        Put {
            page: entry_pfn,
            offset: entry_off,
            bytes: jmp,
        },
    ])
}

fn snapshot_reader(
    mem: &dyn Memory,
    touched: &BTreeSet<u64>,
    puts: &[Put],
) -> impl FnMut(u64) -> Option<Page> + use<> {
    let mut owned = BTreeMap::new();
    for &pfn in touched {
        owned.insert(pfn, Box::new(mem.read_page(pfn)));
    }
    let addr = mem.address() as usize;
    let size = mem.size();
    let puts_owned = puts.to_vec();
    move |pfn: u64| -> Option<Page> {
        if let Some(p) = owned.get(&pfn) {
            return Some(p.clone());
        }
        let off = (pfn as usize).checked_mul(PAGE_SIZE)?;
        if (off + PAGE_SIZE) as u64 > size {
            return None;
        }
        let mut buf = Box::new([0u8; PAGE_SIZE]);
        // SAFETY: off + PAGE_SIZE is within the live mapping owned by `mem`.
        unsafe {
            std::ptr::copy_nonoverlapping((addr + off) as *const u8, buf.as_mut_ptr(), PAGE_SIZE);
        }
        apply_puts(pfn, &mut buf, &puts_owned);
        Some(buf)
    }
}

fn main() -> anyhow::Result<()> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let mut on_demand = false;
    if args.first().map(String::as_str) == Some("--on-demand") {
        on_demand = true;
        args.remove(0);
    }
    if args.len() < 4 {
        bail!("usage: kinship-twin [--on-demand] <ram> <state> <return_addr> <candidate|- ...>");
    }

    let ram_path = &args[0];
    let state_path = &args[1];
    let ret_str = &args[2];
    let candidates = &args[3..];

    let ret_addr = if let Some(hex) = ret_str.strip_prefix("0x").or_else(|| ret_str.strip_prefix("0X")) {
        u64::from_str_radix(hex, 16).with_context(|| format!("invalid return address {ret_str}"))?
    } else {
        ret_str
            .parse::<u64>()
            .with_context(|| format!("invalid return address {ret_str}"))?
    };

    let state_bytes =
        fs::read(state_path).with_context(|| format!("reading state {state_path}"))?;
    let state = State::from_lab(&state_bytes)?;
    let regs = state.regs()?;
    let sregs = state.sregs()?;
    let entry_off = (regs.rip as usize) & (PAGE_SIZE - 1);

    let mut ram = RamFile::open(ram_path)?;
    let ram_size = ram.size();
    let Some(entry_pfn) = walk::translate(
        |pfn| ram.page(pfn).ok().flatten(),
        sregs.cr3,
        sregs.cr4,
        regs.rip,
    ) else {
        println!("{{\"runs\":[]}}");
        return Ok(());
    };

    let kvm = Kvm::new().context("opening /dev/kvm")?;
    let limits = Limits::default();
    let mut runs = Vec::new();
    let old_cold_us;

    if on_demand {
        let mut tape = Tape::new(&mut ram);
        let mut old_mem = OnDemand::new(ram_size)?;
        let old_ran = machine::run_on_demand(&kvm, &mut old_mem, &state, ret_addr, &mut tape, &[], &limits)?;
        let old_touched = old_mem.touched()?;
        old_cold_us = old_ran.elapsed.as_secs_f64() * 1e6;

        let mut old_pages = BTreeMap::new();
        for &pfn in &old_touched {
            old_pages.insert(pfn, Box::new(old_mem.read_page(pfn)));
        }

        for cand in candidates {
            let name = Path::new(cand)
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| cand.clone());
            let puts = build_lab_puts(entry_pfn, entry_off, cand)?;
            let setup_start = Instant::now();
            let mut mem = OnDemand::new(ram_size)?;
            let setup_us = setup_start.elapsed().as_secs_f64() * 1e6;
            let ran = machine::run_on_demand(&kvm, &mut mem, &state, ret_addr, &mut tape, &puts, &limits)?;
            let touched = mem.touched()?;
            let cmp_start = Instant::now();

            let mut new_pages = BTreeMap::new();
            for &pfn in &touched {
                new_pages.insert(pfn, Box::new(mem.read_page(pfn)));
            }
            let mut base = BTreeMap::new();
            for (pfn, page) in tape.recorded() {
                base.insert(pfn, page.clone());
            }

            let finished = matches!(old_ran.stop, Stop::Returned)
                && matches!(ran.stop, Stop::Returned);
            let diff = if finished {
                let puts_c = puts.clone();
                compare::compare(
                    sregs.cr3,
                    sregs.cr4,
                    &old_ran.regs,
                    old_ran.control,
                    &ran.regs,
                    ran.control,
                    Returns::Integer,
                    &old_touched,
                    &touched,
                    |pfn| old_pages.get(&pfn).cloned().or_else(|| base.get(&pfn).cloned()),
                    |pfn| {
                        if let Some(p) = new_pages.get(&pfn) {
                            return Some(p.clone());
                        }
                        let mut p = base.get(&pfn)?.clone();
                        apply_puts(pfn, &mut p, &puts_c);
                        Some(p)
                    },
                    |pfn| base.get(&pfn).cloned(),
                    &puts,
                )
            } else {
                compare::Diff {
                    register: None,
                    bytes: 0,
                    first: None,
                    dead_stack_bytes: 0,
                    kernel_pages: 0,
                    pages_compared: 0,
                }
            };
            let compare_us = cmp_start.elapsed().as_secs_f64() * 1e6;
            runs.push(RunReport {
                name,
                finished,
                exits: [stop_code(&old_ran.stop), stop_code(&ran.stop)],
                registers_differ: diff.register.is_some(),
                live_bytes_differ: diff.bytes,
                first: format!("{:#x}", diff.first.unwrap_or(0)),
                dead_stack_bytes: diff.dead_stack_bytes,
                pages_compared: diff.pages_compared,
                physical_pages_differ: diff.kernel_pages,
                own_pages: [old_touched.len(), touched.len()],
                new_us: ran.elapsed.as_secs_f64() * 1e6,
                cold_us: ran.elapsed.as_secs_f64() * 1e6,
                setup_us,
                compare_us,
            });
        }
    } else {
        let old_mem = Mapped::new(ram.file(), ram_size, &[])?;
        let old_ran = machine::run_mapped(&kvm, &old_mem, &state, ret_addr, &limits)?;
        let old_touched = old_mem.touched()?;
        old_cold_us = old_ran.elapsed.as_secs_f64() * 1e6;

        for cand in candidates {
            let name = Path::new(cand)
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| cand.clone());
            let puts = build_lab_puts(entry_pfn, entry_off, cand)?;
            let setup_start = Instant::now();
            let mem = Mapped::new(ram.file(), ram_size, &puts)?;
            let setup_us = setup_start.elapsed().as_secs_f64() * 1e6;
            let ran = machine::run_mapped(&kvm, &mem, &state, ret_addr, &limits)?;
            let touched = mem.touched()?;
            let cmp_start = Instant::now();

            let finished = matches!(old_ran.stop, Stop::Returned)
                && matches!(ran.stop, Stop::Returned);
            let diff = if finished {
                let old_reader = snapshot_reader(&old_mem, &old_touched, &[]);
                let new_reader = snapshot_reader(&mem, &touched, &puts);
                compare::compare(
                    sregs.cr3,
                    sregs.cr4,
                    &old_ran.regs,
                    old_ran.control,
                    &ran.regs,
                    ran.control,
                    Returns::Integer,
                    &old_touched,
                    &touched,
                    old_reader,
                    new_reader,
                    |pfn| ram.page(pfn).ok().flatten(),
                    &puts,
                )
            } else {
                compare::Diff {
                    register: None,
                    bytes: 0,
                    first: None,
                    dead_stack_bytes: 0,
                    kernel_pages: 0,
                    pages_compared: 0,
                }
            };
            let compare_us = cmp_start.elapsed().as_secs_f64() * 1e6;
            runs.push(RunReport {
                name,
                finished,
                exits: [stop_code(&old_ran.stop), stop_code(&ran.stop)],
                registers_differ: diff.register.is_some(),
                live_bytes_differ: diff.bytes,
                first: format!("{:#x}", diff.first.unwrap_or(0)),
                dead_stack_bytes: diff.dead_stack_bytes,
                pages_compared: diff.pages_compared,
                physical_pages_differ: diff.kernel_pages,
                own_pages: [old_touched.len(), touched.len()],
                new_us: ran.elapsed.as_secs_f64() * 1e6,
                cold_us: ran.elapsed.as_secs_f64() * 1e6,
                setup_us,
                compare_us,
            });
        }
    }

    let report = Report {
        runs,
        old_us: old_cold_us,
        old_cold_us,
    };
    println!("{}", serde_json::to_string(&report)?);
    Ok(())
}
