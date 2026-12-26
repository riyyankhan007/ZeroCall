use zerocall_core::types::*;
use zerocall_core::{Engine, Policy};

fn scope() -> Scope {
    Scope {
        namespace: "billing".into(),
        name: "extract_invoice".into(),
        version: "1".into(),
        schema_version: "1".into(),
        policy_revision: "1".into(),
    }
}
fn schema() -> Schema {
    Schema::new(vec![
        ("invoice_id".into(), FieldType::String),
        ("amount_paise".into(), FieldType::Int),
    ])
    .unwrap()
}
fn ex(id: &str, amt: i64) -> Example {
    Example {
        input: format!("Invoice: {id}\nAmount paise: {amt}\n"),
        output: [
            ("invoice_id".to_string(), Value::String(id.into())),
            ("amount_paise".to_string(), Value::Int(amt)),
        ]
        .into_iter()
        .collect(),
        label_source: LabelSource::Gold,
        record_id: None,
    }
}
fn train() -> Vec<Example> {
    vec![
        ex("INV-1001", 45000),
        ex("INV-1002", 66000),
        ex("INV-1003", 12000),
    ]
}
fn holdout(n: usize) -> Vec<Example> {
    (0..n)
        .map(|i| ex(&format!("INV-{}", 9000 + i), 1000 + i as i64))
        .collect()
}
fn approved_engine() -> Engine {
    let e = Engine::new(Policy::default()).unwrap();
    e.register_task(scope(), schema()).unwrap();
    let c = e.fit(&scope(), 1, &train()).unwrap();
    let r = e.evaluate(&scope(), 1, &c.id, &holdout(299)).unwrap();
    assert!(r.meets_default_policy, "{r:?}");
    e.approve(&scope(), 1, &c.id, &r.id).unwrap();
    e.set_mode(&scope(), 1, Mode::Serve).unwrap();
    e
}

#[test]
fn unseen_hit_exact_values() {
    let e = approved_engine();
    match e.decide(&scope(), 1, "Invoice: INV-9042\nAmount paise: 75600\n") {
        Decision::Hit { value, .. } => {
            assert_eq!(value["invoice_id"], Value::String("INV-9042".into()));
            assert_eq!(value["amount_paise"], Value::Int(75600));
        }
        d => panic!("expected hit, got {d:?}"),
    }
}

#[test]
fn misses_fail_closed() {
    let e = approved_engine();
    for bad in [
        "Invoice: INV-1\nAmount paise: 100", // missing trailing newline
        "Invoice: INV-1\nAmount paise: 100\nExtra", // appended text
        "Invoice: INV-1\nTotal paise: 100\n", // altered label
        "Invoice: INV-1\nAmount paise: \n",  // missing amount
        "Invoice: INV-1\nAmount paise: 99999999999999999999\n", // overflow
        "Invoice: INV-1\nAmount paise: 007\n", // leading zeros
        "Invoice: INV-1\nAmount paise: -0\n",
        "Invoice: INV-1\r\nAmount paise: 100\r\n", // CRLF not normalized
        "",
    ] {
        assert!(!e.decide(&scope(), 1, bad).is_hit(), "should miss: {bad:?}");
    }
    // zero is a real value, distinct from missing
    assert!(
        e.decide(&scope(), 1, "Invoice: INV-7\nAmount paise: 0\n")
            .is_hit()
    );
    assert!(
        e.decide(&scope(), 1, "Invoice: INV-7\nAmount paise: -500\n")
            .is_hit()
    );
}

#[test]
fn off_mode_never_hits() {
    let e = Engine::new(Policy::default()).unwrap();
    e.register_task(scope(), schema()).unwrap();
    assert_eq!(
        e.decide(&scope(), 1, "Invoice: INV-1\nAmount paise: 1\n"),
        Decision::miss("mode_not_serve")
    );
}

