use crate::compiler::validate_rule;
use crate::dsl::{Candidate, CandidateState, RuleSet, candidate_digest};
use crate::evaluation::{Report, evaluate as eval_candidate};
use crate::learning::synthesize;
use crate::metrics::Stats;
use crate::policy::Policy;
use crate::types::{
    Decision, Error, Example, LabelSource, Mode, Output, Result, Schema, Scope, invalid,
};
use crate::vm::execute_rules;
use std::collections::HashMap;
use std::sync::{Arc, RwLock};

struct TaskState {
    schema: Schema,
    mode: Mode,
    candidates: HashMap<String, Candidate>,
    reports: HashMap<String, Report>,
    active: Option<Arc<RuleSet>>,
    history: Vec<Arc<RuleSet>>,
    generation: u64,
    retained: Vec<Example>,
    stats: Stats,
}

#[derive(Default)]
struct State {
    tasks: HashMap<String, TaskState>,
}

/// Embedded engine. Thread-safe; decisions clone an immutable snapshot under a
/// short read lock, then execute outside the lock. No network, no callbacks.
pub struct Engine {
    policy: Policy,
    state: RwLock<State>,
}

impl Engine {
    pub fn new(policy: Policy) -> Result<Self> {
        policy.validate()?;
        Ok(Engine {
            policy,
            state: RwLock::new(State::default()),
        })
    }
    pub fn policy(&self) -> &Policy {
        &self.policy
    }

    pub fn register_task(&self, scope: Scope, schema: Schema) -> Result<()> {
        scope.validate()?;
        schema.validate()?;
        if schema.fields.len() > self.policy.limits.max_fields {
            return Err(Error::Limit("too many fields".into()));
        }
        let mut st = self.state.write().unwrap();
        if let Some(t) = st.tasks.get(&scope.key()) {
            if t.schema != schema {
                return invalid("task already registered with different schema");
            }
            return Ok(());
        }
        if st.tasks.len() >= self.policy.limits.max_tasks {
            return Err(Error::Limit("too many tasks".into()));
        }
        let mode = self.policy.mode;
        st.tasks.insert(
            scope.key(),
            TaskState {
                schema,
                mode,
                candidates: HashMap::new(),
                reports: HashMap::new(),
                active: None,
                history: Vec::new(),
                generation: 0,
                retained: Vec::new(),
                stats: Stats {
                    mode: mode.as_str().to_string(),
                    ..Default::default()
                },
            },
        );
        Ok(())
    }

    fn with_task<R>(
        &self,
        scope: &Scope,
        f: impl FnOnce(&mut TaskState) -> Result<R>,
    ) -> Result<R> {
        let mut st = self.state.write().unwrap();
        let t = st
            .tasks
            .get_mut(&scope.key())
            .ok_or_else(|| Error::NotFound("task not registered".into()))?;
        f(t)
    }

    pub fn set_mode(&self, scope: &Scope, mode: Mode) -> Result<()> {
        self.with_task(scope, |t| {
            t.mode = mode;
            t.stats.mode = mode.as_str().to_string();
            Ok(())
        })
    }
    pub fn mode(&self, scope: &Scope) -> Result<Mode> {
        let st = self.state.read().unwrap();
        st.tasks
            .get(&scope.key())
            .map(|t| t.mode)
            .ok_or_else(|| Error::NotFound("task not registered".into()))
    }

    pub fn fit(&self, scope: &Scope, examples: &[Example]) -> Result<Candidate> {
        let schema = {
            let st = self.state.read().unwrap();
            st.tasks
                .get(&scope.key())
                .map(|t| t.schema.clone())
                .ok_or_else(|| Error::NotFound("task not registered".into()))?
        };
        let candidate = synthesize(scope, &schema, examples, &self.policy.limits)?;
        self.with_task(scope, |t| {
            Stats::bump(&mut t.stats.fits);
            t.candidates.insert(candidate.id.clone(), candidate.clone());
            Ok(candidate)
        })
    }

