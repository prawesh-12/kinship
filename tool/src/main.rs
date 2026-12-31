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
#[command(name = "kinship", about = "Speed up a hot library function in a whole family of running virtax VMs, without a restart")]
struct Cli {
    /// Print the result as JSON
    #[arg(long, global = true)]
    json: bool,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// List the family machines on this server, with their memory layers and vmm sockets
    Machines,

    /// List leftover scouts (the temporary forks used for testing), or remove them
    Scouts {
        /// Remove all scouts and their temporary points
        #[arg(long)]
        remove: bool,
    },

    /// Show where a function is in memory, and where new code for it would go
    Where {
        /// The function's card (card.json)
        card: PathBuf,
        /// Inspect this family machine. It is only read
        #[arg(long)]
        machine: Option<String>,
        /// Ask this scout for the page map again, instead of using the cached answer
        #[arg(long)]
        scout: Option<String>,
    },

    /// Put one compiled version into use by hand. `rollout` does this step by step and is safer
    ///
    /// This does not wait for the 1,000 equal calls that `rollout` needs before every machine gets a version. Any
    /// accepted verdict is enough, and 100 calls are enough for that.
    Apply {
        /// The function's card (card.json)
        card: PathBuf,
        /// The compiled version (new.bin)
        code_bin: PathBuf,
        /// Percentage of the machines that get it
        #[arg(long, default_value_t = 100)]
        share: u8,
        /// The improvement that this version replaces. Defaults to the active one of the same function
        #[arg(long)]
        replaces: Option<String>,
        /// Name of the author for the record
        #[arg(long, default_value = "manual")]
        author: String,
        /// The verdict that accepted this code, from `judge --verdict`
        #[arg(long)]
        verdict: Option<PathBuf>,
        /// Apply without a verdict. For tests only
        #[arg(long)]
        unjudged: bool,
    },

    /// Show which machines have which improvement, read from each machine's memory
    Status {
        /// Show only this improvement
        id: Option<String>,
        /// Also repair machines whose own copy of a page hides an improvement
        #[arg(long)]
        fix: bool,
    },

    /// Change the percentage of machines that have an improvement, by hand
    ///
    /// This judges no calls, even at 100%.
    Share {
        /// The improvement, such as at_374dc0-1
        id: String,
        /// Percentage from 0 to 100
        share: u8,
    },

    /// Take back an improvement, and every improvement that rests on it
    Withdraw {
        /// The improvement, such as at_374dc0-1
        id: String,
    },

    /// Stop a scout at live calls of a function, to test capturing or to save the calls
    Capture {
        /// The function's card (card.json)
        card: PathBuf,
        /// Number of calls to stop at
        #[arg(long, default_value_t = 100)]
        calls: usize,
        /// Only stop and resume. This is the default without --keep
        #[arg(long, conflicts_with = "keep")]
        check: bool,
        /// Save each call with the memory it used, for `judge --saved`
        #[arg(long)]
        keep: bool,
        #[command(flatten)]
        origin: OriginArgs,
        /// Number of calls to let pass first
        #[arg(long, default_value_t = 0)]
        skip: usize,
    },

    /// Compare compiled versions with the original on live calls
    Judge {
        /// The function's card (card.json)
        card: PathBuf,
        /// Compiled versions (new.bin). Without any, the original is compared with itself
        code_bins: Vec<PathBuf>,
        /// Number of calls to judge
        #[arg(long, default_value_t = 300)]
        calls: usize,
        /// Use the calls saved by `capture --keep` instead of a scout. `apply` does not accept such a verdict
        #[arg(long)]
        saved: bool,
        #[command(flatten)]
        origin: OriginArgs,
        /// Number of calls to let pass first
        #[arg(long, default_value_t = 0)]
        skip: usize,
        /// Write the verdict to this file, for `apply --verdict`. Works with one version only
        #[arg(long)]
        verdict: Option<PathBuf>,
    },

    /// Compile a version and check that it is safe to insert into the library
    Gate {
        /// The function's card (card.json)
        card: PathBuf,
        /// The C source of the version
        new_c: PathBuf,
        /// Folder for new.bin and gate.json
        #[arg(short, long)]
        out: PathBuf,
        /// Maximum size in bytes
        #[arg(long, default_value_t = 4096)]
        room: usize,
        /// CPU features that the version may use, by their names in /proc/cpuinfo
        #[arg(long)]
        cpu_flags: Option<String>,
    },

