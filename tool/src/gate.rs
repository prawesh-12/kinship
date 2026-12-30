//! Static gate for candidate C replacements: compiles to a flat position-independent
//! block and checks relocations, sections, size, instructions, and CPU feature requirements.

use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, bail, ensure};
use iced_x86::{CpuidFeature, Decoder, DecoderOptions, FlowControl, Mnemonic, OpKind, Register};
use kinship_plan::door;
use object::{Object, ObjectSection, ObjectSymbol, RelocationFlags, SectionKind, SymbolKind};
use serde::{Deserialize, Serialize};

use crate::apply::sha256_hex;

const MAX_SOURCE_BYTES: usize = 64 * 1024;
const MAX_ALIGN: u64 = kinship_plan::door::ALIGNED as u64;
/// The entry point of the original function, for new code that passes some calls to it.
const OLD: &str = "kinship_old";
const ALLOWED_HEADERS: &[&str] = &["stdint.h", "stddef.h", "immintrin.h"];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GateReport {
    pub passed: bool,
    pub reasons: Vec<String>,
    pub bytes: usize,
    pub code_bytes: usize,
    pub needs: Vec<String>,
    pub room: usize,
    /// The SHA-256 of `new.bin`. The report is valid only for that code.
    #[serde(default)]
    pub sha256: String,
}

/// The CPU features that the code in `new_bin` needs, from the gate report next to it.
pub fn needs(new_bin: &Path) -> anyhow::Result<Vec<String>> {
    let file = new_bin.with_file_name("gate.json");
    let raw = fs::read(&file).with_context(|| format!("cannot read {}. Run the gate on this code first", file.display()))?;
    let report: GateReport = serde_json::from_slice(&raw).with_context(|| format!("parsing {}", file.display()))?;
    let code = fs::read(new_bin).with_context(|| format!("reading {}", new_bin.display()))?;
    ensure!(report.sha256 == sha256_hex(&code), "{} is for different code. Run the gate again", file.display());
    Ok(report.needs)
}

fn guest_file(name: &str) -> anyhow::Result<PathBuf> {
    if let Ok(home) = std::env::var("KINSHIP_HOME") {
        let p = PathBuf::from(home).join("tool/guest").join(name);
        if p.is_file() {
            return Ok(p);
        }
    }
    let fallback = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("guest").join(name);
    if fallback.is_file() {
        return Ok(fallback);
    }
    bail!("could not find {name}. Set KINSHIP_HOME")
}

/// Runs a compiler tool for at most 20 seconds. Returns whether it succeeded, and its output.
fn run(tool: &mut Command) -> anyhow::Result<(bool, String)> {
    run_for(20, tool)
}

fn run_for(seconds: u32, tool: &mut Command) -> anyhow::Result<(bool, String)> {
    let mut timed = Command::new("timeout");
    timed.arg(seconds.to_string()).arg(tool.get_program()).args(tool.get_args());
    let done = timed.output().with_context(|| format!("{:?} could not be started", tool.get_program()))?;
    if done.status.code() == Some(124) {
        bail!("{:?} did not finish within {seconds} s", tool.get_program());
    }
    let said = [done.stdout, done.stderr].concat();
    Ok((done.status.success(), String::from_utf8_lossy(&said).into_owned()))
}

/// Preprocessor directives that a version may use. `embed` is not allowed, because it could read a file from this
/// server into the code.
const ALLOWED_DIRECTIVES: &[&str] = &[
    "define", "undef", "include", "if", "ifdef", "ifndef", "elif", "elifdef", "elifndef", "else", "endif", "pragma",
    "error", "warning", "line",
];

/// Checks the source text before the compiler sees it. A compiler message that quotes a file from this server would end
/// up in the next task text.
fn check_source(source: &str, reasons: &mut Vec<String>) {
    if source.len() > MAX_SOURCE_BYTES {
        reasons.push(format!("source is {} bytes, maximum is {MAX_SOURCE_BYTES}", source.len()));
    }
    // A line that ends with a backslash continues on the next line.
    for line in source.replace("\\\n", "").lines() {
        let line = line.trim_start();
        let Some(directive) = line.strip_prefix('#').or_else(|| line.strip_prefix("%:")).or_else(|| line.strip_prefix("??=")) else {
            continue;
        };
        let directive = directive.trim_start();
        let end = directive.find(|c: char| !c.is_ascii_alphabetic()).unwrap_or(directive.len());
        let (word, rest) = directive.split_at(end);
        if !word.is_empty() && !ALLOWED_DIRECTIVES.contains(&word) {
            reasons.push(format!("#{word} is not allowed"));
        }
        if word == "include" {
            let header = rest.trim();
            let named = ALLOWED_HEADERS.iter().any(|allowed| {
                header.strip_prefix(&format!("<{allowed}>")).or_else(|| header.strip_prefix(&format!("\"{allowed}\""))).is_some()
            });
            if !named {
                reasons.push(format!("only these headers are allowed: {}", ALLOWED_HEADERS.join(", ")));
            }
        }
    }
    for word in [".section", ".pushsection", ".incbin", ".include", "__has_include", "__has_embed"] {
        if source.contains(word) {
            reasons.push(format!("{word} is not allowed"));
        }
    }
}