    pub fn evaluate(
        &self,
        scope: &Scope,
        candidate_id: &str,
        holdout: &[Example],
    ) -> Result<Report> {
        let candidate = {
            let st = self.state.read().unwrap();
            let t = st
                .tasks
                .get(&scope.key())
                .ok_or_else(|| Error::NotFound("task".into()))?;
            t.candidates
                .get(candidate_id)
                .cloned()
                .ok_or_else(|| Error::NotFound("candidate".into()))?
        };
        if candidate.scope != *scope {
            return invalid("candidate scope mismatch");
        }
        let report = eval_candidate(
            &candidate,
            holdout,
            &self.policy.limits,
            self.policy.min_holdout_accepted,
            self.policy.epoch,
        )?;
        self.with_task(scope, |t| {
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
    pub fn approve(&self, scope: &Scope, candidate_id: &str, report_id: &str) -> Result<u64> {
        let limits = self.policy.limits.clone();
        let min_accepted = self.policy.min_holdout_accepted;
        let epoch = self.policy.epoch;
        self.with_task(scope, |t| {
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
            if report.candidate_id != candidate.id || report.candidate_digest != candidate.digest {
                return Err(Error::Policy(
                    "report does not bind this candidate digest".into(),
                ));
            }
            if report.policy_epoch != epoch {
                return Err(Error::Policy("stale policy epoch".into()));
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
            if report.accepted_correct < min_accepted {
                return Err(Error::Insufficient(format!(
                    "need >={} independent gold accepted holdout cases, got {}",
                    min_accepted, report.accepted_correct
                )));
            }
            for rule in &candidate.rules {
                validate_rule(rule, &t.schema, &limits)?;
            }
            t.generation += 1;
            let generation = t.generation;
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

    pub fn decide(&self, scope: &Scope, input: &str) -> Decision {
        if input.len() > self.policy.limits.max_input_bytes {
            return Decision::miss("input_over_limit");
        }
        let (mode, active) = {
            let st = self.state.read().unwrap();
            match st.tasks.get(&scope.key()) {
                Some(t) => (t.mode, t.active.clone()),
                None => return Decision::miss("unknown_task"),
            }
        };
        // Execute outside the lock on the immutable snapshot.
        let decision = match (mode, active) {
            (Mode::Serve, Some(rs)) => match execute_rules(&rs.rules, input, &self.policy.limits) {
                Ok(Some((value, rule_id))) => Decision::Hit {
                    value,
                    rule_id,
                    generation: rs.generation,
                },
                Ok(None) => Decision::miss("no_rule_match"),
                Err(reason) => Decision::miss(reason),
            },
            (Mode::Serve, None) => Decision::miss("no_active_rule"),
            _ => Decision::miss("mode_not_serve"),
        };
        if let Ok(mut st) = self.state.write()
            && let Some(t) = st.tasks.get_mut(&scope.key())
        {
            match &decision {
                Decision::Hit { .. } => Stats::bump(&mut t.stats.hits),
                Decision::Miss { reason } => {
                    Stats::bump(&mut t.stats.misses);
                    if reason == "conflicting_rules" {
                        Stats::bump(&mut t.stats.conflicts);
                    }
                }
            }
        }
        decision
    }

    /// Shadow: compute candidate output without serving it.
    pub fn shadow_decide(
        &self,
        scope: &Scope,
        candidate_id: &str,
        input: &str,
    ) -> Result<Decision> {
        let (mode, candidate) = {
            let st = self.state.read().unwrap();
            let t = st
                .tasks
                .get(&scope.key())
                .ok_or_else(|| Error::NotFound("task".into()))?;
            (
                t.mode,
                t.candidates
                    .get(candidate_id)
                    .cloned()
                    .ok_or_else(|| Error::NotFound("candidate".into()))?,
            )
        };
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

    pub fn record_shadow(
        &self,
        scope: &Scope,
        local: Option<&Output>,
        actual: &Output,
    ) -> Result<()> {
        self.with_task(scope, |t| {
            Stats::bump(&mut t.stats.shadow_compared);
            match local {
                None => Stats::bump(&mut t.stats.shadow_abstain),
                Some(v) if v == actual => Stats::bump(&mut t.stats.shadow_agree),
                Some(_) => Stats::bump(&mut t.stats.shadow_disagree),
            }
            Ok(())
        })
    }

    /// Observe mode only. Retention is explicit and bounded; default retains nothing.
    pub fn observe(
        &self,
        scope: &Scope,
        input: &str,
        output: Option<Output>,
        retain: bool,
    ) -> Result<usize> {
        let limits = self.policy.limits.clone();
        self.with_task(scope, |t| {
            if t.mode != Mode::Observe {
                return Err(Error::Policy("task not in observe mode".into()));
            }
            Stats::bump(&mut t.stats.observed);
            if retain {
                let output =
                    output.ok_or_else(|| Error::Invalid("retain requires output".into()))?;
                t.schema.validate_output(&output)?;
                if input.len() > limits.max_input_bytes {
                    return Err(Error::Limit("input over limit".into()));
                }
                let bytes: usize = t.retained.iter().map(|e| e.input.len()).sum();
                if t.retained.len() >= limits.max_retained_examples
                    || bytes + input.len() > limits.max_retained_bytes
                {
                    return Err(Error::Limit(
                        "retained example budget exceeded; not retained".into(),
                    ));
                }
                t.retained.push(Example {
                    input: input.to_string(),
                    output,
                    label_source: LabelSource::Teacher,
                    record_id: None,
                });
            }
            t.stats.retained_examples = t.retained.len();
            Ok(t.retained.len())
        })
    }

    pub fn disable(&self, scope: &Scope) -> Result<()> {
        self.with_task(scope, |t| {
            t.active = None;
            t.stats.active_candidate = None;
            Stats::bump(&mut t.stats.disables);
            Ok(())
        })
    }

    /// Roll back to a previously approved generation (or re-enable after disable).
    pub fn rollback(&self, scope: &Scope) -> Result<u64> {
        self.with_task(scope, |t| {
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

    pub fn clear(&self, scope: &Scope) -> Result<()> {
        let mut st = self.state.write().unwrap();
        st.tasks
            .remove(&scope.key())
            .map(|_| ())
            .ok_or_else(|| Error::NotFound("task".into()))
    }

    pub fn stats(&self, scope: &Scope) -> Result<Stats> {
        let st = self.state.read().unwrap();
        let t = st
            .tasks
            .get(&scope.key())
            .ok_or_else(|| Error::NotFound("task".into()))?;
        let mut s = t.stats.clone();
        s.mode = t.mode.as_str().to_string();
        s.retained_examples = t.retained.len();
        s.candidates = t.candidates.len();
        Ok(s)
    }

    /// Explicit export. Artifact contains rule literals, which may be sensitive.
    pub fn export_candidate(&self, scope: &Scope, candidate_id: &str) -> Result<String> {
        let st = self.state.read().unwrap();
        let t = st
            .tasks
            .get(&scope.key())
            .ok_or_else(|| Error::NotFound("task".into()))?;
        let c = t
            .candidates
            .get(candidate_id)
            .ok_or_else(|| Error::NotFound("candidate".into()))?;
        Ok(serde_json::json!({
            "artifact_version": 1, "grammar_version": crate::dsl::GRAMMAR_VERSION,
            "scope": c.scope, "schema": c.schema, "rules": c.rules, "digest": c.digest,
        })
        .to_string())
    }

    /// Import is untrusted and always inactive: fresh evaluation + approval required.
    pub fn import_artifact(&self, scope: &Scope, artifact: &str) -> Result<Candidate> {
        if artifact.len() > self.policy.limits.max_artifact_bytes {
            return Err(Error::Limit("artifact over limit".into()));
        }
        let v: serde_json::Value = serde_json::from_str(artifact)
            .map_err(|e| Error::Invalid(format!("malformed artifact: {e}")))?;
        if v.get("artifact_version").and_then(|x| x.as_u64()) != Some(1) {
            return invalid("unsupported artifact version");
        }
        let art_scope: Scope = serde_json::from_value(v.get("scope").cloned().unwrap_or_default())
            .map_err(|_| Error::Invalid("bad artifact scope".into()))?;
        let art_schema: Schema =
            serde_json::from_value(v.get("schema").cloned().unwrap_or_default())
                .map_err(|_| Error::Invalid("bad artifact schema".into()))?;
        let rules: Vec<crate::dsl::Rule> =
            serde_json::from_value(v.get("rules").cloned().unwrap_or_default())
                .map_err(|_| Error::Invalid("bad artifact rules".into()))?;
        if art_scope != *scope {
            return invalid("artifact scope does not match task scope");
        }
        if rules.is_empty() || rules.len() > self.policy.limits.max_rules_per_task {
            return invalid("bad artifact rule count");
        }
        let digest = candidate_digest(&art_scope, &art_schema, &rules);
        if v.get("digest").and_then(|x| x.as_str()) != Some(digest.as_str()) {
            return invalid("artifact digest mismatch (tampered or corrupt)");
        }
        let candidate = Candidate {
            id: format!("cand-{}", &digest[..12]),
            digest,
            scope: art_scope,
            schema: art_schema,
            rules,
            state: CandidateState::Candidate,
            train_inputs: Vec::new(),
            support: 0,
        };
        let limits = self.policy.limits.clone();
        self.with_task(scope, |t| {
            if t.schema != candidate.schema {
                return invalid("artifact schema does not match task schema");
            }
            for rule in &candidate.rules {
                validate_rule(rule, &t.schema, &limits)?;
            }
            t.candidates.insert(candidate.id.clone(), candidate.clone());
            Ok(candidate)
        })
    }
}
