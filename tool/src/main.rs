use std::collections::BTreeSet;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use anyhow::{Context, ensure};
use clap::{Parser, Subcommand};
use virtax_host_module::Control;

use kinship::capture::{self, Candidate};
use kinship::library::Card;
use kinship::output;
use kinship::propose::Asked;
use kinship::rollout::Plan;
use kinship::scout::{self, Origin};
use kinship::whereis;
use kinship_plan::record::Record;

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
        /// Look into this family machine (it is only read)
        #[arg(long)]
        machine: Option<String>,
        /// Ask this scout again which page holds what, instead of using the kept answer
        #[arg(long)]
        scout: Option<String>,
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
        /// Only stop and let go, which is all it does without --keep
        #[arg(long, conflicts_with = "keep")]
        check: bool,
        /// Save each call with the memory it touched, for judge --saved
        #[arg(long)]
        keep: bool,
        #[command(flatten)]
        origin: OriginArgs,
        #[arg(long, default_value_t = 0)]
        skip: usize,
    },

    /// Judge candidate binary(ies) against the original on live scout calls
    Judge {
        card: PathBuf,
        code_bins: Vec<PathBuf>,
        #[arg(long, default_value_t = 300)]
        calls: usize,
        /// Judge the calls that capture --keep saved, without a scout. apply takes no such verdict
        #[arg(long)]
        saved: bool,
        #[command(flatten)]
        origin: OriginArgs,
        #[arg(long, default_value_t = 0)]
        skip: usize,
        /// Write the verdict of the one version judged to this file, for apply --verdict
        #[arg(long)]
        verdict: Option<PathBuf>,
    },

    /// Check whether a candidate C file has a valid form to patch into a shared library
    Gate {
        card: PathBuf,
        new_c: PathBuf,
        #[arg(short, long)]
        out: PathBuf,
        #[arg(long, default_value_t = 4096)]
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
        /// Go on after the first accepted version, and take the fastest
        #[arg(long)]
        best: bool,
        /// The most bytes a version may have: the library's other functions need room too
        #[arg(long, default_value_t = 4096)]
        room: usize,
        /// Go on from the last tries of an earlier command
        #[arg(long)]
        go_on: bool,
        /// Who writes the versions, such as a model's name; the command when not given
        #[arg(long)]
        author: Option<String>,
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
        /// Take code without a verdict: only to see that the rollout stops a wrong version
        #[arg(long)]
        unjudged: bool,
    },

    /// Give an improvement to every other family here that has the same library, each after a live check of its own
    Spread {
        id: String,
        #[arg(long, default_value = "5,25,100")]
        steps: String,
        #[arg(long, default_value_t = 1)]
        minutes: u64,
        /// Run inside every machine that has it, while it is rolled out; must end with 0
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
        /// The most bytes a version may have: the library's other functions need room too
        #[arg(long, default_value_t = 4096)]
        room: usize,
        #[arg(long)]
        author: Option<String>,
        /// Run inside every machine that has a new version, while it is rolled out; must end with 0
        #[arg(long)]
        check: Option<String>,
        /// Offer each improvement to every other family here, too
        #[arg(long)]
        spread: bool,
    },

    /// Sample all relatives in a family and rank hot library functions
    Top {
        #[arg(long, default_value_t = 10)]
        seconds: u64,
        #[arg(long, default_value_t = 100)]
        rate: u64,
        #[arg(long)]
        family: Option<String>,
        /// Show what a function that is this many times as fast would free
        #[arg(long)]
        what_if: Option<f64>,
        /// A line of its own for each program
        #[arg(long)]
        by_program: bool,
        /// Begin a card for this line of the table
        #[arg(long)]
        card: Option<usize>,
    },

    /// Survey ELF shared libraries to estimate how many functions qualify
    Survey { files: Vec<PathBuf> },
}

/// Where the scout comes from: a fork of the family's point when nothing is given.
#[derive(clap::Args)]
#[group(multiple = false)]
struct OriginArgs {
    /// Use this scout, and leave it there
    #[arg(long)]
    scout: Option<String>,
    /// Fork this point
    #[arg(long)]
    of: Option<String>,
    /// Fork this running relative as it is now
    #[arg(long)]
    from: Option<String>,
}

