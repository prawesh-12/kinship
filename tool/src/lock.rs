//! Advisory file lock serializing mutating `kinship` commands.

use std::fs::{File, OpenOptions};
use std::time::{Duration, Instant};

use anyhow::{Context, bail};

use crate::host::{LOCK_FILE, STATE_DIR};

/// Held guard for `/var/lib/kinship/lock`; releases the flock automatically on drop.
pub struct Lock(#[allow(dead_code)] File);

impl Lock {
    /// Acquire the lock, waiting up to `timeout` (60s by default).
    pub fn acquire(timeout: Duration) -> anyhow::Result<Self> {
        std::fs::create_dir_all(STATE_DIR)
            .with_context(|| format!("creating {STATE_DIR}"))?;
        let file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(LOCK_FILE)
            .with_context(|| format!("opening {LOCK_FILE}"))?;

        let deadline = Instant::now() + timeout;
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(Self(file)),
                Err(std::fs::TryLockError::WouldBlock) => {
                    if Instant::now() >= deadline {
                        let holder = std::fs::read_to_string(LOCK_FILE).unwrap_or_default();
                        bail!("another kinship command runs: {}", holder.trim());
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
                Err(std::fs::TryLockError::Error(err)) => {
                    return Err(err).context("acquiring kinship lock");
                }
            }
        }
    }
}
