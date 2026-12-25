use crate::types::{Mode, Result, invalid};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Limits {
    pub max_input_bytes: usize,
    pub max_fields: usize,
    pub max_rules_per_task: usize,
    pub max_tasks: usize,
    pub max_rule_attempts: usize,
    pub max_rule_ir_bytes: usize,
    pub max_capture_bytes: usize,
    pub max_retained_examples: usize,
    pub max_retained_bytes: usize,
    pub max_candidates_per_fit: usize,
    pub max_artifact_bytes: usize,
    pub max_compiled_bytes: usize,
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
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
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
        if l.max_input_bytes == 0 || l.max_input_bytes > 1_048_576 {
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
        if l.max_rule_attempts == 0 || l.max_rule_attempts > 64 {
            return invalid("max_rule_attempts out of range");
        }
        if l.max_capture_bytes == 0 || l.max_capture_bytes > 4_096 {
            return invalid("max_capture_bytes out of range");
        }
        // Every limit must be bounded above: an unbounded (e.g. usize::MAX)
        // limit is a limit bypass, however it was configured. Zero stays
        // allowed where it simply disables a feature (fail closed).
        if l.max_rule_ir_bytes > 1_048_576 {
            return invalid("max_rule_ir_bytes out of range");
        }
        if l.max_retained_examples > 100_000 {
            return invalid("max_retained_examples out of range");
        }
        if l.max_retained_bytes > 256 * 1024 * 1024 {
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
        if self.min_holdout_accepted < 299 {
            return invalid(
                "min_holdout_accepted must be >= 299 (1% error budget, one-sided 95%, zero errors)",
            );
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
