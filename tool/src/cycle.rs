//! The whole loop in one command: observe -> propose -> rollout -> spread -> judge again. Every decision is made by the
//! single commands.

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, ensure};
use serde_json::json;
use virtax_host_module::Control;

use crate::library::Card;
use crate::observe::{self, Improve, TopLine};
use crate::propose::{self, Asked};
use crate::rollout::{self, Plan};
use crate::{output, spread, watch};

/// The folder with what is known about each function.
pub fn functions() -> PathBuf {
    let home = std::env::var("KINSHIP_HOME").map_or_else(|_| Path::new(env!("CARGO_MANIFEST_DIR")).join(".."), PathBuf::from);
    home.join("functions")
}

/// Every card there is, with its path. One that cannot be read is an error: a function without a card gets no door.
pub fn all_cards() -> anyhow::Result<Vec<(PathBuf, Card)>> {
    let all = functions();
    let mut cards = Vec::new();
    for library in std::fs::read_dir(&all).with_context(|| format!("reading {}", all.display()))? {
        for function in std::fs::read_dir(library?.path())? {
            let path = function?.path().join("card.json");
            if path.is_file() {
                let card = Card::load(&path)?;
                cards.push((path, card));
            }
        }
    }
    Ok(cards)
}

/// The card for a line of `top`. The library's file may have a longer name than its card says, and a program may lie on
/// the disk twice, as git does: then the card is made out to the copy that is hot.
fn card_for(line: &TopLine) -> anyhow::Result<Option<(PathBuf, Card)>> {
    let of_it = all_cards()?.into_iter().filter(|(_, card)| Some(&card.name) == line.function.as_ref());
    let mut found = None;
    for (path, card) in of_it {
        if card.is_file(&line.file) {
            return Ok(Some((path, card)));
        }
        if Path::new(&card.file).file_name() == Path::new(&line.file).file_name() {
            found = Some((path, Card { file: line.file.clone(), ..card }));
        }
    }
    Ok(found)
}

/// Up to `rounds` improvements, each of the function that is hottest by then, and offered to the other families too when
/// `to_all`. Gives how many there were.
#[allow(clippy::too_many_arguments)]
pub async fn cycle(
    control: &Control,
    asked: &Asked<'_>,
    plan: &Plan<'_>,
    rounds: usize,
    min_share: f64,
    to_all: bool,
    json: bool,
) -> anyhow::Result<usize> {
    let mut improved = 0;
    let mut given = Vec::new();
    for round in 1..=rounds {
        let tell = |stage: &str, function: Option<&str>, result: &str| {
            if json {
                println!("{}", json!({ "round": round, "stage": stage, "function": function, "result": result }));
            } else {
                eprintln!("round {round}: {stage} {}: {result}", function.unwrap_or(""));
            }
        };
        // Agents go from one kind of work to another within seconds.
        let report = observe::top(control, &observe::Asked { seconds: 60, rate: 100, family: None, by_program: false }).await?;
        let hot: Vec<_> = report.lines.iter().filter(|line| line.share >= min_share && line.function.is_some()).collect();
        tell("top", None, &hot.iter().filter_map(|line| line.function.as_deref()).collect::<Vec<_>>().join(", "));

        let before = improved;
        for line in hot.into_iter().filter(|line| line.improve == Improve::CanHaveADoor) {
            let function = line.function.as_deref();
            let Some((path, card)) = card_for(line)? else {
                tell("skip", function, "needs a card: kinship top --card N writes the beginning of one");
                continue;
            };
            let dir = match propose::propose(control, &card, &path, asked).await {
                Ok(Some(dir)) => dir,
                Ok(None) => {
                    tell("propose", function, "no version was accepted");
                    continue;
                }
                Err(why) => {
                    tell("propose", function, &format!("{why:#}"));
                    continue;
                }
            };
            tell("propose", function, &format!("accepted: {}", dir.display()));
            match rollout::rollout(control, &card, &dir, plan).await {
                Ok(id) => {
                    tell("rollout", function, &format!("{id} is at 100"));
                    improved += 1;
                    given.push(id.clone());
                    if to_all {
                        for family in spread::spread(control, &id, plan).await? {
                            tell("spread", function, &format!("{} in the family {}: {}", family.file, family.base, family.result));
                            given.extend(family.id);
                        }
                    }
                    break;
                }
                Err(why) => tell("rollout", function, &format!("{why:#}")),
            }
        }
        if improved == before {
            break;
        }
    }
    if !given.is_empty() {
        // Says of each what it finds, and withdraws one that differs.
        let code = watch::once(control, &given, plan.calls, json).await?;
        ensure!(code == output::EXIT_OK, "judging again what was given out ended with {code}");
    }
    let watched = Command::new("systemctl").args(["is-active", "--quiet", "kinship-watch"]).status();
    if improved > 0 && !watched.is_ok_and(|status| status.success()) {
        eprintln!(
            "nothing goes on judging what was given out. Start it with:\n  sudo systemd-run --unit kinship-watch \
             --collect --property=Restart=on-failure --property=SuccessExitStatus=130 \
             $HOME/virtax/kinship/demo/vm/k watch --every 10m"
        );
    }
    Ok(improved)
}
