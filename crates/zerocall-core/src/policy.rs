use crate::types::{Mode, Result, invalid};
use serde::{Deserialize, Serialize};

/// Absolute ceilings, enforced even when a caller hands a hand-built
/// `Limits` (with e.g. `usize::MAX` fields) directly to a public core
/// function instead of going through `Policy::validate`. A limit above
/// its ceiling is clamped to the ceiling, never honoured as unbounded.
pub(crate) const MAX_INPUT_BYTES_CEILING: usize = 1_048_576;
pub(crate) const MAX_CAPTURE_BYTES_CEILING: usize = 4_096;
pub(crate) const MAX_RULE_ATTEMPTS_CEILING: usize = 64;
pub(crate) const MAX_RULE_IR_BYTES_CEILING: usize = 1_048_576;
pub(crate) const MAX_RETAINED_EXAMPLES_CEILING: usize = 100_000;
pub(crate) const MAX_RETAINED_BYTES_CEILING: usize = 256 * 1024 * 1024;
/// Holdout size cap; also the largest approvable `min_holdout_accepted`.
pub const MAX_HOLDOUT_EXAMPLES: usize = 100_000;
/// Holdout total-byte cap (inputs + output reprs), enforced in core and
/// pre-checked at the FFI boundary before conversion allocates.
pub const MAX_HOLDOUT_BYTES: usize = 64 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Limits {
    pub max_input_bytes: usize,
    pub max_fields: usize,
    pub max_rules_per_task: usize,
    pub max_tasks: usize,
    pub max_rule_attempts: usize,
    pub max_rule_ir_bytes: usize,
    pub max_capture_bytes: usize,
    /// Retained examples per task (observe mode).
    pub max_retained_examples: usize,
    /// Retained bytes across the whole engine (all tasks), not per task.
    pub max_retained_bytes: usize,
    pub max_candidates_per_fit: usize,
    pub max_artifact_bytes: usize,
    pub max_compiled_bytes: usize,
    /// Audit-event retention. Default 0: core keeps no audit log (stats
    /// counters only, no raw inputs/outputs). Non-zero is rejected until
    /// an audit sink exists, rather than silently not auditing.
    pub max_audit_events: usize,
}
impl Default for Limits {
    fn default() -> Self {
        Limits {
            max_input_bytes: 65_536,
            max_fields: 16,
            max_rules_per_task: 64,
            max_tasks: 128,
            max_rule_attempts: 16,
            max_rule_ir_bytes: 16_384,
            max_capture_bytes: 4_096,
            max_retained_examples: 512,
            max_retained_bytes: 8 * 1024 * 1024,
            max_candidates_per_fit: 1_024,
            max_artifact_bytes: 4 * 1024 * 1024,
            max_compiled_bytes: 32 * 1024 * 1024,
            max_audit_events: 0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    pub mode: Mode,
    pub limits: Limits,
    /// Minimum independent gold accepted holdout cases for approval (299 => 1%/95% zero-error bound).
    pub min_holdout_accepted: usize,
    pub epoch: u64,
}
impl Default for Policy {
    fn default() -> Self {
        Policy {
            mode: Mode::Off,
            limits: Limits::default(),
            min_holdout_accepted: 299,
            epoch: 1,
        }
    }
}
impl Policy {
    pub fn validate(&self) -> Result<()> {
        let l = &self.limits;
        if l.max_input_bytes == 0 || l.max_input_bytes > MAX_INPUT_BYTES_CEILING {
            return invalid("max_input_bytes out of range");
        }
        if l.max_fields == 0 || l.max_fields > 16 {
            return invalid("max_fields out of range");
        }
        if l.max_rules_per_task == 0 || l.max_rules_per_task > 64 {
            return invalid("max_rules_per_task out of range");
        }
        if l.max_tasks == 0 || l.max_tasks > 128 {
            return invalid("max_tasks out of range");
        }
        if l.max_rule_attempts == 0 || l.max_rule_attempts > MAX_RULE_ATTEMPTS_CEILING {
            return invalid("max_rule_attempts out of range");
        }
        if l.max_capture_bytes == 0 || l.max_capture_bytes > MAX_CAPTURE_BYTES_CEILING {
            return invalid("max_capture_bytes out of range");
        }
        // Every limit must be bounded above: an unbounded (e.g. usize::MAX)
        // limit is a limit bypass, however it was configured. Zero stays
        // allowed where it simply disables a feature (fail closed).
        if l.max_rule_ir_bytes > MAX_RULE_IR_BYTES_CEILING {
            return invalid("max_rule_ir_bytes out of range");
        }
        if l.max_retained_examples > MAX_RETAINED_EXAMPLES_CEILING {
            return invalid("max_retained_examples out of range");
        }
        if l.max_retained_bytes > MAX_RETAINED_BYTES_CEILING {
            return invalid("max_retained_bytes out of range");
        }
        if l.max_candidates_per_fit > 65_536 {
            return invalid("max_candidates_per_fit out of range");
        }
        if l.max_artifact_bytes > 64 * 1024 * 1024 {
            return invalid("max_artifact_bytes out of range");
        }
        if l.max_compiled_bytes > 256 * 1024 * 1024 {
            return invalid("max_compiled_bytes out of range");
        }
        if l.max_audit_events != 0 {
            return invalid("max_audit_events must be 0 (no audit retention in core)");
        }
        if self.min_holdout_accepted < 299 {
            return invalid(
                "min_holdout_accepted must be >= 299 (1% error budget, one-sided 95%, zero errors)",
            );
        }
        // Above the holdout cap no evaluation could ever satisfy the
        // floor: reject the impossible policy instead of failing every
        // approval silently forever.
        if self.min_holdout_accepted > MAX_HOLDOUT_EXAMPLES {
            return invalid("min_holdout_accepted exceeds maximum holdout size");
        }
        Ok(())
    }
}

/// One-sided exact 95% upper bound on error rate given zero errors in n accepted cases.
pub fn zero_error_upper_bound_95(n: usize) -> Option<f64> {
    if n == 0 {
        None
    } else {
        Some(1.0 - 0.05f64.powf(1.0 / n as f64))
    }
}
