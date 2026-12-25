//! Identity: domain-separated SHA-256 over scope+schema+rules+train-input
//! hashes (see dsl::candidate_digest), plus per-input train hashes bound
//! to scope (dsl::train_input_hash) for holdout-leakage rejection.
pub use crate::dsl::{candidate_digest, sha256_hex, train_input_hash};
