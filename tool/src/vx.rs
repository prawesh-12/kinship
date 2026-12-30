//! Thin wrapper around the `vx` CLI for cluster operations.

use std::io::Write;
use std::process::{Command, Stdio};

use anyhow::{Context, bail};
use serde_json::Value;

pub fn bytes(words: &[&str]) -> anyhow::Result<Vec<u8>> {
    let done = Command::new("vx")
        .args(words)
        .stdin(Stdio::null())
        .output()
        .context("vx failed to start")?;
    if !done.status.success() {
        bail!(
            "vx {}: {}",
            words.join(" "),
            String::from_utf8_lossy(&done.stderr).trim()
        );
    }
    Ok(done.stdout)
}

/// Call `vx <words> --json` and parse stdout as JSON.
/// Inserts `--json` before any `--` argument separator.
pub fn json(words: &[&str]) -> anyhow::Result<Value> {
    let mut args: Vec<&str> = Vec::with_capacity(words.len() + 1);
    if let Some(sep) = words.iter().position(|w| *w == "--") {
        args.extend_from_slice(&words[..sep]);
        args.push("--json");
        args.extend_from_slice(&words[sep..]);
    } else {
        args.extend_from_slice(words);
        args.push("--json");
    }
    let out = bytes(&args)?;
    serde_json::from_slice(&out).with_context(|| format!("vx {} returned invalid JSON", args.join(" ")))
}

/// Run a command inside a running virtax machine (`vx machine exec ID -- <words>`).
pub fn inside(machine: &str, words: &[&str]) -> anyhow::Result<Vec<u8>> {
    let mut args = vec!["machine", "exec", machine, "--"];
    args.extend_from_slice(words);
    bytes(&args)
}

/// Like [`inside`], but gives up after `seconds`, for a machine that may not respond.
pub fn inside_within(machine: &str, seconds: u32, words: &[&str]) -> anyhow::Result<Vec<u8>> {
    let done = Command::new("timeout")
        .arg(seconds.to_string())
        .args(["vx", "machine", "exec", machine, "--"])
        .args(words)
        .stdin(Stdio::null())
        .output()
        .context("timeout failed to start")?;
    match done.status.code() {
        Some(0) => Ok(done.stdout),
        Some(124) => bail!("there was no answer within {seconds} s"),
        _ => bail!("{}: {}", done.status, String::from_utf8_lossy(&done.stderr).trim()),
    }
}

/// Runs `vx <words>` and returns the list under `key` in its answer.
pub fn list(words: &[&str], key: &str) -> anyhow::Result<Vec<Value>> {
    match json(words)?.get_mut(key).map(Value::take) {
        Some(Value::Array(found)) => Ok(found),
        _ => bail!("vx {} returned no list of {key}", words.join(" ")),
    }
}

/// Read a file from inside a running virtax machine (`vx machine fs read ID PATH`).
pub fn file(machine: &str, path: &str) -> anyhow::Result<Vec<u8>> {
    bytes(&["machine", "fs", "read", machine, path])
}

/// Write raw bytes into a file inside a running virtax machine (`vx machine fs write ID PATH`).
pub fn put(machine: &str, data: &[u8], path: &str) -> anyhow::Result<()> {
    let mut child = Command::new("vx")
        .args(["machine", "fs", "write", machine, path])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .context("vx machine fs write failed to start")?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(data)
            .with_context(|| format!("writing bytes to {machine}:{path}"))?;
    }
    let done = child.wait_with_output()?;
    if !done.status.success() {
        bail!(
            "vx machine fs write {machine} {path}: {}",
            String::from_utf8_lossy(&done.stderr).trim()
        );
    }
    Ok(())
}