/// Maps the CPU features that the gate allows to their names in /proc/cpuinfo.
const FEATURES: &[(CpuidFeature, &str)] = &[
    (CpuidFeature::SSE3, "pni"),
    (CpuidFeature::SSSE3, "ssse3"),
    (CpuidFeature::SSE4_1, "sse4_1"),
    (CpuidFeature::SSE4_2, "sse4_2"),
    (CpuidFeature::POPCNT, "popcnt"),
    (CpuidFeature::MOVBE, "movbe"),
    (CpuidFeature::PCLMULQDQ, "pclmulqdq"),
    (CpuidFeature::AES, "aes"),
    (CpuidFeature::AVX, "avx"),
    (CpuidFeature::AVX2, "avx2"),
    (CpuidFeature::FMA, "fma"),
    (CpuidFeature::F16C, "f16c"),
    (CpuidFeature::BMI1, "bmi1"),
    (CpuidFeature::BMI2, "bmi2"),
    (CpuidFeature::LZCNT, "abm"),
    (CpuidFeature::ADX, "adx"),
    (CpuidFeature::SHA, "sha_ni"),
    (CpuidFeature::GFNI, "gfni"),
    (CpuidFeature::VAES, "vaes"),
    (CpuidFeature::VPCLMULQDQ, "vpclmulqdq"),
    (CpuidFeature::AVX_VNNI, "avx_vnni"),
    (CpuidFeature::AVX_IFMA, "avx_ifma"),
    (CpuidFeature::AVX512F, "avx512f"),
    (CpuidFeature::AVX512BW, "avx512bw"),
    (CpuidFeature::AVX512CD, "avx512cd"),
    (CpuidFeature::AVX512DQ, "avx512dq"),
    (CpuidFeature::AVX512VL, "avx512vl"),
    (CpuidFeature::AVX512_IFMA, "avx512ifma"),
    (CpuidFeature::AVX512_VBMI, "avx512vbmi"),
    (CpuidFeature::AVX512_VBMI2, "avx512_vbmi2"),
    (CpuidFeature::AVX512_VNNI, "avx512_vnni"),
    (CpuidFeature::AVX512_VPOPCNTDQ, "avx512_vpopcntdq"),
    (CpuidFeature::AVX512_BITALG, "avx512_bitalg"),
];

/// Features that every x86-64 CPU has.
const ALWAYS_THERE: &[CpuidFeature] = &[
    CpuidFeature::INTEL8086,
    CpuidFeature::INTEL186,
    CpuidFeature::INTEL286,
    CpuidFeature::INTEL386,
    CpuidFeature::INTEL486,
    CpuidFeature::X64,
    CpuidFeature::CMOV,
    CpuidFeature::CX8,
    CpuidFeature::FPU,
    CpuidFeature::FPU287,
    CpuidFeature::FPU387,
    CpuidFeature::FXSR,
    CpuidFeature::MMX,
    CpuidFeature::MULTIBYTENOP,
    CpuidFeature::PAUSE,
    CpuidFeature::SSE,
    CpuidFeature::SSE2,
    // `endbr64` has no effect here, so it needs no feature.
    CpuidFeature::CET_IBT,
];