impl OriginArgs {
    fn or_family_of<'a>(&'a self, machine: &'a str) -> Origin<'a> {
        match (&self.scout, &self.of, &self.from) {
            (Some(scout), ..) => Origin::Existing(scout),
            (_, Some(point), _) => Origin::Point(point),
            (.., Some(relative)) => Origin::Relative(relative),
            _ => Origin::FamilyOf(machine),
        }
    }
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
    let steps = spec
        .split(',')
        .map(|p| p.trim().parse::<u8>().ok().filter(|step| (1..=100).contains(step)))
        .collect::<Option<Vec<u8>>>()
        .context("--steps takes numbers from 1 to 100, such as 5,25,100")?;
    ensure!(steps.is_sorted(), "--steps must grow");
    Ok(steps)
}

/// The function's place for a new version of it, in the family that is worked on.
async fn place(
    control: &Control,
    card: &Card,
    records: &[Record],
    machine: Option<&str>,
) -> anyhow::Result<whereis::Place> {
    whereis::find(control, card, records, None, machine).await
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
                        let chain: Vec<&str> = r["chain"].as_array().into_iter().flatten().filter_map(|one| one.as_str()).collect();
                        format!(
                            "{}  {} MiB  {}\n  {}",
                            r["id"].as_str().unwrap_or(""),
                            r["size"].as_u64().unwrap_or(0) >> 20,
                            r["socket"].as_str().unwrap_or("no vmm"),
                            chain.join("\n  ")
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
        Command::Where { card, machine, scout } => {
            let control = open_control()?;
            let card = Card::load(&card)?;
            let records = kinship::apply::load_all_records()?;
            if let Some(scout) = scout {
                let scout = scout::get(Origin::Existing(&scout)).await?;
                let base = kinship::host::base_layer(&scout.region).context("the scout is no fork")?;
                kinship::atlas::ask(&scout, base)?;
            }
            let place = place(&control, &card, &records, machine.as_deref()).await?;
            output::show(json, &place, |p| {
                format!(
                    "{} {}   build {}   entry {:#x}\nentry: page {}, place {}   free place: page {}\nparent: {}   family: {} machines here",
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
                None,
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
                let _lock = kinship::lock::Lock::acquire(Duration::from_secs(60))?;
                for rec in &records {
                    if id.as_deref().is_none_or(|i| i == rec.id) {
                        for (machine, done) in kinship::status::fix(&control, &records, &rec.id).await? {
                            let said = if done { "mended" } else { "NOT mended: its bytes changed meanwhile" };
                            eprintln!("{} on {machine}: {said}", rec.id);
                        }
                    }
                }
            }
            let mut entries = kinship::status::inspect(&control, &records, id.as_deref())?;
            if let Some(id) = &id {
                ensure!(!entries.is_empty(), "unknown improvement id: {id}");
            }
            let asleep = kinship::status::count_asleep()?;
            for entry in &mut entries {
                entry.counts.asleep = asleep;
            }
            output::show(json, &entries, |es| kinship::status::format(es))?;
            Ok(output::EXIT_OK)
        }
        Command::Share { id, share } => {
            let control = open_control()?;
            let (has_it, running, secs) = kinship::apply::set_share(&control, &id, share).await?;
            output::show(
                json,
                &serde_json::json!({ "id": id, "share": share, "has_it": has_it, "running": running, "seconds": secs }),
                |_| format!("{id}: share {share}% ({has_it}/{running} after {secs:.1} s)"),
            )?;
            Ok(output::EXIT_OK)
        }
        Command::Withdraw { id } => {
            let control = open_control()?;
            let start = std::time::Instant::now();
            let gone = kinship::apply::withdraw(&control, &id).await?;
            let took = start.elapsed().as_secs_f64();
            output::show(json, &serde_json::json!({ "withdrawn": gone }), |_| {
                let mut text = format!("no running machine has a door of {id} any more, after {took:.1} s");
                for one in &gone {
                    let dir = kinship::apply::improvement_dir(one);
                    let dir = dir.display();
                    text += &format!(
                        "\n{one} is withdrawn. Again: kinship apply {dir}/card.json {dir}/new.bin --verdict {dir}/verdict.json"
                    );
                }
                text
            })?;
            Ok(output::EXIT_OK)
        }
        Command::Capture { card, calls, check: _, keep, origin, skip } => {
            let control = open_control()?;
            let card = Card::load(&card)?;
            let records = kinship::apply::load_all_records()?;
            let place = place(&control, &card, &records, None).await?;
            let scout = scout::get(origin.or_family_of(&place.machine)).await?;
            let mut stops =
                capture::capture(&control, &card, &place, &records, &scout, calls, skip, keep).await?;
            stops.sort_by(f64::total_cmp);
            let middle = stops.get(stops.len() / 2).copied().unwrap_or(0.0);
            let longest = stops.last().copied().unwrap_or(0.0);
            output::show(json, &serde_json::json!({ "calls": stops.len(), "stops_ms": stops }), |_| {
                format!("{} calls of {}   one stop: {middle:.1} ms in the middle, {longest:.1} ms at most", stops.len(), card.name)
            })?;
            // Fewer than asked: the program stopped calling it.
            Ok(if stops.len() == calls { output::EXIT_OK } else { output::EXIT_CANNOT_JUDGE })
        }
        Command::Judge { card, code_bins, calls, saved, origin, skip, verdict } => {
            ensure!(verdict.is_none() || code_bins.len() == 1, "--verdict needs exactly one version");
            let control = open_control()?;
            let card = Card::load(&card)?;
            let records = kinship::apply::load_all_records()?;
            let place = place(&control, &card, &records, None).await?;
            let candidates =
                code_bins.iter().map(|file| Candidate::new(&place, file)).collect::<anyhow::Result<Vec<_>>>()?;
            let verdicts = if saved {
                tokio::task::block_in_place(|| capture::judge_saved(&card, &place, &records, &candidates, calls))?
            } else {
                let scout = scout::get(origin.or_family_of(&place.machine)).await?;
                capture::judge(&control, &card, &place, &records, &scout, &candidates, calls, skip).await?
            };
            if let (Some(file), [found]) = (&verdict, &verdicts[..]) {
                std::fs::write(file, serde_json::to_vec_pretty(found)?)
                    .with_context(|| format!("writing {}", file.display()))?;
            }
            output::show(json, &verdicts, |all| {
                let mut lines: Vec<String> = all.iter().map(capture::Verdict::text).collect();
                if let Some(one) = all.first() {
                    lines.push(format!(
                        "  {} calls   old against old: {} differ   one stop: {:.0} ms in the middle, {:.0} ms at most",
                        one.calls, one.old_against_old_different, one.median_stop_ms, one.max_stop_ms
                    ));
                }
                lines.join("\n")
            })?;
            // A refusal says more than "cannot be judged": it comes first.
            let codes: Vec<i32> = verdicts.iter().map(capture::Verdict::exit_code).collect();
            let worst = [output::EXIT_FAIL, output::EXIT_CANNOT_JUDGE].into_iter().find(|code| codes.contains(code));
            Ok(worst.unwrap_or(output::EXIT_OK))
        }
        Command::Gate {
            card,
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
            let report = kinship::gate::check(&new_c, &out, room, flags.as_ref(), kinship::gate::own_check(&card).as_deref())?;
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
            room,
            go_on,
            author,
        } => {
            let control = open_control()?;
            let card_obj = Card::load(&card)?;
            let asked = Asked { command: &with, author: author.as_deref(), tries, calls, best, room, go_on };
            let accepted = kinship::propose::propose(&control, &card_obj, &card, &asked).await?;
            match accepted {
                Some(dir) => {
                    output::show(
                        json,
                        &serde_json::json!({ "accepted": dir.display().to_string() }),
                        |_| dir.display().to_string(),
                    )?;
                    Ok(output::EXIT_OK)
                }
                None => anyhow::bail!("no version of {} was accepted in {tries} tries", card_obj.name),
            }
        }
        Command::Rollout {
            card,
            dir,
            steps,
            minutes,
            check,
            calls,
            unjudged,
        } => {
            let control = open_control()?;
            let card_obj = Card::load(&card)?;
            let parsed_steps = parse_steps(&steps)?;
            let last = parsed_steps.last().copied().unwrap_or(0);
            let plan = Plan { steps: &parsed_steps, minutes, check: check.as_deref(), calls, unjudged, machine: None };
            let id = kinship::rollout::rollout(&control, &card_obj, &dir, &plan).await?;
            output::show(json, &serde_json::json!({ "id": id, "share": last }), |_| {
                format!("{id} is at share {last}")
            })?;
            Ok(output::EXIT_OK)
        }
        Command::Spread { id, steps, minutes, check, calls } => {
            let control = open_control()?;
            let steps = parse_steps(&steps)?;
            let plan = Plan { steps: &steps, minutes, check: check.as_deref(), calls, unjudged: false, machine: None };
            let families = kinship::spread::spread(&control, &id, &plan).await?;
            output::show(json, &families, |all| kinship::spread::format(all))?;
            Ok(kinship::spread::exit_code(&families))
        }
        Command::Watch {
            ids,
            every,
            calls,
            once,
        } => {
            let control = open_control()?;
            if once {
                kinship::watch::once(&control, &ids, calls, json).await
            } else {
                let interval = parse_duration(&every)?;
                kinship::watch::forever(&control, &ids, calls, interval, json).await
            }
        }
        Command::Cycle {
            with,
            rounds,
            min_share,
            tries,
            calls,
            room,
            author,
            check,
            spread,
        } => {
            let control = open_control()?;
            let asked = Asked { command: &with, author: author.as_deref(), tries, calls, best: false, room, go_on: false };
            let plan = Plan { steps: &[5, 25, 100], minutes: 1, check: check.as_deref(), calls, unjudged: false, machine: None };
            let improved = kinship::cycle::cycle(&control, &asked, &plan, rounds, min_share, spread, json).await?;
            Ok(if improved == rounds { output::EXIT_OK } else { output::EXIT_FAIL })
        }
        Command::Top {
            seconds,
            rate,
            family,
            what_if,
            by_program,
            card,
        } => {
            let control = open_control()?;
            let asked = kinship::observe::Asked { seconds, rate, family: family.as_deref(), by_program };
            let report = kinship::observe::top(&control, &asked).await?;
            output::show(json, &report, |r| kinship::observe::format(r, what_if))?;
            if let Some(number) = card {
                let line = number.checked_sub(1).and_then(|at| report.lines.get(at));
                let path = kinship::observe::begin_card(line.with_context(|| format!("the table has no line {number}"))?)?;
                eprintln!(
                    "{} is begun. Fill in every \"?\" by hand, from the library's header, and put the original's source \
                     beside it as old.c.",
                    path.display()
                );
            }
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

/// Ctrl-C, or systemd's stop.
async fn told_to_stop() {
    use tokio::signal::unix::{SignalKind, signal};
    let (Ok(mut interrupt), Ok(mut terminate)) =
        (signal(SignalKind::interrupt()), signal(SignalKind::terminate()))
    else {
        return std::future::pending().await;
    };
    tokio::select! {
        _ = interrupt.recv() => {}
        _ = terminate.recv() => {}
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    // Dropping what runs is what removes its scouts.
    let done = tokio::select! {
        done = run(cli) => done,
        () = told_to_stop() => {
            eprintln!("kinship: stopped. What is given out stays so: see kinship status");
            return ExitCode::from(130);
        }
    };
    match done {
        Ok(code) => ExitCode::from(code as u8),
        Err(err) => {
            eprintln!("kinship: {err:#}");
            ExitCode::from(output::exit_code(&err) as u8)
        }
    }
}
