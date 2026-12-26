use crate::compiler::validate_rule;
use crate::dsl::{
    Candidate, CandidateState, GRAMMAR_VERSION, LearningDiagnostics, Rule, Segment,
    candidate_digest, candidate_id, rule_id, train_input_hash,
};
use crate::policy::{
    Limits, MAX_CAPTURE_BYTES_CEILING, MAX_INPUT_BYTES_CEILING, MAX_RETAINED_BYTES_CEILING,
    MAX_RETAINED_EXAMPLES_CEILING,
};
use crate::types::{Error, Example, FieldType, Result, Schema, Scope, Value, invalid};
use crate::vm::{parse_canonical_i64, valid_token};
use std::collections::{BTreeMap, HashMap, HashSet};

/// Stable privacy-safe reason codes for unsupported training records.
pub mod reason {
    pub const VALUE_ABSENT: &str = "VALUE_ABSENT";
    pub const AMBIGUOUS_ALIGNMENT: &str = "AMBIGUOUS_ALIGNMENT";
    pub const UNSUPPORTED_VALUE: &str = "UNSUPPORTED_VALUE";
    pub const OVER_LIMIT: &str = "OVER_LIMIT";
    pub const OVERLAPPING_FIELDS: &str = "OVERLAPPING_FIELDS";
    pub const ADJACENT_CAPTURES: &str = "ADJACENT_CAPTURES";
    pub const INSUFFICIENT_SUPPORT: &str = "INSUFFICIENT_SUPPORT";
    pub const RULE_REJECTED: &str = "RULE_REJECTED";
    pub const REPRODUCTION_FAILED: &str = "REPRODUCTION_FAILED";
}

fn align(
    schema: &Schema,
    ex: &Example,
    max_capture_bytes: usize,
) -> std::result::Result<Vec<Segment>, &'static str> {
    // Find unique span for every field value; reject absent/duplicated/ambiguous.
    let mut spans: Vec<(usize, usize, String, FieldType)> = Vec::new();
    for f in &schema.fields {
        let v = ex.output.get(&f.name).ok_or(reason::VALUE_ABSENT)?;
        let repr = v.repr();
        match (f.ty, v) {
            (FieldType::String, Value::String(s)) => {
                if !valid_token(s) {
                    return Err(reason::UNSUPPORTED_VALUE);
                }
            }
            (FieldType::Int, Value::Int(i)) => {
                if parse_canonical_i64(&repr) != Some(*i) {
                    return Err(reason::UNSUPPORTED_VALUE);
                }
            }
            _ => return Err(reason::UNSUPPORTED_VALUE),
        }
        if repr.len() > max_capture_bytes {
            return Err(reason::OVER_LIMIT);
        }
        let occ: Vec<usize> = ex.input.match_indices(&repr).map(|(i, _)| i).collect();
        if occ.is_empty() {
            return Err(reason::VALUE_ABSENT);
        }
        if occ.len() != 1 {
            return Err(reason::AMBIGUOUS_ALIGNMENT);
        }
        // match_indices is non-overlapping: "aa" in "aaa" reports one hit but
        // also occurs at offset 1. Any second occurrence must start inside
        // the first span, so search only the bounded window that could
        // contain such a start (ambiguity), not every offset by hand.
        if repr.len() > 1 {
            let mut window_end = (occ[0] + 2 * repr.len() - 1).min(ex.input.len());
            while window_end > occ[0] + 1 && !ex.input.is_char_boundary(window_end) {
                window_end -= 1;
            }
            if let Some(rel) = ex.input[occ[0] + 1..window_end].find(repr.as_str())
                && occ[0] + 1 + rel < occ[0] + repr.len()
            {
                return Err(reason::AMBIGUOUS_ALIGNMENT);
            }
        }
        spans.push((occ[0], occ[0] + repr.len(), f.name.clone(), f.ty));
    }
    spans.sort_by_key(|s| s.0);
    for w in spans.windows(2) {
        if w[0].1 > w[1].0 {
            return Err(reason::OVERLAPPING_FIELDS);
        }
    }
    let mut segments = Vec::new();
    let mut pos = 0usize;
    for (start, end, name, ty) in &spans {
        if *start > pos {
            segments.push(Segment::Literal {
                text: ex.input[pos..*start].to_string(),
            });
        } else if *start == pos && pos != 0 {
            return Err(reason::ADJACENT_CAPTURES);
        }
        segments.push(Segment::Capture {
            field: name.clone(),
            ty: *ty,
            max_bytes: max_capture_bytes,
        });
        pos = *end;
    }
    if pos < ex.input.len() {
        segments.push(Segment::Literal {
            text: ex.input[pos..].to_string(),
        });
    }
    Ok(segments)
}

