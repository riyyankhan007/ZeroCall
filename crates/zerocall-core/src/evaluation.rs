use crate::dsl::{Candidate, DigestBuilder, train_input_hash};
use crate::policy::{
    Limits, MAX_HOLDOUT_EXAMPLES, MAX_INPUT_BYTES_CEILING, zero_error_upper_bound_95,
};
use crate::types::{Error, Example, LabelSource, Result, Scope, Value, invalid};
use crate::vm::execute_rules;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};

/// Evaluator identity bound into every report; approval requires the
/// current evaluator, so evidence from a different evaluator version
/// cannot promote a candidate.
pub const EVALUATOR_VERSION: &str = "zerocall-evaluator/2";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Report {
    pub id: String,
    pub candidate_id: String,
    pub candidate_digest: String,
    pub scope: Scope,
    pub total: usize,
    pub accepted_correct: usize,
    pub accepted_incorrect: usize,
    pub abstained: usize,
    pub label_source: LabelSource,
    pub policy_epoch: u64,
    /// Dataset binding: digest of the exact holdout evidence list.
    pub holdout_digest: String,
    pub evaluator_version: String,
    /// Task generation (and active generation) at evaluation time.
    /// Approval requires both unchanged, so stale evidence gathered
    /// before another promotion/rollback/disable cannot promote.
    pub evaluated_generation: u64,
    pub evaluated_active_generation: Option<u64>,
    /// Accepted-correct count per rule id. The 299 floor applies per
    /// rule/format, never in aggregate across rules.
    pub per_rule_accepted_correct: BTreeMap<String, usize>,
    pub per_rule_accepted_incorrect: BTreeMap<String, usize>,
    /// Per-rule one-sided 95% zero-error upper bound (None if rule had an
    /// incorrect acceptance or no accepted cases). Aggregate bounds must
    /// never conceal a weak rule.
    pub per_rule_error_upper_bound_95: BTreeMap<String, Option<f64>>,
    /// One-sided 95% upper bound on accepted-case error rate; only exact for zero errors.
    pub error_upper_bound_95: Option<f64>,
    pub meets_default_policy: bool,
}

