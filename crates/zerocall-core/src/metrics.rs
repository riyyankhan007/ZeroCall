use serde::Serialize;

#[derive(Debug, Clone, Default, Serialize)]
pub struct Stats {
    pub mode: String,
    pub generation: u64,
    pub active_candidate: Option<String>,
    pub hits: u64,
    pub misses: u64,
    pub conflicts: u64,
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
    pub candidates: usize,
}
impl Stats {
    pub fn bump(v: &mut u64) {
        *v = v.saturating_add(1);
    }
}
