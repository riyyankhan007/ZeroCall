//! Atomic routing (ZC-D03): the mode + active snapshot + shadow candidate
//! for one call are read under a single registry lock in
//! `Engine::route`, so a wrapper call needs exactly one FFI crossing to
//! learn whether to serve, shadow, observe or pass through. Python never
//! re-reads the mode and then decides in a second call (that split had a
//! mode-flip race window and let two handles diverge).
use crate::types::{ExplainReason, Mode, Output};
pub use crate::vm::execute_rules;

/// What the wrapper must do for one call, decided atomically in Rust.
#[derive(Debug, Clone, PartialEq)]
pub struct RouteDecision {
    /// Mode snapshot the decision was made under. `Off` for stale/unknown
    /// handles: the callback runs and nothing is recorded.
    pub mode: Mode,
    /// Finite reason: `Hit` only when `value` is served.
    pub reason: ExplainReason,
    /// Served value on a serve-mode hit (callback invoked zero times).
    /// `None` in every other case: the callback runs exactly once.
    pub value: Option<Output>,
    pub rule_id: Option<String>,
    pub generation: Option<u64>,
    /// Shadow-mode local candidate output (never served), to compare
    /// against the callback result after it runs. `None` = abstain.
    pub shadow_value: Option<Output>,
    /// Whether post-callback shadow bookkeeping may be recorded for this
    /// call. False when the shadow candidate was stale/cross-task
    /// (`CandidateUnavailable`) so a foreign candidate cannot pollute
    /// this task's shadow denominators; true for a valid candidate and
    /// for shadow mode with no candidate set (an honest abstain).
    pub shadow_record: bool,
}

/// Wrapper input as seen by the router. `Invalid` carries the finite
/// reason the text could not be routed (invalid UTF-8 / over limit at
/// the FFI boundary, checked before any conversion allocation); routing
/// still snapshots mode/shadow state so bookkeeping denominators stay
/// honest and the callback runs exactly once.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RouteInput<'a> {
    Text(&'a str),
    Invalid(ExplainReason),
}

impl RouteDecision {
    pub fn callback(mode: Mode, reason: ExplainReason) -> Self {
        RouteDecision {
            mode,
            reason,
            value: None,
            rule_id: None,
            generation: None,
            shadow_value: None,
            shadow_record: false,
        }
    }
    pub fn is_hit(&self) -> bool {
        self.value.is_some()
    }
}
