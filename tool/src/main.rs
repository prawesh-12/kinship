use std::collections::BTreeSet;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use anyhow::Context;
use clap::{Parser, Subcommand};
use virtax_host_module::Control;

use kinship::library::Card;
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
    /// List machines held on this worker with their memory chain and VMM socket
    Machines,

    /// List or remove temporary kinship scout forks
    Scouts {
        #[arg(long)]
        remove: bool,
    },

    /// Locate a function's physical entry page, free room page, and shared parent layer
    Where {
        card: PathBuf,
        #[arg(long)]
        machine: Option<String>,
    },

    /// Build the two shared layers and write a record for the worker to deliver
    Apply {
        card: PathBuf,
        code_bin: PathBuf,
        #[arg(long, default_value_t = 100)]
        share: u8,
        #[arg(long)]
        replaces: Option<String>,
        #[arg(long, default_value = "manual")]
        author: String,
        #[arg(long)]
        verdict: Option<PathBuf>,
        #[arg(long)]
        unjudged: bool,
    },

    /// Show what every relative actually has (by reading guest memory bytes)
    Status {
        id: Option<String>,
        #[arg(long)]
        fix: bool,
    },

    /// Change the rollout share (0-100) of an improvement
    Share { id: String, share: u8 },

    /// Withdraw an improvement (share 0) and everything resting on it
    Withdraw { id: String },

    /// Capture live calls from a scout (optionally checking or saving call files)
    Capture {
        card: PathBuf,
        #[arg(long, default_value_t = 100)]
        calls: usize,
        #[arg(long)]
        check: bool,
        #[arg(long)]
        keep: bool,
        #[arg(long)]
        of: Option<String>,
        #[arg(long)]
        from: Option<String>,
        #[arg(long, default_value_t = 0)]
        skip: usize,
        #[arg(long)]
        pid: Option<u32>,
    },

    /// Judge candidate binary(ies) against the original on live scout calls
    Judge {
        card: PathBuf,
        code_bins: Vec<PathBuf>,
        #[arg(long, default_value_t = 300)]
        calls: usize,
        #[arg(long)]
        of: Option<String>,
        #[arg(long)]
        from: Option<String>,
        #[arg(long, default_value_t = 0)]
        skip: usize,
    },

    /// Check whether a candidate C file has a valid form to patch into a shared library
    Gate {
        card: PathBuf,
        new_c: PathBuf,
        #[arg(short, long)]
        out: PathBuf,
        #[arg(long, default_value_t = 1900)]
        room: usize,
        #[arg(long)]
        cpu_flags: Option<String>,
    },

    /// Run the proposer loop: task -> command -> gate -> live judge
    Propose {
        card: PathBuf,
        #[arg(long)]
        with: String,
        #[arg(long, default_value_t = 8)]
        tries: usize,
        #[arg(long, default_value_t = 300)]
        calls: usize,
        #[arg(long)]
        best: bool,
    },

    /// Gradually roll out an accepted try directory across steps (default: 5,25,100)
    Rollout {
        card: PathBuf,
        dir: PathBuf,
        #[arg(long, default_value = "5,25,100")]
        steps: String,
        #[arg(long, default_value_t = 1)]
        minutes: u64,
        #[arg(long)]
        check: Option<String>,
        #[arg(long, default_value_t = 300)]
        calls: usize,
    },

    /// Continuously re-judge active improvements on fresh scouts and withdraw on difference
    Watch {
        ids: Vec<String>,
        #[arg(long, default_value = "10m")]
        every: String,
        #[arg(long, default_value_t = 300)]
        calls: usize,
        #[arg(long)]
        once: bool,
    },

    /// Run the full loop: observe -> propose -> rollout
    Cycle {
        #[arg(long)]
        with: String,
        #[arg(long, default_value_t = 1)]
        rounds: usize,
        #[arg(long, default_value_t = 0.05)]
        min_share: f64,
        #[arg(long, default_value_t = 8)]
        tries: usize,
        #[arg(long, default_value_t = 300)]
        calls: usize,
    },

    /// Sample all relatives in a family and rank hot library functions
    Top {
        #[arg(long, default_value_t = 10)]
        seconds: u64,
        #[arg(long, default_value_t = 100)]
        rate: u64,
        #[arg(long)]
        family: Option<String>,
        #[arg(long)]
        what_if: Option<f64>,
    },

    /// Survey ELF shared libraries to estimate how many functions qualify
    Survey { files: Vec<PathBuf> },
}

