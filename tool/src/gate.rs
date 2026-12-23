//! Static gate for candidate C replacements: compiles to a flat position-independent
//! block and checks relocations, sections, size, instructions, and CPU feature requirements.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, bail};
use iced_x86::{CpuidFeature, Decoder, DecoderOptions, FlowControl, Mnemonic, OpKind, Register};
use object::{Object, ObjectRelocation, ObjectSection, ObjectSymbol, RelocationFlags, SymbolKind};
use serde::{Deserialize, Serialize};

const MAX_SOURCE_BYTES: usize = 64 * 1024;
const MAX_ALIGN: u64 = 16;
const TOOL_TIMEOUT: Duration = Duration::from_secs(20);
const ALLOWED_HEADERS: &[&str] = &["stdint.h", "stddef.h", "immintrin.h"];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GateReport {
    pub passed: bool,
    pub reasons: Vec<String>,
    pub bytes: usize,
    pub code_bytes: usize,
    pub needs: Vec<String>,
    pub room: usize,
}

fn find_flat_ld() -> anyhow::Result<PathBuf> {
    if let Ok(home) = std::env::var("KINSHIP_HOME") {
        let p = PathBuf::from(home).join("tool/guest/flat.ld");
        if p.is_file() {
            return Ok(p);
        }
    }
    let fallback = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("guest/flat.ld");
    if fallback.is_file() {
        return Ok(fallback);
    }
    bail!("could not locate flat.ld (set KINSHIP_HOME)")
}

fn run_with_timeout(cmd: &mut Command, timeout: Duration) -> anyhow::Result<(bool, String)> {
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = cmd.spawn().context("spawning command")?;
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            let output = child.wait_with_output()?;
            let mut combined = String::from_utf8_lossy(&output.stdout).into_owned();
            combined.push_str(&String::from_utf8_lossy(&output.stderr));
            return Ok((status.success(), combined));
        }
        if start.elapsed() >= timeout {
            let _ = child.kill();
            let _ = child.wait();
            bail!("command timed out after {}s", timeout.as_secs());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn check_source(source: &str, reasons: &mut Vec<String>) {
    if source.len() > MAX_SOURCE_BYTES {
        reasons.push(format!(
            "source is {} bytes, maximum is {MAX_SOURCE_BYTES}",
            source.len()
        ));
    }

    for line in source.lines() {
        let trimmed = line.trim_start();
        if let Some(rest) = trimmed.strip_prefix("#include") {
            let rest = rest.trim();
            let header = rest
                .strip_prefix('<')
                .and_then(|s| s.split('>').next())
                .or_else(|| rest.strip_prefix('"').and_then(|s| s.split('"').next()))
                .unwrap_or(rest);
            if !ALLOWED_HEADERS.contains(&header) {
                reasons.push(format!(
                    "only these headers are allowed (stdint.h, stddef.h, immintrin.h): found {header}"
                ));
            }
        }
        if trimmed.contains(".section") && trimmed.contains("asm") {
            reasons.push("inline assembly with .section is not allowed".into());
        }
    }
}

fn cpuid_feature_flag(feat: CpuidFeature) -> Option<&'static str> {
    match feat {
        CpuidFeature::INTEL8086
        | CpuidFeature::INTEL186
        | CpuidFeature::INTEL286
        | CpuidFeature::INTEL386
        | CpuidFeature::INTEL486
        | CpuidFeature::INTEL486_FPU
        | CpuidFeature::PENTIUM
        | CpuidFeature::PENTIUMPRO
        | CpuidFeature::CMOV
        | CpuidFeature::FPU
        | CpuidFeature::FXSR
        | CpuidFeature::MMX
        | CpuidFeature::SSE
        | CpuidFeature::SSE2
        | CpuidFeature::X64 => None,
        CpuidFeature::SSE3 => Some("pni"),
        CpuidFeature::SSSE3 => Some("ssse3"),
        CpuidFeature::SSE4_1 => Some("sse4_1"),
        CpuidFeature::SSE4_2 => Some("sse4_2"),
        CpuidFeature::POPCNT => Some("popcnt"),
        CpuidFeature::PCLMULQDQ => Some("pclmulqdq"),
        CpuidFeature::AES => Some("aes"),
        CpuidFeature::AVX => Some("avx"),
        CpuidFeature::AVX2 => Some("avx2"),
        CpuidFeature::FMA => Some("fma"),
        CpuidFeature::BMI1 => Some("bmi1"),
        CpuidFeature::BMI2 => Some("bmi2"),
        CpuidFeature::LZCNT => Some("abm"),
        CpuidFeature::ADX => Some("adx"),
        CpuidFeature::AVX512F => Some("avx512f"),
        CpuidFeature::AVX512BW => Some("avx512bw"),
        CpuidFeature::AVX512CD => Some("avx512cd"),
        CpuidFeature::AVX512DQ => Some("avx512dq"),
        CpuidFeature::AVX512VL => Some("avx512vl"),
        CpuidFeature::AVX512_VBMI => Some("avx512_vbmi"),
        CpuidFeature::AVX512_VBMI2 => Some("avx512_vbmi2"),
        CpuidFeature::AVX512_VNNI => Some("avx512_vnni"),
        CpuidFeature::AVX512_VPOPCNTDQ => Some("avx512_vpopcntdq"),
        CpuidFeature::AVX512_BITALG => Some("avx512_bitalg"),
        CpuidFeature::VPCLMULQDQ => Some("vpclmulqdq"),
        CpuidFeature::VAES => Some("vaes"),
        CpuidFeature::SHA => Some("sha_ni"),
        CpuidFeature::GFNI => Some("gfni"),
        CpuidFeature::F16C => Some("f16c"),
        _ => None,
    }
}