#[test]
fn insufficient_support_and_duplicates() {
    let e = Engine::new(Policy::default()).unwrap();
    e.register_task(scope(), schema()).unwrap();
    assert!(e.fit(&scope(), 1, &train()[..2]).is_err());
    let dup = vec![ex("INV-1", 1), ex("INV-1", 1), ex("INV-1", 1)];
    assert!(e.fit(&scope(), 1, &dup).is_err());
    let mut bad = ex("INV-1", 1);
    bad.output.insert("amount_paise".into(), Value::Int(2));
    let contra = vec![ex("INV-1", 1), bad, ex("INV-2", 3), ex("INV-3", 4)];
    assert!(e.fit(&scope(), 1, &contra).is_err());
}

#[test]
fn holdout_threshold_298_vs_299_and_teacher() {
    let e = Engine::new(Policy::default()).unwrap();
    e.register_task(scope(), schema()).unwrap();
    let c = e.fit(&scope(), 1, &train()).unwrap();
    let r298 = e.evaluate(&scope(), 1, &c.id, &holdout(298)).unwrap();
    assert!(!r298.meets_default_policy);
    assert!(e.approve(&scope(), 1, &c.id, &r298.id).is_err());
    // teacher labels cannot approve
    let mut teacher = holdout(299);
    for x in &mut teacher {
        x.label_source = LabelSource::Teacher;
    }
    let rt = e.evaluate(&scope(), 1, &c.id, &teacher).unwrap();
    assert!(e.approve(&scope(), 1, &c.id, &rt.id).is_err());
    // leaked holdout rejected
    let mut leaked = holdout(10);
    leaked.push(train()[0].clone());
    assert!(e.evaluate(&scope(), 1, &c.id, &leaked).is_err());
    // 299 gold qualifies
    let r299 = e.evaluate(&scope(), 1, &c.id, &holdout(299)).unwrap();
    assert!(r299.error_upper_bound_95.unwrap() < 0.01);
    assert!(e.approve(&scope(), 1, &c.id, &r299.id).is_ok());
}

#[test]
fn gold_mismatch_rejects_promotion() {
    let e = Engine::new(Policy::default()).unwrap();
    e.register_task(scope(), schema()).unwrap();
    let c = e.fit(&scope(), 1, &train()).unwrap();
    let mut h = holdout(299);
    h[0].output
        .insert("amount_paise".into(), Value::Int(424242));
    let r = e.evaluate(&scope(), 1, &c.id, &h).unwrap();
    assert_eq!(r.accepted_incorrect, 1);
    assert!(e.approve(&scope(), 1, &c.id, &r.id).is_err());
}

#[test]
fn scope_isolation_disable_rollback() {
    let e = approved_engine();
    let other = Scope {
        namespace: "other-tenant".into(),
        ..scope()
    };
    assert!(
        !e.decide(&other, 1, "Invoice: INV-9042\nAmount paise: 75600\n")
            .is_hit()
    );
    e.disable(&scope(), 1).unwrap();
    assert!(
        !e.decide(&scope(), 1, "Invoice: INV-9042\nAmount paise: 75600\n")
            .is_hit()
    );
    e.rollback(&scope(), 1).unwrap();
    assert!(
        e.decide(&scope(), 1, "Invoice: INV-9042\nAmount paise: 75600\n")
            .is_hit()
    );
}

#[test]
fn export_import_inactive_and_tamper() {
    let e = approved_engine();
    let c = e.fit(&scope(), 1, &train()).unwrap();
    let artifact = e.export_candidate(&scope(), 1, &c.id).unwrap();
    // v2 artifact: train-input hashes only, never raw training inputs.
    assert!(artifact.contains("\"artifact_version\":2"));
    assert!(artifact.contains("\"train_input_hashes\""));
    assert!(!artifact.contains("INV-1001"));
    let e2 = Engine::new(Policy::default()).unwrap();
    e2.register_task(scope(), schema()).unwrap();
    let imported = e2.import_artifact(&scope(), 1, &artifact).unwrap();
    e2.set_mode(&scope(), 1, Mode::Serve).unwrap();
    assert!(
        !e2.decide(&scope(), 1, "Invoice: INV-9042\nAmount paise: 75600\n")
            .is_hit(),
        "imported rule must start inactive"
    );
    let tampered = artifact.replace("Invoice: ", "Invoice; ");
    assert!(e2.import_artifact(&scope(), 1, &tampered).is_err());
    assert!(e2.import_artifact(&scope(), 1, "not json").is_err());
    // imported rejects a leaked holdout, and can be approved only with
    // fresh independent gold evidence
    let mut leaked = holdout(298);
    leaked.push(train()[0].clone());
    assert!(e2.evaluate(&scope(), 1, &imported.id, &leaked).is_err());
    let r = e2
        .evaluate(&scope(), 1, &imported.id, &holdout(299))
        .unwrap();
    e2.approve(&scope(), 1, &imported.id, &r.id).unwrap();
    assert!(
        e2.decide(&scope(), 1, "Invoice: INV-9042\nAmount paise: 75600\n")
            .is_hit()
    );
}