/// Each feature that new code may use, by its Linux name and its GCC name.
pub fn known_features() -> impl Iterator<Item = (&'static str, String)> {
    FEATURES.iter().map(|(_, flag)| {
        let gcc = match *flag {
            "pni" => "sse3".into(),
            "abm" => "lzcnt".into(),
            "bmi1" => "bmi".into(),
            "pclmulqdq" => "pclmul".into(),
            "sha_ni" => "sha".into(),
            "avx_vnni" => "avxvnni".into(),
            "avx_ifma" => "avxifma".into(),
            other => other.replace("sse4_", "sse4.").replace("avx512_", "avx512"),
        };
        (*flag, gcc)
    })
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
    bin: &[u8],
    code_bytes: usize,
    cpu_flags: Option<&BTreeSet<String>>,
    reasons: &mut Vec<String>,
) -> BTreeSet<String> {
    let (code, total_len) = (&bin[..code_bytes], bin.len());
    let mut needs = BTreeSet::new();
    let mut to_old = BTreeSet::new();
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
                reasons.push(format!("it uses an indirect jump or call at {ip:#x}"));
            }
            FlowControl::UnconditionalBranch
            | FlowControl::ConditionalBranch
            | FlowControl::Call => {
                let target = instr.near_branch_target();
                if target == door::ORIGINAL as u64 {
                    // The last four bytes of the instruction hold the distance.
                    to_old.insert(instr.next_ip() as usize - 4);
                } else if target >= code.len() as u64 {
                    reasons.push(format!(
                        "the jump or call at {ip:#x} goes to {target:#x}, outside its own code ({:#x})",
                        code.len()
                    ));
                }
            }
            _ => {}
        }

        if instr.segment_prefix() == Register::FS || instr.segment_prefix() == Register::GS {
            reasons.push(format!("it uses thread-local memory (fs or gs) at {ip:#x}"));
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
                    reasons.push(format!("it writes to its own code or constants at {ip:#x}"));
                }
                let addr = instr.ip_rel_memory_address();
                if addr >= total_len as u64 {
                    reasons.push(format!(
                        "the instruction at {ip:#x} refers to {addr:#x}, outside its own code and constants ({total_len:#x})"
                    ));
                }
            }
        }

        // Also check operands for fs/gs base explicitly.
        for op in 0..instr.op_count() {
            if instr.op_kind(op) == OpKind::Memory
                && matches!(instr.memory_segment(), Register::FS | Register::GS)
            {
                reasons.push(format!("it uses thread-local memory (fs or gs) at {ip:#x}"));
            }
        }

        for &feat in instr.cpuid_features() {
            if ALWAYS_THERE.contains(&feat) {
                continue;
            }
            let Some((_, flag)) = FEATURES.iter().find(|(known, _)| *known == feat) else {
                reasons.push(format!("it needs the CPU feature {feat:?}, which the gate does not support"));
                continue;
            };
            needs.insert(flag.to_string());
            if cpu_flags.is_some_and(|there| !there.contains(*flag)) {
                reasons.push(format!("it needs the CPU feature {flag}, which this family does not have"));
            }
        }
    }

    // The jumps that door.rs will redirect must be exactly the real jumps. A constant that looks like one would be
    // changed by mistake.
    if door::to_original(bin).into_iter().collect::<BTreeSet<_>>() != to_old {
        reasons.push(format!("the address of {OLD} is used outside of a jump or call"));
    }
    needs
}

/// The path of the function's own `check.c`, next to its card. It covers cases that live calls may never show, such as
/// an attack that the function is supposed to detect.
pub fn own_check(card: &Path) -> Option<PathBuf> {
    Some(card.with_file_name("check.c")).filter(|file| file.is_file())
}

/// Builds the function's own check together with the version's object file, and runs it. If the caller is root, it runs
/// as `nobody`, because the code runs outside a twin here. The code cannot make system calls, or the gate would have
/// refused it earlier.
fn run_own_check(check: &Path, obj: &Path, reasons: &mut Vec<String>) -> anyhow::Result<()> {
    let dir = Command::new("mktemp").args(["-d", "/tmp/kinship-check.XXXXXX"]).output()?;
    let dir = PathBuf::from(String::from_utf8_lossy(&dir.stdout).trim());
    let done = (|| {
        let program = dir.join("check");
        let mut gcc = Command::new("gcc");
        let (ok, said) = run(gcc.args(["-O2", "-w", "-o"]).args([&program, check, obj]))?;
        anyhow::ensure!(ok, "{} does not build: {said}", check.display());
        let mut own = if fs::metadata("/proc/self")?.uid() == 0 {
            Command::new("chmod").args(["755"]).args([&dir, &program]).status()?;
            let mut nobody = Command::new("setpriv");
            nobody.args(["--reuid=65534", "--regid=65534", "--clear-groups", "--no-new-privs"]).arg(&program);
            nobody
        } else {
            Command::new(&program)
        };
        run_for(60, &mut own)
    })();
    fs::remove_dir_all(&dir)?;
    match done? {
        (true, _) => {}
        (false, said) => {
            let said: Vec<&str> = said.lines().take(3).collect();
            reasons.push(format!("the function's own test failed: {}", said.join("; ")));
        }
    }
    Ok(())
}