fn is_forbidden_mnemonic(m: Mnemonic) -> bool {
    matches!(
        m,
        Mnemonic::Syscall
            | Mnemonic::Sysenter
            | Mnemonic::Sysret
            | Mnemonic::Sysexit
            | Mnemonic::Int
            | Mnemonic::Int1
            | Mnemonic::Int3
            | Mnemonic::Into
            | Mnemonic::In
            | Mnemonic::Insb
            | Mnemonic::Insd
            | Mnemonic::Insw
            | Mnemonic::Out
            | Mnemonic::Outsb
            | Mnemonic::Outsd
            | Mnemonic::Outsw
            | Mnemonic::Hlt
            | Mnemonic::Cpuid
            | Mnemonic::Rdtsc
            | Mnemonic::Rdtscp
            | Mnemonic::Rdrand
            | Mnemonic::Rdseed
            | Mnemonic::Xgetbv
            | Mnemonic::Xsetbv
            | Mnemonic::Wrfsbase
            | Mnemonic::Wrgsbase
            | Mnemonic::Rdfsbase
            | Mnemonic::Rdgsbase
            | Mnemonic::Lgdt
            | Mnemonic::Lidt
            | Mnemonic::Cli
            | Mnemonic::Sti
            | Mnemonic::Ud0
            | Mnemonic::Ud1
            | Mnemonic::Ud2
            | Mnemonic::INVALID
    )
}