/// Synthesize candidate rules from labeled examples. >=3 distinct supporting examples per rule.
pub fn synthesize(
    scope: &Scope,
    schema: &Schema,
    examples: &[Example],
    limits: &Limits,
) -> Result<Candidate> {
    scope.validate()?;
    schema.validate()?;
    // Effective caps clamp hand-built limits to the policy ceilings.
    let max_examples = limits
        .max_retained_examples
        .min(MAX_RETAINED_EXAMPLES_CEILING);
    let max_bytes = limits.max_retained_bytes.min(MAX_RETAINED_BYTES_CEILING);
    let max_input_bytes = limits.max_input_bytes.min(MAX_INPUT_BYTES_CEILING);
    let max_capture_bytes = limits.max_capture_bytes.min(MAX_CAPTURE_BYTES_CEILING);
    if examples.len() > max_examples {
        return Err(Error::Limit("too many training examples".into()));
    }
    // Count output bytes too: a huge output string must not bypass the
    // training-byte budget just because its input is small.
    let total_bytes: usize = examples.iter().fold(0usize, |acc, e| {
        acc.saturating_add(e.input.len()).saturating_add(
            e.output
                .values()
                .fold(0usize, |a, v| a.saturating_add(v.repr_len())),
        )
    });
    if total_bytes > max_bytes {
        return Err(Error::Limit("training bytes over limit".into()));
    }
    // Distinct inputs; contradictory labels rejected; duplicates do not increase support.
    let mut by_input: HashMap<&str, &Example> = HashMap::new();
    for ex in examples {
        if ex.input.len() > max_input_bytes || ex.input.contains('\0') {
            return invalid("training input over limit or contains NUL");
        }
        schema.validate_output(&ex.output)?;
        match by_input.get(ex.input.as_str()) {
            Some(prev) if prev.output != ex.output => {
                return invalid("contradictory labels for same input");
            }
            Some(_) => {}
            None => {
                by_input.insert(&ex.input, ex);
            }
        }
    }
    let distinct: Vec<&Example> = by_input.values().copied().collect();
    if distinct.len() < 3 {
        return Err(Error::Insufficient(format!(
            "need >=3 distinct examples, got {}",
            distinct.len()
        )));
    }
    // Keyed by the segments themselves: no serialization step whose
    // failure could merge distinct layouts under one key.
    let mut groups: BTreeMap<Vec<Segment>, Vec<(String, crate::types::Output)>> = BTreeMap::new();
    let mut unsupported_reasons: BTreeMap<String, usize> = BTreeMap::new();
    for ex in &distinct {
        match align(schema, ex, max_capture_bytes) {
            Ok(segments) => groups
                .entry(segments)
                .or_default()
                .push((ex.input.clone(), ex.output.clone())),
            Err(code) => {
                *unsupported_reasons.entry(code.to_string()).or_insert(0) += 1;
            }
        }
    }
    if groups.len() > limits.max_candidates_per_fit {
        return Err(Error::Limit("candidate search over limit".into()));
    }
    let mut rules = Vec::new();
    let mut support = 0usize;
    let mut rejected_rules = 0usize;
    let mut per_rule_support: BTreeMap<String, usize> = BTreeMap::new();
    for (segments, inputs) in groups {
        if inputs.len() < 3 {
            rejected_rules += 1;
            *unsupported_reasons
                .entry(reason::INSUFFICIENT_SUPPORT.to_string())
                .or_insert(0) += inputs.len();
            continue;
        }
        let rule = Rule {
            id: rule_id(&segments),
            grammar_version: GRAMMAR_VERSION,
            segments,
        };
        // A layout that fails validation or does not reproduce every
        // supporting example is dropped, not fatal: other layouts may still
        // be sound. If none survive, the fit is Insufficient below.
        if validate_rule(&rule, schema, limits).is_err() {
            rejected_rules += 1;
            *unsupported_reasons
                .entry(reason::RULE_REJECTED.to_string())
                .or_insert(0) += inputs.len();
            continue;
        }
        let reproduces = inputs.iter().all(|(input, expected)| {
            matches!(crate::vm::execute(&rule, input, limits), Some(out) if out == *expected)
        });
        if !reproduces {
            rejected_rules += 1;
            *unsupported_reasons
                .entry(reason::REPRODUCTION_FAILED.to_string())
                .or_insert(0) += inputs.len();
            continue;
        }
        support = support.saturating_add(inputs.len());
        per_rule_support.insert(rule.id.clone(), inputs.len());
        rules.push(rule);
    }
    if rules.is_empty() {
        return Err(Error::Insufficient(format!(
            "no layout with >=3 distinct supporting examples; diagnostics:              total={} distinct={} supported=0 unsupported={} reasons={unsupported_reasons:?}",
            examples.len(),
            distinct.len(),
            distinct.len()
        )));
    }
    // A candidate with more rules than the attempt budget could never serve
    // (execute_rules would always abstain), so cap at both limits.
    if rules.len() > limits.max_rules_per_task.min(limits.max_rule_attempts) {
        return Err(Error::Limit("too many rules per task".into()));
    }
    let mut rule_ids = HashSet::new();
    let mut compiled_bytes = 0usize;
    for rule in &rules {
        if !rule_ids.insert(&rule.id) {
            return invalid("duplicate rule id (digest collision)");
        }
        compiled_bytes = compiled_bytes.saturating_add(
            serde_json::to_string(rule)
                .map(|s| s.len())
                .unwrap_or(usize::MAX),
        );
    }
    if compiled_bytes > limits.max_compiled_bytes {
        return Err(Error::Limit("compiled candidate over limit".into()));
    }
    rules.sort_by(|a, b| a.id.cmp(&b.id));
    let candidate_rule_count = rules.len();
    // Provenance covers every distinct input presented to fit, not only
    // the supporting ones: non-supporting inputs were still seen by the
    // learner, so a holdout containing one is not independent evidence.
    // Hashes only; raw inputs are dropped here.
    let mut train_input_hashes: Vec<String> = by_input
        .keys()
        .map(|input| train_input_hash(scope, input))
        .collect();
    train_input_hashes.sort_unstable();
    train_input_hashes.dedup();
    let digest = candidate_digest(scope, schema, &rules, &train_input_hashes);
    Ok(Candidate {
        id: candidate_id(&digest),
        digest,
        scope: scope.clone(),
        schema: schema.clone(),
        rules,
        state: CandidateState::Candidate,
        train_input_hashes,
        support,
        diagnostics: LearningDiagnostics {
            known: true,
            total_records: examples.len(),
            distinct_records: distinct.len(),
            supported_records: support,
            unsupported_records: distinct.len().saturating_sub(support),
            training_coverage_percent: if distinct.is_empty() {
                0.0
            } else {
                support as f64 * 100.0 / distinct.len() as f64
            },
            candidate_rules: candidate_rule_count,
            rejected_rules,
            unsupported_reasons,
            per_rule_support,
        },
    })
}
