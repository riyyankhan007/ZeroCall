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
pub use dsl::{Candidate, Rule, Segment};
pub use evaluation::Report;
pub use metrics::Stats;
pub use policy::{Limits, Policy};
pub use registry::Engine;
pub use types::{
    Decision, Error, Example, FieldType, LabelSource, Mode, Output, Result, Schema, Scope, Value,
};
