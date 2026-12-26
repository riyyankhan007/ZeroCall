//! Delimiter-aware synthesis + learning diagnostics (production mandate).
use zerocall_core::types::*;
use zerocall_core::{Engine, Policy};

fn scope() -> Scope {
    Scope {
        namespace: "logistics".into(),
        name: "shipment".into(),
        version: "1".into(),
        schema_version: "1".into(),
        policy_revision: "1".into(),
    }
}
fn schema() -> Schema {
    Schema::new(vec![
        ("city".into(), FieldType::String),
        ("pincode".into(), FieldType::Int),
        ("weight_grams".into(), FieldType::Int),
        ("cod_paise".into(), FieldType::Int),
        ("status".into(), FieldType::String),
    ])
    .unwrap()
}
fn sms(city: &str, pin: i64, wt: i64, cod: i64, status: &str) -> Example {
    Example {
        input: format!("to {city}-{pin} wt {wt}g cod {cod}p status {status}"),
        output: [
            ("city".to_string(), Value::String(city.into())),
            ("pincode".to_string(), Value::Int(pin)),
            ("weight_grams".to_string(), Value::Int(wt)),
            ("cod_paise".to_string(), Value::Int(cod)),
            ("status".to_string(), Value::String(status.into())),
        ]
        .into_iter()
        .collect(),
        label_source: LabelSource::Gold,
        record_id: None,
    }
}
fn train() -> Vec<Example> {
    vec![
        sms("BENGALURU", 560102, 1250, 49900, "DELIVERED"),
        sms("MUMBAI", 400001, 800, 12345, "IN-TRANSIT"),
        sms("PUNE", 411001, 30000, 299900, "PICKED-UP"),
        sms("DELHI", 110001, 50, 9900, "OUT-FOR-DELIVERY"),
    ]
}

#[test]
fn sms_delimiter_joined_layout_learns_and_serves_unseen() {
    let e = Engine::new(Policy::default()).unwrap();
    e.register_task(scope(), schema()).unwrap();
    let c = e.fit(&scope(), 1, &train()).unwrap();
    assert_eq!(c.diagnostics.supported_records, 4);
    assert_eq!(c.diagnostics.unsupported_records, 0);
    assert_eq!(c.diagnostics.training_coverage_percent, 100.0);
    let holdout: Vec<_> = (0..299)
        .map(|i| sms("CHENNAI", 600000 + i, 100 + i, 1000 + i, "DELIVERED"))
        .collect();
    let r = e.evaluate(&scope(), 1, &c.id, &holdout).unwrap();
    assert!(r.meets_default_policy, "{r:?}");
    assert_eq!(r.per_rule_accepted_incorrect.values().sum::<usize>(), 0);
    assert!(
        r.per_rule_error_upper_bound_95
            .values()
            .all(|b| b.is_some())
    );
    e.approve(&scope(), 1, &c.id, &r.id).unwrap();
    e.set_mode(&scope(), 1, Mode::Serve).unwrap();
    match e.decide(
        &scope(),
        1,
        "to HYDERABAD-500001 wt 1250g cod 49900p status DELIVERED",
    ) {
        Decision::Hit { value, .. } => {
            assert_eq!(value["city"], Value::String("HYDERABAD".into()));
            assert_eq!(value["pincode"], Value::Int(500001));
            assert_eq!(value["weight_grams"], Value::Int(1250));
        }
        d => panic!("expected hit, got {d:?}"),
    }
    // Changed unit, truncated, appended, overflow, negative pin: miss.
    for bad in [
        "to HYDERABAD-500001 wt 1250kg cod 49900p status DELIVERED",
        "to HYDERABAD-500001 wt 1250g cod 49900p status",
        "to HYDERABAD-500001 wt 1250g cod 49900p status DELIVERED extra",
        "to HYDERABAD-99999999999999999999 wt 1g cod 1p status DELIVERED",
        "to HYDERABAD--500001 wt 1g cod 1p status DELIVERED",
        "to HYDERABAD-0500001 wt 1g cod 1p status DELIVERED",
    ] {
        assert!(!e.decide(&scope(), 1, bad).is_hit(), "should miss: {bad}");
    }
}

#[test]
fn diagnostics_surface_unsupported_layout_with_reason_codes() {
    let e = Engine::new(Policy::default()).unwrap();
    e.register_task(scope(), schema()).unwrap();
    let mut examples = train();
    // Unsupported: city value with space (not a token) in 3 records.
    for i in 0..3 {
        let mut ex = sms("NEWDELHI", 110002 + i, 100, 100, "DELIVERED");
        ex.input = ex.input.replace("NEWDELHI", "NEW DELHI");
        ex.output
            .insert("city".to_string(), Value::String("NEW DELHI".into()));
        examples.push(ex);
    }
    let c = e.fit(&scope(), 1, &examples).unwrap();
    let d = &c.diagnostics;
    assert!(d.known);
    assert_eq!(d.total_records, 7);
    assert_eq!(d.distinct_records, 7);
    assert_eq!(d.supported_records, 4);
    assert_eq!(d.unsupported_records, 3);
    assert!(d.training_coverage_percent < 60.0);
    assert_eq!(d.candidate_rules, 1);
    assert_eq!(
        d.unsupported_reasons.get("UNSUPPORTED_VALUE"),
        Some(&3),
        "{d:?}"
    );
    assert_eq!(d.per_rule_support.values().sum::<usize>(), 4);
    // Diagnostics never leak training content.
    let json = serde_json::to_string(d).unwrap();
    assert!(!json.contains("BENGALURU") && !json.contains("NEW DELHI"));
}
