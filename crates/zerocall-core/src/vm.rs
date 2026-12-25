use crate::dsl::{GRAMMAR_VERSION, Rule, Segment};
use crate::policy::{
    Limits, MAX_CAPTURE_BYTES_CEILING, MAX_INPUT_BYTES_CEILING, MAX_RULE_ATTEMPTS_CEILING,
};
use crate::types::{FieldType, Output, Value};

fn is_token_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.')
}

pub fn valid_token(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(is_token_byte)
}

/// Canonical signed decimal i64: optional '-', no leading zeros (except "0"), no "-0", no '+'.
pub fn parse_canonical_i64(s: &str) -> Option<i64> {
    if s.is_empty() || s.len() > 20 {
        return None;
    }
    let digits = s.strip_prefix('-').unwrap_or(s);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if digits.len() > 1 && digits.starts_with('0') {
        return None;
    }
    if s == "-0" {
        return None;
    }
    s.parse::<i64>().ok()
}

/// Bounded deterministic VM. Full-input match only; any deviation is a miss (None).
pub fn execute(rule: &Rule, input: &str, limits: &Limits) -> Option<Output> {
    // Effective caps clamp hand-built limits to the policy ceilings.
    if input.len() > limits.max_input_bytes.min(MAX_INPUT_BYTES_CEILING) || input.contains('\0') {
        return None;
    }
    // Defense in depth for unvalidated rules reaching the VM directly:
    // the compiler rejects these, and the VM must fail closed too.
    if rule.grammar_version != GRAMMAR_VERSION
        || rule.segments.is_empty()
        || rule.segments.len() > 64
    {
        return None;
    }
    let max_capture_bytes = limits.max_capture_bytes.min(MAX_CAPTURE_BYTES_CEILING);
    let bytes = input.as_bytes();
    let mut pos = 0usize;
    let mut out = Output::new();
    let mut prev_capture = false;
    for seg in &rule.segments {
        match seg {
            Segment::Literal { text } => {
                if text.is_empty() || !input[pos..].starts_with(text.as_str()) {
                    return None;
                }
                pos += text.len();
                prev_capture = false;
            }
            Segment::Capture {
                field,
                ty,
                max_bytes,
            } => {
                if prev_capture {
                    return None; // adjacent captures are ambiguous
                }
                prev_capture = true;
                let start = pos;
                match ty {
                    FieldType::String => {
                        while pos < bytes.len() && is_token_byte(bytes[pos]) {
                            pos += 1;
                        }
                    }
                    FieldType::Int => {
                        if pos < bytes.len() && bytes[pos] == b'-' {
                            pos += 1;
                        }
                        while pos < bytes.len() && bytes[pos].is_ascii_digit() {
                            pos += 1;
                        }
                    }
                }
                let captured = &input[start..pos];
                if captured.is_empty()
                    || captured.len() > *max_bytes
                    || captured.len() > max_capture_bytes
                {
                    return None;
                }
                let value = match ty {
                    FieldType::String => {
                        if !valid_token(captured) {
                            return None;
                        }
                        Value::String(captured.to_string())
                    }
                    FieldType::Int => Value::Int(parse_canonical_i64(captured)?),
                };
                if out.insert(field.clone(), value).is_some() {
                    return None;
                }
            }
        }
    }
    if pos != input.len() {
        return None;
    }
    Some(out)
}

/// Run rules, abstain on conflicting outputs. Returns (output, winning rule id).
pub fn execute_rules(
    rules: &[Rule],
    input: &str,
    limits: &Limits,
) -> Result<Option<(Output, String)>, &'static str> {
    if rules.len() > limits.max_rule_attempts.min(MAX_RULE_ATTEMPTS_CEILING) {
        return Err("rule_attempt_budget");
    }
    let mut hits: Vec<(Output, String)> = Vec::new();
    for rule in rules {
        if let Some(out) = execute(rule, input, limits) {
            hits.push((out, rule.id.clone()));
        }
    }
    if hits.is_empty() {
        return Ok(None);
    }
    let first = &hits[0].0;
    if hits.iter().any(|(o, _)| o != first) {
        return Err("conflicting_rules");
    }
    hits.sort_by(|a, b| a.1.cmp(&b.1));
    Ok(hits.into_iter().next())
}
