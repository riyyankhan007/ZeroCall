use crate::compiler::validate_rule;
use crate::dsl::{
    ARTIFACT_VERSION, Candidate, CandidateState, RuleSet, candidate_digest, candidate_id,
    validate_train_input_hashes,
};
use crate::evaluation::{
    EVALUATOR_VERSION, Report, evaluate as eval_candidate, report_id as derive_report_id,
};
use crate::learning::synthesize;
use crate::metrics::Stats;
use crate::persistence::{parse_artifact_json, require_exact_keys};
use crate::policy::Policy;
use crate::router::{RouteDecision, RouteInput};
use crate::types::{
    Decision, Error, Example, ExplainReason, Explanation, LabelSource, Mode, Output, Result,
    Schema, Scope, invalid,
};
use crate::vm::execute_rules;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock, RwLockReadGuard, RwLockWriteGuard};

/// Retained approved generations per task (rollback depth). Bounded so
/// repeated approvals cannot grow memory without limit. At the cap,
/// approval is rejected explicitly — generations are never silently
/// evicted (clear the task to reset).
const MAX_HISTORY: usize = 128;

/// Simultaneous-fit limits: at most 1 fit per task and 2 per engine.
/// Excess fits are rejected immediately, never queued.
pub const MAX_SIMULTANEOUS_FITS_PER_TASK: usize = 1;
pub const MAX_SIMULTANEOUS_FITS_PER_ENGINE: usize = 2;

#[derive(Default)]
struct FitGate {
    tasks: HashSet<String>,
    total: usize,
}

/// RAII fit permit; releases the gate slot on drop, including on panic
/// unwinding through synthesis.
struct FitPermit<'a> {
    engine: &'a Engine,
    key: String,
}
impl Drop for FitPermit<'_> {
    fn drop(&mut self) {
        let mut gate = match self.engine.fit_gate.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        gate.tasks.remove(&self.key);
        gate.total = gate.total.saturating_sub(1);
    }
}

/// Candidate-level rule checks shared by approve/import: count within both
/// the per-task and attempt budgets, unique ids, each rule valid, total
/// compiled size bounded.
fn check_candidate_rules(
    candidate: &Candidate,
    schema: &Schema,
    limits: &crate::policy::Limits,
    max_rules: usize,
) -> Result<()> {
    if candidate.rules.is_empty() || candidate.rules.len() > max_rules {
        return invalid("bad candidate rule count");
    }
    let mut ids = HashSet::new();
    let mut compiled = 0usize;
    for rule in &candidate.rules {
        if !ids.insert(&rule.id) {
            return invalid("duplicate rule id in candidate");
        }
        validate_rule(rule, schema, limits)?;
        compiled = compiled.saturating_add(
            serde_json::to_string(rule)
                .map(|s| s.len())
                .unwrap_or(usize::MAX),
        );
    }
    if compiled > limits.max_compiled_bytes {
        return Err(Error::Limit("compiled candidate over limit".into()));
    }
    Ok(())
}

struct TaskState {
    /// Incarnation token: bumped on every fresh registration. Operations
    /// that snapshot state, work outside the lock, then write back (fit,
    /// evaluate, decide-stats) verify it, so a clear + re-register of the
    /// same scope in between cannot receive the old task's candidate,
    /// report or stats.
    incarnation: u64,
    schema: Schema,
    mode: Mode,
    candidates: HashMap<String, Candidate>,
    reports: HashMap<String, Report>,
    active: Option<Arc<RuleSet>>,
    history: Vec<Arc<RuleSet>>,
    generation: u64,
    retained: Vec<Example>,
    retained_bytes: usize,
    stats: Stats,
}

#[derive(Default)]
struct State {
    tasks: HashMap<String, TaskState>,
    next_incarnation: u64,
    /// Retained observe bytes across all tasks (global budget).
    retained_bytes_total: usize,
}

/// Embedded engine. Thread-safe; decisions clone an immutable snapshot under a
/// short read lock, then execute outside the lock. No network, no callbacks.
pub struct Engine {
    policy: Policy,
    state: RwLock<State>,
    fit_gate: Mutex<FitGate>,
    kill_switch: AtomicBool,
}

impl Engine {
    pub fn new(policy: Policy) -> Result<Self> {
        policy.validate()?;
        Ok(Engine {
            policy,
            state: RwLock::new(State::default()),
            fit_gate: Mutex::new(FitGate::default()),
            kill_switch: AtomicBool::new(false),
        })
    }
    pub fn policy(&self) -> &Policy {
        &self.policy
    }

