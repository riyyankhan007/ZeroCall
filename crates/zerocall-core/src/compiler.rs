use crate::dsl::{GRAMMAR_VERSION, Rule, Segment, rule_id};
use crate::policy::{
    Limits, MAX_CAPTURE_BYTES_CEILING, MAX_INPUT_BYTES_CEILING, MAX_RULE_IR_BYTES_CEILING,
};
use crate::types::{Result, Schema, invalid};
use std::collections::HashSet;

/// Validate rule IR (data-only DSL) before execution. Fail closed on anything unsupported.
pub fn validate_rule(rule: &Rule, schema: &Schema, limits: &Limits) -> Result<()> {
    if rule.grammar_version != GRAMMAR_VERSION {
        return invalid("unsupported grammar version");
    }
    if rule.segments.is_empty() || rule.segments.len() > 64 {
        return invalid("bad segment count");
    }
    // Rule ids are canonical: derived from the segments, never chosen by
    // the producer. A chosen id could squat on another rule's identity in
    // logs/audit or collide across candidates; a derived 128-bit id cannot
    // be assigned to different segments.
    if rule.id != rule_id(&rule.segments) {
        return invalid("rule id is not derived from its segments");
    }
    // Effective caps clamp hand-built limits to the policy ceilings.
    let max_literal_bytes = limits.max_input_bytes.min(MAX_INPUT_BYTES_CEILING);
    let max_capture_bytes = limits.max_capture_bytes.min(MAX_CAPTURE_BYTES_CEILING);
    let max_ir_bytes = limits.max_rule_ir_bytes.min(MAX_RULE_IR_BYTES_CEILING);
    // Cheap pre-check so a huge literal is rejected before serializing it.
    let literal_bytes: usize = rule
        .segments
        .iter()
        .map(|s| match s {
            Segment::Literal { text } => text.len(),
            Segment::Capture { .. } => 0,
        })
        .fold(0usize, |a, b| a.saturating_add(b));
    if literal_bytes > max_ir_bytes {
        return invalid("rule IR over limit");
    }
    let ir_bytes = serde_json::to_string(rule)
        .map(|s| s.len())
        .unwrap_or(usize::MAX);
    if ir_bytes > max_ir_bytes {
        return invalid("rule IR over limit");
    }
    let mut captures = HashSet::new();
    let mut prev_capture = false;
    for seg in &rule.segments {
        match seg {
            Segment::Literal { text } => {
                if text.is_empty() || text.len() > max_literal_bytes || text.contains('\0') {
                    return invalid("bad literal");
                }
                prev_capture = false;
            }
            Segment::Capture {
                field,
                ty,
                max_bytes,
            } => {
                if prev_capture {
                    return invalid("adjacent captures are ambiguous");
                }
                if *max_bytes == 0 || *max_bytes > max_capture_bytes {
                    return invalid("capture over limit");
                }
                match schema.field_type(field) {
                    Some(t) if t == *ty => {}
                    _ => {
                        return invalid("capture field not in schema or type mismatch");
                    }
                }
                if !captures.insert(field.clone()) {
                    return invalid("duplicate capture");
                }
                prev_capture = true;
            }
        }
    }
    if captures.len() != schema.fields.len() {
        return invalid("rule must capture every schema field exactly once");
    }
    Ok(())
}
