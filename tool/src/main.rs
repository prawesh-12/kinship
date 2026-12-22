use std::collections::BTreeSet;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};

use kinship::output;

#[derive(Parser)]
#[command(name = "kinship", about = "Live function optimization for virtax VM families")]
struct Cli {
    /// Emit machine-readable JSON on stdout
    #[arg(long, global = true)]
    json: bool,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Check whether a candidate C file has a valid form to patch into a shared library
    Gate {
        /// Path to the function card.json
        card: PathBuf,
        /// Path to the candidate C source file
        new_c: PathBuf,
        /// Output directory for new.c, new.bin, and gate.json
        #[arg(short, long)]
        out: PathBuf,
        /// Maximum allowed bytes (code + constants)
        #[arg(long, default_value_t = 1900)]
        room: usize,
        /// Comma-separated CPU flags available in the family (optional)
        #[arg(long)]
        cpu_flags: Option<String>,
    },
}

fn run(cli: Cli) -> anyhow::Result<i32> {
    match cli.command {
        Command::Gate {
            card: _,
            new_c,
            out,
            room,
            cpu_flags,
        } => {
            let flags = cpu_flags.map(|s| {
                s.split(',')
                    .map(|f| f.trim().to_string())
                    .filter(|f| !f.is_empty())
                    .collect::<BTreeSet<_>>()
            });
            let report = kinship::gate::check(&new_c, &out, room, flags.as_ref())?;
            if cli.json {
                output::print_json(&report)?;
            } else if report.passed {
                println!(
                    "gate ok: {} bytes ({} code), needs: [{}]",
                    report.bytes,
                    report.code_bytes,
                    report.needs.join(", ")
                );
            } else {
                for r in &report.reasons {
                    eprintln!("kinship: {r}");
                }
            }
            Ok(if report.passed {
                output::EXIT_OK
            } else {
                output::EXIT_FAIL
            })
        }
    }
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli) {
        Ok(code) => ExitCode::from(code as u8),
        Err(err) => {
            output::print_error(&err);
            ExitCode::from(output::EXIT_FAIL as u8)
        }
    }
}