    // Fail closed on lock poisoning instead of panicking: a poisoned lock
    // means a prior mutation may be partial, so no serving or mutation.
    fn read_state(&self) -> Result<RwLockReadGuard<'_, State>> {
        self.state
            .read()
            .map_err(|_| Error::Policy("engine lock poisoned; failing closed".into()))
    }
    fn write_state(&self) -> Result<RwLockWriteGuard<'_, State>> {
        self.state
            .write()
            .map_err(|_| Error::Policy("engine lock poisoned; failing closed".into()))
    }
    fn stored_candidate_cap(&self) -> usize {
        // Zero is a real limit (store nothing, fail closed), not a
        // request for a minimum of one.
        self.policy.limits.max_candidates_per_fit
    }

    /// Register a task and return its incarnation token. Every other
    /// method requires the token: a handle from a cleared incarnation
    /// can never act on a re-registered scope (ZC-D01). Re-registering
    /// the same scope+schema returns the live incarnation token.
    pub fn register_task(&self, scope: Scope, schema: Schema) -> Result<u64> {
        scope.validate()?;
        schema.validate()?;
        if schema.fields.len() > self.policy.limits.max_fields {
            return Err(Error::Limit("too many fields".into()));
        }
        let mut st = self.write_state()?;
        if let Some(t) = st.tasks.get(&scope.key()) {
            if t.schema != schema {
                return invalid("task already registered with different schema");
            }
            return Ok(t.incarnation);
        }
        if st.tasks.len() >= self.policy.limits.max_tasks {
            return Err(Error::Limit("too many tasks".into()));
        }
        let mode = self.policy.mode;
        let incarnation = st
            .next_incarnation
            .checked_add(1)
            .ok_or_else(|| Error::Limit("task incarnation overflow".into()))?;
        st.next_incarnation = incarnation;
        st.tasks.insert(
            scope.key(),
            TaskState {
                incarnation,
                schema,
                mode,
                candidates: HashMap::new(),
                reports: HashMap::new(),
                active: None,
                history: Vec::new(),
                generation: 0,
                retained: Vec::new(),
                retained_bytes: 0,
                stats: Stats {
                    mode: mode.as_str().to_string(),
                    ..Default::default()
                },
            },
        );
        Ok(incarnation)
    }

    fn stale() -> Error {
        Error::NotFound("stale task handle".into())
    }

    /// Validate a handle token without mutating anything.
    fn check_incarnation(&self, scope: &Scope, incarnation: u64) -> Result<()> {
        scope.validate()?;
        let st = self.read_state()?;
        match st.tasks.get(&scope.key()) {
            Some(t) if t.incarnation == incarnation => Ok(()),
            Some(_) => Err(Self::stale()),
            None if incarnation != 0 => Err(Self::stale()),
            None => Err(Error::NotFound("task not registered".into())),
        }
    }

    fn with_task<R>(
        &self,
        scope: &Scope,
        incarnation: u64,
        f: impl FnOnce(&mut TaskState) -> Result<R>,
    ) -> Result<R> {
        scope.validate()?;
        let mut st = self.write_state()?;
        let t = match st.tasks.get_mut(&scope.key()) {
            Some(t) if t.incarnation == incarnation => t,
            Some(_) => return Err(Self::stale()),
            None if incarnation != 0 => return Err(Self::stale()),
            None => return Err(Error::NotFound("task not registered".into())),
        };
        f(t)
    }

    pub fn set_mode(&self, scope: &Scope, incarnation: u64, mode: Mode) -> Result<()> {
        self.with_task(scope, incarnation, |t| {
            t.mode = mode;
            t.stats.mode = mode.as_str().to_string();
            Ok(())
        })
    }
    pub fn mode(&self, scope: &Scope, incarnation: u64) -> Result<Mode> {
        scope.validate()?;
        let st = self.read_state()?;
        match st.tasks.get(&scope.key()) {
            Some(t) if t.incarnation == incarnation => Ok(t.mode),
            Some(_) => Err(Self::stale()),
            None if incarnation != 0 => Err(Self::stale()),
            None => Err(Error::NotFound("task not registered".into())),
        }
    }

    fn acquire_fit(&self, scope: &Scope) -> Result<FitPermit<'_>> {
        let key = scope.key();
        let mut gate = self
            .fit_gate
            .lock()
            .map_err(|_| Error::Policy("fit gate lock poisoned; failing closed".into()))?;
        if gate.tasks.contains(&key) {
            return Err(Error::Limit(
                "simultaneous fit already running for this task".into(),
            ));
        }
        if gate.total >= MAX_SIMULTANEOUS_FITS_PER_ENGINE {
            return Err(Error::Limit(
                "simultaneous fit limit for engine reached".into(),
            ));
        }
        gate.tasks.insert(key.clone());
        gate.total = gate.total.saturating_add(1);
        Ok(FitPermit { engine: self, key })
    }

    pub fn fit(&self, scope: &Scope, incarnation: u64, examples: &[Example]) -> Result<Candidate> {
        scope.validate()?;
        let _permit = self.acquire_fit(scope)?;
        let schema = {
            let st = self.read_state()?;
            match st.tasks.get(&scope.key()) {
                Some(t) if t.incarnation == incarnation => t.schema.clone(),
                Some(_) => return Err(Self::stale()),
                None if incarnation != 0 => return Err(Self::stale()),
                None => return Err(Error::NotFound("task not registered".into())),
            }
        };
        let candidate = synthesize(scope, &schema, examples, &self.policy.limits)?;
        let cap = self.stored_candidate_cap();
        self.with_task(scope, incarnation, |t| {
            // with_task re-validates the incarnation: the task must not
            // have been cleared/re-registered while synthesizing.
            if t.schema != candidate.schema {
                return invalid("task changed during fit");
            }
            Stats::bump(&mut t.stats.fits);
            // Never silently overwrite: same id + same digest is the same
            // candidate (keep its state/provenance, e.g. Approved);
            // same id + different digest is an id collision, reject.
            if let Some(existing) = t.candidates.get(&candidate.id) {
                if existing.digest == candidate.digest {
                    return Ok(existing.clone());
                }
                return invalid("candidate id collision with different digest");
            }
            if t.candidates.len() >= cap {
                return Err(Error::Limit("too many stored candidates".into()));
            }
            t.candidates.insert(candidate.id.clone(), candidate.clone());
            Ok(candidate)
        })
    }

    pub fn evaluate(
        &self,
        scope: &Scope,
        incarnation: u64,
        candidate_id: &str,
        holdout: &[Example],
    ) -> Result<Report> {
        scope.validate()?;
        let (candidate, generation, active_generation) = {
            let st = self.read_state()?;
            let t = match st.tasks.get(&scope.key()) {
                Some(t) if t.incarnation == incarnation => t,
                Some(_) => return Err(Self::stale()),
                None if incarnation != 0 => return Err(Self::stale()),
                None => return Err(Error::NotFound("task".into())),
            };
            (
                t.candidates
                    .get(candidate_id)
                    .cloned()
                    .ok_or_else(|| Error::NotFound("candidate".into()))?,
                t.generation,
                t.active.as_ref().map(|r| r.generation),
            )
        };
        if candidate.scope != *scope {
            return invalid("candidate scope mismatch");
        }
        let mut report = eval_candidate(
            &candidate,
            holdout,
            &self.policy.limits,
            self.policy.min_holdout_accepted,
            self.policy.epoch,
        )?;
        // Bind evidence to the generation it was gathered at; approval
        // requires that generation (and active generation) unchanged.
        report.evaluated_generation = generation;
        report.evaluated_active_generation = active_generation;
        report.id = derive_report_id(
            &report.candidate_digest,
            &report.holdout_digest,
            generation,
            active_generation,
        );
        let cap = self.stored_candidate_cap();
        self.with_task(scope, incarnation, |t| {
            // with_task re-validates the incarnation; the candidate must
            // not have been swapped while evaluating outside the lock.
            match t.candidates.get(candidate_id) {
                Some(c) if c.digest == report.candidate_digest => {}
                _ => return invalid("candidate changed during evaluation"),
            }
            if let Some(existing) = t.reports.get(&report.id)
                && existing != &report
            {
                return invalid("report id collision with different contents");
            }
            if !t.reports.contains_key(&report.id) && t.reports.len() >= cap {
                return Err(Error::Limit("too many stored reports".into()));
            }
            Stats::bump(&mut t.stats.evaluations);
            if let Some(c) = t.candidates.get_mut(candidate_id)
                && c.state == CandidateState::Candidate
            {
                c.state = CandidateState::Validated;
            }
            t.reports.insert(report.id.clone(), report.clone());
            Ok(report)
        })
    }

    /// Explicit promotion. Binds candidate digest + scope + report + policy epoch.
    pub fn approve(
        &self,
        scope: &Scope,
        incarnation: u64,
        candidate_id: &str,
        report_id: &str,
    ) -> Result<u64> {
        if self.kill_switch_engaged() {
            return Err(Error::Policy("kill switch engaged".into()));
        }
        let limits = self.policy.limits.clone();
        let min_accepted = self.policy.min_holdout_accepted;
        let epoch = self.policy.epoch;
        self.with_task(scope, incarnation, |t| {
            let candidate = t
                .candidates
                .get(candidate_id)
                .ok_or_else(|| Error::NotFound("candidate".into()))?
                .clone();
            let report = t
                .reports
                .get(report_id)
                .ok_or_else(|| Error::NotFound("report".into()))?
                .clone();
            if candidate.scope != *scope || report.scope != *scope {
                return invalid("scope mismatch");
            }
            if !matches!(
                candidate.state,
                CandidateState::Validated | CandidateState::Approved
            ) {
                return invalid("candidate not validated (or rejected/disabled)");
            }
            if candidate.schema != t.schema {
                return invalid("candidate schema does not match task schema");
            }
            // Recompute identity from the actual contents: approval must
            // bind the bytes that will serve and the exact train-input
            // provenance the holdout was checked against, not stored
            // strings. Unknown/altered provenance fails closed here too.
            candidate.validate_identity().map_err(|_| {
                Error::Policy("candidate identity/provenance does not verify".into())
            })?;
            if report.id
                != derive_report_id(
                    &report.candidate_digest,
                    &report.holdout_digest,
                    report.evaluated_generation,
                    report.evaluated_active_generation,
                )
                || report.holdout_digest.len() != 64
                || !report
                    .holdout_digest
                    .bytes()
                    .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
            {
                return Err(Error::Policy("report identity does not verify".into()));
            }
            if report
                .accepted_correct
                .saturating_add(report.accepted_incorrect)
                .saturating_add(report.abstained)
                != report.total
            {
                return Err(Error::Policy("report counts inconsistent".into()));
            }
            if report.candidate_id != candidate.id || report.candidate_digest != candidate.digest {
                return Err(Error::Policy(
                    "report does not bind this candidate digest".into(),
                ));
            }
            if report.policy_epoch != epoch {
                return Err(Error::Policy("stale policy epoch".into()));
            }
            if report.evaluator_version != EVALUATOR_VERSION {
                return Err(Error::Policy("stale evaluator version".into()));
            }
            // Generation binding: evidence gathered before another
            // promotion, rollback or disable is stale and must be
            // re-gathered against the current serving state.
            if report.evaluated_generation != t.generation
                || report.evaluated_active_generation != t.active.as_ref().map(|r| r.generation)
            {
                return Err(Error::Policy(
                    "stale generation: re-evaluate before approval".into(),
                ));
            }
            if report.label_source != LabelSource::Gold {
                return Err(Error::Policy(
                    "teacher-only labels cannot approve serving; gold required".into(),
                ));
            }
            if report.accepted_incorrect > 0 {
                return Err(Error::Policy(
                    "gold holdout false accepts: promotion rejected".into(),
                ));
            }
            // Per-rule/format floor: every rule needs its own >=299
            // independent gold accepted cases; aggregate evidence across
            // rules never promotes an unevidenced rule.
            let floor = min_accepted.max(299);
            let per_rule_sum = report
                .per_rule_accepted_correct
                .values()
                .fold(0usize, |a, n| a.saturating_add(*n));
            if candidate.rules.is_empty()
                || report.per_rule_accepted_correct.len() != candidate.rules.len()
                || per_rule_sum != report.accepted_correct
                || candidate.rules.iter().any(|r| {
                    report
                        .per_rule_accepted_correct
                        .get(&r.id)
                        .is_none_or(|n| *n < floor)
                })
            {
                return Err(Error::Insufficient(format!(
                    "need >={floor} independent gold accepted holdout cases per rule"
                )));
            }
            // Approval additionally requires fitting the attempt budget:
            // a candidate that can never execute must never serve.
            check_candidate_rules(
                &candidate,
                &t.schema,
                &limits,
                limits.max_rules_per_task.min(limits.max_rule_attempts),
            )?;
            if t.history.len() >= MAX_HISTORY {
                return Err(Error::Limit(
                    "approved generation history full; no silent eviction (clear task to reset)"
                        .into(),
                ));
            }
            let generation = t
                .generation
                .checked_add(1)
                .ok_or_else(|| Error::Limit("generation overflow".into()))?;
            t.generation = generation;
            let ruleset = Arc::new(RuleSet {
                generation,
                candidate_id: candidate.id.clone(),
                digest: candidate.digest.clone(),
                rules: candidate.rules.clone(),
            });
            t.history.push(ruleset.clone());
            t.active = Some(ruleset);
            if let Some(c) = t.candidates.get_mut(candidate_id) {
                c.state = CandidateState::Approved;
            }
            Stats::bump(&mut t.stats.approvals);
            t.stats.generation = generation;
            t.stats.active_candidate = Some(candidate.id.clone());
            Ok(generation)
        })
    }

    pub fn decide(&self, scope: &Scope, incarnation: u64, input: &str) -> Decision {
        self.decide_inner(scope, incarnation, input, true).decision
    }

    /// Like `decide`, plus a finite reason and, on a hit, the serving
    /// rule's id/version, candidate digest and generation. Does not count
    /// toward hit/miss stats: explaining is not serving.
    pub fn explain(&self, scope: &Scope, incarnation: u64, input: &str) -> Explanation {
        self.decide_inner(scope, incarnation, input, false)
    }

    /// Atomic routing for one wrapper call (ZC-D03): incarnation, mode,
    /// active snapshot and shadow candidate are read under one lock, so
    /// the caller needs a single FFI crossing and can never act on a
    /// mode/candidate pair from two different instants. Never errors:
    /// stale handles, cross-task shadow candidates and over-limit input
    /// all return a callback decision (ZC-D01/D02/D10). Serve hits and
    /// misses count toward stats exactly like `decide`; shadow/observe/
    /// off routing counts nothing (post-callback bookkeeping is separate
    /// and can never discard the callback result).
    pub fn route(
        &self,
        scope: &Scope,
        incarnation: u64,
        shadow_candidate_id: Option<&str>,
        input: RouteInput<'_>,
    ) -> RouteDecision {
        if scope.validate().is_err() {
            return RouteDecision::callback(Mode::Off, ExplainReason::InvalidScope);
        }
        if self.kill_switch_engaged() {
            return RouteDecision::callback(Mode::Off, ExplainReason::KillSwitch);
        }
        // One lock: mode + active snapshot + shadow candidate rules.
        let (mode, active, shadow_rules, shadow_record, candidate_unavailable) = {
            let st = match self.read_state() {
                Ok(st) => st,
                Err(_) => {
                    return RouteDecision::callback(Mode::Off, ExplainReason::LockPoisoned);
                }
            };
            let t = match st.tasks.get(&scope.key()) {
                Some(t) if t.incarnation == incarnation => t,
                Some(_) => {
                    return RouteDecision::callback(Mode::Off, ExplainReason::StaleTaskHandle);
                }
                None if incarnation != 0 => {
                    return RouteDecision::callback(Mode::Off, ExplainReason::StaleTaskHandle);
                }
                None => {
                    return RouteDecision::callback(Mode::Off, ExplainReason::UnknownTask);
                }
            };
            let (rules, record, unavailable) = if t.mode == Mode::Shadow {
                match shadow_candidate_id {
                    None => (None, true, false),
                    Some(id) => match t.candidates.get(id) {
                        Some(c) if c.scope == *scope => (Some(c.rules.clone()), true, false),
                        // Stale/cross-task candidate: skip bookkeeping,
                        // never block the callback.
                        _ => (None, false, true),
                    },
                }
            } else {
                (None, false, false)
            };
            (t.mode, t.active.clone(), rules, record, unavailable)
        };
        let input = match input {
            RouteInput::Text(text) if text.len() <= self.policy.limits.max_input_bytes => text,
            RouteInput::Text(_) => {
                let mut d = RouteDecision::callback(mode, ExplainReason::InputOverLimit);
                d.shadow_record = shadow_record;
                return d;
            }
            RouteInput::Invalid(reason) => {
                let mut d = RouteDecision::callback(mode, reason);
                d.shadow_record = shadow_record;
                return d;
            }
        };
        match mode {
            Mode::Serve => {
                let decision = match &active {
                    Some(rs) => match execute_rules(&rs.rules, input, &self.policy.limits) {
                        Ok(Some((value, rule_id))) => RouteDecision {
                            mode,
                            reason: ExplainReason::Hit,
                            value: Some(value),
                            rule_id: Some(rule_id),
                            generation: Some(rs.generation),
                            shadow_value: None,
                            shadow_record: false,
                        },
                        Ok(None) => RouteDecision::callback(mode, ExplainReason::NoRuleMatch),
                        Err("conflicting_rules") => {
                            RouteDecision::callback(mode, ExplainReason::ConflictingRules)
                        }
                        Err(_) => RouteDecision::callback(mode, ExplainReason::RuleAttemptBudget),
                    },
                    None => RouteDecision::callback(mode, ExplainReason::NoActiveRule),
                };
                // Stats land only on the incarnation routed against.
                if let Ok(mut st) = self.state.write()
                    && let Some(t) = st.tasks.get_mut(&scope.key())
                    && t.incarnation == incarnation
                {
                    if decision.is_hit() {
                        Stats::bump(&mut t.stats.hits);
                    } else {
                        Stats::bump(&mut t.stats.misses);
                        if decision.reason == ExplainReason::ConflictingRules {
                            Stats::bump(&mut t.stats.conflicts);
                        }
                    }
                }
                decision
            }
            Mode::Shadow => {
                if candidate_unavailable {
                    return RouteDecision::callback(mode, ExplainReason::CandidateUnavailable);
                }
                let (shadow_value, reason) = match &shadow_rules {
                    Some(rules) => match execute_rules(rules, input, &self.policy.limits) {
                        Ok(Some((value, _))) => (Some(value), ExplainReason::ShadowHit),
                        Ok(None) => (None, ExplainReason::NoRuleMatch),
                        Err("conflicting_rules") => (None, ExplainReason::ConflictingRules),
                        Err(_) => (None, ExplainReason::RuleAttemptBudget),
                    },
                    None => (None, ExplainReason::NoRuleMatch),
                };
                RouteDecision {
                    mode,
                    reason,
                    value: None,
                    rule_id: None,
                    generation: None,
                    shadow_value,
                    shadow_record,
                }
            }
            Mode::Observe | Mode::Off => RouteDecision::callback(mode, ExplainReason::ModeNotServe),
        }
    }

    fn miss_explanation(reason: ExplainReason) -> Explanation {
        Explanation {
            decision: Decision::miss(reason.as_str()),
            reason,
            rule_id: None,
            rule_version: None,
            candidate_digest: None,
            generation: None,
        }
    }

    fn decide_inner(
        &self,
        scope: &Scope,
        incarnation: u64,
        input: &str,
        count_stats: bool,
    ) -> Explanation {
        if scope.validate().is_err() {
            // Not attributable to any task: counted nowhere (see Stats).
            return Self::miss_explanation(ExplainReason::InvalidScope);
        }
        // Snapshot first so early misses (kill switch, over-limit) are
        // still attributed to the task exactly once instead of vanishing
        // from the denominator. Reason precedence is unchanged:
        // kill_switch > input_over_limit > lock_poisoned > unknown_task.
        enum Snapshot {
            Task(Mode, Option<Arc<RuleSet>>, u64),
            Stale,
            Unknown,
            Poisoned,
        }
        let snapshot = match self.read_state() {
            Ok(st) => match st.tasks.get(&scope.key()) {
                Some(t) if incarnation == 0 || t.incarnation == incarnation => {
                    Snapshot::Task(t.mode, t.active.clone(), t.incarnation)
                }
                Some(_) => Snapshot::Stale,
                None if incarnation != 0 => Snapshot::Stale,
                None => Snapshot::Unknown,
            },
            Err(_) => Snapshot::Poisoned,
        };
        let stats_incarnation = match &snapshot {
            Snapshot::Task(_, _, incarnation) => Some(*incarnation),
            _ => None,
        };
        // Execute outside the lock on the immutable snapshot.
        let explanation = if self.kill_switch_engaged() {
            Self::miss_explanation(ExplainReason::KillSwitch)
        } else if input.len() > self.policy.limits.max_input_bytes {
            Self::miss_explanation(ExplainReason::InputOverLimit)
        } else {
            match snapshot {
                Snapshot::Poisoned => Self::miss_explanation(ExplainReason::LockPoisoned),
                Snapshot::Stale => Self::miss_explanation(ExplainReason::StaleTaskHandle),
                Snapshot::Unknown => Self::miss_explanation(ExplainReason::UnknownTask),
                Snapshot::Task(mode, active, _) => match (mode, active) {
                    (Mode::Serve, Some(rs)) => {
                        match execute_rules(&rs.rules, input, &self.policy.limits) {
                            Ok(Some((value, rule_id))) => Explanation {
                                rule_version: rs
                                    .rules
                                    .iter()
                                    .find(|r| r.id == rule_id)
                                    .map(|r| r.grammar_version),
                                decision: Decision::Hit {
                                    value,
                                    rule_id: rule_id.clone(),
                                    generation: rs.generation,
                                },
                                reason: ExplainReason::Hit,
                                rule_id: Some(rule_id),
                                candidate_digest: Some(rs.digest.clone()),
                                generation: Some(rs.generation),
                            },
                            Ok(None) => Self::miss_explanation(ExplainReason::NoRuleMatch),
                            Err("conflicting_rules") => {
                                Self::miss_explanation(ExplainReason::ConflictingRules)
                            }
                            Err(_) => Self::miss_explanation(ExplainReason::RuleAttemptBudget),
                        }
                    }
                    (Mode::Serve, None) => Self::miss_explanation(ExplainReason::NoActiveRule),
                    _ => Self::miss_explanation(ExplainReason::ModeNotServe),
                },
            }
        };
        // Exactly-once accounting (see Stats): an attributable decide()
        // bumps `decisions` plus exactly one primary bucket. Stats land
        // only on the incarnation that was decided against; a clear +
        // re-register in between starts with clean counters. explain()
        // (count_stats == false) never counts.
        if count_stats
            && let Some(incarnation) = stats_incarnation
            && let Ok(mut st) = self.state.write()
            && let Some(t) = st.tasks.get_mut(&scope.key())
            && t.incarnation == incarnation
        {
            Stats::bump(&mut t.stats.decisions);
            match explanation.reason {
                ExplainReason::Hit => Stats::bump(&mut t.stats.hits),
                ExplainReason::ModeNotServe => Stats::bump(&mut t.stats.decisions_mode_not_serve),
                reason => {
                    Stats::bump(&mut t.stats.misses);
                    match reason {
                        ExplainReason::ConflictingRules => Stats::bump(&mut t.stats.conflicts),
                        ExplainReason::InputOverLimit => {
                            Stats::bump(&mut t.stats.misses_input_over_limit)
                        }
                        ExplainReason::KillSwitch => Stats::bump(&mut t.stats.misses_kill_switch),
                        _ => {}
                    }
                }
            }
        }
        explanation
    }

    /// Engine-wide kill switch: immediately stops all serving in every
    /// scope and clears every active snapshot. Approval and rollback are
    /// blocked while engaged. Releasing it does not resume serving —
    /// an explicit rollback/approval is required. The flag is set before
    /// touching state, so serving stops even if state is poisoned.
    pub fn engage_kill_switch(&self) -> Result<()> {
        self.kill_switch.store(true, Ordering::SeqCst);
        let mut st = self.write_state()?;
        for t in st.tasks.values_mut() {
            if t.active.take().is_some() {
                Stats::bump(&mut t.stats.disables);
            }
            t.stats.active_candidate = None;
        }
        Ok(())
    }
    pub fn release_kill_switch(&self) {
        self.kill_switch.store(false, Ordering::SeqCst);
    }
    pub fn kill_switch_engaged(&self) -> bool {
        self.kill_switch.load(Ordering::SeqCst)
    }

    /// Shadow: compute candidate output without serving it.
    pub fn shadow_decide(
        &self,
        scope: &Scope,
        incarnation: u64,
        candidate_id: &str,
        input: &str,
    ) -> Result<Decision> {
        scope.validate()?;
        if input.len() > self.policy.limits.max_input_bytes {
            return Ok(Decision::miss("input_over_limit"));
        }
        let (mode, candidate) = {
            let st = self.read_state()?;
            let t = match st.tasks.get(&scope.key()) {
                Some(t) if t.incarnation == incarnation => t,
                Some(_) => return Err(Self::stale()),
                None if incarnation != 0 => return Err(Self::stale()),
                None => return Err(Error::NotFound("task".into())),
            };
            (
                t.mode,
                t.candidates
                    .get(candidate_id)
                    .cloned()
                    .ok_or_else(|| Error::NotFound("candidate".into()))?,
            )
        };
        if candidate.scope != *scope {
            return invalid("candidate scope mismatch");
        }
        if mode != Mode::Shadow {
            return Err(Error::Policy("task not in shadow mode".into()));
        }
        Ok(
            match execute_rules(&candidate.rules, input, &self.policy.limits) {
                Ok(Some((value, rule_id))) => Decision::Hit {
                    value,
                    rule_id,
                    generation: 0,
                },
                Ok(None) => Decision::miss("no_rule_match"),
                Err(reason) => Decision::miss(reason),
            },
        )
    }

    /// Record one completed shadow comparison. Exactly-once: a valid
    /// callback output lands in agree/disagree/abstain; an output that is
    /// not an exact schema-conforming value lands in `shadow_invalid`
    /// (counted, then `Ok` -- the accounting succeeded; the callback
    /// result itself is the caller's to return unchanged). Only
    /// mode/task errors are `Err`, and those count nothing.
    pub fn record_shadow(
        &self,
        scope: &Scope,
        incarnation: u64,
        local: Option<&Output>,
        actual: &Output,
    ) -> Result<()> {
        self.with_task(scope, incarnation, |t| {
            if t.mode != Mode::Shadow {
                return Err(Error::Policy("task not in shadow mode".into()));
            }
            let valid = t.schema.validate_output(actual).is_ok()
                && local.is_none_or(|v| t.schema.validate_output(v).is_ok());
            Stats::bump(&mut t.stats.shadow_compared);
            if !valid {
                Stats::bump(&mut t.stats.shadow_invalid);
                return Ok(());
            }
            match local {
                None => Stats::bump(&mut t.stats.shadow_abstain),
                Some(v) if v == actual => Stats::bump(&mut t.stats.shadow_agree),
                Some(_) => Stats::bump(&mut t.stats.shadow_disagree),
            }
            Ok(())
        })
    }

    /// Record a shadow callback result that could not even be converted
    /// to an `Output` at the adapter boundary (non-dict, bool/float/
    /// subclass/huge-int field values, non-string keys). Same
    /// exactly-once `shadow_compared` + `shadow_invalid` accounting as
    /// a schema-invalid output in `record_shadow`; mode/task errors
    /// count nothing. Callers must invoke exactly one of
    /// `record_shadow` / `record_shadow_invalid` per completed shadow
    /// callback, never both.
    pub fn record_shadow_invalid(&self, scope: &Scope, incarnation: u64) -> Result<()> {
        self.with_task(scope, incarnation, |t| {
            if t.mode != Mode::Shadow {
                return Err(Error::Policy("task not in shadow mode".into()));
            }
            Stats::bump(&mut t.stats.shadow_compared);
            Stats::bump(&mut t.stats.shadow_invalid);
            Ok(())
        })
    }

    /// Observe mode only. Retention is explicit and bounded; default retains nothing.
    pub fn observe(
        &self,
        scope: &Scope,
        incarnation: u64,
        input: &str,
        output: Option<Output>,
        retain: bool,
    ) -> Result<usize> {
        scope.validate()?;
        let limits = self.policy.limits.clone();
        let mut st = self.write_state()?;
        // Split borrows: global retained-byte budget lives on State,
        // per-task count/bytes on the task.
        let global_retained = st.retained_bytes_total;
        let t = match st.tasks.get_mut(&scope.key()) {
            Some(t) if t.incarnation == incarnation => t,
            Some(_) => return Err(Self::stale()),
            None if incarnation != 0 => return Err(Self::stale()),
            None => return Err(Error::NotFound("task not registered".into())),
        };
        if t.mode != Mode::Observe {
            return Err(Error::Policy("task not in observe mode".into()));
        }
        if input.len() > limits.max_input_bytes || input.contains('\0') {
            return Err(Error::Limit("input over limit or contains NUL".into()));
        }
        Stats::bump(&mut t.stats.observed);
        let mut added_bytes = 0usize;
        if retain {
            let output = output.ok_or_else(|| Error::Invalid("retain requires output".into()))?;
            t.schema.validate_output(&output)?;
            // Retained bytes count outputs too, or a huge output string
            // bypasses the retention budget entirely. The byte budget is
            // global across tasks; the example count is per task. At the
            // cap the example is rejected, never silently evicted.
            let new_bytes = input.len().saturating_add(
                output
                    .values()
                    .fold(0usize, |a, v| a.saturating_add(v.repr_len())),
            );
            if t.retained.len() >= limits.max_retained_examples
                || global_retained.saturating_add(new_bytes) > limits.max_retained_bytes
            {
                return Err(Error::Limit(
                    "retained example budget exceeded; not retained".into(),
                ));
            }
            added_bytes = new_bytes;
            t.retained_bytes = t.retained_bytes.saturating_add(new_bytes);
            t.retained.push(Example {
                input: input.to_string(),
                output,
                label_source: LabelSource::Teacher,
                record_id: None,
            });
        }
        t.stats.retained_examples = t.retained.len();
        let retained_len = t.retained.len();
        st.retained_bytes_total = st.retained_bytes_total.saturating_add(added_bytes);
        Ok(retained_len)
    }

    pub fn disable(&self, scope: &Scope, incarnation: u64) -> Result<()> {
        self.with_task(scope, incarnation, |t| {
            t.active = None;
            t.stats.active_candidate = None;
            Stats::bump(&mut t.stats.disables);
            Ok(())
        })
    }

    /// Roll back to a previously approved generation (or re-enable after disable).
    pub fn rollback(&self, scope: &Scope, incarnation: u64) -> Result<u64> {
        if self.kill_switch_engaged() {
            return Err(Error::Policy("kill switch engaged".into()));
        }
        self.with_task(scope, incarnation, |t| {
            let target = match &t.active {
                None => t.history.last().cloned(),
                Some(cur) => t
                    .history
                    .iter()
                    .rev()
                    .find(|r| r.generation < cur.generation)
                    .cloned(),
            }
            .ok_or_else(|| Error::NotFound("no previous approved generation".into()))?;
            let generation = target.generation;
            t.stats.active_candidate = Some(target.candidate_id.clone());
            t.stats.generation = generation;
            t.active = Some(target);
            Stats::bump(&mut t.stats.rollbacks);
            Ok(generation)
        })
    }

    /// Clear only this incarnation: a stale handle must never clear a
    /// re-registered task.
    pub fn clear(&self, scope: &Scope, incarnation: u64) -> Result<()> {
        scope.validate()?;
        let mut st = self.write_state()?;
        match st.tasks.get(&scope.key()) {
            Some(t) if t.incarnation == incarnation => {}
            Some(_) => return Err(Self::stale()),
            None if incarnation != 0 => return Err(Self::stale()),
            None => return Err(Error::NotFound("task".into())),
        }
        let task = match st.tasks.remove(&scope.key()) {
            Some(t) => t,
            None => return Err(Error::NotFound("task".into())),
        };
        st.retained_bytes_total = st.retained_bytes_total.saturating_sub(task.retained_bytes);
        Ok(())
    }

    pub fn stats(&self, scope: &Scope, incarnation: u64) -> Result<Stats> {
        scope.validate()?;
        let st = self.read_state()?;
        let t = match st.tasks.get(&scope.key()) {
            Some(t) if t.incarnation == incarnation => t,
            Some(_) => return Err(Self::stale()),
            None if incarnation != 0 => return Err(Self::stale()),
            None => return Err(Error::NotFound("task".into())),
        };
        let mut s = t.stats.clone();
        // Derive from the actual snapshot so stats can never claim an
        // active candidate/generation that is not serving.
        s.active_candidate = t.active.as_ref().map(|r| r.candidate_id.clone());
        if let Some(r) = &t.active {
            s.generation = r.generation;
        }
        s.mode = t.mode.as_str().to_string();
        s.retained_examples = t.retained.len();
        s.candidates = t.candidates.len();
        Ok(s)
    }

    /// Explicit export (artifact v2). Contains rule literals, which may
    /// be sensitive, plus train-input *hashes* (never raw inputs) so the
    /// importing engine can reject a leaked holdout exactly as the
    /// fitting engine would. Fails rather than emitting an artifact over
    /// the byte limit or with truncated provenance.
    pub fn export_candidate(
        &self,
        scope: &Scope,
        incarnation: u64,
        candidate_id: &str,
    ) -> Result<String> {
        scope.validate()?;
        let st = self.read_state()?;
        let t = match st.tasks.get(&scope.key()) {
            Some(t) if t.incarnation == incarnation => t,
            Some(_) => return Err(Self::stale()),
            None if incarnation != 0 => return Err(Self::stale()),
            None => return Err(Error::NotFound("task".into())),
        };
        let c = t
            .candidates
            .get(candidate_id)
            .ok_or_else(|| Error::NotFound("candidate".into()))?;
        if c.scope != *scope {
            return invalid("candidate scope mismatch");
        }
        c.validate_identity()?;
        let artifact = serde_json::json!({
            "artifact_version": ARTIFACT_VERSION,
            "grammar_version": crate::dsl::GRAMMAR_VERSION,
            "scope": c.scope, "schema": c.schema, "rules": c.rules,
            "train_input_hashes": c.train_input_hashes, "digest": c.digest,
        })
        .to_string();
        if artifact.len() > self.policy.limits.max_artifact_bytes {
            return Err(Error::Limit(
                "exported artifact over limit; provenance is never truncated".into(),
            ));
        }
        Ok(artifact)
    }

    /// Import is untrusted and always inactive: fresh evaluation + approval
    /// required. Strict v2 shape only — v1 artifacts carry no train-input
    /// provenance, so leakage would be unknown; they are rejected outright
    /// (fail closed) instead of imported into a never-approvable state.
    pub fn import_artifact(
        &self,
        scope: &Scope,
        incarnation: u64,
        artifact: &str,
    ) -> Result<Candidate> {
        // Fail fast on a stale handle before parsing untrusted input.
        self.check_incarnation(scope, incarnation)?;
        if artifact.len() > self.policy.limits.max_artifact_bytes {
            return Err(Error::Limit("artifact over limit".into()));
        }
        let v = parse_artifact_json(artifact)?;
        match v.get("artifact_version").and_then(|x| x.as_u64()) {
            Some(x) if x == ARTIFACT_VERSION as u64 => {}
            Some(1) => {
                return invalid(
                    "artifact v1 has no train-input hashes; leakage unknown, failing closed (re-export as v2)",
                );
            }
            _ => return invalid("unsupported artifact version"),
        }
        if v.get("grammar_version").and_then(|x| x.as_u64())
            != Some(crate::dsl::GRAMMAR_VERSION as u64)
        {
            return invalid("unsupported artifact grammar version");
        }
        // Strict shape at every level: the digest covers the parsed
        // structs, so any other field would be unauthenticated data
        // riding along, and any missing field could silently default.
        require_exact_keys(
            &v,
            &[
                "artifact_version",
                "grammar_version",
                "scope",
                "schema",
                "rules",
                "train_input_hashes",
                "digest",
            ],
            "artifact",
        )?;
        let scope_v = v.get("scope").cloned().unwrap_or_default();
        require_exact_keys(
            &scope_v,
            &[
                "namespace",
                "name",
                "version",
                "schema_version",
                "policy_revision",
            ],
            "scope",
        )?;
        let schema_v = v.get("schema").cloned().unwrap_or_default();
        require_exact_keys(&schema_v, &["fields"], "schema")?;
        if let Some(fields) = schema_v.get("fields").and_then(|f| f.as_array()) {
            for f in fields {
                require_exact_keys(f, &["name", "type"], "schema field")?;
            }
        }
        let rules_v = v.get("rules").cloned().unwrap_or_default();
        if let Some(rules) = rules_v.as_array() {
            for rule in rules {
                require_exact_keys(rule, &["id", "grammar_version", "segments"], "rule")?;
                if let Some(segments) = rule.get("segments").and_then(|s| s.as_array()) {
                    for seg in segments {
                        match seg.get("op").and_then(|o| o.as_str()) {
                            Some("literal") => require_exact_keys(seg, &["op", "text"], "segment")?,
                            Some("capture") => require_exact_keys(
                                seg,
                                &["op", "field", "type", "max_bytes"],
                                "segment",
                            )?,
                            _ => return invalid("bad artifact segment op"),
                        }
                    }
                }
            }
        }
        let art_scope: Scope = serde_json::from_value(scope_v)
            .map_err(|_| Error::Invalid("bad artifact scope".into()))?;
        let art_schema: Schema = serde_json::from_value(schema_v)
            .map_err(|_| Error::Invalid("bad artifact schema".into()))?;
        let rules: Vec<crate::dsl::Rule> = serde_json::from_value(rules_v)
            .map_err(|_| Error::Invalid("bad artifact rules".into()))?;
        let train_input_hashes: Vec<String> =
            serde_json::from_value(v.get("train_input_hashes").cloned().unwrap_or_default())
                .map_err(|_| Error::Invalid("bad artifact train_input_hashes".into()))?;
        art_scope.validate()?;
        art_schema.validate()?;
        // Canonical provenance (>= 3 sorted unique hashes): removing or
        // shrinking the set is rejected here even before the digest check,
        // so a recomputed digest cannot launder a stripped artifact.
        validate_train_input_hashes(&train_input_hashes)?;
        if art_scope != *scope {
            return invalid("artifact scope does not match task scope");
        }
        if rules.is_empty() || rules.len() > self.policy.limits.max_rules_per_task {
            return invalid("bad artifact rule count");
        }
        let digest = candidate_digest(&art_scope, &art_schema, &rules, &train_input_hashes);
        if v.get("digest").and_then(|x| x.as_str()) != Some(digest.as_str()) {
            return invalid("artifact digest mismatch (tampered or corrupt)");
        }
        let candidate = Candidate {
            id: candidate_id(&digest),
            digest,
            scope: art_scope,
            schema: art_schema,
            rules,
            state: CandidateState::Candidate,
            train_input_hashes,
            support: 0,
            diagnostics: Default::default(),
        };
        candidate.validate_identity()?;
        let limits = self.policy.limits.clone();
        let cap = self.stored_candidate_cap();
        self.with_task(scope, incarnation, |t| {
            if t.schema != candidate.schema {
                return invalid("artifact schema does not match task schema");
            }
            check_candidate_rules(&candidate, &t.schema, &limits, limits.max_rules_per_task)?;
            // Same id + same digest: keep the existing candidate (its state
            // and provenance, which holdout-leakage checks rely on);
            // re-import must not reset an approved candidate to inactive
            // bookkeeping or erase leakage evidence. Different digest
            // under the same id is a collision: reject. (Digest covers
            // provenance, so same digest implies same hash set.)
            if let Some(existing) = t.candidates.get(&candidate.id) {
                if existing.digest == candidate.digest {
                    return Ok(existing.clone());
                }
                return invalid("candidate id collision with different digest");
            }
            if t.candidates.len() >= cap {
                return Err(Error::Limit("too many stored candidates".into()));
            }
            t.candidates.insert(candidate.id.clone(), candidate.clone());
            Ok(candidate)
        })
    }
}
