//! Std-only micro-benchmark (no criterion dependency in shipped tree).
use std::time::Instant;
use zerocall_core::types::*;
use zerocall_core::{Engine, Policy};

fn main() {
    let scope = Scope {
        namespace: "bench".into(),
        name: "invoice".into(),
        version: "1".into(),
        schema_version: "1".into(),
        policy_revision: "1".into(),
    };
    let schema = Schema::new(vec![
        ("invoice_id".into(), FieldType::String),
        ("amount_paise".into(), FieldType::Int),
    ])
    .unwrap();
    let ex = |id: String, amt: i64| Example {
        input: format!("Invoice: {id}\nAmount paise: {amt}\n"),
        output: [
            ("invoice_id".to_string(), Value::String(id)),
            ("amount_paise".to_string(), Value::Int(amt)),
        ]
        .into_iter()
        .collect(),
        label_source: LabelSource::Gold,
        record_id: None,
    };
    let e = Engine::new(Policy::default()).unwrap();
    e.register_task(scope.clone(), schema).unwrap();
    let train: Vec<_> = (0..3)
        .map(|i| ex(format!("INV-{}", 1000 + i), 70000 + i))
        .collect();
    let c = e.fit(&scope, 1, &train).unwrap();
    let holdout: Vec<_> = (0..299)
        .map(|i| ex(format!("INV-{}", 9000 + i), 500 + i))
        .collect();
    let r = e.evaluate(&scope, 1, &c.id, &holdout).unwrap();
    e.approve(&scope, 1, &c.id, &r.id).unwrap();
    e.set_mode(&scope, 1, Mode::Serve).unwrap();

    for (label, input) in [
        ("hit", "Invoice: INV-424242\nAmount paise: 123456\n"),
        ("miss", "Completely different format here\n"),
    ] {
        let n = 20_000;
        let mut times = Vec::with_capacity(n);
        for _ in 0..n {
            let t = Instant::now();
            std::hint::black_box(e.decide(&scope, 1, input));
            times.push(t.elapsed().as_nanos());
        }
        times.sort_unstable();
        let pct = |p: f64| times[((n as f64 * p) as usize).min(n - 1)] as f64 / 1000.0;
        println!(
            "{label}: p50={:.2}us p95={:.2}us p99={:.2}us n={n}",
            pct(0.50),
            pct(0.95),
            pct(0.99)
        );
    }
}