fn parse_duration(spec: &str) -> anyhow::Result<Duration> {
    let s = spec.trim();
    if let Some(m) = s.strip_suffix('m') {
        Ok(Duration::from_secs(m.parse::<u64>()? * 60))
    } else if let Some(sec) = s.strip_suffix('s') {
        Ok(Duration::from_secs(sec.parse::<u64>()?))
    } else {
        Ok(Duration::from_secs(s.parse::<u64>()?))
    }
}

fn parse_steps(spec: &str) -> anyhow::Result<Vec<u8>> {
    spec.split(',')
        .map(|p| Ok(p.trim().parse::<u8>()?))
        .collect()
}

fn open_control() -> anyhow::Result<Control> {
    Control::open().context("opening virtax_host control device (needs root and loaded module)")
}

async fn run(cli: Cli) -> anyhow::Result<i32> {
    let json = cli.json;
    match cli.command {
        Command::Machines => {
            let machines = kinship::host::machines()?;
            let sockets = kinship::host::sockets().await?;
            let rows: Vec<_> = machines
                .iter()
                .map(|(id, r)| {
                    serde_json::json!({
                        "id": id,
                        "region": r.name,
                        "size": r.size,
                        "chain": r.under,
                        "socket": sockets.get(id).map(|p| p.display().to_string()),
                    })
                })
                .collect();
            output::show(json, &rows, |rs| {
                rs.iter()
                    .map(|r| {
                        format!(
                            "{}  size={}  chain={:?}  sock={}",
                            r["id"].as_str().unwrap_or(""),
                            r["size"],
                            r["chain"],
                            r["socket"].as_str().unwrap_or("-")
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            })?;
            Ok(output::EXIT_OK)
        }
        Command::Scouts { remove } => {
            if remove {
                let n = kinship::scout::remove_all()?;
                output::show(json, &serde_json::json!({ "removed": n }), |_| {
                    format!("removed {n} scout(s)")
                })?;
            } else {
                let list = kinship::scout::list()?;
                output::show(json, &list, |ls| {
                    ls.iter()
                        .map(|s| format!("{}  {}  {}", s.id, s.name, s.phase))
                        .collect::<Vec<_>>()
                        .join("\n")
                })?;
            }
            Ok(output::EXIT_OK)
        }
        Command::Where { card, machine } => {
            let control = open_control()?;
            let card = Card::load(&card)?;
            let records = kinship::apply::load_all_records().unwrap_or_default();
            let machines = kinship::host::machines()?;
            let m = machine
                .or_else(|| machines.keys().next().cloned())
                .context("no running machines in held.json")?;
            let place = kinship::whereis::find(&control, &card, &m, &records, None).await?;
            output::show(json, &place, |p| {
                format!(
                    "{} {}   build {}   entry {:#x}\nentry: page {}, place {}   free: page {}\nparent: {}   family: {} machines",
                    p.function.file,
                    p.function.name,
                    &p.function.build_id[..p.function.build_id.len().min(12)],
                    p.entry,
                    p.entry_page,
                    p.entry % 4096,
                    p.free_page,
                    p.parent,
                    p.family_count
                )
            })?;
            Ok(output::EXIT_OK)
        }
        Command::Apply {
            card,
            code_bin,
            share,
            replaces,
            author,
            verdict,
            unjudged,
        } => {
            let control = open_control()?;
            let card = Card::load(&card)?;
            let res = kinship::apply::apply(
                &control,
                &card,
                &code_bin,
                share,
                replaces.as_deref(),
                &author,
                verdict.as_deref(),
                unjudged,
            )
            .await?;
            output::show(json, &res, |r| {
                format!(
                    "{}: {} of {} running machines, after {:.1} s (share {}%)",
                    r.id, r.has_it, r.running, r.seconds, r.share
                )
            })?;
            Ok(output::EXIT_OK)
        }
        Command::Status { id, fix } => {
            let control = open_control()?;
            let records = kinship::apply::load_all_records()?;
            if fix {
                for rec in &records {
                    if id.as_deref().is_none_or(|i| i == rec.id) {
                        let _ = kinship::status::fix(&control, rec, rec.share == 0).await?;
                    }
                }
            }
            let entries = kinship::status::inspect(&control, &records, id.as_deref())?;
            output::show(json, &entries, |es| kinship::status::format(es))?;
            Ok(output::EXIT_OK)
        }
        Command::Share { id, share } => {
            let control = open_control()?;
            let (has_it, running, secs) = kinship::apply::set_share(&control, &id, share)?;
            output::show(
                json,
                &serde_json::json!({ "id": id, "share": share, "has_it": has_it, "running": running, "seconds": secs }),
                |_| format!("{id}: share {share}% ({has_it}/{running} after {secs:.1} s)"),
            )?;
            Ok(output::EXIT_OK)
        }
        Command::Withdraw { id } => {
            let control = open_control()?;
            let gone = kinship::apply::withdraw(&control, &id).await?;
            output::show(json, &serde_json::json!({ "withdrawn": gone }), |_| {
                format!("withdrawn: {}", gone.join(", "))
            })?;
            Ok(output::EXIT_OK)
        }
        Command::Capture {
            card,
            calls,
            check: _,
            keep,
            of,
            from,
            skip,
            pid,
        } => {
            let control = open_control()?;
            let card = Card::load(&card)?;
            let records = kinship::apply::load_all_records().unwrap_or_default();
            let machines = kinship::host::machines()?;
            let ref_m = machines
                .keys()
                .next()
                .context("no running machines in held.json")?
                .clone();
            let place = kinship::whereis::find(&control, &card, &ref_m, &records, None).await?;
            let scout = if let Some(m) = from.as_deref() {
                kinship::scout::make_from(m).await?
            } else if let Some(p) = of.as_deref() {
                kinship::scout::make(p).await?
            } else {
                let pt = kinship::scout::point_of(&ref_m)?;
                kinship::scout::make(&pt).await?
            };
            let _guard = kinship::scout::Guard(Some(scout.clone()));
            let keep_dir = keep.then(|| PathBuf::from(kinship::host::CALLS).join(&card.name));
            let stops = kinship::capture::capture(
                &control,
                &card,
                &place,
                &scout,
                calls,
                skip,
                pid,
                keep_dir.as_deref(),
            )
            .await?;
            output::show(
                json,
                &serde_json::json!({ "calls": stops.len(), "stops_ms": stops }),
                |_| format!("captured {} calls of {}", stops.len(), card.name),
            )?;
            Ok(output::EXIT_OK)
        }
        Command::Judge {
            card,
            code_bins,
            calls,
            of,
            from,
            skip,
        } => {
            let control = open_control()?;
            let card = Card::load(&card)?;
            let records = kinship::apply::load_all_records().unwrap_or_default();
            let mut verdicts = Vec::new();
            let mut all_ok = true;
            let mut any_cannot = false;

            if code_bins.is_empty() {
                let v = kinship::capture::judge_with_scout(
                    &control,
                    &card,
                    &records,
                    None,
                    None,
                    calls,
                    skip,
                    of.as_deref(),
                    from.as_deref(),
                )
                .await?;
                if v.old_against_old_different > 0 {
                    any_cannot = true;
                }
                all_ok = v.accepted;
                verdicts.push(v);
            } else {
                for bin in &code_bins {
                    let v = kinship::capture::judge_with_scout(
                        &control,
                        &card,
                        &records,
                        Some(bin),
                        None,
                        calls,
                        skip,
                        of.as_deref(),
                        from.as_deref(),
                    )
                    .await?;
                    if !v.accepted {
                        all_ok = false;
                        if v.different.is_empty() && v.not_finished.is_empty() {
                            any_cannot = true;
                        }
                    }
                    verdicts.push(v);
                }
            }

            output::show(json, &verdicts, |vs| {
                vs.iter()
                    .map(|v| {
                        format!(
                            "{}  {}  {} of {} judged  {}  diff={} not_finished={} cannot={}",
                            v.function,
                            v.version,
                            v.same,
                            v.judged,
                            if v.accepted { "ACCEPTED" } else { "REFUSED" },
                            v.different.len(),
                            v.not_finished.len(),
                            v.cannot_be_judged.len()
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            })?;

            Ok(if all_ok {
                output::EXIT_OK
            } else if any_cannot {
                output::EXIT_CANNOT_JUDGE
            } else {
                output::EXIT_FAIL
            })
        }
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
            output::show(json, &report, |r| {
                if r.passed {
                    format!(
                        "gate ok: {} bytes ({} code), needs: [{}]",
                        r.bytes,
                        r.code_bytes,
                        r.needs.join(", ")
                    )
                } else {
                    format!("gate REFUSED:\n  {}", r.reasons.join("\n  "))
                }
            })?;
            Ok(if report.passed {
                output::EXIT_OK
            } else {
                output::EXIT_FAIL
            })
        }
        Command::Propose {
            card,
            with,
            tries,
            calls,
            best,
        } => {
            let control = open_control()?;
            let card_obj = Card::load(&card)?;
            let accepted =
                kinship::propose::propose(&control, &card_obj, &card, &with, tries, calls, best)
                    .await?;
            match accepted {
                Some(dir) => {
                    output::show(
                        json,
                        &serde_json::json!({ "accepted": dir.display().to_string() }),
                        |_| dir.display().to_string(),
                    )?;
                    Ok(output::EXIT_OK)
                }
                None => Ok(output::EXIT_FAIL),
            }
        }
        Command::Rollout {
            card,
            dir,
            steps,
            minutes,
            check,
            calls,
        } => {
            let control = open_control()?;
            let card_obj = Card::load(&card)?;
            let parsed_steps = parse_steps(&steps)?;
            let id = kinship::rollout::rollout(
                &control,
                &card_obj,
                &dir,
                &parsed_steps,
                minutes,
                check.as_deref(),
                calls,
            )
            .await?;
            output::show(json, &serde_json::json!({ "id": id, "state": "100%" }), |_| {
                format!("{id}: rollout complete")
            })?;
            Ok(output::EXIT_OK)
        }
        Command::Watch {
            ids,
            every,
            calls,
            once,
        } => {
            let control = open_control()?;
            if once {
                kinship::watch::watch_once(&control, &ids, calls).await
            } else {
                let interval = parse_duration(&every)?;
                kinship::watch::watch_loop(&control, &ids, calls, interval).await
            }
        }
        Command::Cycle {
            with,
            rounds,
            min_share,
            tries,
            calls,
        } => {
            let control = open_control()?;
            kinship::cycle::cycle(&control, &with, rounds, min_share, tries, calls, json).await?;
            Ok(output::EXIT_OK)
        }
        Command::Top {
            seconds,
            rate,
            family,
            what_if,
        } => {
            let control = open_control()?;
            let report =
                kinship::observe::top(&control, seconds, rate, family.as_deref()).await?;
            output::show(json, &report, |r| kinship::observe::format(r, what_if))?;
            Ok(output::EXIT_OK)
        }
        Command::Survey { files } => {
            let mut results = Vec::new();
            for file in &files {
                results.push(kinship::survey::survey_file(file)?);
            }
            output::show(json, &results, |rs| kinship::survey::format(rs))?;
            Ok(output::EXIT_OK)
        }
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli).await {
        Ok(code) => ExitCode::from(code as u8),
        Err(err) => {
            output::print_error(&err);
            ExitCode::from(output::EXIT_FAIL as u8)
        }
    }
}
