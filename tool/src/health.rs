//! Checks whether machines with an improvement are doing worse than machines without it.

use std::collections::{BTreeMap, BTreeSet};

use kinship_plan::record::Record;
use virtax_host_module::Control;

use crate::{scout, status, vx};

/// The state of the family before a rollout step, and which machines have had the improvement since.
pub struct Before {
    /// Each running family machine with the boot ID that its Linux reports.
    boots: BTreeMap<String, String>,
    had: BTreeSet<String>,
}

/// Reads the boot ID. It works only while the machine can run programs, and it changes when the guest restarts.
fn boot(machine: &str) -> anyhow::Result<String> {
    let answer = vx::inside_within(machine, 10, &["cat", "/proc/sys/kernel/random/boot_id"])?;
    Ok(String::from_utf8_lossy(&answer).trim().to_string())
}

impl Before {
    /// Machines that do not respond now are left out, because a later problem with them cannot be blamed on the
    /// improvement.
    pub fn new(parent: &str) -> anyhow::Result<Self> {
        let boots = scout::relatives(parent)?.into_iter().filter_map(|id| Some((id.clone(), boot(&id).ok()?)));
        Ok(Self { boots: boots.collect(), had: BTreeSet::new() })
    }

    /// Problems with machines that have `id`, or had it since the step began. A problem that also affects a machine
    /// without the improvement does not count. `check` runs in each machine that has it and must exit with 0.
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
            .map(|one| format!("{}: its memory contains neither the old nor the new bytes", one.id))
            .collect();

        let phases: BTreeMap<String, String> = vx::list(&["machine", "list"], "machines")?
            .iter()
            .filter_map(|one| Some((one["id"].as_str()?.to_string(), one["phase"].as_str()?.to_string())))
            .collect();
        let mut signs: BTreeMap<&str, (Vec<&str>, bool)> = BTreeMap::new();
        for (machine, before) in &self.boots {
            let sign = match phases.get(machine).map(String::as_str) {
                // Asleep, moved, or removed on purpose.
                None | Some("hibernated" | "paused") => continue,
                Some("running") => match boot(machine) {
                    Ok(now) if now == *before => continue,
                    Ok(_) => "it restarted",
                    Err(_) => "it does not respond",
                },
                Some(_) => "it stopped",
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
                // A busy computer may respond late once. A real problem is still there on the second try.
                let answer = ask().or_else(|_| {
                    std::thread::sleep(std::time::Duration::from_secs(5));
                    ask()
                });
                if let Err(why) = answer {
                    bad.push(format!("{machine}: the health check failed: {why:#}"));
                }
            }
        }
        Ok(bad)
    }
}
