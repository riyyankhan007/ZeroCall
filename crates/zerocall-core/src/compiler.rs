use crate::dsl::{GRAMMAR_VERSION, Rule, Segment};
use crate::policy::Limits;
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
    if rule.id.is_empty() || rule.id.len() > 128 || rule.id.chars().any(|c| c.is_control()) {
        return invalid("bad rule id");
    }
    // Cheap pre-check so a huge literal is rejected before serializing it.
    let literal_bytes: usize = rule
        .segments
        .iter()
        .map(|s| match s {
            Segment::Literal { text } => text.len(),
            Segment::Capture { .. } => 0,
        })
        .fold(0usize, |a, b| a.saturating_add(b));
    if literal_bytes > limits.max_rule_ir_bytes {
        return invalid("rule IR over limit");
    }
    let ir_bytes = serde_json::to_string(rule)
        .map(|s| s.len())
        .unwrap_or(usize::MAX);
    if ir_bytes > limits.max_rule_ir_bytes {
        return invalid("rule IR over limit");
    }
    let mut captures = HashSet::new();
    let mut prev_capture = false;
    for seg in &rule.segments {
        match seg {
            Segment::Literal { text } => {
                if text.is_empty() || text.len() > limits.max_input_bytes || text.contains('\0') {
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
                if *max_bytes == 0 || *max_bytes > limits.max_capture_bytes {
                    return invalid("capture over limit");
                }
                match schema.field_type(field) {
                    Some(t) if t == *ty => {}
                    _ => {
                        return invalid(format!(
                            "capture field {field} not in schema or type mismatch"
                        ));
                    }
                }
                if !captures.insert(field.clone()) {
                    return invalid(format!("duplicate capture {field}"));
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
