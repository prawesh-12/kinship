//! The decisions of Kinship, with no input or output, so that every rule can be tested without a machine.
//! The worker and the `kinship` tool both use this crate, so that both always agree.
pub mod door;
pub mod plan;
pub mod record;