    /// Ask a command, such as an AI model, for faster versions until one passes every check
    Propose {
        /// The function's card (card.json)
        card: PathBuf,
        /// Command that reads the task on stdin and writes C code to stdout
        #[arg(long)]
        with: String,
        /// Maximum number of versions to ask for
        #[arg(long, default_value_t = 8)]
        tries: usize,
        /// Number of live calls to judge each version on
        #[arg(long, default_value_t = 300)]
        calls: usize,
        /// Continue after the first accepted version and keep the fastest one
        #[arg(long)]
        best: bool,
        /// Maximum size of a version in bytes. Other functions of the library need space too
        #[arg(long, default_value_t = 4096)]
        room: usize,
        /// Continue from the last tries of an earlier command
        #[arg(long)]
        go_on: bool,
        /// Who writes the versions, such as the name of a model. Defaults to the command
        #[arg(long)]
        author: Option<String>,
    },

    /// Give an accepted version to 5, 25, then 100% of the machines, with checks at every step
    ///
    /// Before a step reaches every running machine, 1,000 live calls must have been equal. With one running machine,
    /// that is the first step.
    Rollout {
        /// The function's card (card.json)
        card: PathBuf,
        /// The folder of the accepted version, as printed by `propose`
        dir: PathBuf,
        /// Percentages of the machines, in increasing order
        #[arg(long, default_value = "5,25,100")]
        steps: String,
        /// Minutes to observe the machines after each step
        #[arg(long, default_value_t = 1)]
        minutes: u64,
        /// Command to run inside every machine that has the version. It must exit with 0
        #[arg(long)]
        check: Option<String>,
        /// Number of live calls to judge after each step
        #[arg(long, default_value_t = 300)]
        calls: usize,
        /// Accept code without a verdict. Used only to test that the rollout stops a wrong version
        #[arg(long)]
        unjudged: bool,
    },

    /// Offer an improvement to every other family with the same library, after new checks on its own calls
    Spread {
        /// The improvement, such as at_374dc0-1
        id: String,
        /// Percentages of the machines, in increasing order
        #[arg(long, default_value = "5,25,100")]
        steps: String,
        /// Minutes to observe the machines after each step
        #[arg(long, default_value_t = 1)]
        minutes: u64,
        /// Command to run inside every machine that has the version. It must exit with 0
        #[arg(long)]
        check: Option<String>,
        /// Number of live calls to judge after each step
        #[arg(long, default_value_t = 300)]
        calls: usize,
    },

    /// Keep judging active improvements on new calls, and withdraw one at the first difference
    ///
    /// It judges and withdraws on this server only.
    Watch {
        /// Watch only these improvements. Defaults to all active ones
        ids: Vec<String>,
        /// Time between rounds, such as 30s or 10m
        #[arg(long, default_value = "10m")]
        every: String,
        /// Number of live calls to judge per round
        #[arg(long, default_value_t = 300)]
        calls: usize,
        /// Run one round and exit
        #[arg(long)]
        once: bool,
        /// Also withdraw an improvement after N rounds in a row that could not judge it. Without this option, it stays
        /// active, with a warning from the third such round on
        ///
        /// A round counts if too few calls could be judged, if no program called the function, or if no scout could be
        /// created, for example because all machines sleep. So N rounds should take longer than a family is ever idle.
        /// A round that judges enough calls starts the count again. The count is kept between runs, also with --once.
        #[arg(long, value_name = "N", value_parser = clap::value_parser!(u32).range(1..))]
        withdraw_after: Option<u32>,
    },

    /// Run the whole loop: find the hottest function, propose, roll out, and check again
    Cycle {
        /// Command that reads the task on stdin and writes C code to stdout
        #[arg(long)]
        with: String,
        /// Maximum number of improvements to make
        #[arg(long, default_value_t = 1)]
        rounds: usize,
        /// Ignore functions that use less than this fraction of the CPU time
        #[arg(long, default_value_t = 0.05)]
        min_share: f64,
        /// Maximum number of versions to ask for, per function
        #[arg(long, default_value_t = 8)]
        tries: usize,
        /// Number of live calls to judge each version on
        #[arg(long, default_value_t = 300)]
        calls: usize,
        /// Maximum size of a version in bytes. Other functions of the library need space too
        #[arg(long, default_value_t = 4096)]
        room: usize,
        /// Who writes the versions, such as the name of a model. Defaults to the command
        #[arg(long)]
        author: Option<String>,
        /// Command to run inside every machine that has the version. It must exit with 0
        #[arg(long)]
        check: Option<String>,
        /// Also offer each improvement to the other families
        #[arg(long)]
        spread: bool,
    },

