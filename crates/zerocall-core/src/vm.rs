use crate::dsl::{GRAMMAR_VERSION, Rule, Segment};
use crate::policy::{
    Limits, MAX_CAPTURE_BYTES_CEILING, MAX_INPUT_BYTES_CEILING, MAX_RULE_ATTEMPTS_CEILING,
};
use crate::types::{FieldType, Output, Value};

fn is_token_char(c: char) -> bool {
    // ASCII identifier token (grammar v1 contract). Unicode may appear in
    // literals; unicode capture values abstain rather than guess.
    c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')
}

pub fn valid_token(s: &str) -> bool {
    !s.is_empty() && s.chars().all(is_token_char)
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

/// Bounded deterministic VM. Full-input match only; any deviation is a miss.
///
/// Delimiter-aware captures: a capture may end at any position where the
/// following literal matches (e.g. city in `BENGALURU-560102`, weight in
/// `1250g`), not only at the greedy token end. The search is bounded
/// (step budget, capture/input caps) and fail-closed: if two different
/// full parses produce different outputs, the input is ambiguous and
/// abstains; identical outputs from different parses are one result.
pub fn execute(rule: &Rule, input: &str, limits: &Limits) -> Option<Output> {
    if input.len() > limits.max_input_bytes.min(MAX_INPUT_BYTES_CEILING) || input.contains('\0') {
        return None;
    }
    if rule.grammar_version != GRAMMAR_VERSION
        || rule.segments.is_empty()
        || rule.segments.len() > 64
    {
        return None;
    }
    // Adjacent captures / empty literals are ambiguous: fail closed.
    let mut prev_capture = false;
    for seg in &rule.segments {
        match seg {
            Segment::Literal { text } => {
                if text.is_empty() {
                    return None;
                }
                prev_capture = false;
            }
            Segment::Capture { .. } => {
                if prev_capture {
                    return None;
                }
                prev_capture = true;
            }
        }
    }
    let max_capture_bytes = limits.max_capture_bytes.min(MAX_CAPTURE_BYTES_CEILING);
    let mut search = Search {
        segments: &rule.segments,
        input,
        max_capture_bytes,
        steps: 0,
        results: Vec::new(),
    };
    search.run(0, 0, Output::new());
    if search.steps > MAX_SEARCH_STEPS {
        return None; // budget exhausted: ambiguity unresolved, abstain
    }
    match search.results.len() {
        1 => search.results.into_iter().next(),
        _ => None, // 0 = no match, >1 distinct outputs = ambiguous
    }
}

/// Hard cap on parse-search steps per rule execution. Typical layouts
/// resolve in tens of steps; adversarial delimiter soup abstains.
const MAX_SEARCH_STEPS: usize = 20_000;

struct Search<'a> {
    segments: &'a [Segment],
    input: &'a str,
    max_capture_bytes: usize,
    steps: usize,
    /// Up to 2 distinct outputs (2 proves ambiguity; more is useless).
    results: Vec<Output>,
}

impl Search<'_> {
    fn run(&mut self, seg_idx: usize, pos: usize, out: Output) {
        if self.results.len() > 1 || self.steps > MAX_SEARCH_STEPS {
            return;
        }
        self.steps += 1;
        if seg_idx == self.segments.len() {
            if pos == self.input.len() && !self.results.contains(&out) {
                self.results.push(out);
            }
            return;
        }
        match &self.segments[seg_idx] {
            Segment::Literal { text } => {
                if self.input[pos..].starts_with(text.as_str()) {
                    self.run(seg_idx + 1, pos + text.len(), out);
                }
            }
            Segment::Capture {
                field,
                ty,
                max_bytes,
            } => {
                if out.contains_key(field) {
                    return;
                }
                let cap = (*max_bytes).min(self.max_capture_bytes);
                // Candidate end positions: every char boundary within the
                // capture cap where the captured text is a valid typed
                // value. The following literal (or end-of-input) then
                // decides; multiple full parses are checked for conflict.
                let rest = &self.input[pos..];
                let mut ends: Vec<usize> = Vec::new();
                match ty {
                    FieldType::String => {
                        let mut end = 0usize;
                        for c in rest.chars() {
                            if !is_token_char(c) {
                                break;
                            }
                            end += c.len_utf8();
                            if end > cap {
                                break;
                            }
                            ends.push(end);
                        }
                    }
                    FieldType::Int => {
                        let bytes = rest.as_bytes();
                        let mut end = 0usize;
                        if end < bytes.len() && bytes[end] == b'-' {
                            end += 1;
                        }
                        while end < bytes.len() && bytes[end].is_ascii_digit() {
                            end += 1;
                            if end <= cap {
                                ends.push(end);
                            }
                        }
                    }
                }
                // Longest first: the common case (greedy token) resolves
                // immediately; shorter delimiter splits are the fallback.
                for end in ends.into_iter().rev() {
                    if self.results.len() > 1 || self.steps > MAX_SEARCH_STEPS {
                        return;
                    }
                    let captured = &rest[..end];
                    let value = match ty {
                        FieldType::String => {
                            if !valid_token(captured) {
                                continue;
                            }
                            Value::String(captured.to_string())
                        }
                        FieldType::Int => match parse_canonical_i64(captured) {
                            Some(i) => Value::Int(i),
                            None => continue,
                        },
                    };
                    // Prune: next literal must match right after capture,
                    // or capture must end the input.
                    let after = pos + end;
                    let next_ok = match self.segments.get(seg_idx + 1) {
                        Some(Segment::Literal { text }) => {
                            self.input[after..].starts_with(text.as_str())
                        }
                        Some(Segment::Capture { .. }) => false,
                        None => after == self.input.len(),
                    };
                    if !next_ok {
                        continue;
                    }
                    let mut next_out = out.clone();
                    next_out.insert(field.clone(), value);
                    self.run(seg_idx + 1, after, next_out);
                }
            }
        }
    }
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
