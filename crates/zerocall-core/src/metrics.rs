use serde::Serialize;

/// Per-task counters with honest, exactly-once denominators (P05).
///
/// Decision accounting: every `decide()` call that can be attributed to a
/// registered task increments `decisions` exactly once and lands in
/// exactly one primary bucket, so
/// `decisions == hits + misses + decisions_mode_not_serve`.
/// `explain()` never counts (explaining is not serving), and neither do
/// wrapper calls in off/observe/shadow mode (they have their own
/// denominators: `observed`, `shadow_compared`). Decisions that cannot be
/// attributed to a task (`invalid_scope`, `unknown_task`, `lock_poisoned`)
/// are not counted anywhere -- there is no task to charge them to.
///
/// `conflicts`, `misses_input_over_limit` and `misses_kill_switch` are
/// named sub-buckets of `misses` (already included in it; do not add them
/// again). In particular an over-limit or kill-switch miss is a real miss
/// in the denominator, never silently dropped.
///
/// Shadow accounting: every completed shadow callback result increments
/// `shadow_compared` exactly once and lands in exactly one of
/// `shadow_agree` / `shadow_disagree` / `shadow_abstain` /
/// `shadow_invalid`, so
/// `shadow_compared == agree + disagree + abstain + invalid`.
/// A callback result that is not an exact schema-conforming output
/// (wrong/missing/extra fields, bool/float/subclass values, non-dict) is
/// `shadow_invalid`, never silently excluded from the denominator.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Stats {
    pub mode: String,
    pub generation: u64,
    pub active_candidate: Option<String>,
    /// Attributable `decide()` calls (see type docs for the invariant).
    pub decisions: u64,
    pub hits: u64,
    pub misses: u64,
    /// Sub-bucket of `misses`: conflicting rules abstained.
    pub conflicts: u64,
    /// Sub-bucket of `misses`: input over `max_input_bytes`.
    pub misses_input_over_limit: u64,
    /// Sub-bucket of `misses`: engine kill switch engaged.
    pub misses_kill_switch: u64,
    /// Primary bucket: `decide()` while mode was off/observe/shadow.
    /// Not a serving miss, so it is kept out of `misses`.
    pub decisions_mode_not_serve: u64,
    pub fits: u64,
    pub evaluations: u64,
    pub approvals: u64,
    pub disables: u64,
    pub rollbacks: u64,
    pub observed: u64,
    pub retained_examples: usize,
    pub shadow_compared: u64,
    pub shadow_agree: u64,
    pub shadow_disagree: u64,
    pub shadow_abstain: u64,
    /// Callback result was not an exact schema-conforming output.
    pub shadow_invalid: u64,
    pub candidates: usize,
}
impl Stats {
    pub fn bump(v: &mut u64) {
        *v = v.saturating_add(1);
    }
}
