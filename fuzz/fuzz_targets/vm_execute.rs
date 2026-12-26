//! Fuzz the bounded VM: arbitrary rule JSON + arbitrary input text.
//! Input format: `<rule-json>\0<input-text>`; if the rule does not
//! parse, a fixed invoice rule is used so input mutation still reaches
//! the executor. Invariants: never panic; a hit's captures are exact
//! substrings/values of the input (checked for the fixed rule), and
//! execute_rules agrees with execute on a single rule.
#![no_main]
use libfuzzer_sys::fuzz_target;
use zerocall_core::compiler::validate_rule;
use zerocall_core::dsl::{Rule, Segment};
use zerocall_core::policy::Limits;
use zerocall_core::types::{FieldType, Schema, Value};
use zerocall_core::vm::{execute, execute_rules, parse_canonical_i64, valid_token};

fn invoice_rule() -> Rule {
    Rule {
        id: "rule-fuzz".into(),
        grammar_version: 1,
        segments: vec![
            Segment::Literal { text: "Invoice: ".into() },
            Segment::Capture { field: "invoice_id".into(), ty: FieldType::String, max_bytes: 4096 },
            Segment::Literal { text: "\nAmount paise: ".into() },
            Segment::Capture { field: "amount_paise".into(), ty: FieldType::Int, max_bytes: 4096 },
            Segment::Literal { text: "\n".into() },
        ],
    }
}

fuzz_target!(|data: &[u8]| {
    if data.len() > 70_000 {
        return; // core input ceiling is 64KiB by default; stay near it
    }
    let text = String::from_utf8_lossy(data);
    let (rule_json, input) = match text.split_once('\0') {
        Some((r, i)) => (r, i),
        None => ("", text.as_ref()),
    };
    let rule: Rule = serde_json::from_str(rule_json).unwrap_or_else(|_| invoice_rule());
    let limits = Limits::default();
    let schema = Schema::new(vec![
        ("invoice_id".into(), FieldType::String),
        ("amount_paise".into(), FieldType::Int),
    ])
    .expect("fixed schema");
    let _ = validate_rule(&rule, &schema, &limits);
    let single = execute(&rule, input, &limits);
    if let Ok(multi) = execute_rules(std::slice::from_ref(&rule), input, &limits) {
        assert_eq!(single.is_some(), multi.is_some(), "execute/execute_rules disagree");
        if let (Some(a), Some((b, _))) = (&single, &multi) {
            assert_eq!(a, b);
        }
    }
    if let Some(out) = &single {
        for (field, value) in out {
            match value {
                Value::String(s) => {
                    assert!(valid_token(s), "string capture {field} not a token");
                    assert!(input.contains(s.as_str()), "capture not in input");
                }
                Value::Int(i) => {
                    assert_eq!(parse_canonical_i64(&i.to_string()), Some(*i));
                    assert!(input.contains(&i.to_string()), "int capture not in input");
                }
            }
        }
    }
    // Token/int parsers on the raw input too.
    let _ = valid_token(input);
    let _ = parse_canonical_i64(input);
});
