//! Full closed loop: observe -> propose -> rollout -> (watch).

use std::path::{Path, PathBuf};

use serde_json::json;
use virtax_host_module::Control;

use crate::library::Card;
use crate::observe;
use crate::propose;
use crate::rollout;

fn find_card_for(file: &str, func: &str) -> Option<PathBuf> {
    let lib_name = Path::new(file).file_name()?.to_str()?;
    let home = std::env::var("KINSHIP_HOME").unwrap_or_else(|_| "kinship".into());
    let path = PathBuf::from(home)
        .join("functions")
        .join(lib_name)
        .join(func)
        .join("card.json");
    path.is_file().then_some(path)
}

/// Run `rounds` iterations of the observe -> propose -> rollout loop.
pub async fn cycle(
    control: &Control,
    command: &str,
    rounds: usize,
    min_share: f64,
    tries: usize,
    calls: usize,
    json_lines: bool,
) -> anyhow::Result<()> {
    for round in 1..=rounds {
        let report = observe::top(control, 10, 100, None).await?;
        if json_lines {
            println!(
                "{}",
                json!({
                    "round": round,
                    "stage": "top",
                    "function": serde_json::Value::Null,
                    "result": format!("{} lines", report.lines.len())
                })
            );
        }

        let mut improved_any = false;
        for line in &report.lines {
            if line.share < min_share {
                continue;
            }
            let Some(ref fname) = line.function else {
                continue;
            };
            if line.improve != "can_have_a_door" {
                continue;
            }
            let Some(card_path) = find_card_for(&line.file, fname) else {
                eprintln!("skip {fname} ({:.1}%): needs a card (kinship top --card)", line.share * 100.0);
                if json_lines {
                    println!(
                        "{}",
                        json!({
                            "round": round,
                            "stage": "skip",
                            "function": fname,
                            "result": "needs a card"
                        })
                    );
                }
                continue;
            };

            let card = Card::load(&card_path)?;
            let accepted = propose::propose(control, &card, &card_path, command, tries, calls, false).await?;
            if json_lines {
                println!(
                    "{}",
                    json!({
                        "round": round,
                        "stage": "propose",
                        "function": fname,
                        "result": if accepted.is_some() { "accepted" } else { "none" }
                    })
                );
            }
            let Some(dir) = accepted else {
                continue;
            };

            let rolled = rollout::rollout(control, &card, &dir, &[5, 25, 100], 1, None, calls).await;
            if json_lines {
                println!(
                    "{}",
                    json!({
                        "round": round,
                        "stage": "rollout",
                        "function": fname,
                        "result": if rolled.is_ok() { "100%" } else { "withdrawn" }
                    })
                );
            }
            if rolled.is_ok() {
                improved_any = true;
                break;
            }
        }

        if !improved_any {
            eprintln!("cycle round {round}: no qualifying function improved");
            break;
        }
    }

    eprintln!(
        "tip: keep judging after 100% with:\n  sudo systemd-run --unit kinship-watch --property=Restart=on-failure $HOME/virtax/kinship/demo/vm/k watch --every 10m"
    );
    Ok(())
}