pub fn evaluate(
    candidate: &Candidate,
    holdout: &[Example],
    limits: &Limits,
    min_accepted: usize,
    policy_epoch: u64,
) -> Result<Report> {
    // Identity includes canonical train-input provenance: a candidate
    // whose leakage set is missing/altered cannot gather evidence at all,
    // however it was constructed. Leakage unknown == fail closed.
    candidate.validate_identity()?;
    if holdout.is_empty() {
        return Err(Error::Insufficient("empty holdout".into()));
    }
    // Holdout is caller-supplied and otherwise unbounded: cap count and
    // total bytes so evaluation cannot be used as a memory/time sink.
    const MAX_HOLDOUT_BYTES: usize = 64 * 1024 * 1024;
    if holdout.len() > MAX_HOLDOUT_EXAMPLES {
        return Err(Error::Limit("holdout too large".into()));
    }
    let holdout_bytes = holdout.iter().fold(0usize, |acc, e| {
        acc.saturating_add(e.input.len()).saturating_add(
            e.output
                .values()
                .fold(0usize, |a, v| a.saturating_add(v.repr_len())),
        )
    });
    if holdout_bytes > MAX_HOLDOUT_BYTES {
        return Err(Error::Limit("holdout bytes over limit".into()));
    }
    let train_hashes: HashSet<&str> = candidate
        .train_input_hashes
        .iter()
        .map(|s| s.as_str())
        .collect();
    let max_input_bytes = limits.max_input_bytes.min(MAX_INPUT_BYTES_CEILING);
    let mut seen_inputs = HashSet::new();
    let mut seen_records = HashSet::new();
    let mut label_source: Option<LabelSource> = None;
    for ex in holdout {
        if ex.input.len() > max_input_bytes || ex.input.contains('\0') {
            return invalid("holdout input over limit or contains NUL");
        }
        candidate.schema.validate_output(&ex.output)?;
        // Overlap is checked by hash, so imported candidates (which never
        // carried raw training inputs) get exactly the same protection as
        // locally fitted ones.
        if train_hashes.contains(train_input_hash(&candidate.scope, &ex.input).as_str()) {
            return invalid("holdout overlaps training input (leaked holdout)");
        }
        if !seen_inputs.insert(ex.input.as_str()) {
            return invalid("duplicate holdout input does not count as independent evidence");
        }
        if let Some(rid) = &ex.record_id {
            if rid.is_empty() || rid.len() > 128 || rid.chars().any(|c| c.is_control()) {
                return invalid("bad holdout record_id");
            }
            if !seen_records.insert(rid.as_str()) {
                return invalid("duplicate holdout record_id");
            }
        }
        match label_source {
            None => label_source = Some(ex.label_source),
            Some(ls) if ls != ex.label_source => return invalid("mixed label sources in holdout"),
            _ => {}
        }
    }
    let (mut correct, mut incorrect, mut abstained) = (0usize, 0usize, 0usize);
    let mut per_rule_accepted_correct: BTreeMap<String, usize> = candidate
        .rules
        .iter()
        .map(|r| (r.id.clone(), 0usize))
        .collect();
    let mut per_rule_accepted_incorrect = per_rule_accepted_correct.clone();
    for ex in holdout {
        match execute_rules(&candidate.rules, &ex.input, limits) {
            Ok(Some((out, rule_id))) => {
                if out == ex.output {
                    correct = correct.saturating_add(1);
                    let n = per_rule_accepted_correct.entry(rule_id).or_insert(0);
                    *n = n.saturating_add(1);
                } else {
                    incorrect = incorrect.saturating_add(1);
                    let n = per_rule_accepted_incorrect.entry(rule_id).or_insert(0);
                    *n = n.saturating_add(1);
                }
            }
            Ok(None) | Err(_) => abstained = abstained.saturating_add(1),
        }
    }
    let accepted = correct + incorrect;
    // Bind the digest to inputs AND expected outputs AND label source AND
    // record ids, streamed field-by-field with length prefixes (no
    // whole-holdout copy): joining inputs alone would let the same report
    // id stand for different expected outputs, and separator joins are
    // ambiguous when inputs contain the separator. Order-sensitive by
    // design: the digest identifies this exact evidence list.
    let mut b = DigestBuilder::new("zerocall/holdout/v2");
    b.usize_field(holdout.len());
    for e in holdout {
        b.str_field(&e.input);
        b.usize_field(e.output.len());
        for (k, v) in &e.output {
            b.str_field(k);
            match v {
                Value::String(s) => {
                    b.str_field("string").str_field(s);
                }
                Value::Int(i) => {
                    b.str_field("int").u64_field(*i as u64);
                }
            }
        }
        b.str_field(match e.label_source {
            LabelSource::Gold => "gold",
            LabelSource::Teacher => "teacher",
        });
        match &e.record_id {
            Some(rid) => {
                b.str_field("record").str_field(rid);
            }
            None => {
                b.str_field("no-record");
            }
        }
    }
    let holdout_digest = b.finish_hex();
    let ls = label_source.ok_or_else(|| Error::Insufficient("empty holdout".into()))?;
    // The 299-case gold floor is constitutional and per rule/format: a
    // caller passing a smaller minimum, or a candidate whose evidence is
    // concentrated in one rule while another is unevidenced, must not
    // make a report claim it meets policy.
    let floor = min_accepted.max(299);
    let meets = ls == LabelSource::Gold
        && incorrect == 0
        && !candidate.rules.is_empty()
        && per_rule_accepted_correct.len() == candidate.rules.len()
        && per_rule_accepted_correct.values().all(|n| *n >= floor);
    Ok(Report {
        id: report_id(&candidate.digest, &holdout_digest, 0, None),
        candidate_id: candidate.id.clone(),
        candidate_digest: candidate.digest.clone(),
        scope: candidate.scope.clone(),
        total: holdout.len(),
        accepted_correct: correct,
        accepted_incorrect: incorrect,
        abstained,
        label_source: ls,
        policy_epoch,
        holdout_digest,
        evaluator_version: EVALUATOR_VERSION.to_string(),
        evaluated_generation: 0,
        evaluated_active_generation: None,
        per_rule_error_upper_bound_95: per_rule_accepted_correct
            .iter()
            .map(|(id, n)| {
                let bad = per_rule_accepted_incorrect.get(id).copied().unwrap_or(0);
                (
                    id.clone(),
                    if bad == 0 {
                        zero_error_upper_bound_95(*n)
                    } else {
                        None
                    },
                )
            })
            .collect(),
        per_rule_accepted_correct,
        per_rule_accepted_incorrect,
        error_upper_bound_95: if incorrect == 0 {
            zero_error_upper_bound_95(accepted)
        } else {
            None
        },
        meets_default_policy: meets,
    })
}

/// Report identity: 128 bits over candidate digest (incl. train
/// provenance) + holdout dataset digest + evaluator version + generation
/// binding, so a report id cannot be ground into colliding with a
/// different report or reused across generations.
pub fn report_id(
    candidate_digest: &str,
    holdout_digest: &str,
    evaluated_generation: u64,
    evaluated_active_generation: Option<u64>,
) -> String {
    let mut b = DigestBuilder::new("zerocall/report/v2");
    b.str_field(candidate_digest)
        .str_field(holdout_digest)
        .str_field(EVALUATOR_VERSION)
        .u64_field(evaluated_generation);
    match evaluated_active_generation {
        Some(g) => {
            b.str_field("active").u64_field(g);
        }
        None => {
            b.str_field("no-active");
        }
    }
    format!("rep-{}", &b.finish_hex()[..32])
}
