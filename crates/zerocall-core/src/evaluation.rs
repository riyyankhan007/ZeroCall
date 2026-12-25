use crate::dsl::{Candidate, sha256_hex};
use crate::policy::{Limits, zero_error_upper_bound_95};
use crate::types::{Error, Example, LabelSource, Result, Scope, invalid};
use crate::vm::execute_rules;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Debug, Clone, Serialize, Deserialize)]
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
    if holdout.is_empty() {
        return Err(Error::Insufficient("empty holdout".into()));
    }
    let train: HashSet<&str> = candidate.train_inputs.iter().map(|s| s.as_str()).collect();
    let mut seen_inputs = HashSet::new();
    let mut seen_records = HashSet::new();
    let mut label_source: Option<LabelSource> = None;
    for ex in holdout {
        if ex.input.len() > limits.max_input_bytes {
            return invalid("holdout input over limit");
        }
        candidate.schema.validate_output(&ex.output)?;
        if train.contains(ex.input.as_str()) {
            return invalid("holdout overlaps training input (leaked holdout)");
        }
        if !seen_inputs.insert(ex.input.clone()) {
            return invalid("duplicate holdout input does not count as independent evidence");
        }
        if let Some(rid) = &ex.record_id
            && !seen_records.insert(rid.clone())
        {
            return invalid("duplicate holdout record_id");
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
    let holdout_digest = sha256_hex(
        holdout
            .iter()
            .map(|e| e.input.as_str())
            .collect::<Vec<_>>()
            .join("\0")
            .as_bytes(),
    );
    let ls = label_source.unwrap();
    let meets = ls == LabelSource::Gold && incorrect == 0 && correct >= min_accepted;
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
