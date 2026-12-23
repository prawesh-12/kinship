//! Shared output helpers for `kinship` CLI commands (`--json` mode and standard exit codes).

use serde::Serialize;

/// Standard exit codes defined in architecture section 5.8.
pub const EXIT_OK: i32 = 0;
pub const EXIT_FAIL: i32 = 1;
pub const EXIT_CANNOT_JUDGE: i32 = 3;

/// Emit JSON to stdout when `json` is true, or print the human-readable `text` otherwise.
pub fn show<T: Serialize>(json: bool, value: &T, text: impl FnOnce(&T) -> String) -> anyhow::Result<()> {
    if json {
        print_json(value)?;
    } else {
        println!("{}", text(value));
    }
    Ok(())
}

/// Emit a JSON value to stdout.
pub fn print_json<T: Serialize>(value: &T) -> anyhow::Result<()> {
    println!("{}", serde_json::to_string_pretty(value)?);
    Ok(())
}

/// Emit an error message on stderr prefixed with `kinship: `.
pub fn print_error(err: &anyhow::Error) {
    eprintln!("kinship: {err}");
}
