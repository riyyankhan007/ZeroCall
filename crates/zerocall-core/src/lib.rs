//! ZeroCall core: embedded adaptive inference-elimination engine.
//! Rust owns routing, synthesis, compilation, VM, validation, registry,
//! evaluation, limits and metrics. No network, no callbacks, no unsafe.
#![forbid(unsafe_code)]
pub mod compiler;
pub mod dsl;
pub mod evaluation;
pub mod fingerprint;
pub mod learning;
pub mod metrics;
pub mod persistence;
pub mod policy;
pub mod registry;
pub mod router;
pub mod types;
pub mod vm;
pub use dsl::{
    ARTIFACT_VERSION, Candidate, MAX_TRAIN_INPUT_HASHES, MIN_TRAIN_INPUT_HASHES, Rule, Segment,
    train_input_hash, validate_train_input_hashes,
};
pub use evaluation::Report;
pub use metrics::Stats;
pub use policy::{Limits, Policy};
pub use policy::{MAX_HOLDOUT_BYTES, MAX_HOLDOUT_EXAMPLES};
pub use registry::{Engine, MAX_SIMULTANEOUS_FITS_PER_ENGINE, MAX_SIMULTANEOUS_FITS_PER_TASK};
pub use router::{RouteDecision, RouteInput};
pub use types::{
    Decision, Error, Example, ExplainReason, Explanation, FieldType, LabelSource, Mode, Output,
    Result, Schema, Scope, Value,
};