fn check_code_instructions(
    code: &[u8],
    total_len: usize,
    cpu_flags: Option<&BTreeSet<String>>,
    reasons: &mut Vec<String>,
) -> BTreeSet<String> {
    let mut needs = BTreeSet::new();
    let mut decoder = Decoder::with_ip(64, code, 0, DecoderOptions::NONE);
    let mut info_factory = iced_x86::InstructionInfoFactory::new();

    while decoder.can_decode() {
        let instr = decoder.decode();
        let ip = instr.ip();
        let mnemonic = instr.mnemonic();

        if is_forbidden_mnemonic(mnemonic) || instr.is_privileged() {
            reasons.push(format!("it uses {mnemonic:?} at {ip:#x}"));
            continue;
        }

        match instr.flow_control() {
            FlowControl::IndirectBranch | FlowControl::IndirectCall => {
                reasons.push(format!("it uses an indirect jump/call at {ip:#x}"));
            }
            FlowControl::UnconditionalBranch
            | FlowControl::ConditionalBranch
            | FlowControl::Call => {
                let target = instr.near_branch_target();
                if target >= code.len() as u64 {
                    reasons.push(format!(
                        "branch/call at {ip:#x} targets {target:#x}, outside code ({:#x})",
                        code.len()
                    ));
                }
            }
            _ => {}
        }

        if instr.segment_prefix() == Register::FS || instr.segment_prefix() == Register::GS {
            reasons.push(format!("it accesses thread memory (fs/gs) at {ip:#x}"));
        }

        // Refuse RIP-relative memory writes (would mutate embedded constants).
        if instr.is_ip_rel_memory_operand() {
            let info = info_factory.info(&instr);
            for mem in info.used_memory() {
                if matches!(
                    mem.access(),
                    iced_x86::OpAccess::Write
                        | iced_x86::OpAccess::CondWrite
                        | iced_x86::OpAccess::ReadWrite
                        | iced_x86::OpAccess::ReadCondWrite
                ) {
                    reasons.push(format!("it writes relative to rip at {ip:#x}"));
                }
                let addr = instr.ip_rel_memory_address();
                if addr >= total_len as u64 {
                    reasons.push(format!(
                        "rip-relative reference at {ip:#x} targets {addr:#x}, outside block ({total_len:#x})"
                    ));
                }
            }
        }

        // Also check operands for fs/gs base explicitly.
        for op in 0..instr.op_count() {
            if instr.op_kind(op) == OpKind::Memory
                && matches!(instr.memory_segment(), Register::FS | Register::GS)
            {
                reasons.push(format!("it accesses thread memory (fs/gs) at {ip:#x}"));
            }
        }

        for &feat in instr.cpuid_features() {
            if let Some(flag) = cpuid_feature_flag(feat) {
                needs.insert(flag.to_string());
                if let Some(allowed) = cpu_flags
                    && !allowed.contains(flag)
                {
                    reasons.push(format!("it needs {flag}, the family does not have it"));
                }
            }
        }
    }

    needs
}

