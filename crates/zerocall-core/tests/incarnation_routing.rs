//! ZC-D01/D02/D03 regression: incarnation tokens and atomic routing.
use zerocall_core::types::{Example, ExplainReason, FieldType, LabelSource, Mode, Output, Value};
use zerocall_core::{Engine, Policy, RouteInput, Schema, Scope};

fn scope(ns: &str) -> Scope {
    Scope {
        namespace: ns.into(),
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
fn ex(i: i64) -> Example {
    Example {
        input: format!("Invoice: INV-{i}\nAmount paise: {}\n", 1000 + i),
        output: [
            ("invoice_id".to_string(), Value::String(format!("INV-{i}"))),
            ("amount_paise".to_string(), Value::Int(1000 + i)),
        ]
        .into_iter()
        .collect::<Output>(),
        label_source: LabelSource::Gold,
        record_id: None,
    }
}
fn train() -> Vec<Example> {
    vec![ex(1001), ex(1002), ex(1003)]
}
fn holdout() -> Vec<Example> {
    (0..299).map(|i| ex(9000 + i)).collect()
}
const HIT: &str = "Invoice: INV-9042\nAmount paise: 10042\n";

fn approved(e: &Engine, s: &Scope, inc: u64) -> String {
    let c = e.fit(s, inc, &train()).unwrap();
    let r = e.evaluate(s, inc, &c.id, &holdout()).unwrap();
    e.approve(s, inc, &c.id, &r.id).unwrap();
    c.id
}

#[test]
fn stale_token_rejected_by_every_method_after_reregister() {
    let e = Engine::new(Policy::default()).unwrap();
    let s = scope("billing");
    let inc1 = e.register_task(s.clone(), schema()).unwrap();
    let cand = approved(&e, &s, inc1);
    let report = e.evaluate(&s, inc1, &cand, &holdout()).unwrap();
    let artifact = e.export_candidate(&s, inc1, &cand).unwrap();
    e.set_mode(&s, inc1, Mode::Serve).unwrap();
    assert!(e.decide(&s, inc1, HIT).is_hit());

    e.clear(&s, inc1).unwrap();
    let inc2 = e.register_task(s.clone(), schema()).unwrap();
    assert_ne!(inc1, inc2);
    let cand2 = approved(&e, &s, inc2);
    e.set_mode(&s, inc2, Mode::Serve).unwrap();
    let before = e.stats(&s, inc2).unwrap();

    // Every management method with the stale token fails closed.
    assert!(e.set_mode(&s, inc1, Mode::Off).is_err());
    assert!(e.mode(&s, inc1).is_err());
    assert!(e.fit(&s, inc1, &train()).is_err());
    assert!(e.evaluate(&s, inc1, &cand2, &holdout()).is_err());
    assert!(e.approve(&s, inc1, &cand2, &report.id).is_err());
    assert!(e.shadow_decide(&s, inc1, &cand2, HIT).is_err());
    assert!(e.record_shadow(&s, inc1, None, &ex(1).output).is_err());
    assert!(e.observe(&s, inc1, HIT, None, false).is_err());
    assert!(e.disable(&s, inc1).is_err());
    assert!(e.rollback(&s, inc1).is_err());
    assert!(e.stats(&s, inc1).is_err());
    assert!(e.export_candidate(&s, inc1, &cand2).is_err());
    assert!(e.import_artifact(&s, inc1, &artifact).is_err());
    // A stale clear must not clear the new incarnation.
    assert!(e.clear(&s, inc1).is_err());
    assert_eq!(e.mode(&s, inc2).unwrap(), Mode::Serve);
    // Decide/explain/route miss with the finite stale reason, no stats.
    match e.decide(&s, inc1, HIT) {
        zerocall_core::Decision::Miss { reason } => assert_eq!(reason, "stale_task_handle"),
        d => panic!("stale decide must miss, got {d:?}"),
    }
    assert_eq!(
        e.explain(&s, inc1, HIT).reason,
        ExplainReason::StaleTaskHandle
    );
    let route = e.route(&s, inc1, Some(&cand2), RouteInput::Text(HIT));
    assert_eq!(route.reason, ExplainReason::StaleTaskHandle);
    assert!(!route.is_hit() && !route.shadow_record);
    let after = e.stats(&s, inc2).unwrap();
    assert_eq!((after.hits, after.misses), (before.hits, before.misses));
    // The live token still serves.
    assert!(e.decide(&s, inc2, HIT).is_hit());
}

#[test]
fn route_is_atomic_across_modes_and_shadow_candidate() {
    let e = Engine::new(Policy::default()).unwrap();
    let s = scope("billing");
    let inc = e.register_task(s.clone(), schema()).unwrap();
    let cand = approved(&e, &s, inc);

    // Off/observe: callback, no value, mode snapshot reported.
    let r = e.route(&s, inc, Some(&cand), RouteInput::Text(HIT));
    assert_eq!((r.mode, r.reason), (Mode::Off, ExplainReason::ModeNotServe));
    assert!(!r.is_hit());
    e.set_mode(&s, inc, Mode::Observe).unwrap();
    let r = e.route(&s, inc, Some(&cand), RouteInput::Text(HIT));
    assert_eq!(r.mode, Mode::Observe);
    assert!(!r.is_hit() && r.shadow_value.is_none());

    // Shadow with valid candidate: local value computed, never served.
    e.set_mode(&s, inc, Mode::Shadow).unwrap();
    let r = e.route(&s, inc, Some(&cand), RouteInput::Text(HIT));
    assert_eq!(r.reason, ExplainReason::ShadowHit);
    assert!(!r.is_hit(), "shadow must never serve");
    assert_eq!(r.shadow_value, Some(ex(9042).output));
    assert!(r.shadow_record);
    // Shadow abstain and no-candidate abstain both record honestly.
    let r = e.route(&s, inc, Some(&cand), RouteInput::Text("junk"));
    assert_eq!(r.reason, ExplainReason::NoRuleMatch);
    assert!(r.shadow_record && r.shadow_value.is_none());
    let r = e.route(&s, inc, None, RouteInput::Text(HIT));
    assert!(r.shadow_record && r.shadow_value.is_none());

    // Cross-task candidate id: unavailable, no bookkeeping, callback path.
    let other = scope("other-tenant");
    let inc_b = e.register_task(other.clone(), schema()).unwrap();
    let cand_b = e.fit(&other, inc_b, &train()).unwrap();
    // Same layout => same candidate id may exist in both tasks; use a
    // candidate that only exists in B by fitting a different layout there.
    let alt: Vec<Example> = (1001..1004)
        .map(|i| Example {
            input: format!("Other: INV-{i} total {}\n", 1000 + i),
            ..ex(i)
        })
        .collect();
    let cand_b2 = e.fit(&other, inc_b, &alt).unwrap();
    assert_ne!(cand_b.id, cand_b2.id);
    let r = e.route(&s, inc, Some(&cand_b2.id), RouteInput::Text(HIT));
    assert_eq!(r.reason, ExplainReason::CandidateUnavailable);
    assert!(!r.is_hit() && !r.shadow_record && r.shadow_value.is_none());
    let r = e.route(&s, inc, Some("cand-does-not-exist"), RouteInput::Text(HIT));
    assert_eq!(r.reason, ExplainReason::CandidateUnavailable);

    // Serve: hit carries value+generation; miss counts exactly once.
    e.set_mode(&s, inc, Mode::Serve).unwrap();
    let before = e.stats(&s, inc).unwrap();
    let r = e.route(&s, inc, Some(&cand), RouteInput::Text(HIT));
    assert!(r.is_hit());
    assert_eq!(r.value, Some(ex(9042).output));
    assert_eq!(r.generation, Some(1));
    let r = e.route(&s, inc, None, RouteInput::Text("junk"));
    assert_eq!(r.reason, ExplainReason::NoRuleMatch);
    let after = e.stats(&s, inc).unwrap();
    assert_eq!(after.hits, before.hits + 1);
    assert_eq!(after.misses, before.misses + 1);
    // Over-limit serve route misses without serving.
    let r = e.route(&s, inc, None, RouteInput::Text(&"x".repeat(65_537)));
    assert_eq!(r.reason, ExplainReason::InputOverLimit);
    assert!(!r.is_hit());
}