/// Runs the full static gate on `new_c` and writes `new.c`, `new.bin`, and `gate.json` to `out_dir`. A version that
/// passes is then tested with `own_check`, if the function has one.
pub fn check(
    new_c: &Path,
    out_dir: &Path,
    room: usize,
    cpu_flags: Option<&BTreeSet<String>>,
    own_check: Option<&Path>,
) -> anyhow::Result<GateReport> {
    fs::create_dir_all(out_dir)
        .with_context(|| format!("creating the output folder {}", out_dir.display()))?;

    let source =
        fs::read_to_string(new_c).with_context(|| format!("reading {}", new_c.display()))?;
    let src_dst = out_dir.join("new.c");
    if new_c != src_dst {
        fs::write(&src_dst, &source)?;
    }

    let mut reasons = Vec::new();
    check_source(&source, &mut reasons);
    if !reasons.is_empty() {
        return finish(out_dir, reasons, 0, 0, BTreeSet::new(), room);
    }

    let obj_path = out_dir.join("new.o");
    let elf_path = out_dir.join("new.o.elf");
    let bin_path = out_dir.join("new.bin");

    // Keep these flags the same as in build-code.sh.
    let (ok, gcc_out) = run(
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
                // Without this flag, GCC aligns large tables more strictly than needed.
                "-malign-data=abi",
                "-Werror=implicit-function-declaration",
                "-c",
                "-include",
            ])
            .arg(guest_file("hidden.h")?)
            .arg(&src_dst)
            .arg("-o")
            .arg(&obj_path),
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
        // The block will be placed at a multiple of this alignment. Stricter alignment of code only affects speed, but
        // constants depend on it.
        if section.kind() != SectionKind::Text && section.align() > MAX_ALIGN {
            reasons.push(format!(
                "section {} has alignment {} (maximum {MAX_ALIGN}). Use unaligned loads",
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
                if sym.is_undefined() && name == OLD {
                    if rtype != 2 && rtype != 4 {
                        reasons.push(format!("{OLD} can only be called. Its address cannot be stored"));
                    }
                } else if sym.is_undefined() {
                    reasons.push(format!("it calls {name}, which is not available"));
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
    let flat_ld = guest_file("flat.ld")?;
    let (ok, ld_out) = run(
        Command::new("ld")
            .arg("-T")
            .arg(&flat_ld)
            .args(["-e", "kinship_new", "--no-warn-rwx-segments"])
            .arg(&obj_path)
            .arg("-o")
            .arg(&elf_path),
    )?;
    if !ok {
        // The missing symbols were already reported.
        if reasons.is_empty() {
            let preview: String = ld_out.lines().take(20).collect::<Vec<_>>().join("\n");
            reasons.push(format!("linking failed. The usual cause is a static or global variable that changes:\n{preview}"));
        }
        return finish(out_dir, reasons, 0, 0, BTreeSet::new(), room);
    }

    // Verify `kinship_new` exists at address 0 and find end of last function symbol.
    let elf_bytes = fs::read(&elf_path)?;
    let elf = object::File::parse(elf_bytes.as_slice()).context("parsing new.o.elf")?;
    let mut has_entry_at_zero = false;
    let mut code_end = 0u64;
    for sym in elf.symbols() {
        // When there is no such function, `ld -e` creates an undefined symbol with that name at address 0.
        if sym.name() == Ok("kinship_new") && sym.is_definition() && sym.address() == 0 {
            has_entry_at_zero = true;
        }
        if sym.kind() == SymbolKind::Text && sym.is_definition() {
            code_end = code_end.max(sym.address() + sym.size());
        }
    }
    if !has_entry_at_zero {
        reasons.push("there is no function named kinship_new".into());
    }

    // Extract raw flat binary.
    let (ok, objcopy_out) = run(
        Command::new("objcopy")
            .args(["-O", "binary"])
            .arg(&elf_path)
            .arg(&bin_path),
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
    if code_bytes == 0 {
        reasons.push("kinship_new has no size. It must be a C function".into());
    }
    let needs = check_code_instructions(&bin, code_bytes, cpu_flags, &mut reasons);
    if let Some(check) = own_check.filter(|_| reasons.is_empty()) {
        run_own_check(check, &obj_path, &mut reasons)?;
    }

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
    let mut told = BTreeSet::new();
    reasons.retain(|reason| told.insert(reason.clone()));
    let report = GateReport {
        passed: reasons.is_empty(),
        reasons,
        bytes,
        code_bytes,
        needs: needs.into_iter().collect(),
        room,
        sha256: fs::read(out_dir.join("new.bin")).map(|code| sha256_hex(&code)).unwrap_or_default(),
    };
    fs::write(
        out_dir.join("gate.json"),
        serde_json::to_vec_pretty(&report)?,
    )?;
    Ok(report)
}
