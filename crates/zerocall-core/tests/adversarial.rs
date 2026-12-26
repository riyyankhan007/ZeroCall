//! Adversarial / property / concurrency tests for ZeroCall core.
//!
//! Deterministic (seeded xorshift, no new deps). Core invariants under test:
//!  - unseen in-format values hit with EXACT values;
//!  - any hit, on any fuzzed input, reconstructs the input byte-for-byte
//!    (fail-closed: no normalization, no partial match, no injection);
//!  - mutations (prefix/suffix/delimiter/CRLF/NUL/unicode/overflow/leading
//!    zeros) miss; scope isolation; conflict abstention; approval evidence
//!    boundaries; tampered/recomputed-digest imports stay inactive;
//!  - concurrent decide/disable/rollback/mode-toggle never yields a torn
//!    or wrong hit, and stats account for every decision.

use std::sync::Arc;
use zerocall_core::ExplainReason;
use zerocall_core::dsl::{
    Rule, Segment, candidate_digest, rule_id, sha256_hex, train_input_hash,
    validate_train_input_hashes,
};
use zerocall_core::types::*;
use zerocall_core::vm::execute as vm_execute;
use zerocall_core::vm::execute_rules;
use zerocall_core::{Engine, Limits, Policy};

// ---------- deterministic RNG (xorshift64*) ----------
struct Rng(u64);
impl Rng {
    fn new(seed: u64) -> Self {
        Rng(seed | 1)
    }
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    fn pick<'a, T>(&mut self, xs: &'a [T]) -> &'a T {
        &xs[self.below(xs.len())]
    }
}

