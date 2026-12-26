//! Fuzz untrusted artifact import: arbitrary bytes as the artifact
//! JSON for a fixed registered task. Invariants: never panic; import
//! either fails with a typed error or yields an *inactive* candidate
//! (decide still misses -- import alone can never serve), and a
//! successful import re-exports to an artifact that imports again
//! with the same digest (round-trip stability).
#![no_main]
use libfuzzer_sys::fuzz_target;
use zerocall_core::types::{Decision, FieldType, Schema, Scope};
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

fuzz_target!(|data: &[u8]| {
    if data.len() > 1_000_000 {
        return; // artifact byte limit is 4MiB; keep iterations fast
    }
    let artifact = String::from_utf8_lossy(data);
    let engine = Engine::new(Policy::default()).expect("default policy");
    let schema = Schema::new(vec![
        ("invoice_id".into(), FieldType::String),
        ("amount_paise".into(), FieldType::Int),
    ])
    .expect("fixed schema");
    engine.register_task(scope(), schema).expect("register");
    if let Ok(candidate) = engine.import_artifact(&scope(), &artifact) {
        // Imported candidates are inactive until gold evaluation +
        // explicit approval: serving must still miss.
        assert!(matches!(
            engine.decide(&scope(), "Invoice: INV-1\nAmount paise: 100\n"),
            Decision::Miss { .. }
        ));
        if let Ok(reexported) = engine.export_candidate(&scope(), &candidate.id) {
            let again = engine
                .import_artifact(&scope(), &reexported)
                .expect("re-exported artifact must re-import");
            assert_eq!(again.digest, candidate.digest);
        }
    }
});
