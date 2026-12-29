//! Whether machines that have an improvement fare worse than those that have not.

use std::collections::{BTreeMap, BTreeSet};

use kinship_plan::record::Record;
use virtax_host_module::Control;

use crate::{scout, status, vx};

/// What the family was like before a step, and who has had the improvement since.
pub struct Before {
    /// Each relative that ran, and the id its Linux gave this boot.
    boots: BTreeMap<String, String>,
    had: BTreeSet<String>,
}

/// Read only. Answers only while the machine runs programs, and changes when its Linux starts again.
fn boot(machine: &str) -> anyhow::Result<String> {
    let answer = vx::inside_within(machine, 10, &["cat", "/proc/sys/kernel/random/boot_id"])?;
    Ok(String::from_utf8_lossy(&answer).trim().to_string())
}

impl Before {
    /// A relative that does not answer now is left out: nothing that comes later can be blamed for it.
    pub fn new(parent: &str) -> anyhow::Result<Self> {
        let boots = scout::relatives(parent)?.into_iter().filter_map(|id| Some((id.clone(), boot(&id).ok()?)));
        Ok(Self { boots: boots.collect(), had: BTreeSet::new() })
    }

    /// What is wrong with a machine that has `id`, or had it since the step began, and with none that never had it.
    /// `check` is run in each machine that has it, and must end with 0.
    pub fn compare(
        &mut self,
        control: &Control,
        records: &[Record],
        id: &str,
        check: Option<&str>,
    ) -> anyhow::Result<Vec<String>> {
        let found = status::inspect(control, records, Some(id))?;
        let machines: Vec<_> = found.iter().flat_map(|one| &one.machines).collect();
        let has: Vec<&str> = machines.iter().filter(|one| one.state == "has_it").map(|one| one.id.as_str()).collect();
        self.had.extend(has.iter().map(ToString::to_string));
        let mut bad: Vec<String> = machines
            .iter()
            .filter(|one| one.state == "not_known")
            .map(|one| format!("{}: its memory has neither the old nor the new bytes", one.id))
            .collect();

        let phases: BTreeMap<String, String> = vx::list(&["machine", "list"], "machines")?
            .iter()
            .filter_map(|one| Some((one["id"].as_str()?.to_string(), one["phase"].as_str()?.to_string())))
            .collect();
        let mut signs: BTreeMap<&str, (Vec<&str>, bool)> = BTreeMap::new();
        for (machine, before) in &self.boots {
            let sign = match phases.get(machine).map(String::as_str) {
                // Asleep, moved on, or removed: that was somebody's wish.
                None | Some("hibernated" | "paused") => continue,
                Some("running") => match boot(machine) {
                    Ok(now) if now == *before => continue,
                    Ok(_) => "started again",
                    Err(_) => "does not answer",
                },
                Some(_) => "ended",
            };
            let (with, without) = signs.entry(sign).or_default();
            if self.had.contains(machine) {
                with.push(machine);
            } else {
                *without = true;
            }
        }
        for (sign, (with, without)) in signs {
            if !without {
                bad.extend(with.iter().map(|machine| format!("{machine}: {sign}")));
            }
        }
        if let Some(check) = check {
            for machine in has {
                let ask = || vx::inside_within(machine, 10, &["sh", "-c", check]);
                // A busy computer may answer late once. What is wrong stays wrong.
                let answer = ask().or_else(|_| {
                    std::thread::sleep(std::time::Duration::from_secs(5));
                    ask()
                });
                if let Err(why) = answer {
                    bad.push(format!("{machine}: the check failed: {why:#}"));
                }
            }
        }
        Ok(bad)
    }
}