#[test]
fn observe_retention_explicit_and_bounded() {
    let e = Engine::new(Policy::default()).unwrap();
    e.register_task(scope(), schema()).unwrap();
    e.set_mode(&scope(), 1, Mode::Observe).unwrap();
    let out = ex("INV-1", 1).output;
    assert_eq!(
        e.observe(
            &scope(),
            1,
            "Invoice: INV-1\nAmount paise: 1\n",
            Some(out.clone()),
            false
        )
        .unwrap(),
        0
    );
    assert_eq!(
        e.observe(
            &scope(),
            1,
            "Invoice: INV-1\nAmount paise: 1\n",
            Some(out),
            true
        )
        .unwrap(),
        1
    );
    assert_eq!(e.stats(&scope(), 1).unwrap().retained_examples, 1);
}

#[test]
fn concurrent_decisions_and_disable() {
    use std::sync::Arc;
    let e = Arc::new(approved_engine());
    let mut handles = Vec::new();
    for _ in 0..8 {
        let e = e.clone();
        handles.push(std::thread::spawn(move || {
            for i in 0..200 {
                let _ = e.decide(
                    &scope(),
                    1,
                    &format!("Invoice: INV-{}\nAmount paise: {}\n", 5000 + i, i),
                );
            }
        }));
    }
    e.disable(&scope(), 1).unwrap();
    for h in handles {
        h.join().unwrap();
    }
    assert!(
        !e.decide(&scope(), 1, "Invoice: INV-9042\nAmount paise: 75600\n")
            .is_hit()
    );
}

#[test]
fn conflicting_rules_abstain() {
    // Two formats that both match one input with different outputs -> abstain.
    let e = Engine::new(Policy::default()).unwrap();
    let sch = Schema::new(vec![
        ("a".into(), FieldType::String),
        ("b".into(), FieldType::Int),
    ])
    .unwrap();
    e.register_task(scope(), sch).unwrap();
    let mk = |input: &str, a: &str, b: i64| Example {
        input: input.into(),
        output: [
            ("a".to_string(), Value::String(a.into())),
            ("b".to_string(), Value::Int(b)),
        ]
        .into_iter()
        .collect(),
        label_source: LabelSource::Gold,
        record_id: None,
    };
    // Format1: "X <a> Y <b>\n" ; Format2: "X <a> Y <b> Z\n" cannot both match same input,
    // so instead directly test vm conflict via two rules in one candidate from two layouts
    // that overlap: "A <a> <b>\n" vs "A <a> <b>\n" identical skeleton = same rule.
    // Use layouts differing only in literal that is also a token suffix is not possible;
    // verify execute_rules conflict directly:
    use zerocall_core::Limits;
    use zerocall_core::dsl::{GRAMMAR_VERSION, Rule, Segment};
    use zerocall_core::vm::execute_rules;
    let rule = |id: &str, field: &str| Rule {
        id: id.into(),
        grammar_version: GRAMMAR_VERSION,
        segments: vec![
            Segment::Literal { text: "A ".into() },
            Segment::Capture {
                field: field.into(),
                ty: FieldType::String,
                max_bytes: 64,
            },
            Segment::Literal { text: "\n".into() },
        ],
    };
    let rules = vec![rule("rule-1", "a"), rule("rule-2", "b")];
    // b is Int in schema but rule captures string: VM is schema-agnostic, outputs differ by key.
    assert_eq!(
        execute_rules(&rules, "A hello\n", &Limits::default()),
        Err("conflicting_rules")
    );
    let _ = mk;
}
