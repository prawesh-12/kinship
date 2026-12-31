//! `kinship spread`: offers one improvement to other families. Each family on this server with the same build of the
//! library gets its own two layers, and so does each extra copy of the file within a family. The code is reused, but it
//! is judged again on that family's own live calls.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, bail, ensure};
use kinship_plan::record::Record;
use serde::Serialize;
use virtax_host_module::Control;

use crate::apply;
use crate::atlas;
use crate::capture::{self, Candidate};
use crate::gate;
use crate::host::{self, SPREAD};
use crate::library::{self, Card};
use crate::output;
use crate::rollout::{self, Plan};
use crate::scout::{self, Origin};
use crate::whereis;

/// The result for one family.
#[derive(Debug, Clone, Serialize)]
pub struct Family {
    /// The family's lowest layer, which no other family shares.
    pub base: String,
    /// The path of the file in this family. A machine can have the same program at two paths.
    pub file: String,
    pub machines: usize,
    /// The improvement the family has now, if it got one.
    pub id: Option<String>,
    /// True if the code could not be judged here. That is different from being refused.
    pub not_judged: bool,
    pub result: String,
}

/// Offers the code of `id` to every other running family that has the same build of the library.
pub async fn spread(control: &Control, id: &str, plan: &Plan<'_>) -> anyhow::Result<Vec<Family>> {
    let records = apply::load_all_records()?;
    let record = records.iter().find(|one| one.id == id).with_context(|| format!("unknown improvement id: {id}"))?;
    ensure!(record.share == 100, "{id} is at {}%. Roll it out to 100% of its own family before you spread it", record.share);
    let mut found = Vec::new();
    for (base, ids) in scout::families()? {
        let Some(machine) = ids.first() else { continue };
        let machines = host::machines()?;
        let own = ids.iter().filter_map(|id| machines.get(id)).any(|region| region.under.contains(&record.parent));
        let files = copies(record, &base, machine).await?;
        if files.is_empty() {
            let result = format!("skipped: no program in this family uses {}", record.function.file);
            eprintln!("{base}: {result}");
            let file = record.function.file.clone();
            found.push(Family { base: base.clone(), file, machines: ids.len(), id: None, not_judged: true, result });
        }
        for file in files {
            if own && file == record.function.file {
                continue;
            }
            eprintln!("{base}, {file}: {} machines", ids.len());
            let mut family =
                Family { base: base.clone(), file, machines: ids.len(), id: None, not_judged: false, result: String::new() };
            match give(control, record, plan, machine, &base, &family.file).await {
                Ok(Given::Now(new)) => {
                    family.result = format!("{new} is at {}%", plan.steps.last().copied().unwrap_or(0));
                    family.id = Some(new);
                }
                Ok(Given::Before(old)) => {
                    family.result = format!("already has the same code, as {old}");
                    family.id = Some(old);
                }
                Err(why) => {
                    family.not_judged = output::exit_code(&why) == output::EXIT_CANNOT_JUDGE;
                    family.result = format!("skipped: {why:#}");
                }
            }
            eprintln!("  {}", family.result);
            found.push(family);
        }
    }
    Ok(found)
}

/// The paths in the family's memory where this file appears: the path in the record, and any other path with the same
/// name.
async fn copies(record: &Record, base: &str, machine: &str) -> anyhow::Result<BTreeSet<String>> {
    let own = Path::new(&record.function.file);
    let mut files = BTreeSet::new();
    for line in atlas::of_family(base, machine).await? {
        let there = Path::new(&line.file);
        // The card says libz.so.1, which is a link to the file that is mapped, libz.so.1.3.1.
        if library::is_library(&record.function.file, &line.file) {
            files.insert(record.function.file.clone());
        } else if there.file_name() == own.file_name() {
            files.insert(line.file);
        }
    }
    Ok(files)
}

enum Given {
    Now(String),
    Before(String),
}