    /// Show which functions use the most CPU time across a family
    Top {
        /// How long to sample
        #[arg(long, default_value_t = 10)]
        seconds: u64,
        /// Samples per second for each processor
        #[arg(long, default_value_t = 100)]
        rate: u64,
        /// A memory layer of the family to profile. Defaults to the current family
        #[arg(long)]
        family: Option<String>,
        /// Show how much time would be saved if a function were this many times as fast
        #[arg(long)]
        what_if: Option<f64>,
        /// Show a separate line for each program
        #[arg(long)]
        by_program: bool,
        /// Write a draft card for this line of the table
        #[arg(long)]
        card: Option<usize>,
    },

    /// Estimate how many functions of a shared library could be improved
    Survey {
        /// Shared libraries (.so files)
        files: Vec<PathBuf>,
    },
}

/// Which scout to use. By default it is a new fork of the family's point.
#[derive(clap::Args)]
#[group(multiple = false)]
struct OriginArgs {
    /// Use this existing scout and do not remove it
    #[arg(long)]
    scout: Option<String>,
    /// Fork this point (a virtax snapshot)
    #[arg(long)]
    of: Option<String>,
    /// Fork this running family machine in its current state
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
    ensure!(steps.is_sorted(), "--steps must be in increasing order");
    Ok(steps)
}

/// Finds where a new version of the function would go in the current family.
async fn place(
    control: &Control,
    card: &Card,
    records: &[Record],
    machine: Option<&str>,
) -> anyhow::Result<whereis::Place> {
    whereis::find(control, card, records, None, machine).await
}

fn open_control() -> anyhow::Result<Control> {
    Control::open().context("cannot open the virtax_host device. Run this as root, with the kernel module loaded")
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
                let base = kinship::host::base_layer(&scout.region).context("the scout is not a fork")?;
                kinship::atlas::ask(&scout, base)?;
            }
            let place = place(&control, &card, &records, machine.as_deref()).await?;
            output::show(json, &place, |p| {
                format!(
                    "{} {}   build {}   entry {:#x}\nentry: page {}, offset {}   free space: page {}\nparent: {}   family: {} machines on this server",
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
                            let said = if done { "repaired" } else { "NOT repaired, because its memory changed during the repair" };
                            eprintln!("{} on {machine}: {said}", rec.id);
                        }
                    }
                }
            }
            let mut entries = kinship::status::inspect(&control, &records, id.as_deref())?;
            match &id {
                Some(id) => ensure!(!entries.is_empty(), "unknown improvement id: {id}"),
                None => entries.retain(|entry| kinship::scout::is_in_the_named_family(&entry.parent)),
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
            let (found, secs) = kinship::apply::set_share(&control, &id, share).await?;
            let (has_it, running) = (found.counts.has_it, found.running);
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
                let mut text = format!("no running machine uses {id} any more, after {took:.1} s");
                for one in &gone {
                    text += &format!("\n{one} is withdrawn. To turn it on again, run: kinship share {one} 100");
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
                format!("{} calls of {}   length of a stop: median {middle:.1} ms, maximum {longest:.1} ms", stops.len(), card.name)
            })?;
            // Fewer calls than requested, because the program stopped calling the function.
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
                        "  {} calls   original against itself: {} differ   length of a stop: median {:.0} ms, maximum {:.0} ms",
                        one.calls, one.old_against_old_different, one.median_stop_ms, one.max_stop_ms
                    ));
                }
                lines.join("\n")
            })?;
            // A refusal is a clearer result than "cannot be judged", so it decides the exit code.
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
                        "gate passed: {} bytes ({} bytes of code), CPU features: [{}]",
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
                format!("{id} is at {last}%")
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
            withdraw_after,
        } => {
            let control = open_control()?;
            if once {
                kinship::watch::once(&control, &ids, calls, withdraw_after, json).await
            } else {
                let interval = parse_duration(&every)?;
                kinship::watch::forever(&control, &ids, calls, interval, withdraw_after, json).await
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
                    "wrote the draft card {}. Replace every \"?\" with the value from the library's header, and save the original source \
                     next to the card as old.c.",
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

/// Waits for Ctrl-C, or for the stop signal from systemd.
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
    // Dropping the running future also removes its scouts.
    let done = tokio::select! {
        done = run(cli) => done,
        () = told_to_stop() => {
            eprintln!("kinship: stopped. Active improvements stay active. To see them, run: kinship status");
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