// ---------- fixtures (invoice format) ----------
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
fn fmt_input(id: &str, amt: i64) -> String {
    format!("Invoice: {id}\nAmount paise: {amt}\n")
}
fn out(id: &str, amt: i64) -> Output {
    [
        ("invoice_id".to_string(), Value::String(id.into())),
        ("amount_paise".to_string(), Value::Int(amt)),
    ]
    .into_iter()
    .collect()
}
fn ex(id: &str, amt: i64) -> Example {
    Example {
        input: fmt_input(id, amt),
        output: out(id, amt),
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
/// Engine with the invoice candidate approved and serving. Returns (engine, candidate_id).
fn approved_engine() -> (Engine, String) {
    approved_engine_policy(Policy::default())
}
fn approved_engine_policy(policy: Policy) -> (Engine, String) {
    let e = Engine::new(policy).unwrap();
    e.register_task(scope(), schema()).unwrap();
    let c = e.fit(&scope(), 1, &train()).unwrap();
    let r = e.evaluate(&scope(), 1, &c.id, &holdout(299)).unwrap();
    assert!(r.meets_default_policy, "{r:?}");
    e.approve(&scope(), 1, &c.id, &r.id).unwrap();
    e.set_mode(&scope(), 1, Mode::Serve).unwrap();
    (e, c.id)
}
fn fresh_engine() -> Engine {
    let e = Engine::new(Policy::default()).unwrap();
    e.register_task(scope(), schema()).unwrap();
    e
}
fn miss_reason(d: &Decision) -> &str {
    match d {
        Decision::Miss { reason } => reason,
        h => panic!("expected miss, got {h:?}"),
    }
}
fn assert_hit_exact(e: &Engine, s: &Scope, id: &str, amt: i64) {
    match e.decide(s, 1, &fmt_input(id, amt)) {
        Decision::Hit { value, .. } => assert_eq!(value, out(id, amt), "id={id} amt={amt}"),
        d => panic!("expected hit id={id} amt={amt}, got {d:?}"),
    }
}
fn assert_miss(e: &Engine, input: &str) {
    let d = e.decide(&scope(), 1, input);
    assert!(!d.is_hit(), "should miss: {input:?}, got {d:?}");
}

// ---------- property: random unseen values hit exactly ----------
#[test]
fn prop_random_unseen_values_hit_exactly() {
    let (e, _) = approved_engine();
    let mut rng = Rng::new(0xC0FF_EE00_1234_5678);
    const ID_CHARS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789._-";
    for i in 0..2000 {
        let len = 1 + rng.below(48);
        let id: String = (0..len)
            .map(|_| ID_CHARS[rng.below(ID_CHARS.len())] as char)
            .collect();
        // Mix full-range i64, small, and near-boundary amounts.
        let amt = match i % 4 {
            0 => rng.next() as i64,
            1 => (rng.below(200_001) as i64) - 100_000,
            2 => i64::MAX - rng.below(1000) as i64,
            _ => i64::MIN + rng.below(1000) as i64,
        };
        assert_hit_exact(&e, &scope(), &id, amt);
    }
    // Deterministic edge cross-product: ids that look like numbers / amounts /
    // delimiters, amounts at every interesting boundary.
    let ids = [
        "0",
        "007",
        "-5",
        ".",
        "-",
        "_",
        "..",
        "a.b_c-d",
        "INV-9223372036854775807",
        "12345",
        "Z",
        "a".repeat(64).leak() as &str,
    ];
    let amts = [
        0i64,
        1,
        -1,
        9,
        10,
        -10,
        99,
        -99,
        i64::MAX,
        i64::MIN,
        i64::MAX - 1,
        i64::MIN + 1,
        1_000_000_000_000,
        -1_000_000_000_000,
    ];
    for id in ids {
        for amt in amts {
            assert_hit_exact(&e, &scope(), id, amt);
        }
    }
}

// ---------- property: any hit reconstructs the input exactly ----------
#[test]
fn prop_hit_implies_exact_reconstruction_under_fuzz() {
    let (e, _) = approved_engine();
    let mut rng = Rng::new(0xDEAD_BEEF_0000_0001);
    // Fragment alphabet biased toward near-miss inputs: real literals, partial
    // literals, token chars, delimiters, control/unicode troublemakers.
    let frags: &[&str] = &[
        "Invoice: ",
        "Invoice:",
        "invoice: ",
        "Amount paise: ",
        "Amount paise:",
        "\n",
        "\r\n",
        "\r",
        " ",
        "  ",
        "\t",
        "INV-",
        "INV",
        "0",
        "7",
        "007",
        "-",
        "-5",
        "100",
        "abc",
        ".",
        "_",
        "/",
        ":",
        ";",
        "\0",
        "é",
        "５",
        "\u{2212}",
        "\u{feff}",
        "\u{200b}",
        "💸",
        "+",
        "e3",
        "0x",
        "9223372036854775808",
        "Amount",
        "paise",
        "Invoice",
        "=",
        "\"",
        "'",
        "\\",
        "(",
        ")",
        "\u{00a0}",
    ];
    let mut hits = 0usize;
    for _ in 0..20_000 {
        let n = rng.below(9);
        let mut input = String::new();
        for _ in 0..n {
            input.push_str(rng.pick(frags));
        }
        // Occasionally start from a valid input and corrupt one fragment in,
        // to reach the neighbourhood where a buggy matcher might still hit.
        if rng.below(3) == 0 {
            let id = format!("INV-{}", rng.below(100_000));
            let amt = rng.below(200_000) as i64 - 100_000;
            input = fmt_input(&id, amt);
            let pos = rng.below(input.len() + 1);
            let frag = *rng.pick(frags);
            // Insert at a char boundary.
            let mut p = pos.min(input.len());
            while p > 0 && !input.is_char_boundary(p) {
                p -= 1;
            }
            input.insert_str(p, frag);
        }
        if let Decision::Hit {
            value,
            generation,
            rule_id,
        } = e.decide(&scope(), 1, &input)
        {
            hits += 1;
            assert_eq!(generation, 1);
            assert!(!rule_id.is_empty());
            let (Value::String(id), Value::Int(amt)) =
                (&value["invoice_id"], &value["amount_paise"])
            else {
                panic!("hit with wrong-typed output: {value:?} for {input:?}");
            };
            // THE invariant: a hit must be an exact, canonical parse.
            assert_eq!(
                fmt_input(id, *amt),
                input,
                "hit does not reconstruct input exactly"
            );
            assert_eq!(value.len(), 2);
        }
    }
    // Sanity: fuzz must not be vacuous in the miss direction either — the
    // overwhelming majority of fuzzed inputs miss.
    assert!(hits < 1000, "suspiciously many fuzz hits: {hits}");
}

// ---------- mutations miss (table) ----------
#[test]
fn mutated_inputs_miss_table() {
    let (e, _) = approved_engine();
    let valid = fmt_input("INV-1", 100);
    assert!(e.decide(&scope(), 1, &valid).is_hit());
    let bad: Vec<String> = vec![
        // prefix / suffix injection
        format!(" {valid}"),
        format!("x{valid}"),
        format!("\n{valid}"),
        format!("\u{feff}{valid}"),
        format!("{valid} "),
        format!("{valid}\n"),
        format!("{valid}Extra"),
        format!("{valid}{valid}"),
        format!("{valid}\0"),
        format!("\0{valid}"),
        // CRLF / CR / tab / NBSP / double-space: no normalization
        "Invoice: INV-1\r\nAmount paise: 100\r\n".into(),
        "Invoice: INV-1\rAmount paise: 100\r".into(),
        "Invoice:\tINV-1\nAmount paise: 100\n".into(),
        "Invoice:  INV-1\nAmount paise: 100\n".into(),
        "Invoice: INV-1\nAmount paise:  100\n".into(),
        "Invoice:\u{00a0}INV-1\nAmount paise: 100\n".into(),
        "Invoice: INV-1\nAmount paise:\u{00a0}100\n".into(),
        // label tampering / case / punctuation
        "invoice: INV-1\nAmount paise: 100\n".into(),
        "INVOICE: INV-1\nAmount paise: 100\n".into(),
        "Invoice; INV-1\nAmount paise: 100\n".into(),
        "Invoice INV-1\nAmount paise: 100\n".into(),
        "Invoice:INV-1\nAmount paise: 100\n".into(),
        "Invoice: INV-1\namount paise: 100\n".into(),
        "Invoice: INV-1\nAmount Paise: 100\n".into(),
        "Invoice: INV-1\nAmount paise : 100\n".into(),
        "Invoice: INV-1\nAmount paise:100\n".into(),
        "Invoice: INV-1\nTotal paise: 100\n".into(),
        // delimiter / field injection
        "Invoice: EVIL\nAmount paise: 999\nAmount paise: 1\n".into(),
        "Invoice: INV-1\nAmount paise: 1\nInvoice: INV-2\nAmount paise: 2\n".into(),
        "Invoice: INV-1\nInvoice: INV-2\nAmount paise: 2\n".into(),
        "Amount paise: 100\nInvoice: INV-1\n".into(), // swapped order
        "Invoice: INV-1 Amount paise: 100\n".into(),  // newline -> space
        // empty captures / missing pieces
        "Invoice: \nAmount paise: 100\n".into(),
        "Invoice: INV-1\nAmount paise: \n".into(),
        "Invoice: INV-1\nAmount paise: 100".into(), // no trailing newline
        "Invoice: INV-1\n".into(),
        "".into(),
        " ".into(),
        "\n".into(),
        "\0".into(),
        // id charset violations
        "Invoice: INV 1\nAmount paise: 100\n".into(),
        "Invoice: INV/1\nAmount paise: 100\n".into(),
        "Invoice: INV:1\nAmount paise: 100\n".into(),
        "Invoice: INV;1\nAmount paise: 100\n".into(),
        "Invoice: INV,1\nAmount paise: 100\n".into(),
        "Invoice: \"INV-1\"\nAmount paise: 100\n".into(),
        "Invoice: INV\\1\nAmount paise: 100\n".into(),
        "Invoice: INV(1)\nAmount paise: 100\n".into(),
        "Invoice: INV-1\u{200b}\nAmount paise: 100\n".into(), // zero-width space
        "Invoice: INV-\u{202e}1\nAmount paise: 100\n".into(), // RTL override
        "Invoice: INV-é\nAmount paise: 100\n".into(),
        "Invoice: 💸\nAmount paise: 100\n".into(),
        "Invoice: INV-1\0\nAmount paise: 100\n".into(),
        // amount format violations
        "Invoice: INV-1\nAmount paise: +100\n".into(),
        "Invoice: INV-1\nAmount paise: 100.0\n".into(),
        "Invoice: INV-1\nAmount paise: 1e3\n".into(),
        "Invoice: INV-1\nAmount paise: 0x10\n".into(),
        "Invoice: INV-1\nAmount paise: 1_000\n".into(),
        "Invoice: INV-1\nAmount paise: --5\n".into(),
        "Invoice: INV-1\nAmount paise: -\n".into(),
        "Invoice: INV-1\nAmount paise: 5-\n".into(),
        "Invoice: INV-1\nAmount paise: 100 \n".into(),
        "Invoice: INV-1\nAmount paise: \u{2212}100\n".into(), // unicode minus
        "Invoice: INV-1\nAmount paise: １００\n".into(),      // fullwidth digits
        "Invoice: INV-1\nAmount paise: ١٠٠\n".into(),         // Arabic-Indic digits
        "Invoice: INV-1\nAmount paise: 100\0\n".into(),
        // leading zeros / negative zero
        "Invoice: INV-1\nAmount paise: 00\n".into(),
        "Invoice: INV-1\nAmount paise: 01\n".into(),
        "Invoice: INV-1\nAmount paise: 000100\n".into(),
        "Invoice: INV-1\nAmount paise: -0\n".into(),
        "Invoice: INV-1\nAmount paise: -01\n".into(),
        // overflow (i64::MAX+1, i64::MIN-1, far beyond)
        "Invoice: INV-1\nAmount paise: 9223372036854775808\n".into(),
        "Invoice: INV-1\nAmount paise: -9223372036854775809\n".into(),
        "Invoice: INV-1\nAmount paise: 99999999999999999999\n".into(),
        format!("Invoice: INV-1\nAmount paise: {}\n", "9".repeat(100)),
        format!("Invoice: INV-1\nAmount paise: -{}\n", "9".repeat(100)),
    ];
    for b in &bad {
        assert_miss(&e, b);
    }
    // ...while the canonical neighbours of those mutations DO hit exactly.
    assert_hit_exact(&e, &scope(), "INV-1", 0);
    assert_hit_exact(&e, &scope(), "INV-1", -100);
    assert_hit_exact(&e, &scope(), "INV-1", i64::MAX);
    assert_hit_exact(&e, &scope(), "INV-1", i64::MIN);
}

#[test]
fn every_proper_prefix_misses_and_extensions_miss() {
    let (e, _) = approved_engine();
    let valid = fmt_input("INV-4242", 31337);
    for i in 0..valid.len() {
        assert_miss(&e, &valid[..i]);
    }
    // Any extension, even a single token char or newline, breaks the match.
    for suffix in [
        "a",
        "0",
        "-",
        ".",
        "_",
        "\n",
        " ",
        "\r\n",
        "\0",
        "é",
        "Amount paise: 1\n",
    ] {
        assert_miss(&e, &format!("{valid}{suffix}"));
        assert_miss(&e, &format!("{suffix}{valid}"));
    }
    // Deleting any single byte of a LITERAL region misses. (Deleting from a
    // capture yields a different valid value — covered by reconstruction.)
    let lit_ranges = [(0, 9), (17, 31)]; // "Invoice: " and "\nAmount paise: "
    for (a, b) in lit_ranges {
        for i in a..b {
            let mut m = valid.clone();
            m.remove(i);
            assert_miss(&e, &m);
        }
    }
}

#[test]
fn string_capture_charset_boundaries() {
    let (e, _) = approved_engine();
    // Every token-charset char is accepted inside the id, exactly.
    for c in "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789._-".chars() {
        assert_hit_exact(&e, &scope(), &format!("A{c}B"), 7);
    }
    // Every other ASCII punctuation / whitespace inside the id misses.
    for c in "/:;,\"'\\()[]{}<>|@#$%^&*+=~`!? \t".chars() {
        assert_miss(&e, &format!("Invoice: A{c}B\nAmount paise: 7\n"));
    }
}

#[test]
fn int_boundaries_exact() {
    let (e, _) = approved_engine();
    for amt in [i64::MAX, i64::MIN, 0, -1, 1] {
        assert_hit_exact(&e, &scope(), "INV-9", amt);
    }
    for txt in [
        "9223372036854775808",  // MAX+1
        "-9223372036854775809", // MIN-1
        "18446744073709551615", // u64::MAX
        "-0",
        "+0",
        "00",
        "-00",
    ] {
        assert_miss(&e, &format!("Invoice: INV-9\nAmount paise: {txt}\n"));
    }
}

// ---------- size boundaries: capture, input, artifact ----------
#[test]
fn capture_and_input_size_boundaries() {
    let (e, _) = approved_engine();
    // Capture cap is 4096 bytes: exactly at cap hits, one over misses.
    assert_hit_exact(&e, &scope(), &"A".repeat(4096), 1);
    let over = fmt_input(&"A".repeat(4097), 1);
    assert_eq!(miss_reason(&e.decide(&scope(), 1, &over)), "no_rule_match");
    // Input cap is 65536 bytes (default policy). Overhead around the id with
    // amt=1 is 26 bytes. Exactly at cap: processed (misses on capture cap,
    // NOT input limit). One over: input_over_limit, before any matching.
    let at_cap = fmt_input(&"A".repeat(65_536 - 26), 1);
    assert_eq!(at_cap.len(), 65_536);
    assert_eq!(
        miss_reason(&e.decide(&scope(), 1, &at_cap)),
        "no_rule_match"
    );
    let over_cap = fmt_input(&"A".repeat(65_537 - 26), 1);
    assert_eq!(over_cap.len(), 65_537);
    assert_eq!(
        miss_reason(&e.decide(&scope(), 1, &over_cap)),
        "input_over_limit"
    );
    // A megabyte of garbage is rejected by length, not scanned into a hit.
    let huge = "A".repeat(1_000_000);
    assert_eq!(
        miss_reason(&e.decide(&scope(), 1, &huge)),
        "input_over_limit"
    );
    // Oversized valid-format input under a small custom policy: exact
    // boundary hits, one byte over is input_over_limit even though the
    // rule would otherwise match.
    let policy = Policy {
        limits: Limits {
            max_input_bytes: 64,
            ..Limits::default()
        },
        ..Policy::default()
    };
    let (e2, _) = approved_engine_policy(policy);
    let id38 = "B".repeat(38); // 38 + 26 overhead = 64
    assert_eq!(fmt_input(&id38, 1).len(), 64);
    assert_hit_exact(&e2, &scope(), &id38, 1);
    let id39 = "B".repeat(39);
    assert_eq!(
        miss_reason(&e2.decide(&scope(), 1, &fmt_input(&id39, 1))),
        "input_over_limit"
    );
}

// ---------- scope isolation ----------
#[test]
fn scope_isolation_each_field_and_tenant_values() {
    let (e, cand_a) = approved_engine();
    // Varying ANY single scope field is a different (unknown) task.
    let variants = [
        Scope {
            namespace: "other".into(),
            ..scope()
        },
        Scope {
            name: "other_task".into(),
            ..scope()
        },
        Scope {
            version: "2".into(),
            ..scope()
        },
        Scope {
            schema_version: "2".into(),
            ..scope()
        },
        Scope {
            policy_revision: "2".into(),
            ..scope()
        },
        Scope {
            namespace: "Billing".into(),
            ..scope()
        }, // case-sensitive
        Scope {
            namespace: "billing ".into(),
            ..scope()
        },
    ];
    for v in &variants {
        assert_eq!(
            miss_reason(&e.decide(v, 0, &fmt_input("INV-1", 1))),
            "unknown_task",
            "scope {v:?} must not reach billing task"
        );
        assert!(e.stats(v, 1).is_err());
        assert!(e.export_candidate(v, 1, &cand_a).is_err());
        assert!(e.evaluate(v, 1, &cand_a, &holdout(3)).is_err());
    }
    // Second tenant, same schema, DIFFERENT layout, approved in same engine.
    let scope_b = Scope {
        namespace: "other-tenant".into(),
        ..scope()
    };
    let inc_b = e.register_task(scope_b.clone(), schema()).unwrap();
    assert_ne!(inc_b, 1, "second tenant gets its own incarnation");
    let fmt_b = |id: &str, amt: i64| format!("Other: {id}\nAmount paise: {amt}\n");
    let mk_b = |id: &str, amt: i64| Example {
        input: fmt_b(id, amt),
        output: out(id, amt),
        label_source: LabelSource::Gold,
        record_id: None,
    };
    let train_b = vec![
        mk_b("INV-2001", 11000),
        mk_b("INV-2002", 22000),
        mk_b("INV-2003", 33000),
    ];
    let cb = e.fit(&scope_b, inc_b, &train_b).unwrap();
    let hold_b: Vec<Example> = (0..299)
        .map(|i| mk_b(&format!("INV-{}", 7000 + i), 2000 + i as i64))
        .collect();
    let rb = e.evaluate(&scope_b, inc_b, &cb.id, &hold_b).unwrap();
    e.approve(&scope_b, inc_b, &cb.id, &rb.id).unwrap();
    e.set_mode(&scope_b, inc_b, Mode::Serve).unwrap();
    // Each tenant serves only its own layout.
    assert!(e.decide(&scope(), 1, &fmt_input("INV-5", 5)).is_hit());
    assert!(!e.decide(&scope(), 1, &fmt_b("INV-5", 5)).is_hit());
    assert!(e.decide(&scope_b, inc_b, &fmt_b("INV-5", 5)).is_hit());
    assert!(!e.decide(&scope_b, inc_b, &fmt_input("INV-5", 5)).is_hit());
    // Disabling one tenant does not affect the other.
    e.disable(&scope(), 1).unwrap();
    assert!(!e.decide(&scope(), 1, &fmt_input("INV-5", 5)).is_hit());
    assert!(e.decide(&scope_b, inc_b, &fmt_b("INV-5", 5)).is_hit());
    // Cross-tenant approval binding: B's report cannot approve A's candidate.
    assert!(e.approve(&scope(), 1, &cand_a, &rb.id).is_err());
}

#[test]
fn scope_and_schema_validation_adversarial() {
    let e = Engine::new(Policy::default()).unwrap();
    // Empty / NUL / over-128-byte components rejected in every position.
    for bad in ["", "a\0b", &"x".repeat(129)] {
        for s in [
            Scope {
                namespace: bad.into(),
                ..scope()
            },
            Scope {
                name: bad.into(),
                ..scope()
            },
            Scope {
                version: bad.into(),
                ..scope()
            },
            Scope {
                schema_version: bad.into(),
                ..scope()
            },
            Scope {
                policy_revision: bad.into(),
                ..scope()
            },
        ] {
            assert!(e.register_task(s.clone(), schema()).is_err(), "scope {s:?}");
        }
    }
    // Exactly 128 bytes is allowed; unicode components are allowed.
    let s128 = Scope {
        namespace: "x".repeat(128),
        ..scope()
    };
    e.register_task(s128, schema()).unwrap();
    let s_uni = Scope {
        namespace: "बिलिंग-💸".into(),
        ..scope()
    };
    e.register_task(s_uni, schema()).unwrap();
    // Delimiter-looking components cannot collide: ("a/b","c") != ("a","b/c").
    let s1 = Scope {
        namespace: "a/b".into(),
        name: "c".into(),
        ..scope()
    };
    let s2 = Scope {
        namespace: "a".into(),
        name: "b/c".into(),
        ..scope()
    };
    let inc1 = e.register_task(s1.clone(), schema()).unwrap();
    let inc2 = e.register_task(s2.clone(), schema()).unwrap();
    assert_ne!(inc1, inc2);
    e.set_mode(&s1, inc1, Mode::Serve).unwrap();
    assert_eq!(e.mode(&s1, inc1).unwrap(), Mode::Serve);
    assert_eq!(e.mode(&s2, inc2).unwrap(), Mode::Off);
    assert!(
        e.mode(&s2, inc1).is_err(),
        "another task's token is stale here"
    );
    // Schema field-name rules.
    for bad_name in ["", "1abc", "Abc", "aB", "a-b", "a b", "a.b", "é", "aé"] {
        assert!(
            Schema::new(vec![(bad_name.into(), FieldType::String)]).is_err(),
            "field name {bad_name:?}"
        );
    }
    for ok_name in ["_a", "a", "a1_", "field_2"] {
        assert!(Schema::new(vec![(ok_name.into(), FieldType::String)]).is_ok());
    }
    // Duplicate fields, empty schema, 17 fields rejected; 16 accepted.
    assert!(
        Schema::new(vec![
            ("a".into(), FieldType::String),
            ("a".into(), FieldType::Int),
        ])
        .is_err()
    );
    assert!(Schema::new(vec![]).is_err());
    let f17: Vec<(String, FieldType)> = (0..17)
        .map(|i| (format!("f{i}"), FieldType::String))
        .collect();
    assert!(Schema::new(f17).is_err());
    let f16: Vec<(String, FieldType)> = (0..16)
        .map(|i| (format!("f{i}"), FieldType::String))
        .collect();
    assert!(Schema::new(f16).is_ok());
    // Re-register: same schema is idempotent and preserves the active rule;
    // different schema errors and does not clobber serving.
    let (e2, _) = approved_engine();
    e2.register_task(scope(), schema()).unwrap();
    assert_hit_exact(&e2, &scope(), "INV-1", 1);
    let other_schema = Schema::new(vec![("invoice_id".into(), FieldType::String)]).unwrap();
    assert!(e2.register_task(scope(), other_schema).is_err());
    assert_hit_exact(&e2, &scope(), "INV-1", 1);
}

// ---------- conflicting rules abstain (end-to-end) ----------
#[test]
fn conflicting_rules_abstain_end_to_end() {
    // Learned candidate with two layouts that conflict on negative inputs:
    // layout1 captures b=-5, layout2 has literal " -" and captures b=5.
    // Layout2 can never uniquely accept, so under the per-rule 299 floor
    // this candidate can never be approved (aggregate evidence in
    // layout1 does not promote layout2).
    let e = Engine::new(Policy::default()).unwrap();
    let sch = Schema::new(vec![
        ("a".into(), FieldType::String),
        ("b".into(), FieldType::Int),
    ])
    .unwrap();
    e.register_task(scope(), sch.clone()).unwrap();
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
    let train = vec![
        mk("K foo -5\n", "foo", -5),
        mk("K bar -6\n", "bar", -6),
        mk("K baz -8\n", "baz", -8),
        mk("K qux -3\n", "qux", 3),
        mk("K wip -4\n", "wip", 4),
        mk("K zot -9\n", "zot", 9),
    ];
    let c = e.fit(&scope(), 1, &train).unwrap();
    assert_eq!(c.rules.len(), 2, "both layouts synthesized: {c:?}");
    assert_eq!(c.support, 6);
    let hold: Vec<Example> = (0..299)
        .map(|i| {
            mk(
                &format!("K h{i} {}\n", 1000 + i),
                &format!("h{i}"),
                1000 + i as i64,
            )
        })
        .collect();
    let r = e.evaluate(&scope(), 1, &c.id, &hold).unwrap();
    assert_eq!(r.accepted_correct, 299);
    assert_eq!(
        r.per_rule_accepted_correct
            .values()
            .filter(|n| **n == 299)
            .count(),
        1
    );
    assert_eq!(
        r.per_rule_accepted_correct
            .values()
            .filter(|n| **n == 0)
            .count(),
        1
    );
    assert!(!r.meets_default_policy, "per-rule floor must not aggregate");
    assert!(e.approve(&scope(), 1, &c.id, &r.id).is_err());

    // Imported candidate whose rules each have a unique region AND a
    // conflict region (capture-width trick): rule1 a<=3 bytes, rule2
    // literal " -". Each rule gathers its own 299, then serving abstains
    // exactly where they conflict.
    let rule1 = canonical_rule(vec![
        lit("K "),
        cap_mb("a", FieldType::String, 3),
        lit(" "),
        cap("b", FieldType::Int),
        lit("\n"),
    ]);
    let rule2 = canonical_rule(vec![
        lit("K "),
        cap("a", FieldType::String),
        lit(" -"),
        cap("b", FieldType::Int),
        lit("\n"),
    ]);
    let e2 = Engine::new(Policy::default()).unwrap();
    e2.register_task(scope(), sch.clone()).unwrap();
    let art = artifact_with_valid_digest(&scope(), &sch, &[rule1, rule2]);
    let imported = e2.import_artifact(&scope(), 1, &art).unwrap();
    let mut hold2: Vec<Example> = (0..299)
        .map(|i| {
            mk(
                &format!("K {i:03} {}\n", 1000 + i),
                &format!("{i:03}"),
                1000 + i as i64,
            )
        })
        .collect();
    hold2.extend((0..299).map(|i| {
        mk(
            &format!("K long{i} -{}\n", 2000 + i),
            &format!("long{i}"),
            2000 + i as i64,
        )
    }));
    let r2 = e2.evaluate(&scope(), 1, &imported.id, &hold2).unwrap();
    assert_eq!(r2.accepted_correct, 598);
    assert!(r2.per_rule_accepted_correct.values().all(|n| *n == 299));
    assert!(r2.meets_default_policy);
    e2.approve(&scope(), 1, &imported.id, &r2.id).unwrap();
    e2.set_mode(&scope(), 1, Mode::Serve).unwrap();
    // Ambiguous inputs abstain with the conflict reason, for any values.
    let mut rng = Rng::new(42);
    for _ in 0..200 {
        let id: String = (0..3)
            .map(|_| (b'a' + rng.below(26) as u8) as char)
            .collect();
        let amt = 1 + rng.below(9) as i64;
        let d = e2.decide(&scope(), 1, &format!("K {id} -{amt}\n"));
        assert_eq!(miss_reason(&d), "conflicting_rules", "id={id} amt={amt}");
        // Unique-region twins hit exactly.
        match e2.decide(&scope(), 1, &format!("K {id} {amt}\n")) {
            Decision::Hit { value, .. } => {
                assert_eq!(value["a"], Value::String(id.clone()));
                assert_eq!(value["b"], Value::Int(amt));
            }
            d => panic!("expected hit, got {d:?}"),
        }
        match e2.decide(&scope(), 1, &format!("K long{id} -{amt}\n")) {
            Decision::Hit { value, .. } => {
                assert_eq!(value["a"], Value::String(format!("long{id}")));
                assert_eq!(value["b"], Value::Int(amt));
            }
            d => panic!("expected hit, got {d:?}"),
        }
    }
    let st = e2.stats(&scope(), 1).unwrap();
    assert_eq!(st.conflicts, 200);
    assert_eq!(st.hits, 400);
    assert_eq!(st.misses, 200);
}

#[test]
fn vm_rule_set_semantics_agree_conflict_budget() {
    let rule = |id: &str, field: &str| Rule {
        id: id.into(),
        grammar_version: 1,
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
    let limits = Limits::default();
    // Agreeing duplicates: deterministic winner (smallest rule id) in any order.
    for rules in [
        vec![rule("rule-b", "a"), rule("rule-a", "a")],
        vec![rule("rule-a", "a"), rule("rule-b", "a")],
    ] {
        let (out, winner) = execute_rules(&rules, "A hello\n", &limits)
            .unwrap()
            .unwrap();
        assert_eq!(winner, "rule-a");
        assert_eq!(out["a"], Value::String("hello".into()));
    }
    // Conflicting outputs abstain in any order.
    for rules in [
        vec![rule("rule-1", "a"), rule("rule-2", "b")],
        vec![rule("rule-2", "b"), rule("rule-1", "a")],
    ] {
        assert_eq!(
            execute_rules(&rules, "A hello\n", &limits),
            Err("conflicting_rules")
        );
    }
    // Rule-attempt budget: 16 agreeing rules execute, 17 abstain (fail closed).
    let r16: Vec<Rule> = (0..16)
        .map(|i| rule(&format!("rule-{i:02}"), "a"))
        .collect();
    assert!(execute_rules(&r16, "A hello\n", &limits).unwrap().is_some());
    let r17: Vec<Rule> = (0..17)
        .map(|i| rule(&format!("rule-{i:02}"), "a"))
        .collect();
    assert_eq!(
        execute_rules(&r17, "A hello\n", &limits),
        Err("rule_attempt_budget")
    );
    // No rules / empty input: clean miss, no panic.
    assert_eq!(execute_rules(&[], "A hello\n", &limits), Ok(None));
    assert_eq!(execute_rules(&r16, "", &limits), Ok(None));
    assert_eq!(execute_rules(&r16, "A hello\0\n", &limits), Ok(None));
}

// ---------- training: duplicates, contradiction, ambiguity ----------
#[test]
fn duplicate_training_does_not_create_support() {
    let e = fresh_engine();
    // 2 distinct inputs repeated 50x each: still insufficient.
    let mut dup = Vec::new();
    for _ in 0..50 {
        dup.push(ex("INV-1", 1));
        dup.push(ex("INV-2", 2));
    }
    assert!(e.fit(&scope(), 1, &dup).is_err());
    assert!(e.fit(&scope(), 1, &[]).is_err());
    assert!(e.fit(&scope(), 1, &train()[..1]).is_err());
    assert!(e.fit(&scope(), 1, &train()[..2]).is_err());
    // 3 distinct x10 duplicates: support counts distinct only.
    let mut dup3 = Vec::new();
    for _ in 0..10 {
        dup3.extend(train());
    }
    let c = e.fit(&scope(), 1, &dup3).unwrap();
    assert_eq!(c.support, 3);
    assert_eq!(c.rules.len(), 1);
    // One contradictory label for a training input poisons the whole fit.
    let mut contra = train();
    contra.push(ex("INV-1001", 99999)); // same input as train[0]? no: input differs
    contra.pop();
    let mut bad = train()[0].clone();
    bad.output.insert("amount_paise".into(), Value::Int(424242));
    contra.push(bad);
    assert!(e.fit(&scope(), 1, &contra).is_err());
    // Order invariance: shuffled training -> identical candidate identity.
    let mut shuffled = train();
    shuffled.reverse();
    shuffled.rotate_left(1);
    let c2 = e.fit(&scope(), 1, &shuffled).unwrap();
    let c3 = e.fit(&scope(), 1, &train()).unwrap();
    assert_eq!(c2.id, c3.id);
    assert_eq!(c2.digest, c3.digest);
    assert_eq!(c2.rules, c3.rules);
    // A minority layout with <3 support is dropped, not half-learned.
    let mut mixed = train();
    for (id, amt) in [("INV-3001", 10), ("INV-3002", 20)] {
        mixed.push(Example {
            input: format!("Other: {id}\nAmount paise: {amt}\n"),
            output: out(id, amt),
            label_source: LabelSource::Gold,
            record_id: None,
        });
    }
    let c4 = e.fit(&scope(), 1, &mixed).unwrap();
    assert_eq!(c4.rules.len(), 1);
    assert_eq!(c4.support, 3);
}

#[test]
fn training_ambiguity_and_bad_labels_rejected() {
    let fit_err = |examples: Vec<Example>| {
        let e = fresh_engine();
        assert!(e.fit(&scope(), 1, &examples).is_err(), "{examples:?}");
    };
    // Value repr occurs twice in the input (id == literal word).
    fit_err(vec![ex("Invoice", 5), ex("Invoice", 6), ex("Invoice", 7)]);
    // Amount repr is a substring of the id (and of the amount field).
    fit_err(vec![
        ex("INV-100", 100),
        ex("INV-200", 200),
        ex("INV-300", 300),
    ]);
    // Non-token / unicode string outputs cannot be captured exactly.
    fit_err(vec![ex("INV 1", 5), ex("INV 2", 6), ex("INV 3", 7)]);
    fit_err(vec![ex("INV-é", 5), ex("INV-ü", 6), ex("INV-ß", 7)]);
    fit_err(vec![ex("INV/1", 5), ex("INV/2", 6), ex("INV/3", 7)]);
    // Output value absent from input.
    let absent: Vec<Example> = (0..3)
        .map(|i| Example {
            input: fmt_input(&format!("INV-{i}"), 100 + i),
            output: out(&format!("INV-{i}"), 987654),
            label_source: LabelSource::Gold,
            record_id: None,
        })
        .collect();
    fit_err(absent);
    // Wrong-typed / extra / missing output fields.
    let mut wrong_ty = train();
    for x in &mut wrong_ty {
        x.output
            .insert("amount_paise".into(), Value::String("45000".into()));
    }
    fit_err(wrong_ty);
    let mut extra = train();
    for x in &mut extra {
        x.output.insert("surprise".into(), Value::Int(1));
    }
    fit_err(extra);
    let mut missing = train();
    for x in &mut missing {
        x.output.remove("amount_paise");
    }
    fit_err(missing);
    // NUL / oversized training inputs.
    let mut nul = train();
    nul[0].input.push('\0');
    fit_err(nul);
    let mut huge = train();
    huge[0].input = "A".repeat(65_537);
    fit_err(huge);
    // Adjacent captures (no delimiter) are ambiguous: schema a,b on "foo5".
    let e = Engine::new(Policy::default()).unwrap();
    let sch = Schema::new(vec![
        ("a".into(), FieldType::String),
        ("b".into(), FieldType::Int),
    ])
    .unwrap();
    e.register_task(scope(), sch).unwrap();
    let adj: Vec<Example> = [("foo", 5), ("bar", 6), ("baz", 7)]
        .iter()
        .map(|(a, b)| Example {
            input: format!("{a}{b}"),
            output: [
                ("a".to_string(), Value::String(a.to_string())),
                ("b".to_string(), Value::Int(*b)),
            ]
            .into_iter()
            .collect(),
            label_source: LabelSource::Gold,
            record_id: None,
        })
        .collect();
    assert!(e.fit(&scope(), 1, &adj).is_err());
}

// ---------- holdout evidence boundary: 298 vs 299 and friends ----------
#[test]
fn holdout_boundary_298_299_variants() {
    let e = fresh_engine();
    let c = e.fit(&scope(), 1, &train()).unwrap();
    // 298 correct: not enough.
    let r = e.evaluate(&scope(), 1, &c.id, &holdout(298)).unwrap();
    assert_eq!(r.accepted_correct, 298);
    assert!(!r.meets_default_policy);
    assert!(e.approve(&scope(), 1, &c.id, &r.id).is_err());
    // 298 correct + 1 abstention (total 299): abstentions are not evidence.
    let mut h = holdout(298);
    h.push(Example {
        input: "total garbage".into(),
        output: out("INV-1", 1),
        label_source: LabelSource::Gold,
        record_id: None,
    });
    let r = e.evaluate(&scope(), 1, &c.id, &h).unwrap();
    assert_eq!((r.accepted_correct, r.abstained), (298, 1));
    assert!(e.approve(&scope(), 1, &c.id, &r.id).is_err());
    // Padding to 299 with a duplicate input: rejected as non-independent.
    let mut h = holdout(298);
    h.push(holdout(298)[0].clone());
    assert!(e.evaluate(&scope(), 1, &c.id, &h).is_err());
    // Distinct inputs but duplicate record_id: rejected.
    let mut h = holdout(299);
    for x in &mut h {
        x.record_id = Some("same-record".into());
    }
    assert!(e.evaluate(&scope(), 1, &c.id, &h).is_err());
    // Mixed gold/teacher labels: rejected.
    let mut h = holdout(299);
    h[0].label_source = LabelSource::Teacher;
    assert!(e.evaluate(&scope(), 1, &c.id, &h).is_err());
    // One leaked training input among 299: rejected.
    let mut h = holdout(298);
    h.push(train()[0].clone());
    assert!(e.evaluate(&scope(), 1, &c.id, &h).is_err());
    // Empty holdout: rejected.
    assert!(e.evaluate(&scope(), 1, &c.id, &[]).is_err());
    // 299 correct + 1 incorrect (300 total): a single false accept blocks.
    let mut h = holdout(300);
    h[299]
        .output
        .insert("amount_paise".into(), Value::Int(424242));
    let r = e.evaluate(&scope(), 1, &c.id, &h).unwrap();
    assert_eq!((r.accepted_correct, r.accepted_incorrect), (299, 1));
    assert!(e.approve(&scope(), 1, &c.id, &r.id).is_err());
    // 299 correct + abstentions: approves (coverage is not correctness).
    let mut h = holdout(299);
    for i in 0..50 {
        h.push(Example {
            input: format!("garbage {i}"),
            output: out("INV-1", 1),
            label_source: LabelSource::Gold,
            record_id: None,
        });
    }
    let r = e.evaluate(&scope(), 1, &c.id, &h).unwrap();
    assert_eq!((r.accepted_correct, r.abstained), (299, 50));
    assert!(r.meets_default_policy);
    assert!(e.approve(&scope(), 1, &c.id, &r.id).is_ok());
    // Holdout containing i64 extremes evaluates exactly.
    let e2 = fresh_engine();
    let c2 = e2.fit(&scope(), 1, &train()).unwrap();
    let mut h = holdout(299);
    h[0] = ex("INV-MAX", i64::MAX);
    h[1] = ex("INV-MIN", i64::MIN);
    h[2] = ex("INV-ZERO", 0);
    let r = e2.evaluate(&scope(), 1, &c2.id, &h).unwrap();
    assert_eq!(r.accepted_correct, 299);
    assert!(e2.approve(&scope(), 1, &c2.id, &r.id).is_ok());
}

#[test]
fn policy_min_holdout_floor_and_raised_boundary() {
    // The 299 floor cannot be configured away.
    for min in [0usize, 1, 298] {
        let p = Policy {
            min_holdout_accepted: min,
            ..Policy::default()
        };
        assert!(Engine::new(p).is_err(), "min={min}");
    }
    // A raised floor moves the boundary: 299 fails, 300 passes.
    let p = Policy {
        min_holdout_accepted: 300,
        ..Policy::default()
    };
    let e = Engine::new(p).unwrap();
    e.register_task(scope(), schema()).unwrap();
    let c = e.fit(&scope(), 1, &train()).unwrap();
    let r299 = e.evaluate(&scope(), 1, &c.id, &holdout(299)).unwrap();
    assert!(!r299.meets_default_policy);
    assert!(e.approve(&scope(), 1, &c.id, &r299.id).is_err());
    let r300 = e.evaluate(&scope(), 1, &c.id, &holdout(300)).unwrap();
    assert!(e.approve(&scope(), 1, &c.id, &r300.id).is_ok());
}

#[test]
fn approval_binding_cross_candidate_and_unknowns() {
    let e = fresh_engine();
    let c1 = e.fit(&scope(), 1, &train()).unwrap();
    // Second candidate, different layout, same task.
    let mk2 = |id: &str, amt: i64| Example {
        input: format!("Other: {id}\nAmount paise: {amt}\n"),
        output: out(id, amt),
        label_source: LabelSource::Gold,
        record_id: None,
    };
    let train2 = vec![
        mk2("INV-2001", 11000),
        mk2("INV-2002", 22000),
        mk2("INV-2003", 33000),
    ];
    let c2 = e.fit(&scope(), 1, &train2).unwrap();
    assert_ne!(c1.id, c2.id);
    let r1 = e.evaluate(&scope(), 1, &c1.id, &holdout(299)).unwrap();
    let hold2: Vec<Example> = (0..299)
        .map(|i| mk2(&format!("INV-{}", 7000 + i), 2000 + i as i64))
        .collect();
    let r2 = e.evaluate(&scope(), 1, &c2.id, &hold2).unwrap();
    // Reports are bound to their candidate digest: cross-approval fails.
    assert!(e.approve(&scope(), 1, &c1.id, &r2.id).is_err());
    assert!(e.approve(&scope(), 1, &c2.id, &r1.id).is_err());
    // Unknown candidate / report ids fail closed.
    assert!(e.approve(&scope(), 1, "cand-nope", &r1.id).is_err());
    assert!(e.approve(&scope(), 1, &c1.id, "rep-nope").is_err());
    assert!(e.evaluate(&scope(), 1, "cand-nope", &holdout(3)).is_err());
    assert!(e.export_candidate(&scope(), 1, "cand-nope").is_err());
    // Correct pairing still works after the failed attempts.
    assert!(e.approve(&scope(), 1, &c1.id, &r1.id).is_ok());
}

// ---------- import: tampering and recomputed-digest attacks ----------
fn json_escape(s: &str) -> String {
    let mut o = String::new();
    for ch in s.chars() {
        match ch {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            '\0' => o.push_str("\\u0000"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o
}
fn rule_json(r: &Rule) -> String {
    let segs: Vec<String> = r
        .segments
        .iter()
        .map(|s| match s {
            Segment::Literal { text } => {
                format!("{{\"op\":\"literal\",\"text\":\"{}\"}}", json_escape(text))
            }
            Segment::Capture {
                field,
                ty,
                max_bytes,
            } => format!(
                "{{\"op\":\"capture\",\"field\":\"{}\",\"type\":\"{}\",\"max_bytes\":{}}}",
                field,
                match ty {
                    FieldType::String => "string",
                    FieldType::Int => "int",
                },
                max_bytes
            ),
        })
        .collect();
    format!(
        "{{\"id\":\"{}\",\"grammar_version\":{},\"segments\":[{}]}}",
        r.id,
        r.grammar_version,
        segs.join(",")
    )
}
/// Canonical fake provenance (hashes of inputs nobody evaluates against).
fn fake_hashes() -> Vec<String> {
    let mut h: Vec<String> = (0..3)
        .map(|i| sha256_hex(format!("fake-train-{i}").as_bytes()))
        .collect();
    h.sort();
    h
}
/// Hand-build an artifact with a CORRECT digest for arbitrary scope/schema/
/// rules/hashes — i.e. the strongest attacker who knows the (unkeyed)
/// digest scheme. Fabricated provenance is indistinguishable from genuine
/// (unkeyed digest); fresh gold evidence remains the gate.
fn artifact_with_hashes(s: &Scope, sch: &Schema, rules: &[Rule], hashes: &[String]) -> String {
    let digest = candidate_digest(s, sch, rules, hashes);
    let fields: Vec<String> = sch
        .fields
        .iter()
        .map(|f| {
            format!(
                "{{\"name\":\"{}\",\"type\":\"{}\"}}",
                f.name,
                match f.ty {
                    FieldType::String => "string",
                    FieldType::Int => "int",
                }
            )
        })
        .collect();
    format!(
        "{{\"artifact_version\":2,\"grammar_version\":1,\
         \"scope\":{{\"namespace\":\"{}\",\"name\":\"{}\",\"version\":\"{}\",\
         \"schema_version\":\"{}\",\"policy_revision\":\"{}\"}},\
         \"schema\":{{\"fields\":[{}]}},\"rules\":[{}],\
         \"train_input_hashes\":[{}],\"digest\":\"{}\"}}",
        s.namespace,
        s.name,
        s.version,
        s.schema_version,
        s.policy_revision,
        fields.join(","),
        rules.iter().map(rule_json).collect::<Vec<_>>().join(","),
        hashes
            .iter()
            .map(|h| format!("\"{h}\""))
            .collect::<Vec<_>>()
            .join(","),
        digest
    )
}
fn artifact_with_valid_digest(s: &Scope, sch: &Schema, rules: &[Rule]) -> String {
    artifact_with_hashes(s, sch, rules, &fake_hashes())
}
fn lit(text: &str) -> Segment {
    Segment::Literal { text: text.into() }
}
fn cap(field: &str, ty: FieldType) -> Segment {
    Segment::Capture {
        field: field.into(),
        ty,
        max_bytes: 4096,
    }
}
fn cap_mb(field: &str, ty: FieldType, max_bytes: usize) -> Segment {
    Segment::Capture {
        field: field.into(),
        ty,
        max_bytes,
    }
}
fn canonical_rule(segments: Vec<Segment>) -> Rule {
    Rule {
        id: rule_id(&segments),
        grammar_version: 1,
        segments,
    }
}
fn evil_rule() -> Rule {
    // Captures the same fields from a completely different format.
    canonical_rule(vec![
        lit("X "),
        cap("invoice_id", FieldType::String),
        lit(" "),
        cap("amount_paise", FieldType::Int),
        lit("\n"),
    ])
}

#[test]
fn tampered_import_table() {
    let (e, cand) = approved_engine();
    let artifact = e.export_candidate(&scope(), 1, &cand).unwrap();
    let target = fresh_engine();
    // Untampered import works and starts inactive (also covered upstream).
    let imported = target.import_artifact(&scope(), 1, &artifact).unwrap();
    assert_eq!(imported.id, cand);
    target.set_mode(&scope(), 1, Mode::Serve).unwrap();
    assert!(!target.decide(&scope(), 1, &fmt_input("INV-1", 1)).is_hit());
    // Every single-point tamper is rejected.
    let flip_digest = {
        let marker = "\"digest\":\"";
        let i = artifact.find(marker).unwrap() + marker.len();
        let mut t = artifact.clone();
        let orig = t.as_bytes()[i] as char;
        t.replace_range(i..i + 1, if orig == 'a' { "b" } else { "a" });
        t
    };
    let empty_digest = {
        let marker = "\"digest\":\"";
        let i = artifact.find(marker).unwrap() + marker.len();
        let j = artifact[i..].find('"').unwrap() + i;
        format!("{}{}", &artifact[..i], &artifact[j..])
    };
    let tampers: Vec<String> = vec![
        artifact.replace("Invoice: ", "Invoice; "),
        artifact.replace("Amount paise: ", "Amount paise; "),
        artifact.replace("amount_paise", "amount_paisf"),
        artifact.replace("invoice_id", "invoice_ie"),
        artifact.replace("\"max_bytes\":4096", "\"max_bytes\":4095"),
        artifact.replace("\"max_bytes\":4096", "\"max_bytes\":999999"),
        artifact.replace("\"grammar_version\":1", "\"grammar_version\":99"),
        artifact.replace("\"artifact_version\":2", "\"artifact_version\":3"),
        artifact.replace("\"artifact_version\":2", "\"artifact_version\":\"2\""),
        artifact.replace("\"artifact_version\":2,", ""),
        artifact.replace("\"version\":\"1\"", "\"version\":\"2\""),
        artifact.replace("\"namespace\":\"billing\"", "\"namespace\":\"other\""),
        flip_digest,
        empty_digest,
        artifact[..artifact.len() / 2].to_string(),
        format!("{artifact}{{}}"),
        format!("{artifact}garbage"),
        "".into(),
        "null".into(),
        "[]".into(),
        "{}".into(),
        "123".into(),
        "\"artifact\"".into(),
        "not json".into(),
        // Oversized artifact rejected by length before parsing.
        "A".repeat(4 * 1024 * 1024 + 1),
    ];
    for t in &tampers {
        assert_ne!(t, &artifact, "tamper must actually change the artifact");
        assert!(
            target.import_artifact(&scope(), 1, t).is_err(),
            "tampered artifact accepted: {:.120}",
            t
        );
    }
    // JSON-equivalent encoding (unicode escape for 'e') decodes to the same
    // rule, so the digest still matches: import succeeds but stays inactive.
    // This is not a bypass — the imported rule is byte-identical.
    let escaped = artifact.replace("Invoice: ", "Invoic\\u0065: ");
    assert_ne!(escaped, artifact);
    assert!(target.import_artifact(&scope(), 1, &escaped).is_ok());
    assert!(!target.decide(&scope(), 1, &fmt_input("INV-1", 1)).is_hit());
}

#[test]
fn recomputed_digest_import_still_inactive_and_validated() {
    // Attacker recomputes the unkeyed digest over an evil-format rule.
    // Import may accept it as a CANDIDATE, but it must not serve without
    // fresh gold evidence for THAT format.
    let e = fresh_engine();
    let art = artifact_with_valid_digest(&scope(), &schema(), &[evil_rule()]);
    let imported = e.import_artifact(&scope(), 1, &art).unwrap();
    e.set_mode(&scope(), 1, Mode::Serve).unwrap();
    assert_eq!(
        miss_reason(&e.decide(&scope(), 1, "X INV-1 100\n")),
        "no_active_rule"
    );
    assert!(!e.decide(&scope(), 1, &fmt_input("INV-1", 100)).is_hit());
    // Gold holdout in the NORMAL format gives the evil rule no evidence.
    let r = e
        .evaluate(&scope(), 1, &imported.id, &holdout(299))
        .unwrap();
    assert_eq!(r.accepted_correct, 0);
    assert_eq!(r.abstained, 299);
    assert!(e.approve(&scope(), 1, &imported.id, &r.id).is_err());
    assert!(!e.decide(&scope(), 1, "X INV-1 100\n").is_hit());
    // Only matching-format gold evidence can activate it — then it serves
    // exactly that format and nothing else.
    let evil_hold: Vec<Example> = (0..299)
        .map(|i| Example {
            input: format!("X INV-{} {}\n", 5000 + i, 3000 + i),
            output: out(&format!("INV-{}", 5000 + i), 3000 + i as i64),
            label_source: LabelSource::Gold,
            record_id: None,
        })
        .collect();
    let r = e.evaluate(&scope(), 1, &imported.id, &evil_hold).unwrap();
    e.approve(&scope(), 1, &imported.id, &r.id).unwrap();
    match e.decide(&scope(), 1, "X INV-1 100\n") {
        Decision::Hit { value, .. } => assert_eq!(value, out("INV-1", 100)),
        d => panic!("expected hit, got {d:?}"),
    }
    assert!(!e.decide(&scope(), 1, &fmt_input("INV-1", 100)).is_hit());
}

#[test]
#[allow(clippy::vec_init_then_push)] // variants built incrementally for readability
fn recomputed_digest_invalid_rules_rejected() {
    let e = fresh_engine();
    let base = evil_rule();
    let mut variants: Vec<Rule> = Vec::new();
    // Unsupported grammar version.
    variants.push(Rule {
        grammar_version: 99,
        ..base.clone()
    });
    variants.push(Rule {
        grammar_version: 0,
        ..base.clone()
    });
    // Unknown capture field.
    variants.push(Rule {
        segments: vec![
            lit("X "),
            cap("nope", FieldType::String),
            lit(" "),
            cap("amount_paise", FieldType::Int),
            lit("\n"),
        ],
        ..base.clone()
    });
    // Wrong capture type for the field.
    variants.push(Rule {
        segments: vec![
            lit("X "),
            cap("invoice_id", FieldType::Int),
            lit(" "),
            cap("amount_paise", FieldType::Int),
            lit("\n"),
        ],
        ..base.clone()
    });
    // Duplicate capture of one field.
    variants.push(Rule {
        segments: vec![
            lit("X "),
            cap("invoice_id", FieldType::String),
            lit(" "),
            cap("invoice_id", FieldType::String),
            lit(" "),
            cap("amount_paise", FieldType::Int),
            lit("\n"),
        ],
        ..base.clone()
    });
    // Missing a schema field entirely.
    variants.push(Rule {
        segments: vec![lit("X "), cap("invoice_id", FieldType::String), lit("\n")],
        ..base.clone()
    });
    // Adjacent captures (ambiguous delimiter).
    variants.push(Rule {
        segments: vec![
            lit("X "),
            cap("invoice_id", FieldType::String),
            cap("amount_paise", FieldType::Int),
            lit("\n"),
        ],
        ..base.clone()
    });
    // Capture byte caps out of range.
    for mb in [0usize, 4097, usize::MAX] {
        variants.push(Rule {
            segments: vec![
                lit("X "),
                Segment::Capture {
                    field: "invoice_id".into(),
                    ty: FieldType::String,
                    max_bytes: mb,
                },
                lit(" "),
                cap("amount_paise", FieldType::Int),
                lit("\n"),
            ],
            ..base.clone()
        });
    }
    // Empty literal / NUL literal / no segments.
    variants.push(Rule {
        segments: vec![
            lit(""),
            cap("invoice_id", FieldType::String),
            lit(" "),
            cap("amount_paise", FieldType::Int),
            lit("\n"),
        ],
        ..base.clone()
    });
    variants.push(Rule {
        segments: vec![
            lit("X\0 "),
            cap("invoice_id", FieldType::String),
            lit(" "),
            cap("amount_paise", FieldType::Int),
            lit("\n"),
        ],
        ..base.clone()
    });
    variants.push(Rule {
        segments: vec![],
        ..base.clone()
    });
    // Canonical ids for the mutated segments, so each variant is rejected
    // for its own defect, not for a stale rule id.
    let variants: Vec<Rule> = variants
        .into_iter()
        .map(|mut v| {
            v.id = rule_id(&v.segments);
            v
        })
        .collect();
    for v in &variants {
        let art = artifact_with_valid_digest(&scope(), &schema(), std::slice::from_ref(v));
        assert!(
            e.import_artifact(&scope(), 1, &art).is_err(),
            "invalid rule accepted: {v:?}"
        );
    }
    // Valid digest but for a different scope / schema than the task.
    let other_scope = Scope {
        namespace: "other".into(),
        ..scope()
    };
    let art = artifact_with_valid_digest(&other_scope, &schema(), &[evil_rule()]);
    assert!(e.import_artifact(&scope(), 1, &art).is_err());
    let other_schema = Schema::new(vec![
        ("invoice_id".into(), FieldType::String),
        ("amount".into(), FieldType::Int),
    ])
    .unwrap();
    let mut r = evil_rule();
    r.segments[3] = cap("amount", FieldType::Int);
    r.id = rule_id(&r.segments);
    let art = artifact_with_valid_digest(&scope(), &other_schema, &[r]);
    assert!(e.import_artifact(&scope(), 1, &art).is_err());
    // Rule-count limits: 65 rules rejected at import even with valid digest;
    // 17 rules import as a candidate but can never gather evidence
    // (rule-attempt budget abstains every evaluation) nor be approved.
    let distinct_rule = |i: usize| {
        canonical_rule(vec![
            lit(&format!("X{i} ")),
            cap("invoice_id", FieldType::String),
            lit(" "),
            cap("amount_paise", FieldType::Int),
            lit("\n"),
        ])
    };
    let r65: Vec<Rule> = (0..65).map(distinct_rule).collect();
    let art = artifact_with_valid_digest(&scope(), &schema(), &r65);
    assert!(e.import_artifact(&scope(), 1, &art).is_err());
    let r17: Vec<Rule> = (0..17).map(distinct_rule).collect();
    let art = artifact_with_valid_digest(&scope(), &schema(), &r17);
    let imported = e.import_artifact(&scope(), 1, &art).unwrap();
    let evil_hold: Vec<Example> = (0..299)
        .map(|i| Example {
            input: format!("X INV-{} {}\n", 5000 + i, 3000 + i),
            output: out(&format!("INV-{}", 5000 + i), 3000 + i as i64),
            label_source: LabelSource::Gold,
            record_id: None,
        })
        .collect();
    let rep = e.evaluate(&scope(), 1, &imported.id, &evil_hold).unwrap();
    assert_eq!(rep.accepted_correct, 0);
    assert_eq!(rep.abstained, 299);
    assert!(e.approve(&scope(), 1, &imported.id, &rep.id).is_err());
}

// ---------- modes, generations, rollback, clear ----------
#[test]
fn modes_gate_serving_and_unknown_task_ops() {
    let (e, cand) = approved_engine();
    for mode in [Mode::Off, Mode::Observe, Mode::Shadow] {
        e.set_mode(&scope(), 1, mode).unwrap();
        assert_eq!(
            miss_reason(&e.decide(&scope(), 1, &fmt_input("INV-1", 1))),
            "mode_not_serve",
            "mode {mode:?} must not serve"
        );
    }
    // Shadow computes but does not serve; shadow_decide is mode-gated.
    e.set_mode(&scope(), 1, Mode::Shadow).unwrap();
    match e
        .shadow_decide(&scope(), 1, &cand, &fmt_input("INV-1", 1))
        .unwrap()
    {
        Decision::Hit {
            value, generation, ..
        } => {
            assert_eq!(value, out("INV-1", 1));
            assert_eq!(generation, 0, "shadow hits carry no serving generation");
        }
        d => panic!("expected shadow hit, got {d:?}"),
    }
    assert!(
        e.shadow_decide(&scope(), 1, "cand-nope", &fmt_input("INV-1", 1))
            .is_err()
    );
    e.set_mode(&scope(), 1, Mode::Serve).unwrap();
    assert!(
        e.shadow_decide(&scope(), 1, &cand, &fmt_input("INV-1", 1))
            .is_err()
    );
    assert!(
        e.observe(
            &scope(),
            1,
            &fmt_input("INV-1", 1),
            Some(out("INV-1", 1)),
            true
        )
        .is_err()
    );
    assert_hit_exact(&e, &scope(), "INV-1", 1);
    // Unknown task: decide misses (never panics), management ops error.
    let ghost = Scope {
        namespace: "ghost".into(),
        ..scope()
    };
    assert_eq!(
        miss_reason(&e.decide(&ghost, 0, &fmt_input("INV-1", 1))),
        "unknown_task"
    );
    assert!(e.mode(&ghost, 1).is_err());
    assert!(e.set_mode(&ghost, 1, Mode::Serve).is_err());
    assert!(e.fit(&ghost, 1, &train()).is_err());
    assert!(e.disable(&ghost, 1).is_err());
    assert!(e.rollback(&ghost, 1).is_err());
    assert!(e.clear(&ghost, 1).is_err());
    assert!(e.stats(&ghost, 1).is_err());
    // Clear removes everything; re-register starts fresh and inactive.
    e.clear(&scope(), 1).unwrap();
    assert_eq!(
        miss_reason(&e.decide(&scope(), 1, &fmt_input("INV-1", 1))),
        "stale_task_handle",
        "cleared handle fails closed"
    );
    assert!(e.clear(&scope(), 1).is_err());
    let inc2 = e.register_task(scope(), schema()).unwrap();
    assert_ne!(inc2, 1, "re-registration is a new incarnation");
    // The old token cannot act on the new incarnation (no resurrection).
    assert!(e.set_mode(&scope(), 1, Mode::Serve).is_err());
    assert_eq!(
        miss_reason(&e.decide(&scope(), 1, &fmt_input("INV-1", 1))),
        "stale_task_handle"
    );
    e.set_mode(&scope(), inc2, Mode::Serve).unwrap();
    assert_eq!(
        miss_reason(&e.decide(&scope(), inc2, &fmt_input("INV-1", 1))),
        "no_active_rule"
    );
    assert!(
        e.rollback(&scope(), inc2).is_err(),
        "no history to roll back to"
    );
}

#[test]
fn generation_rollback_disable_sequence() {
    let e = fresh_engine();
    // Generation 1: invoice layout.
    let c1 = e.fit(&scope(), 1, &train()).unwrap();
    let r1 = e.evaluate(&scope(), 1, &c1.id, &holdout(299)).unwrap();
    assert_eq!(e.approve(&scope(), 1, &c1.id, &r1.id).unwrap(), 1);
    e.set_mode(&scope(), 1, Mode::Serve).unwrap();
    // Generation 2: different layout replaces serving.
    let mk2 = |id: &str, amt: i64| Example {
        input: format!("Other: {id}\nAmount paise: {amt}\n"),
        output: out(id, amt),
        label_source: LabelSource::Gold,
        record_id: None,
    };
    let c2 = e
        .fit(
            &scope(),
            1,
            &[
                mk2("INV-2001", 11000),
                mk2("INV-2002", 22000),
                mk2("INV-2003", 33000),
            ],
        )
        .unwrap();
    let hold2: Vec<Example> = (0..299)
        .map(|i| mk2(&format!("INV-{}", 7000 + i), 2000 + i as i64))
        .collect();
    let r2 = e.evaluate(&scope(), 1, &c2.id, &hold2).unwrap();
    assert_eq!(e.approve(&scope(), 1, &c2.id, &r2.id).unwrap(), 2);
    match e.decide(&scope(), 1, "Other: INV-5\nAmount paise: 5\n") {
        Decision::Hit { generation, .. } => assert_eq!(generation, 2),
        d => panic!("expected gen2 hit, got {d:?}"),
    }
    assert!(!e.decide(&scope(), 1, &fmt_input("INV-5", 5)).is_hit());
    // Rollback to generation 1; hits carry generation 1 again.
    assert_eq!(e.rollback(&scope(), 1).unwrap(), 1);
    match e.decide(&scope(), 1, &fmt_input("INV-5", 5)) {
        Decision::Hit {
            generation, value, ..
        } => {
            assert_eq!(generation, 1);
            assert_eq!(value, out("INV-5", 5));
        }
        d => panic!("expected gen1 hit, got {d:?}"),
    }
    assert!(
        !e.decide(&scope(), 1, "Other: INV-5\nAmount paise: 5\n")
            .is_hit()
    );
    // No generation before 1.
    assert!(e.rollback(&scope(), 1).is_err());
    // Disable, then rollback re-enables the most recent approved generation.
    e.disable(&scope(), 1).unwrap();
    assert!(!e.decide(&scope(), 1, &fmt_input("INV-5", 5)).is_hit());
    assert_eq!(e.rollback(&scope(), 1).unwrap(), 2);
    assert!(
        e.decide(&scope(), 1, "Other: INV-5\nAmount paise: 5\n")
            .is_hit()
    );
    assert_eq!(e.rollback(&scope(), 1).unwrap(), 1);
    let st = e.stats(&scope(), 1).unwrap();
    assert_eq!(st.approvals, 2);
    assert_eq!(st.disables, 1);
    assert_eq!(st.rollbacks, 3);
    assert_eq!(st.generation, 1);
}

#[test]
fn determinism_fit_evaluate_decide_export() {
    let (e1, cand1) = approved_engine();
    let (e2, cand2) = approved_engine();
    assert_eq!(cand1, cand2);
    assert_eq!(
        e1.export_candidate(&scope(), 1, &cand1).unwrap(),
        e2.export_candidate(&scope(), 1, &cand2).unwrap()
    );
    // Same input -> identical Decision, repeatedly.
    let d = e1.decide(&scope(), 1, &fmt_input("INV-77", 777));
    for _ in 0..50 {
        assert_eq!(e1.decide(&scope(), 1, &fmt_input("INV-77", 777)), d);
        assert_eq!(e2.decide(&scope(), 1, &fmt_input("INV-77", 777)), d);
    }
    // Refit / re-evaluate are identity-stable.
    let c = e1.fit(&scope(), 1, &train()).unwrap();
    assert_eq!(c.id, cand1);
    let ra = e1.evaluate(&scope(), 1, &c.id, &holdout(299)).unwrap();
    let rb = e1.evaluate(&scope(), 1, &c.id, &holdout(299)).unwrap();
    assert_eq!(ra.id, rb.id);
    assert_eq!(ra.accepted_correct, rb.accepted_correct);
    assert_eq!(ra.holdout_digest, rb.holdout_digest);
}

#[test]
fn stats_exact_counts_scripted() {
    let (e, _) = approved_engine();
    let st = e.stats(&scope(), 1).unwrap();
    assert_eq!((st.fits, st.evaluations, st.approvals), (1, 1, 1));
    assert_eq!((st.hits, st.misses, st.conflicts), (0, 0, 0));
    assert_eq!(st.generation, 1);
    assert_eq!(st.mode, "serve");
    for i in 0..3 {
        assert!(
            e.decide(&scope(), 1, &fmt_input(&format!("INV-{i}"), i))
                .is_hit()
        );
    }
    for bad in ["garbage", "", "Invoice: INV-1\nAmount paise: 007\n"] {
        assert!(!e.decide(&scope(), 1, bad).is_hit());
    }
    let st = e.stats(&scope(), 1).unwrap();
    assert_eq!((st.hits, st.misses, st.conflicts), (3, 3, 0));
    e.disable(&scope(), 1).unwrap();
    assert!(!e.decide(&scope(), 1, &fmt_input("INV-1", 1)).is_hit());
    e.rollback(&scope(), 1).unwrap();
    assert!(e.decide(&scope(), 1, &fmt_input("INV-1", 1)).is_hit());
    let st = e.stats(&scope(), 1).unwrap();
    assert_eq!((st.hits, st.misses), (4, 4));
    assert_eq!((st.disables, st.rollbacks), (1, 1));
    assert!(st.active_candidate.is_some());
}

// ---------- policy limits / capacity / observe bounds ----------
#[test]
fn policy_validation_and_task_capacity() {
    let bad_limits = [
        Limits {
            max_input_bytes: 0,
            ..Limits::default()
        },
        Limits {
            max_input_bytes: 1_048_577,
            ..Limits::default()
        },
        Limits {
            max_fields: 0,
            ..Limits::default()
        },
        Limits {
            max_fields: 17,
            ..Limits::default()
        },
        Limits {
            max_rules_per_task: 0,
            ..Limits::default()
        },
        Limits {
            max_rules_per_task: 65,
            ..Limits::default()
        },
        Limits {
            max_tasks: 0,
            ..Limits::default()
        },
        Limits {
            max_tasks: 129,
            ..Limits::default()
        },
        Limits {
            max_rule_attempts: 0,
            ..Limits::default()
        },
        Limits {
            max_rule_attempts: 65,
            ..Limits::default()
        },
        Limits {
            max_capture_bytes: 0,
            ..Limits::default()
        },
        Limits {
            max_capture_bytes: 4097,
            ..Limits::default()
        },
    ];
    for l in bad_limits {
        assert!(
            Engine::new(Policy {
                limits: l,
                ..Policy::default()
            })
            .is_err()
        );
    }
    // Task capacity: at cap, new tasks rejected but re-registering an
    // existing task (same schema) still succeeds; clearing frees a slot.
    let p = Policy {
        limits: Limits {
            max_tasks: 2,
            ..Limits::default()
        },
        ..Policy::default()
    };
    let e = Engine::new(p).unwrap();
    let s_b = Scope {
        namespace: "b".into(),
        ..scope()
    };
    let s_c = Scope {
        namespace: "c".into(),
        ..scope()
    };
    assert_eq!(e.register_task(scope(), schema()).unwrap(), 1);
    let inc_b = e.register_task(s_b.clone(), schema()).unwrap();
    assert!(e.register_task(s_c.clone(), schema()).is_err());
    assert_eq!(
        e.register_task(scope(), schema()).unwrap(),
        1,
        "same scope+schema returns the live incarnation"
    );
    assert!(
        e.clear(&s_b, 1).is_err(),
        "wrong token cannot clear another task"
    );
    e.clear(&s_b, inc_b).unwrap();
    e.register_task(s_c, schema()).unwrap();
    // Field cap from policy, below the schema hard cap.
    let p = Policy {
        limits: Limits {
            max_fields: 1,
            ..Limits::default()
        },
        ..Policy::default()
    };
    let e = Engine::new(p).unwrap();
    assert!(e.register_task(scope(), schema()).is_err());
    let one = Schema::new(vec![("only".into(), FieldType::String)]).unwrap();
    e.register_task(scope(), one).unwrap();
}

#[test]
fn observe_retention_bounds_adversarial() {
    let p = Policy {
        limits: Limits {
            max_retained_examples: 2,
            ..Limits::default()
        },
        ..Policy::default()
    };
    let e = Engine::new(p).unwrap();
    e.register_task(scope(), schema()).unwrap();
    // Observe is mode-gated.
    assert!(
        e.observe(
            &scope(),
            1,
            &fmt_input("INV-1", 1),
            Some(out("INV-1", 1)),
            true
        )
        .is_err()
    );
    e.set_mode(&scope(), 1, Mode::Observe).unwrap();
    // Retain requires a schema-valid output and an in-limit input.
    assert!(
        e.observe(&scope(), 1, &fmt_input("INV-1", 1), None, true)
            .is_err()
    );
    let mut bad_out = out("INV-1", 1);
    bad_out.insert("extra".into(), Value::Int(1));
    assert!(
        e.observe(&scope(), 1, &fmt_input("INV-1", 1), Some(bad_out), true)
            .is_err()
    );
    let huge = "A".repeat(65_537);
    assert!(
        e.observe(&scope(), 1, &huge, Some(out("INV-1", 1)), true)
            .is_err()
    );
    assert_eq!(e.stats(&scope(), 1).unwrap().retained_examples, 0);
    // Capacity: 2 retained, third rejected and not retained.
    assert_eq!(
        e.observe(
            &scope(),
            1,
            &fmt_input("INV-1", 1),
            Some(out("INV-1", 1)),
            true
        )
        .unwrap(),
        1
    );
    assert_eq!(
        e.observe(
            &scope(),
            1,
            &fmt_input("INV-2", 2),
            Some(out("INV-2", 2)),
            true
        )
        .unwrap(),
        2
    );
    assert!(
        e.observe(
            &scope(),
            1,
            &fmt_input("INV-3", 3),
            Some(out("INV-3", 3)),
            true
        )
        .is_err()
    );
    assert_eq!(e.stats(&scope(), 1).unwrap().retained_examples, 2);
    // Non-retaining observe never grows retention.
    assert_eq!(
        e.observe(&scope(), 1, &fmt_input("INV-9", 9), None, false)
            .unwrap(),
        2
    );
}

// ---------- a second layout generalizes (not hardcoded to invoices) ----------
#[test]
fn second_layout_generalizes_and_mutations_miss() {
    let e = fresh_engine();
    let fmt2 = |id: &str, amt: i64| format!("id={id};amt={amt}");
    let mk = |id: &str, amt: i64| Example {
        input: fmt2(id, amt),
        output: out(id, amt),
        label_source: LabelSource::Gold,
        record_id: None,
    };
    let c = e
        .fit(
            &scope(),
            1,
            &[mk("AAA-1", 100), mk("BBB-2", 200), mk("CCC-3", 300)],
        )
        .unwrap();
    let hold: Vec<Example> = (0..299)
        .map(|i| mk(&format!("H{i}"), 1000 + i as i64))
        .collect();
    let r = e.evaluate(&scope(), 1, &c.id, &hold).unwrap();
    e.approve(&scope(), 1, &c.id, &r.id).unwrap();
    e.set_mode(&scope(), 1, Mode::Serve).unwrap();
    let mut rng = Rng::new(7);
    for _ in 0..500 {
        let id = format!("X{}-{}", rng.below(100_000), rng.below(1000));
        let amt = rng.next() as i64;
        match e.decide(&scope(), 1, &fmt2(&id, amt)) {
            Decision::Hit { value, .. } => assert_eq!(value, out(&id, amt)),
            d => panic!("expected hit {id} {amt}, got {d:?}"),
        }
    }
    for bad in [
        "id=AAA-1;amt=100\n", // trailing newline not in layout
        "id=AAA-1,amt=100",
        "id=AAA-1; amt=100",
        "id =AAA-1;amt=100",
        "ID=AAA-1;amt=100",
        "id=AAA-1;amt=0100",
        "id=AAA-1;amt=+100",
        "id=AAA-1;amt=100;amt=200",
        "id=;amt=100",
        "id=AAA-1;amt=",
        "id=AAA 1;amt=100",
    ] {
        assert_miss(&e, bad);
    }
}

// ---------- concurrency ----------
#[test]
fn concurrent_decide_disable_rollback_mode_toggle() {
    let (engine, _) = approved_engine();
    let e = Arc::new(engine);
    let before = e.stats(&scope(), 1).unwrap();
    const THREADS: usize = 8;
    const PER_THREAD: usize = 500;
    let mut handles = Vec::new();
    for t in 0..THREADS {
        let e = e.clone();
        handles.push(std::thread::spawn(move || {
            let (mut hits, mut misses) = (0usize, 0usize);
            for i in 0..PER_THREAD {
                let id = format!("INV-{t}-{i}");
                let amt = (t * 100_000 + i) as i64;
                match e.decide(&scope(), 1, &fmt_input(&id, amt)) {
                    Decision::Hit {
                        value, generation, ..
                    } => {
                        // A hit racing disable/rollback/mode-toggle must
                        // still be exact and from the approved generation.
                        assert_eq!(value, out(&id, amt));
                        assert_eq!(generation, 1);
                        hits += 1;
                    }
                    Decision::Miss { reason } => {
                        assert!(
                            reason == "mode_not_serve" || reason == "no_active_rule",
                            "unexpected miss reason {reason}"
                        );
                        misses += 1;
                    }
                }
            }
            (hits, misses)
        }));
    }
    // Hammer lifecycle transitions from the main thread while deciding.
    for _ in 0..100 {
        e.disable(&scope(), 1).unwrap();
        let _ = e.rollback(&scope(), 1);
        e.set_mode(&scope(), 1, Mode::Off).unwrap();
        e.set_mode(&scope(), 1, Mode::Serve).unwrap();
    }
    let (mut hits, mut misses) = (0usize, 0usize);
    for h in handles {
        let (hh, mm) = h.join().expect("decide thread panicked");
        hits += hh;
        misses += mm;
    }
    assert_eq!(hits + misses, THREADS * PER_THREAD);
    // Stats account for every single decision, even under contention.
    let after = e.stats(&scope(), 1).unwrap();
    assert_eq!(after.hits - before.hits, hits as u64);
    // Mode-not-serve decisions are their own primary bucket (ZC-D11):
    // returned misses = serving misses + mode-not-serve decisions.
    assert_eq!(
        (after.misses - before.misses)
            + (after.decisions_mode_not_serve - before.decisions_mode_not_serve),
        misses as u64
    );
    assert_eq!(after.decisions - before.decisions, (hits + misses) as u64);
    // Final state is deterministic: disabled misses, rollback serves exactly.
    e.set_mode(&scope(), 1, Mode::Serve).unwrap();
    e.disable(&scope(), 1).unwrap();
    assert!(!e.decide(&scope(), 1, &fmt_input("INV-1", 1)).is_hit());
    e.rollback(&scope(), 1).unwrap();
    assert_hit_exact(&e, &scope(), "INV-1", 1);
}

#[test]
fn concurrent_mixed_operations_no_panic_exact_hits() {
    let (engine, cand) = approved_engine();
    let e = Arc::new(engine);
    let hold = Arc::new(holdout(299));
    let train_set = Arc::new(train());
    let mut handles = Vec::new();
    // Deciders.
    for t in 0..4 {
        let e = e.clone();
        handles.push(std::thread::spawn(move || {
            for i in 0..400 {
                let id = format!("INV-M{t}-{i}");
                let amt = i as i64 - 200;
                match e.decide(&scope(), 1, &fmt_input(&id, amt)) {
                    Decision::Hit { value, .. } => assert_eq!(value, out(&id, amt)),
                    d => panic!("serving engine must hit, got {d:?}"),
                }
                // Interleaved garbage always misses, never conflicts.
                assert!(!e.decide(&scope(), 1, "garbage").is_hit());
            }
        }));
    }
    // Fitters / evaluators / exporters racing the deciders.
    for _ in 0..2 {
        let (e, hold, train_set, cand) = (e.clone(), hold.clone(), train_set.clone(), cand.clone());
        handles.push(std::thread::spawn(move || {
            for _ in 0..10 {
                // Simultaneous fits for one task are rejected, not queued:
                // retry until this thread wins the gate.
                let c = loop {
                    match e.fit(&scope(), 1, &train_set) {
                        Ok(c) => break c,
                        Err(zerocall_core::types::Error::Limit(_)) => {
                            std::thread::yield_now();
                        }
                        Err(e) => panic!("unexpected fit error: {e}"),
                    }
                };
                assert_eq!(c.id, cand, "concurrent refit identity drift");
                let r = e.evaluate(&scope(), 1, &c.id, &hold).unwrap();
                assert_eq!(r.accepted_correct, 299);
                let art = e.export_candidate(&scope(), 1, &c.id).unwrap();
                assert!(art.contains("\"artifact_version\":2"));
                let _ = e.stats(&scope(), 1).unwrap();
                let _ = e.mode(&scope(), 1).unwrap();
            }
        }));
    }
    // Registrars for other tenants racing everything.
    for t in 0..2 {
        let e = e.clone();
        handles.push(std::thread::spawn(move || {
            for i in 0..20 {
                let s = Scope {
                    namespace: format!("tenant-{t}-{i}"),
                    ..scope()
                };
                let inc = e.register_task(s.clone(), schema()).unwrap();
                e.set_mode(&s, inc, Mode::Serve).unwrap();
                assert_eq!(
                    miss_reason(&e.decide(&s, inc, &fmt_input("INV-1", 1))),
                    "no_active_rule"
                );
            }
        }));
    }
    for h in handles {
        h.join().expect("worker thread panicked");
    }
    // The original task is untouched and still serving exactly.
    assert_hit_exact(&e, &scope(), "INV-final", -42);
    let st = e.stats(&scope(), 1).unwrap();
    assert_eq!(st.hits, 4 * 400 + 1);
    assert_eq!(st.misses, 4 * 400);
}

#[test]
fn concurrent_approve_race_single_winner_state_consistent() {
    // Two threads approve two different candidates evaluated at the same
    // generation. Generation binding means exactly one wins; the loser's
    // evidence is stale and it must re-evaluate before approving.
    // Serving is always exactly one whole layout, never a torn mix.
    let e = Arc::new(fresh_engine());
    let c1 = e.fit(&scope(), 1, &train()).unwrap();
    let r1 = e.evaluate(&scope(), 1, &c1.id, &holdout(299)).unwrap();
    let mk2 = |id: &str, amt: i64| Example {
        input: format!("Other: {id}\nAmount paise: {amt}\n"),
        output: out(id, amt),
        label_source: LabelSource::Gold,
        record_id: None,
    };
    let c2 = e
        .fit(
            &scope(),
            1,
            &[
                mk2("INV-2001", 11000),
                mk2("INV-2002", 22000),
                mk2("INV-2003", 33000),
            ],
        )
        .unwrap();
    let hold2: Vec<Example> = (0..299)
        .map(|i| mk2(&format!("INV-{}", 7000 + i), 2000 + i as i64))
        .collect();
    let r2 = e.evaluate(&scope(), 1, &c2.id, &hold2).unwrap();
    e.set_mode(&scope(), 1, Mode::Serve).unwrap();
    let (e1, e2) = (e.clone(), e.clone());
    let (id1, rep1, id2, rep2) = (c1.id.clone(), r1.id.clone(), c2.id.clone(), r2.id.clone());
    let h1 = std::thread::spawn(move || e1.approve(&scope(), 1, &id1, &rep1));
    let h2 = std::thread::spawn(move || e2.approve(&scope(), 1, &id2, &rep2));
    let g1 = h1.join().unwrap();
    let g2 = h2.join().unwrap();
    assert_ne!(g1.is_ok(), g2.is_ok(), "exactly one winner: {g1:?} {g2:?}");
    let winner_gen = g1.as_ref().or(g2.as_ref()).unwrap();
    assert_eq!(*winner_gen, 1);
    // Exactly one layout serves at generation 1, with exact values.
    let d_inv = e.decide(&scope(), 1, &fmt_input("INV-5", 5));
    let d_oth = e.decide(&scope(), 1, "Other: INV-5\nAmount paise: 5\n");
    assert_ne!(d_inv.is_hit(), d_oth.is_hit(), "{d_inv:?} vs {d_oth:?}");
    // Loser re-evaluates at generation 1 and approves as generation 2.
    let (loser_id, loser_hold) = if g1.is_ok() {
        (c2.id.clone(), hold2.clone())
    } else {
        (c1.id.clone(), holdout(299))
    };
    let r_loser = e.evaluate(&scope(), 1, &loser_id, &loser_hold).unwrap();
    assert_eq!(e.approve(&scope(), 1, &loser_id, &r_loser.id).unwrap(), 2);
    let d_inv = e.decide(&scope(), 1, &fmt_input("INV-5", 5));
    let d_oth = e.decide(&scope(), 1, "Other: INV-5\nAmount paise: 5\n");
    assert_ne!(d_inv.is_hit(), d_oth.is_hit(), "{d_inv:?} vs {d_oth:?}");
    let winner = if d_inv.is_hit() { d_inv } else { d_oth };
    match winner {
        Decision::Hit {
            value, generation, ..
        } => {
            assert_eq!(value, out("INV-5", 5));
            assert_eq!(generation, 2);
        }
        d => panic!("expected hit, got {d:?}"),
    }
    // Rollback reaches the other layout at generation 1.
    assert_eq!(e.rollback(&scope(), 1).unwrap(), 1);
    assert_ne!(
        e.decide(&scope(), 1, &fmt_input("INV-5", 5)).is_hit(),
        e.decide(&scope(), 1, "Other: INV-5\nAmount paise: 5\n")
            .is_hit()
    );
}

// ---------- train-hash provenance / imported leakage (E/L/P gaps) ----------
fn artifact_hashes(artifact: &str) -> Vec<String> {
    let marker = "\"train_input_hashes\":[";
    let i = artifact.find(marker).unwrap() + marker.len();
    let j = artifact[i..].find(']').unwrap() + i;
    artifact[i..j]
        .split(',')
        .map(|h| h.trim_matches('"').to_string())
        .collect()
}
fn replace_hash_array(artifact: &str, hashes: &[String]) -> String {
    let marker = "\"train_input_hashes\":[";
    let i = artifact.find(marker).unwrap() + marker.len();
    let j = artifact[i..].find(']').unwrap() + i;
    let inner = hashes
        .iter()
        .map(|h| format!("\"{h}\""))
        .collect::<Vec<_>>()
        .join(",");
    format!("{}{}{}", &artifact[..i], inner, &artifact[j..])
}

#[test]
fn imported_candidate_rejects_leaked_holdout_and_serves_after_fresh_gold() {
    let (e, cand) = approved_engine();
    let artifact = e.export_candidate(&scope(), 1, &cand).unwrap();
    // Hashes only: no raw training input or value appears in the artifact.
    assert!(artifact.contains("\"artifact_version\":2"));
    for raw in [
        "INV-1001", "INV-1002", "INV-1003", "45000", "66000", "12000",
    ] {
        assert!(!artifact.contains(raw), "raw train data leaked: {raw}");
    }
    let hashes = artifact_hashes(&artifact);
    assert_eq!(hashes.len(), 3);
    assert!(validate_train_input_hashes(&hashes).is_ok());
    let mut sorted = hashes.clone();
    sorted.sort();
    assert_eq!(hashes, sorted, "hashes must be sorted unique");
    // The exported hashes are exactly the scope-bound train hashes.
    let expected: Vec<String> = {
        let mut v: Vec<String> = train()
            .iter()
            .map(|ex| train_input_hash(&scope(), &ex.input))
            .collect();
        v.sort();
        v
    };
    assert_eq!(hashes, expected);

    // Fresh engine: import is inactive, leaked holdout is rejected exactly
    // as on the fitting engine, fresh gold approves and serves.
    let target = fresh_engine();
    let imported = target.import_artifact(&scope(), 1, &artifact).unwrap();
    assert_eq!(imported.id, cand);
    assert_eq!(imported.train_input_hashes, hashes);
    target.set_mode(&scope(), 1, Mode::Serve).unwrap();
    assert!(!target.decide(&scope(), 1, &fmt_input("INV-1", 1)).is_hit());
    let mut leaked = holdout(298);
    leaked.push(train()[0].clone());
    assert!(
        target.evaluate(&scope(), 1, &imported.id, &leaked).is_err(),
        "imported candidate must reject holdout overlapping train"
    );
    // Even a holdout made only of training inputs is rejected, not scored.
    assert!(
        target
            .evaluate(&scope(), 1, &imported.id, &train())
            .is_err()
    );
    let r = target
        .evaluate(&scope(), 1, &imported.id, &holdout(299))
        .unwrap();
    assert!(r.meets_default_policy);
    target.approve(&scope(), 1, &imported.id, &r.id).unwrap();
    assert_hit_exact(&target, &scope(), "INV-4242", 31337);
}

#[test]
fn non_supporting_training_input_is_also_leakage() {
    // A fourth example in a different layout does not support the rule,
    // but the learner saw it: it is part of provenance and a holdout
    // containing it is leaked, locally and after import.
    let e = fresh_engine();
    let mut examples = train();
    examples.push(Example {
        input: "Other: INV-7777\nAmount paise: 1\n".into(),
        output: out("INV-7777", 1),
        label_source: LabelSource::Gold,
        record_id: None,
    });
    let c = e.fit(&scope(), 1, &examples).unwrap();
    assert_eq!(c.support, 3);
    assert_eq!(c.train_input_hashes.len(), 4);
    let mut leaked = holdout(298);
    leaked.push(examples[3].clone());
    assert!(e.evaluate(&scope(), 1, &c.id, &leaked).is_err());
    let artifact = e.export_candidate(&scope(), 1, &c.id).unwrap();
    assert_eq!(artifact_hashes(&artifact).len(), 4);
    let target = fresh_engine();
    let imported = target.import_artifact(&scope(), 1, &artifact).unwrap();
    assert!(target.evaluate(&scope(), 1, &imported.id, &leaked).is_err());
    assert!(
        target
            .evaluate(&scope(), 1, &imported.id, &holdout(299))
            .is_ok()
    );
}

#[test]
fn artifact_v1_and_hash_tampering_fail_closed() {
    let (e, cand) = approved_engine();
    let artifact = e.export_candidate(&scope(), 1, &cand).unwrap();
    let hashes = artifact_hashes(&artifact);
    let target = fresh_engine();
    let mut flipped = hashes.clone();
    flipped[0] = format!(
        "{}{}",
        if flipped[0].starts_with('a') {
            "b"
        } else {
            "a"
        },
        &flipped[0][1..]
    );
    flipped.sort();
    let mut extra = hashes.clone();
    extra.push(sha256_hex(b"extra-train"));
    extra.sort();
    let mut unsorted = hashes.clone();
    unsorted.swap(0, 2);
    let tampers: Vec<String> = vec![
        // v1: no provenance field at all, and v1 label with hashes present.
        artifact
            .replace("\"artifact_version\":2", "\"artifact_version\":1")
            .replace(
                &format!(
                    ",\"train_input_hashes\":[{}]",
                    hashes
                        .iter()
                        .map(|h| format!("\"{h}\""))
                        .collect::<Vec<_>>()
                        .join(",")
                ),
                "",
            ),
        artifact.replace("\"artifact_version\":2", "\"artifact_version\":1"),
        // Removing / shrinking / altering the hash set (digest covers it).
        replace_hash_array(&artifact, &[]),
        replace_hash_array(&artifact, &hashes[..2]),
        replace_hash_array(&artifact, &hashes[1..]),
        replace_hash_array(&artifact, &flipped),
        replace_hash_array(&artifact, &extra),
        replace_hash_array(&artifact, &unsorted),
        replace_hash_array(
            &artifact,
            &[hashes[0].clone(), hashes[0].clone(), hashes[1].clone()],
        ),
        replace_hash_array(
            &artifact,
            &[
                hashes[0].to_uppercase(),
                hashes[1].clone(),
                hashes[2].clone(),
            ],
        ),
        replace_hash_array(
            &artifact,
            &[
                hashes[0][..63].to_string(),
                hashes[1].clone(),
                hashes[2].clone(),
            ],
        ),
        replace_hash_array(
            &artifact,
            &[
                format!("{}g", &hashes[0][..63]),
                hashes[1].clone(),
                hashes[2].clone(),
            ],
        ),
        artifact.replace("\"train_input_hashes\":[", "\"train_input_hashes\":[123,"),
    ];
    for t in &tampers {
        assert_ne!(t, &artifact, "tamper must change the artifact");
        assert!(
            target.import_artifact(&scope(), 1, t).is_err(),
            "tampered provenance accepted: {:.120}",
            t
        );
    }
    // Nothing was stored by the failed imports.
    assert_eq!(target.stats(&scope(), 1).unwrap().candidates, 0);
    // Even with a recomputed digest, a stripped (<3) hash set is rejected:
    // a genuine candidate always has >=3 distinct training inputs.
    let c = e.fit(&scope(), 1, &train()).unwrap();
    for stripped in [&[][..], &hashes[..1], &hashes[..2]] {
        let art = artifact_with_hashes(&scope(), &schema(), &c.rules, stripped);
        assert!(
            target.import_artifact(&scope(), 1, &art).is_err(),
            "stripped provenance with recomputed digest accepted"
        );
    }
    assert_eq!(target.stats(&scope(), 1).unwrap().candidates, 0);
}

#[test]
fn strict_artifact_shape_duplicate_keys_unknown_fields_deep_nesting() {
    let (e, cand) = approved_engine();
    let artifact = e.export_candidate(&scope(), 1, &cand).unwrap();
    let target = fresh_engine();
    let tampers: Vec<String> = vec![
        // Duplicate keys (plain and unicode-escaped) at top level.
        artifact.replace(
            "\"artifact_version\":2",
            "\"artifact_version\":2,\"artifact_version\":2",
        ),
        artifact.replace(
            "\"artifact_version\":2",
            "\"artifact_version\":2,\"artifact_versio\\u006e\":2",
        ),
        // Unknown fields at every level.
        artifact.replace("\"digest\":", "\"extra\":1,\"digest\":"),
        artifact.replace(
            "\"namespace\":\"billing\"",
            "\"namespace\":\"billing\",\"extra\":1",
        ),
        artifact.replace("\"fields\":[", "\"extra\":1,\"fields\":["),
        artifact.replace(
            "\"name\":\"invoice_id\"",
            "\"name\":\"invoice_id\",\"extra\":1",
        ),
        artifact.replace(
            "\"grammar_version\":1,\"id\"",
            "\"grammar_version\":1,\"extra\":1,\"id\"",
        ),
        artifact.replace("\"op\":\"literal\"", "\"op\":\"literal\",\"extra\":1"),
        artifact.replace("\"op\":\"capture\"", "\"op\":\"capture\",\"extra\":1"),
        // Missing scope field must not silently default.
        artifact.replace("\"schema_version\":\"1\",", ""),
        artifact.replace(",\"policy_revision\":\"1\"", ""),
        // Pathological nesting is rejected, not a stack overflow.
        "[".repeat(10_000),
        format!("{{\"a\":{}}}", "[".repeat(500)),
    ];
    for t in &tampers {
        assert_ne!(t, &artifact, "tamper must change the artifact");
        assert!(
            target.import_artifact(&scope(), 1, t).is_err(),
            "non-strict artifact accepted: {:.120}",
            t
        );
    }
    assert_eq!(target.stats(&scope(), 1).unwrap().candidates, 0);
}

#[test]
fn provenance_separates_candidates_with_same_rules() {
    let e = fresh_engine();
    let c1 = e.fit(&scope(), 1, &train()).unwrap();
    // Same layout, different training inputs: different candidate identity.
    let train2 = vec![
        ex("INV-2001", 11000),
        ex("INV-2002", 22000),
        ex("INV-2003", 33000),
    ];
    let c2 = e.fit(&scope(), 1, &train2).unwrap();
    assert_eq!(c1.rules, c2.rules);
    assert_ne!(c1.id, c2.id);
    assert_ne!(c1.digest, c2.digest);
    // Each candidate rejects its own training inputs; the other's are
    // ordinary unseen inputs for it.
    let mut h = holdout(298);
    h.push(train2[0].clone());
    assert!(e.evaluate(&scope(), 1, &c2.id, &h).is_err());
    assert!(e.evaluate(&scope(), 1, &c1.id, &h).is_ok());
    // Import-then-fit of the same provenance keeps identity and leakage
    // protection (fit does not erase or reset provenance).
    let artifact = e.export_candidate(&scope(), 1, &c1.id).unwrap();
    let target = fresh_engine();
    let imported = target.import_artifact(&scope(), 1, &artifact).unwrap();
    let refit = target.fit(&scope(), 1, &train()).unwrap();
    assert_eq!(refit.id, imported.id);
    let mut leaked = holdout(298);
    leaked.push(train()[1].clone());
    assert!(target.evaluate(&scope(), 1, &imported.id, &leaked).is_err());
    // A fabricated hash set that happens to contain a known input's hash
    // blocks that input: the mechanism is hash-based, not raw-based.
    let mut fab: Vec<String> = vec![
        train_input_hash(&scope(), &train()[0].input),
        sha256_hex(b"fab-1"),
        sha256_hex(b"fab-2"),
    ];
    fab.sort();
    let art = artifact_with_hashes(&scope(), &schema(), &c1.rules, &fab);
    let target2 = fresh_engine();
    let imp2 = target2.import_artifact(&scope(), 1, &art).unwrap();
    let mut leaked0 = holdout(298);
    leaked0.push(train()[0].clone());
    assert!(target2.evaluate(&scope(), 1, &imp2.id, &leaked0).is_err());
}

#[test]
fn id_widths_canonical_rule_id_and_hash_bounds() {
    let e = fresh_engine();
    let c = e.fit(&scope(), 1, &train()).unwrap();
    assert_eq!(c.id.len(), "cand-".len() + 32, "128-bit candidate id");
    assert_eq!(c.digest.len(), 64);
    assert!(c.rules.iter().all(|r| r.id.len() == "rule-".len() + 32));
    assert!(c.rules.iter().all(|r| r.id == rule_id(&r.segments)));
    let r = e.evaluate(&scope(), 1, &c.id, &holdout(299)).unwrap();
    assert_eq!(r.id.len(), "rep-".len() + 32, "128-bit report id");
    // Non-canonical (producer-chosen) rule id is rejected at import even
    // with a recomputed digest.
    let mut bad = evil_rule();
    bad.id = "rule-evil".into();
    let art = artifact_with_valid_digest(&scope(), &schema(), &[bad]);
    assert!(fresh_engine().import_artifact(&scope(), 1, &art).is_err());
    // Hash-set bounds.
    assert!(validate_train_input_hashes(&[]).is_err());
    assert!(validate_train_input_hashes(&fake_hashes()[..2]).is_err());
    let max_hashes: Vec<String> = (0..100_000u32).map(|i| format!("{i:064x}")).collect();
    assert!(validate_train_input_hashes(&max_hashes).is_ok());
    let mut over = max_hashes.clone();
    over.push(format!("{:064x}", 100_000u32));
    assert!(validate_train_input_hashes(&over).is_err());
}

#[test]
fn large_train_provenance_roundtrip() {
    let p = Policy {
        limits: Limits {
            max_retained_examples: 1000,
            ..Limits::default()
        },
        ..Policy::default()
    };
    let e = Engine::new(p).unwrap();
    e.register_task(scope(), schema()).unwrap();
    let big_train: Vec<Example> = (0..600)
        .map(|i| ex(&format!("INV-{i}"), 5000 + i as i64))
        .collect();
    let c = e.fit(&scope(), 1, &big_train).unwrap();
    assert_eq!(c.support, 600);
    assert_eq!(c.train_input_hashes.len(), 600);
    let artifact = e.export_candidate(&scope(), 1, &c.id).unwrap();
    assert_eq!(artifact_hashes(&artifact).len(), 600);
    let target = fresh_engine();
    let imported = target.import_artifact(&scope(), 1, &artifact).unwrap();
    let mut leaked = holdout(298);
    leaked.push(big_train[599].clone());
    assert!(target.evaluate(&scope(), 1, &imported.id, &leaked).is_err());
    let r = target
        .evaluate(&scope(), 1, &imported.id, &holdout(299))
        .unwrap();
    target.approve(&scope(), 1, &imported.id, &r.id).unwrap();
    target.set_mode(&scope(), 1, Mode::Serve).unwrap();
    assert_hit_exact(&target, &scope(), "INV-4242", 1);
}

#[test]
fn direct_evaluate_unknown_provenance_fails_closed() {
    let e = fresh_engine();
    let c = e.fit(&scope(), 1, &train()).unwrap();
    // Fabricated candidates with missing/altered provenance or identity
    // cannot gather evidence through the direct evaluation API either.
    let mut no_hashes = c.clone();
    no_hashes.train_input_hashes = Vec::new();
    assert!(
        zerocall_core::evaluation::evaluate(&no_hashes, &holdout(299), &Limits::default(), 299, 1)
            .is_err()
    );
    let mut swapped = c.clone();
    swapped.train_input_hashes = fake_hashes();
    assert!(
        zerocall_core::evaluation::evaluate(&swapped, &holdout(299), &Limits::default(), 299, 1)
            .is_err()
    );
    let mut bad_id = c.clone();
    bad_id.id = "cand-forged".into();
    assert!(
        zerocall_core::evaluation::evaluate(&bad_id, &holdout(299), &Limits::default(), 299, 1)
            .is_err()
    );
}

// ---------- constitution limits / promotion binding (E/L/P gaps) ----------
#[test]
fn limits_table_defaults_match_constitution() {
    let l = Limits::default();
    assert_eq!(l.max_input_bytes, 64 * 1024);
    assert_eq!(l.max_fields, 16);
    assert_eq!(l.max_rules_per_task, 64);
    assert_eq!(l.max_tasks, 128);
    assert_eq!(l.max_rule_attempts, 16);
    assert_eq!(l.max_rule_ir_bytes, 16 * 1024);
    assert_eq!(l.max_capture_bytes, 4 * 1024);
    assert_eq!(l.max_retained_examples, 512);
    assert_eq!(l.max_retained_bytes, 8 * 1024 * 1024);
    assert_eq!(l.max_candidates_per_fit, 1024);
    assert_eq!(l.max_artifact_bytes, 4 * 1024 * 1024);
    assert_eq!(l.max_compiled_bytes, 32 * 1024 * 1024);
    assert_eq!(l.max_audit_events, 0);
    let p = Policy::default();
    assert_eq!(p.mode, Mode::Off, "serving defaults OFF");
    assert_eq!(p.min_holdout_accepted, 299);
    // Audit retention is not silently ignored: non-zero is rejected.
    assert!(
        Engine::new(Policy {
            limits: Limits {
                max_audit_events: 1,
                ..Limits::default()
            },
            ..Policy::default()
        })
        .is_err()
    );
    // Impossible holdout floor is rejected at policy validation.
    assert!(
        Engine::new(Policy {
            min_holdout_accepted: 100_001,
            ..Policy::default()
        })
        .is_err()
    );
}

#[test]
fn per_rule_299_floor_not_aggregate() {
    // Two non-overlapping layouts in one candidate. 299+298 aggregate
    // evidence must not approve; 299 per rule must.
    let sch = Schema::new(vec![
        ("a".into(), FieldType::String),
        ("b".into(), FieldType::Int),
    ])
    .unwrap();
    let mk = |input: String, a: &str, b: i64| Example {
        input,
        output: [
            ("a".to_string(), Value::String(a.into())),
            ("b".to_string(), Value::Int(b)),
        ]
        .into_iter()
        .collect(),
        label_source: LabelSource::Gold,
        record_id: None,
    };
    let rule_a = canonical_rule(vec![
        lit("A "),
        cap("a", FieldType::String),
        lit(" "),
        cap("b", FieldType::Int),
        lit("\n"),
    ]);
    let rule_b = canonical_rule(vec![
        lit("B "),
        cap("a", FieldType::String),
        lit(" "),
        cap("b", FieldType::Int),
        lit("\n"),
    ]);
    let e = Engine::new(Policy::default()).unwrap();
    e.register_task(scope(), sch.clone()).unwrap();
    let art = artifact_with_valid_digest(&scope(), &sch, &[rule_a, rule_b]);
    let c = e.import_artifact(&scope(), 1, &art).unwrap();
    let hold_a: Vec<Example> = (0..299)
        .map(|i| {
            mk(
                format!("A x{i} {}\n", 100 + i),
                &format!("x{i}"),
                100 + i as i64,
            )
        })
        .collect();
    let hold_b298: Vec<Example> = (0..298)
        .map(|i| {
            mk(
                format!("B y{i} {}\n", 200 + i),
                &format!("y{i}"),
                200 + i as i64,
            )
        })
        .collect();
    let mut hold = hold_a.clone();
    hold.extend(hold_b298);
    let r = e.evaluate(&scope(), 1, &c.id, &hold).unwrap();
    assert_eq!(r.accepted_correct, 597);
    assert!(!r.meets_default_policy);
    assert!(e.approve(&scope(), 1, &c.id, &r.id).is_err());
    let mut hold_full = hold_a;
    hold_full.extend((0..299).map(|i| {
        mk(
            format!("B y{i} {}\n", 200 + i),
            &format!("y{i}"),
            200 + i as i64,
        )
    }));
    let r2 = e.evaluate(&scope(), 1, &c.id, &hold_full).unwrap();
    assert!(r2.meets_default_policy);
    assert!(r2.per_rule_accepted_correct.values().all(|n| *n == 299));
    e.approve(&scope(), 1, &c.id, &r2.id).unwrap();
}

#[test]
fn approval_binds_dataset_evaluator_policy_and_generation() {
    let e = fresh_engine();
    let c1 = e.fit(&scope(), 1, &train()).unwrap();
    let mk2 = |id: &str, amt: i64| Example {
        input: format!("Other: {id}\nAmount paise: {amt}\n"),
        output: out(id, amt),
        label_source: LabelSource::Gold,
        record_id: None,
    };
    let c2 = e
        .fit(
            &scope(),
            1,
            &[
                mk2("INV-2001", 11000),
                mk2("INV-2002", 22000),
                mk2("INV-2003", 33000),
            ],
        )
        .unwrap();
    let hold2: Vec<Example> = (0..299)
        .map(|i| mk2(&format!("INV-{}", 7000 + i), 2000 + i as i64))
        .collect();
    let r1 = e.evaluate(&scope(), 1, &c1.id, &holdout(299)).unwrap();
    let r2 = e.evaluate(&scope(), 1, &c2.id, &hold2).unwrap();
    // Dataset/evaluator/policy binding is visible on the report.
    assert_eq!(r1.holdout_digest.len(), 64);
    assert_eq!(r1.evaluator_version, "zerocall-evaluator/2");
    assert_eq!(r1.policy_epoch, 1);
    assert_eq!(r1.candidate_digest, c1.digest);
    assert_eq!(
        (r1.evaluated_generation, r1.evaluated_active_generation),
        (0, None)
    );
    // Promoting c1 makes c2's evidence stale (generation moved).
    assert_eq!(e.approve(&scope(), 1, &c1.id, &r1.id).unwrap(), 1);
    assert!(
        e.approve(&scope(), 1, &c2.id, &r2.id).is_err(),
        "stale generation"
    );
    // Re-evaluation at the current generation approves.
    let r2b = e.evaluate(&scope(), 1, &c2.id, &hold2).unwrap();
    assert_eq!(
        (r2b.evaluated_generation, r2b.evaluated_active_generation),
        (1, Some(1))
    );
    assert_ne!(r2.id, r2b.id, "report identity binds generation");
    assert_eq!(e.approve(&scope(), 1, &c2.id, &r2b.id).unwrap(), 2);
    // Disable changes the active generation: evidence gathered before it
    // is stale even though the generation counter did not move.
    let r1b = e.evaluate(&scope(), 1, &c1.id, &holdout(299)).unwrap();
    e.disable(&scope(), 1).unwrap();
    assert!(
        e.approve(&scope(), 1, &c1.id, &r1b.id).is_err(),
        "active changed"
    );
    let r1c = e.evaluate(&scope(), 1, &c1.id, &holdout(299)).unwrap();
    assert_eq!(e.approve(&scope(), 1, &c1.id, &r1c.id).unwrap(), 3);
}

#[test]
fn kill_switch_stops_all_serving_and_blocks_promotion() {
    let (e, cand) = approved_engine();
    let scope_b = Scope {
        namespace: "other-tenant".into(),
        ..scope()
    };
    let inc_b = e.register_task(scope_b.clone(), schema()).unwrap();
    let cb = e.fit(&scope_b, inc_b, &train()).unwrap();
    let rb = e.evaluate(&scope_b, inc_b, &cb.id, &holdout(299)).unwrap();
    e.approve(&scope_b, inc_b, &cb.id, &rb.id).unwrap();
    e.set_mode(&scope_b, inc_b, Mode::Serve).unwrap();
    assert!(e.decide(&scope(), 1, &fmt_input("INV-1", 1)).is_hit());
    assert!(e.decide(&scope_b, inc_b, &fmt_input("INV-1", 1)).is_hit());

    e.engage_kill_switch().unwrap();
    assert!(e.kill_switch_engaged());
    for (s, inc) in [(&scope(), 1), (&scope_b, inc_b)] {
        assert_eq!(
            miss_reason(&e.decide(s, inc, &fmt_input("INV-1", 1))),
            "kill_switch"
        );
        assert_eq!(
            e.explain(s, inc, &fmt_input("INV-1", 1)).reason,
            ExplainReason::KillSwitch
        );
    }
    // Promotion and rollback cannot bypass the kill switch.
    let r = e.evaluate(&scope(), 1, &cand, &holdout(299)).unwrap();
    assert!(e.approve(&scope(), 1, &cand, &r.id).is_err());
    assert!(e.rollback(&scope(), 1).is_err());
    // Releasing does not resume serving; explicit rollback does.
    e.release_kill_switch();
    assert!(!e.kill_switch_engaged());
    assert_eq!(
        miss_reason(&e.decide(&scope(), 1, &fmt_input("INV-1", 1))),
        "no_active_rule"
    );
    e.rollback(&scope(), 1).unwrap();
    assert!(e.decide(&scope(), 1, &fmt_input("INV-1", 1)).is_hit());
    assert!(!e.decide(&scope_b, inc_b, &fmt_input("INV-1", 1)).is_hit());
}

#[test]
fn explain_finite_reasons_and_rule_version() {
    let (e, cand) = approved_engine();
    let before = e.stats(&scope(), 1).unwrap();
    let x = e.explain(&scope(), 1, &fmt_input("INV-9", 9));
    assert_eq!(x.reason, ExplainReason::Hit);
    assert_eq!(x.rule_version, Some(1));
    assert!(
        x.rule_id
            .as_deref()
            .is_some_and(|id| id.starts_with("rule-"))
    );
    assert_eq!(x.generation, Some(1));
    assert_eq!(
        x.candidate_digest.as_deref(),
        Some(e.fit(&scope(), 1, &train()).unwrap().digest.as_str())
    );
    let _ = cand;
    for (input, reason) in [
        ("garbage", ExplainReason::NoRuleMatch),
        ("", ExplainReason::NoRuleMatch),
    ] {
        let x = e.explain(&scope(), 1, input);
        assert_eq!(x.reason, reason);
        assert_eq!(x.rule_id, None);
        assert_eq!(x.rule_version, None);
    }
    let ghost = Scope {
        namespace: "ghost".into(),
        ..scope()
    };
    assert_eq!(
        e.explain(&ghost, 0, &fmt_input("INV-1", 1)).reason,
        ExplainReason::UnknownTask
    );
    let huge = "A".repeat(65_537);
    assert_eq!(
        e.explain(&scope(), 1, &huge).reason,
        ExplainReason::InputOverLimit
    );
    // Explaining does not count as serving in stats.
    let after = e.stats(&scope(), 1).unwrap();
    assert_eq!((after.hits, after.misses), (before.hits, before.misses));
    // Every miss reason string is from the finite set.
    let finite = [
        "invalid_scope",
        "input_over_limit",
        "kill_switch",
        "lock_poisoned",
        "unknown_task",
        "mode_not_serve",
        "no_active_rule",
        "no_rule_match",
        "conflicting_rules",
        "rule_attempt_budget",
        "stale_task_handle",
        "invalid_utf8",
        "candidate_unavailable",
        "shadow_hit",
    ];
    for input in ["garbage", "", &huge] {
        assert!(finite.contains(&miss_reason(&e.decide(&scope(), 1, input))));
    }
}

#[test]
fn retained_bytes_global_across_tasks_no_silent_eviction() {
    let e = Engine::new(Policy::default()).unwrap();
    let scope_b = Scope {
        namespace: "other-tenant".into(),
        ..scope()
    };
    let inc_a = e.register_task(scope(), schema()).unwrap();
    let inc_b = e.register_task(scope_b.clone(), schema()).unwrap();
    e.set_mode(&scope(), inc_a, Mode::Observe).unwrap();
    e.set_mode(&scope_b, inc_b, Mode::Observe).unwrap();
    let big_out = |n: usize| {
        [
            ("invoice_id".to_string(), Value::String("A".repeat(n))),
            ("amount_paise".to_string(), Value::Int(1)),
        ]
        .into_iter()
        .collect::<Output>()
    };
    // 5 MiB retained in task A; another 5 MiB in task B exceeds the
    // 8 MiB global budget and is rejected, not evicted from A.
    e.observe(&scope(), 1, "in-a", Some(big_out(5 * 1024 * 1024)), true)
        .unwrap();
    assert!(
        e.observe(
            &scope_b,
            inc_b,
            "in-b",
            Some(big_out(5 * 1024 * 1024)),
            true
        )
        .is_err()
    );
    assert_eq!(e.stats(&scope(), 1).unwrap().retained_examples, 1);
    assert_eq!(e.stats(&scope_b, inc_b).unwrap().retained_examples, 0);
    // Clearing A frees the global budget.
    e.clear(&scope(), 1).unwrap();
    e.observe(
        &scope_b,
        inc_b,
        "in-b",
        Some(big_out(5 * 1024 * 1024)),
        true,
    )
    .unwrap();
    assert_eq!(e.stats(&scope_b, inc_b).unwrap().retained_examples, 1);
}

#[test]
fn simultaneous_fit_limits_reject_not_queue() {
    // Large-ish training set so synthesis overlaps across threads.
    let big_train: Vec<Example> = (0..512)
        .map(|i| Example {
            input: format!(
                "Invoice: INV-{i}\nAmount paise: {}\n{}",
                900_000 + i,
                "P".repeat(4000)
            ),
            output: out(&format!("INV-{i}"), 900_000 + i as i64),
            label_source: LabelSource::Gold,
            record_id: None,
        })
        .collect();
    // 1 fit per task: racing fits on one task, some are rejected.
    let mut observed_rejection = false;
    for _ in 0..5 {
        let e = Arc::new(fresh_engine());
        let barrier = Arc::new(std::sync::Barrier::new(6));
        let train_set = Arc::new(big_train.clone());
        let handles: Vec<_> = (0..6)
            .map(|_| {
                let (e, barrier, train_set) = (e.clone(), barrier.clone(), train_set.clone());
                std::thread::spawn(move || {
                    barrier.wait();
                    e.fit(&scope(), 1, &train_set).map(|c| c.id)
                })
            })
            .collect();
        let results: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
        assert!(
            results.iter().any(|r| r.is_ok()),
            "at least one fit succeeds"
        );
        if results.iter().any(|r| r.is_err()) {
            observed_rejection = true;
            break;
        }
    }
    assert!(
        observed_rejection,
        "simultaneous same-task fits must reject"
    );
    // 2 fits per engine: racing fits across distinct tasks, some reject.
    let mut observed_rejection = false;
    for _ in 0..5 {
        let e = Arc::new(Engine::new(Policy::default()).unwrap());
        let scopes: Vec<Scope> = (0..6)
            .map(|i| Scope {
                namespace: format!("tenant-{i}"),
                ..scope()
            })
            .collect();
        for s in &scopes {
            e.register_task(s.clone(), schema()).unwrap();
        }
        let barrier = Arc::new(std::sync::Barrier::new(6));
        let train_set = Arc::new(big_train.clone());
        let handles: Vec<_> = scopes
            .into_iter()
            .map(|s| {
                let (e, barrier, train_set) = (e.clone(), barrier.clone(), train_set.clone());
                std::thread::spawn(move || {
                    barrier.wait();
                    e.fit(&s, 1, &train_set).map(|c| c.id)
                })
            })
            .collect();
        let results: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
        assert!(results.iter().any(|r| r.is_ok()));
        if results.iter().any(|r| r.is_err()) {
            observed_rejection = true;
            break;
        }
    }
    assert!(
        observed_rejection,
        "simultaneous engine fits must reject over 2"
    );
}

#[test]
fn history_full_no_silent_eviction() {
    let e = fresh_engine();
    let c = e.fit(&scope(), 1, &train()).unwrap();
    for generation_no in 1..=128u64 {
        let r = e.evaluate(&scope(), 1, &c.id, &holdout(299)).unwrap();
        assert_eq!(e.approve(&scope(), 1, &c.id, &r.id).unwrap(), generation_no);
    }
    e.set_mode(&scope(), 1, Mode::Serve).unwrap();
    // 129th approval is rejected explicitly; generation 128 still serves
    // and rollback depth is intact (nothing was silently evicted).
    let r = e.evaluate(&scope(), 1, &c.id, &holdout(299)).unwrap();
    assert!(e.approve(&scope(), 1, &c.id, &r.id).is_err());
    match e.decide(&scope(), 1, &fmt_input("INV-1", 1)) {
        Decision::Hit { generation, .. } => assert_eq!(generation, 128),
        d => panic!("expected hit, got {d:?}"),
    }
    assert_eq!(e.rollback(&scope(), 1).unwrap(), 127);
}

#[test]
fn zero_limits_and_export_size_fail_closed() {
    // Candidate storage cap 0 stores nothing.
    let p = Policy {
        limits: Limits {
            max_candidates_per_fit: 0,
            ..Limits::default()
        },
        ..Policy::default()
    };
    let e = Engine::new(p).unwrap();
    e.register_task(scope(), schema()).unwrap();
    assert!(e.fit(&scope(), 1, &train()).is_err());
    assert_eq!(e.stats(&scope(), 1).unwrap().candidates, 0);
    // Export over the artifact byte limit fails instead of truncating.
    let p = Policy {
        limits: Limits {
            max_artifact_bytes: 10,
            ..Limits::default()
        },
        ..Policy::default()
    };
    let e = Engine::new(p).unwrap();
    e.register_task(scope(), schema()).unwrap();
    let c = e.fit(&scope(), 1, &train()).unwrap();
    assert!(e.export_candidate(&scope(), 1, &c.id).is_err());
}

#[test]
fn vm_grammar_version_and_absolute_caps() {
    let mut rule = evil_rule();
    assert!(vm_execute(&rule, "X INV-1 100\n", &Limits::default()).is_some());
    rule.grammar_version = 99;
    assert!(vm_execute(&rule, "X INV-1 100\n", &Limits::default()).is_none());
    // Hand-built unbounded limits are clamped to policy ceilings.
    let huge_limits = Limits {
        max_input_bytes: usize::MAX,
        max_capture_bytes: usize::MAX,
        max_rule_attempts: usize::MAX,
        ..Limits::default()
    };
    let big_input = format!("X {} 100\n", "A".repeat(1_048_577));
    assert!(vm_execute(&evil_rule(), &big_input, &huge_limits).is_none());
    let rules65: Vec<Rule> = (0..65).map(|_| evil_rule()).collect();
    assert_eq!(
        execute_rules(&rules65, "X INV-1 100\n", &huge_limits),
        Err("rule_attempt_budget")
    );
}

#[test]
fn record_shadow_mode_gate_and_fit_output_bytes_counted() {
    let e = fresh_engine();
    // record_shadow outside shadow mode is rejected.
    assert!(
        e.record_shadow(&scope(), 1, None, &out("INV-1", 1))
            .is_err()
    );
    e.set_mode(&scope(), 1, Mode::Shadow).unwrap();
    e.record_shadow(&scope(), 1, None, &out("INV-1", 1))
        .unwrap();
    // Fit byte budget counts outputs: inputs alone fit in 100 bytes,
    // inputs+outputs do not.
    let p = Policy {
        limits: Limits {
            max_retained_bytes: 100,
            ..Limits::default()
        },
        ..Policy::default()
    };
    let e2 = Engine::new(p).unwrap();
    e2.register_task(scope(), schema()).unwrap();
    assert!(e2.fit(&scope(), 1, &train()).is_err());
}

#[test]
fn unicode_literal_layout_trains_and_serves_exactly() {
    let sch = Schema::new(vec![
        ("a".into(), FieldType::String),
        ("b".into(), FieldType::Int),
    ])
    .unwrap();
    let e = Engine::new(Policy::default()).unwrap();
    e.register_task(scope(), sch).unwrap();
    let mk = |a: &str, b: i64| Example {
        input: format!("K {a}é {b}\n"),
        output: [
            ("a".to_string(), Value::String(a.into())),
            ("b".to_string(), Value::Int(b)),
        ]
        .into_iter()
        .collect(),
        label_source: LabelSource::Gold,
        record_id: None,
    };
    let c = e
        .fit(&scope(), 1, &[mk("foo", 1), mk("bar", 2), mk("baz", 3)])
        .unwrap();
    let hold: Vec<Example> = (0..299)
        .map(|i| mk(&format!("h{i}"), 100 + i as i64))
        .collect();
    let r = e.evaluate(&scope(), 1, &c.id, &hold).unwrap();
    e.approve(&scope(), 1, &c.id, &r.id).unwrap();
    e.set_mode(&scope(), 1, Mode::Serve).unwrap();
    assert!(e.decide(&scope(), 1, "K quxé 42\n").is_hit());
    assert!(!e.decide(&scope(), 1, "K quxe 42\n").is_hit());
    assert!(!e.decide(&scope(), 1, "K quxéé 42\n").is_hit());
}

// ---------- ZC-D06/D11: exactly-once stats denominators ----------
#[test]
fn stats_denominators_over_limit_off_mode_kill_switch_exactly_once() {
    let (e, _cand) = approved_engine(); // serve mode, generation 1
    let huge = "A".repeat(65_537);
    // 1 hit + 1 ordinary miss + 1 over-limit miss (was uncounted: ZC-D11).
    assert!(e.decide(&scope(), 1, &fmt_input("INV-1", 1)).is_hit());
    assert!(!e.decide(&scope(), 1, "garbage").is_hit());
    assert_eq!(
        miss_reason(&e.decide(&scope(), 1, &huge)),
        "input_over_limit"
    );
    // explain() never counts, even for over-limit inputs.
    assert_eq!(
        e.explain(&scope(), 1, &huge).reason,
        ExplainReason::InputOverLimit
    );
    assert_eq!(
        e.explain(&scope(), 1, &fmt_input("INV-2", 2)).reason,
        ExplainReason::Hit
    );
    // decide() in off mode is its own bucket, not a serving miss.
    e.set_mode(&scope(), 1, Mode::Off).unwrap();
    assert_eq!(
        miss_reason(&e.decide(&scope(), 1, &fmt_input("INV-1", 1))),
        "mode_not_serve"
    );
    e.set_mode(&scope(), 1, Mode::Serve).unwrap();
    // Kill-switch miss counts as a miss with its named sub-bucket.
    e.engage_kill_switch().unwrap();
    assert_eq!(
        miss_reason(&e.decide(&scope(), 1, &fmt_input("INV-1", 1))),
        "kill_switch"
    );
    e.release_kill_switch();
    let st = e.stats(&scope(), 1).unwrap();
    assert_eq!(st.decisions, 5);
    assert_eq!((st.hits, st.misses, st.decisions_mode_not_serve), (1, 3, 1));
    assert_eq!(
        st.decisions,
        st.hits + st.misses + st.decisions_mode_not_serve
    );
    assert_eq!(st.misses_input_over_limit, 1);
    assert_eq!(st.misses_kill_switch, 1);
    assert_eq!(st.conflicts, 0);
}

#[test]
fn shadow_invalid_outputs_counted_in_denominator_exactly_once() {
    let e = fresh_engine();
    e.set_mode(&scope(), 1, Mode::Shadow).unwrap();
    let local = out("INV-1", 1);
    // agree, disagree, abstain, schema-invalid actual (extra field),
    // schema-invalid local, adapter-invalid: 6 compared, one bucket each.
    e.record_shadow(&scope(), 1, Some(&local), &out("INV-1", 1))
        .unwrap();
    e.record_shadow(&scope(), 1, Some(&local), &out("INV-2", 2))
        .unwrap();
    e.record_shadow(&scope(), 1, None, &out("INV-1", 1))
        .unwrap();
    let mut extra = out("INV-1", 1);
    extra.insert("surprise".to_string(), Value::Int(9));
    e.record_shadow(&scope(), 1, Some(&local), &extra).unwrap();
    e.record_shadow(&scope(), 1, Some(&extra), &out("INV-1", 1))
        .unwrap();
    e.record_shadow_invalid(&scope(), 1).unwrap();
    let st = e.stats(&scope(), 1).unwrap();
    assert_eq!(st.shadow_compared, 6);
    assert_eq!(
        (
            st.shadow_agree,
            st.shadow_disagree,
            st.shadow_abstain,
            st.shadow_invalid
        ),
        (1, 1, 1, 3)
    );
    assert_eq!(
        st.shadow_compared,
        st.shadow_agree + st.shadow_disagree + st.shadow_abstain + st.shadow_invalid
    );
    // Outside shadow mode both record paths error and count nothing.
    e.set_mode(&scope(), 1, Mode::Off).unwrap();
    assert!(
        e.record_shadow(&scope(), 1, None, &out("INV-1", 1))
            .is_err()
    );
    assert!(e.record_shadow_invalid(&scope(), 1).is_err());
    assert_eq!(e.stats(&scope(), 1).unwrap().shadow_compared, 6);
}