async fn give(
    control: &Control,
    record: &Record,
    plan: &Plan<'_>,
    machine: &str,
    base: &str,
    file: &str,
) -> anyhow::Result<Given> {
    let from = apply::improvement_dir(&record.id);
    let card = Card { file: file.to_string(), ..Card::load(&from.join("card.json"))? };
    let records = apply::load_all_records()?;
    let place = whereis::find(control, &card, &records, None, Some(machine)).await?;
    ensure!(
        place.function.build_id == record.function.build_id,
        "its {} is a different build: {}",
        card.file,
        place.function.build_id
    );
    let code = |id: &str| fs::read(apply::improvement_dir(id).join("new.bin")).ok();
    if let Some(same) = place.replaces.as_ref().filter(|same| code(same).is_some() && code(same) == code(&record.id)) {
        return Ok(Given::Before(same.clone()));
    }

    let dir = PathBuf::from(SPREAD).join(&record.id).join(base).join(file.replace('/', "_"));
    host::make_state_dir()?;
    fs::create_dir_all(&dir)?;
    for name in ["new.bin", "gate.json", "author.txt"] {
        fs::copy(from.join(name), dir.join(name)).with_context(|| format!("copying {name} of {}", record.id))?;
    }
    let scout = scout::get(Origin::FamilyOf(machine)).await?;
    // The code might still run on this server, but virtax can move such a machine to a server without the feature.
    let shown = scout::cpu_flags(&scout)?;
    let hidden: Vec<String> = gate::needs(&dir.join("new.bin"))?.into_iter().filter(|need| !shown.contains(need)).collect();
    ensure!(hidden.is_empty(), "the code needs {}, and the CPU of its machines does not have it", hidden.join(", "));
    let candidates = [Candidate::new(&place, &dir.join("new.bin"))?];
    let verdicts = capture::judge(control, &card, &place, &records, &scout, &candidates, plan.calls, 0).await;
    drop(scout);
    // A family that never calls the function cannot be judged. That is not a refusal.
    let verdict = verdicts.map_err(|why| output::CannotJudge(format!("{why:#}")))?;
    let verdict = verdict.into_iter().next().context("no verdict")?;
    eprintln!("  {}", verdict.text());
    fs::write(dir.join("verdict.json"), serde_json::to_vec_pretty(&verdict)?)?;
    if verdict.is_refused() {
        bail!("REFUSED in this family: {}", verdict.smallest_issue().map(|issue| issue.text()).unwrap_or_default());
    }
    if !verdict.accepted {
        let told = format!("{} of {} calls could be judged", verdict.judged, verdict.calls);
        return Err(output::CannotJudge(told).into());
    }
    let here = Plan { machine: Some(machine), ..*plan };
    let new = rollout::rollout(control, &card, &dir, &here).await?;
    apply::log(&new, "spread", "given", serde_json::json!({ "from": record.id }))?;
    Ok(Given::Now(new))
}

pub fn format(families: &[Family]) -> String {
    if families.is_empty() {
        return "there is no other running family on this server, and no other copy of the file".into();
    }
    let line = |one: &Family| format!("{}  {}  {} machines  {}", one.base, one.file, one.machines, one.result);
    families.iter().map(line).collect::<Vec<_>>().join("\n")
}

/// Exit code. 0: every other family has it. 3: one could not be judged. 1: one was left out for another reason.
pub fn exit_code(families: &[Family]) -> i32 {
    let out = |one: &&Family| one.id.is_none();
    match families.iter().filter(out).map(|one| one.not_judged).reduce(|all, one| all && one) {
        None => output::EXIT_OK,
        Some(true) => output::EXIT_CANNOT_JUDGE,
        Some(false) => output::EXIT_FAIL,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_family_left_out_is_never_an_ok() {
        let family = |id: Option<&str>, not_judged| Family {
            base: "b".into(),
            file: "f".into(),
            machines: 1,
            id: id.map(String::from),
            not_judged,
            result: String::new(),
        };
        assert_eq!(exit_code(&[]), output::EXIT_OK);
        assert_eq!(exit_code(&[family(Some("crc32_z-3"), false)]), output::EXIT_OK);
        assert_eq!(exit_code(&[family(Some("crc32_z-3"), false), family(None, true)]), output::EXIT_CANNOT_JUDGE);
        assert_eq!(exit_code(&[family(None, true), family(None, false)]), output::EXIT_FAIL);
    }
}
