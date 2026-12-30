//! The rules of Kinship as pure functions, with no I/O, so every rule can be tested without a VM.
//! The worker and the `kinship` CLI both use this crate, so they always reach the same decision.
pub mod door;
pub mod plan;
pub mod record;
