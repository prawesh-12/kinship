//! Shared output helpers for `kinship` CLI commands (`--json` mode and standard exit codes).

use std::io::Write as _;

use serde::Serialize;

/// Standard exit codes defined in architecture section 5.8.
pub const EXIT_OK: i32 = 0;
pub const EXIT_FAIL: i32 = 1;
pub const EXIT_CANNOT_JUDGE: i32 = 3;

/// The code could not be judged, which is not a refusal. Ends the command with [`EXIT_CANNOT_JUDGE`].
#[derive(Debug)]
pub struct CannotJudge(pub String);

impl std::fmt::Display for CannotJudge {
    fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(to, "cannot be judged: {}", self.0)
    }
}

impl std::error::Error for CannotJudge {}

pub fn exit_code(err: &anyhow::Error) -> i32 {
    if err.is::<CannotJudge>() { EXIT_CANNOT_JUDGE } else { EXIT_FAIL }
}

/// Emit JSON to stdout when `json` is true, or print the human-readable `text` otherwise.
pub fn show<T: Serialize>(json: bool, value: &T, text: impl FnOnce(&T) -> String) -> anyhow::Result<()> {
    let text = if json { serde_json::to_string_pretty(value)? } else { text(value) };
    match writeln!(std::io::stdout(), "{text}") {
        // The reader, such as `head`, closed the pipe.
        Err(why) if why.kind() == std::io::ErrorKind::BrokenPipe => Ok(()),
        written => Ok(written?),
    }
}

/// The current time in the format that verdicts and logs use: `2026-12-27T14:03:11Z`.
pub fn now() -> String {
    let now = jiff::Timestamp::now();
    now.round(jiff::Unit::Second).unwrap_or(now).to_string()
}
