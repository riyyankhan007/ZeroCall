use crate::compiler::validate_rule;
use crate::dsl::{
    Candidate, CandidateState, GRAMMAR_VERSION, Rule, Segment, candidate_digest, rule_id,
};
use crate::policy::Limits;
use crate::types::{Error, Example, FieldType, Result, Schema, Scope, Value, invalid};
use crate::vm::{parse_canonical_i64, valid_token};
use std::collections::{BTreeMap, HashMap, HashSet};

fn align(schema: &Schema, ex: &Example, limits: &Limits) -> Option<Vec<Segment>> {
    // Find unique span for every field value; reject absent/duplicated/ambiguous.
    let mut spans: Vec<(usize, usize, String, FieldType)> = Vec::new();
    for f in &schema.fields {
        let v = ex.output.get(&f.name)?;
        let repr = v.repr();
        match (f.ty, v) {
            (FieldType::String, Value::String(s)) => {
                if !valid_token(s) {
                    return None;
                }
            }
            (FieldType::Int, Value::Int(i)) => {
                if parse_canonical_i64(&repr) != Some(*i) {
                    return None;
                }
            }
            _ => return None,
        }
        if repr.len() > limits.max_capture_bytes {
            return None; // can never be captured under the configured limit
        }
        let occ: Vec<usize> = ex.input.match_indices(&repr).map(|(i, _)| i).collect();
        if occ.len() != 1 {
            return None;
        }
        // match_indices is non-overlapping: "aa" in "aaa" reports one hit but
        // also occurs at offset 1. Any second occurrence must start inside
        // the first span, so check those starts explicitly (ambiguity).
        for start in (occ[0] + 1)..(occ[0] + repr.len()) {
            if ex.input.get(start..start + repr.len()) == Some(repr.as_str()) {
                return None;
            }
        }
        spans.push((occ[0], occ[0] + repr.len(), f.name.clone(), f.ty));
    }
    spans.sort_by_key(|s| s.0);
    for w in spans.windows(2) {
        if w[0].1 > w[1].0 {
            return None;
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
            return None; // adjacent captures: ambiguous delimiter
        }
        segments.push(Segment::Capture {
            field: name.clone(),
            ty: *ty,
            max_bytes: limits.max_capture_bytes,
        });
        pos = *end;
    }
    if pos < ex.input.len() {
        segments.push(Segment::Literal {
            text: ex.input[pos..].to_string(),
        });
    }
    Some(segments)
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
    if examples.len() > limits.max_retained_examples {
        return Err(Error::Limit("too many training examples".into()));
    }
    let total_bytes: usize = examples
        .iter()
        .map(|e| e.input.len())
        .fold(0usize, |a, b| a.saturating_add(b));
    if total_bytes > limits.max_retained_bytes {
        return Err(Error::Limit("training bytes over limit".into()));
    }
    // Distinct inputs; contradictory labels rejected; duplicates do not increase support.
    let mut by_input: HashMap<&str, &Example> = HashMap::new();
    for ex in examples {
        if ex.input.len() > limits.max_input_bytes || ex.input.contains('\0') {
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
    type Group = (Vec<Segment>, Vec<(String, crate::types::Output)>);
    let mut groups: BTreeMap<String, Group> = BTreeMap::new();
    for ex in &distinct {
        if let Some(segments) = align(schema, ex, limits) {
            let key = serde_json::to_string(&segments).unwrap_or_default();
            groups
                .entry(key)
                .or_insert_with(|| (segments, Vec::new()))
                .1
                .push((ex.input.clone(), ex.output.clone()));
        }
    }
    if groups.len() > limits.max_candidates_per_fit {
        return Err(Error::Limit("candidate search over limit".into()));
    }
    let mut rules = Vec::new();
    let mut support = 0usize;
    let mut train_inputs = Vec::new();
    for (_, (segments, inputs)) in groups {
        if inputs.len() < 3 {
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
            continue;
        }
        let reproduces = inputs.iter().all(|(input, expected)| {
            matches!(crate::vm::execute(&rule, input, limits), Some(out) if out == *expected)
        });
        if !reproduces {
            continue;
        }
        support += inputs.len();
        train_inputs.extend(inputs.into_iter().map(|(i, _)| i));
        rules.push(rule);
    }
    if rules.is_empty() {
        return Err(Error::Insufficient(
            "no layout with >=3 distinct supporting examples".into(),
        ));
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
            return invalid("duplicate rule id (digest-prefix collision)");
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
    let digest = candidate_digest(scope, schema, &rules);
    let seen: HashSet<&String> = train_inputs.iter().collect();
    let _ = seen;
    Ok(Candidate {
        id: format!("cand-{}", &digest[..12]),
        digest,
        scope: scope.clone(),
        schema: schema.clone(),
        rules,
        state: CandidateState::Candidate,
        train_inputs,
        support,
    })
}
