//! Fuzz DSL validation surfaces: arbitrary JSON as a Rule, as a
//! Candidate (identity/digest/provenance validation), and as a
//! train-input-hash list. Invariants: never panic; a candidate that
//! passes validate_identity has a digest/id that recompute (checked
//! inside validate_identity) and canonical provenance; a rule that
//! passes validate_rule also executes without panic on probe inputs.
#![no_main]
use libfuzzer_sys::fuzz_target;
use zerocall_core::compiler::validate_rule;
use zerocall_core::dsl::{validate_train_input_hashes, Candidate, Rule};
use zerocall_core::policy::Limits;
use zerocall_core::types::{FieldType, Schema};
use zerocall_core::vm::execute;

fuzz_target!(|data: &[u8]| {
    if data.len() > 200_000 {
        return;
    }
    let text = String::from_utf8_lossy(data);
    let limits = Limits::default();
    let schema = Schema::new(vec![
        ("invoice_id".into(), FieldType::String),
        ("amount_paise".into(), FieldType::Int),
    ])
    .expect("fixed schema");
    if let Ok(rule) = serde_json::from_str::<Rule>(&text) {
        if validate_rule(&rule, &schema, &limits).is_ok() {
            for probe in ["", "Invoice: INV-1\nAmount paise: 100\n", "\0\0\0"] {
                let _ = execute(&rule, probe, &limits);
            }
        }
    }
    if let Ok(candidate) = serde_json::from_str::<Candidate>(&text) {
        if candidate.validate_identity().is_ok() {
            assert!(validate_train_input_hashes(&candidate.train_input_hashes).is_ok());
            for rule in &candidate.rules {
                let _ = validate_rule(rule, &candidate.schema, &limits);
            }
        }
    }
    if let Ok(hashes) = serde_json::from_str::<Vec<String>>(&text) {
        let _ = validate_train_input_hashes(&hashes);
    }
    // Line-oriented hash list mutation path.
    let lines: Vec<String> = text.lines().map(str::to_string).collect();
    let _ = validate_train_input_hashes(&lines);
});