/// Run the full static gate on `new_c`, writing `new.c`, `new.bin`, and `gate.json` into `out_dir`.
pub fn check(
    new_c: &Path,
    out_dir: &Path,
    room: usize,
    cpu_flags: Option<&BTreeSet<String>>,
) -> anyhow::Result<GateReport> {
    fs::create_dir_all(out_dir)
        .with_context(|| format!("creating gate output dir {}", out_dir.display()))?;

    let source =
        fs::read_to_string(new_c).with_context(|| format!("reading {}", new_c.display()))?;
    let src_dst = out_dir.join("new.c");
    if new_c != src_dst {
        fs::write(&src_dst, &source)?;
    }

    let mut reasons = Vec::new();
    check_source(&source, &mut reasons);

    let obj_path = out_dir.join("new.o");
    let elf_path = out_dir.join("new.o.elf");
    let bin_path = out_dir.join("new.bin");

    // Compile with gcc (aligned with build-code.sh flags).
    let (ok, gcc_out) = run_with_timeout(
        Command::new("gcc")
            .args([
                "-O2",
                "-fPIC",
                "-ffreestanding",
                "-fcf-protection=none",
                "-fno-stack-protector",
                "-fno-asynchronous-unwind-tables",
                "-fno-jump-tables",
                "-fno-plt",
                "-ffunction-sections",
                "-mno-red-zone",
                "-Werror=implicit-function-declaration",
                "-c",
            ])
            .arg(&src_dst)
            .arg("-o")
            .arg(&obj_path),
        TOOL_TIMEOUT,
    )?;
    if !ok {
        let preview: String = gcc_out.lines().take(20).collect::<Vec<_>>().join("\n");
        reasons.push(format!("gcc failed:\n{preview}"));
        return finish(out_dir, reasons, 0, 0, BTreeSet::new(), room);
    }

    // Inspect object file relocations and alignment.
    let obj_bytes = fs::read(&obj_path)?;
    let obj = object::File::parse(obj_bytes.as_slice()).context("parsing new.o")?;
    for section in obj.sections() {
        if section.align() > MAX_ALIGN {
            reasons.push(format!(
                "section {} has alignment {} (max {MAX_ALIGN}): use unaligned loads",
                section.name().unwrap_or("?"),
                section.align()
            ));
        }
        for (_off, reloc) in section.relocations() {
            let rtype = match reloc.flags() {
                RelocationFlags::Elf { r_type } => r_type.0,
                _ => 0,
            };
            let target_sym = match reloc.target() {
                object::RelocationTarget::Symbol(idx) => obj.symbol_by_index(idx).ok(),
                _ => None,
            };
            if let Some(sym) = target_sym {
                let name = sym.name().unwrap_or("?");
                if sym.is_undefined() {
                    reasons.push(format!("it calls {name}, which is not there"));
                } else if rtype != 2 && rtype != 4 {
                    reasons.push(format!(
                        "unsupported relocation type {rtype} for {name} (only PC32/PLT32 allowed)"
                    ));
                }
            } else if rtype != 2 && rtype != 4 {
                reasons.push(format!("unsupported relocation type {rtype}"));
            }
        }
    }

    // Link with flat.ld (rejects mutable data / BSS).
    let flat_ld = find_flat_ld()?;
    let (ok, ld_out) = run_with_timeout(
        Command::new("ld")
            .arg("-T")
            .arg(&flat_ld)
            .args(["-e", "kinship_new"])
            .arg(&obj_path)
            .arg("-o")
            .arg(&elf_path),
        TOOL_TIMEOUT,
    )?;
    if !ok {
        let preview: String = ld_out.lines().take(20).collect::<Vec<_>>().join("\n");
        reasons.push(format!("link failed (likely mutable static/global data):\n{preview}"));
        return finish(out_dir, reasons, 0, 0, BTreeSet::new(), room);
    }

    // Verify `kinship_new` exists at address 0 and find end of last function symbol.
    let elf_bytes = fs::read(&elf_path)?;
    let elf = object::File::parse(elf_bytes.as_slice()).context("parsing new.o.elf")?;
    let mut has_entry_at_zero = false;
    let mut code_end = 0u64;
    for sym in elf.symbols() {
        if sym.name() == Ok("kinship_new") && sym.address() == 0 {
            has_entry_at_zero = true;
        }
        if sym.kind() == SymbolKind::Text && sym.is_definition() {
            code_end = code_end.max(sym.address() + sym.size());
        }
    }
    if !has_entry_at_zero {
        reasons.push("no function kinship_new at address 0".into());
    }

    // Extract raw flat binary.
    let (ok, objcopy_out) = run_with_timeout(
        Command::new("objcopy")
            .args(["-O", "binary"])
            .arg(&elf_path)
            .arg(&bin_path),
        TOOL_TIMEOUT,
    )?;
    if !ok {
        reasons.push(format!("objcopy failed: {objcopy_out}"));
        return finish(out_dir, reasons, 0, 0, BTreeSet::new(), room);
    }

    let bin = fs::read(&bin_path)?;
    let total_bytes = bin.len();
    if total_bytes > room {
        reasons.push(format!("{total_bytes} bytes, only {room} are free"));
    }

    let code_bytes = (code_end as usize).min(total_bytes);
    let needs = if code_bytes > 0 {
        check_code_instructions(&bin[..code_bytes], total_bytes, cpu_flags, &mut reasons)
    } else {
        BTreeSet::new()
    };

    finish(out_dir, reasons, total_bytes, code_bytes, needs, room)
}

fn finish(
    out_dir: &Path,
    mut reasons: Vec<String>,
    bytes: usize,
    code_bytes: usize,
    needs: BTreeSet<String>,
    room: usize,
) -> anyhow::Result<GateReport> {
    reasons.dedup();
    let report = GateReport {
        passed: reasons.is_empty(),
        reasons,
        bytes,
        code_bytes,
        needs: needs.into_iter().collect(),
        room,
    };
    fs::write(
        out_dir.join("gate.json"),
        serde_json::to_vec_pretty(&report)?,
    )?;
    Ok(report)
}
