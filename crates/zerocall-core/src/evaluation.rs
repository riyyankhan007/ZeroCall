use crate::dsl::{Candidate, sha256_hex};
use crate::policy::{Limits, zero_error_upper_bound_95};
use crate::types::{Error, Example, LabelSource, Result, Scope, invalid};
use crate::vm::execute_rules;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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
    pub holdout_digest: String,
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
    candidate.scope.validate()?;
    candidate.schema.validate()?;
    if holdout.is_empty() {
        return Err(Error::Insufficient("empty holdout".into()));
    }
    // Holdout is caller-supplied and otherwise unbounded: cap count and
    // total bytes so evaluation cannot be used as a memory/time sink.
    const MAX_HOLDOUT_EXAMPLES: usize = 100_000;
    const MAX_HOLDOUT_BYTES: usize = 64 * 1024 * 1024;
    if holdout.len() > MAX_HOLDOUT_EXAMPLES {
        return Err(Error::Limit("holdout too large".into()));
    }
    let holdout_bytes = holdout.iter().fold(0usize, |acc, e| {
        acc.saturating_add(e.input.len())
            .saturating_add(e.output.values().map(|v| v.repr().len()).sum::<usize>())
    });
    if holdout_bytes > MAX_HOLDOUT_BYTES {
        return Err(Error::Limit("holdout bytes over limit".into()));
    }
    let train: HashSet<&str> = candidate.train_inputs.iter().map(|s| s.as_str()).collect();
    let mut seen_inputs = HashSet::new();
    let mut seen_records = HashSet::new();
    let mut label_source: Option<LabelSource> = None;
    for ex in holdout {
        if ex.input.len() > limits.max_input_bytes || ex.input.contains('\0') {
            return invalid("holdout input over limit or contains NUL");
        }
        candidate.schema.validate_output(&ex.output)?;
        if train.contains(ex.input.as_str()) {
            return invalid("holdout overlaps training input (leaked holdout)");
        }
        if !seen_inputs.insert(ex.input.as_str()) {
            return invalid("duplicate holdout input does not count as independent evidence");
        }
        if let Some(rid) = &ex.record_id {
            if rid.is_empty() || rid.len() > 128 {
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
    for ex in holdout {
        match execute_rules(&candidate.rules, &ex.input, limits) {
            Ok(Some((out, _))) => {
                if out == ex.output {
                    correct += 1;
                } else {
                    incorrect += 1;
                }
            }
            Ok(None) | Err(_) => abstained += 1,
        }
    }
    let accepted = correct + incorrect;
    // Bind the digest to inputs AND expected outputs AND label source with
    // length prefixes: joining inputs alone would let the same report id
    // stand for different expected outputs, and separator joins are
    // ambiguous when inputs contain the separator.
    let mut digest_input = Vec::new();
    for e in holdout {
        let output_json = serde_json::to_string(&e.output).unwrap_or_default();
        for part in [
            e.input.as_bytes(),
            output_json.as_bytes(),
            format!("{:?}", e.label_source).as_bytes(),
            e.record_id.as_deref().unwrap_or("").as_bytes(),
        ] {
            digest_input.extend_from_slice(&(part.len() as u64).to_be_bytes());
            digest_input.extend_from_slice(part);
        }
    }
    let holdout_digest = sha256_hex(&digest_input);
    let ls = label_source.ok_or_else(|| Error::Insufficient("empty holdout".into()))?;
    // The 299-case gold floor is constitutional; a caller passing a smaller
    // minimum must not make a report claim it meets policy.
    let meets = ls == LabelSource::Gold && incorrect == 0 && correct >= min_accepted.max(299);
    Ok(Report {
        id: format!(
            "rep-{}",
            &sha256_hex(format!("{}:{}", candidate.digest, holdout_digest).as_bytes())[..12]
        ),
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
        error_upper_bound_95: if incorrect == 0 {
            zero_error_upper_bound_95(accepted)
        } else {
            None
        },
        meets_default_policy: meets,
    })
}
