//! Maps file offsets to guest-physical pages, using the static `atlas` helper inside a scout.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use anyhow::{Context, ensure};

use crate::host::{self, ATLAS_CACHE};
use crate::scout::{self, Origin, Scout};
use crate::vx;

const ATLAS_BIN: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/atlas"));

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub page: u64,
    pub offset: u64,
    pub pid: Option<u32>,
    pub address: Option<u64>,
    pub pinned: bool,
    pub file: String,
}

fn number(text: &str) -> Option<u64> {
    match text.strip_prefix("0x") {
        Some(digits) => u64::from_str_radix(digits, 16).ok(),
        None => text.parse().ok(),
    }
}

fn parse_line(line: &str) -> Option<Line> {
    let mut words = line.splitn(6, ' ');
    Some(Line {
        page: number(words.next()?)?,
        offset: number(words.next()?)?,
        pid: words.next()?.parse().ok(),
        address: number(words.next()?),
        pinned: words.next()? == "pinned",
        file: words.next()?.to_string(),
    })
}

pub fn parse(raw: &str) -> Vec<Line> {
    raw.lines().filter_map(parse_line).collect()
}

fn cache(base: &str, what: &str) -> PathBuf {
    PathBuf::from(ATLAS_CACHE).join(format!("{base}.{what}"))
}

/// Lists every code page that a program has used, then every page of those files that is in memory. The second part is
/// needed because programs may never touch the end of a library, which is where the free space is.
const EVERY_PAGE: &str = r#"/tmp/kinship-atlas > /tmp/kinship-atlas.txt && cat /tmp/kinship-atlas.txt
cut -d' ' -f6- /tmp/kinship-atlas.txt | sort -u | while IFS= read -r file; do /tmp/kinship-atlas "$file" 2>/dev/null; done
rm -f /tmp/kinship-atlas.txt"#;

/// Asks this scout which page holds which part of each program's code, and what the programs are called. Caches both
/// answers.
pub fn ask(scout: &Scout, base: &str) -> anyhow::Result<Vec<Line>> {
    vx::put(&scout.machine, ATLAS_BIN, "/tmp/kinship-atlas")?;
    vx::inside(&scout.machine, &["chmod", "+x", "/tmp/kinship-atlas"])?;
    let raw = String::from_utf8_lossy(&vx::inside(&scout.machine, &["sh", "-c", EVERY_PAGE])?).into_owned();
    let lines = parse(&raw);
    ensure!(!lines.is_empty(), "the atlas helper found no code pages in the scout");
    let names = vx::inside(
        &scout.machine,
        &["sh", "-c", "for p in /proc/[0-9]*; do echo \"${p#/proc/} $(cat $p/comm 2>/dev/null)\"; done"],
    )?;
    host::make_state_dir()?;
    fs::create_dir_all(ATLAS_CACHE)?;
    fs::write(cache(base, "comm"), names)?;
    fs::write(cache(base, "txt"), raw)?;
    Ok(lines)
}

/// The atlas of the family whose lowest layer is `base`. That layer never changes, so the atlas is created once, in a
/// scout and never in a family machine.
pub async fn of_family(base: &str, machine: &str) -> anyhow::Result<Vec<Line>> {
    let kept = cache(base, "txt");
    if kept.is_file() {
        return Ok(parse(&fs::read_to_string(&kept).with_context(|| format!("reading {}", kept.display()))?));
    }
    ask(&scout::get(Origin::FamilyOf(machine)).await?, base)
}

/// The names of the family's programs, by process ID.
pub fn programs(base: &str) -> BTreeMap<u32, String> {
    let raw = fs::read_to_string(cache(base, "comm")).unwrap_or_default();
    raw.lines()
        .filter_map(|line| line.split_once(' '))
        .filter_map(|(pid, name)| Some((pid.parse().ok()?, name.trim().to_string())))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_are_read_as_atlas_prints_them() {
        let raw = "81234 32768 412 0x7f12a4608000 pinned /usr/lib/libz.so.1.3.1\n7 0 - - loose /a b\nnonsense\n";
        let lines = parse(raw);
        assert_eq!(lines.len(), 2);
        assert_eq!((lines[0].page, lines[0].offset, lines[0].pid), (81234, 32768, Some(412)));
        assert_eq!((lines[0].address, lines[0].pinned), (Some(0x7f12_a460_8000), true));
        assert_eq!((lines[1].pid, lines[1].address, lines[1].pinned), (None, None, false));
        assert_eq!(lines[1].file, "/a b");
    }
}
