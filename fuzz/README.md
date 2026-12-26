# ZeroCall fuzz targets (cargo-fuzz / libFuzzer)

Coverage-guided fuzzing for the three untrusted-input surfaces.
Requires a nightly toolchain and `cargo install cargo-fuzz`
(CI: the `fuzz` job in `.github/workflows/ci.yml`, bounded runs).

| Target | Surface | Invariants |
|---|---|---|
| `vm_execute` | `vm::execute`/`execute_rules` with arbitrary rule JSON + input | no panic; execute/execute_rules agree; captures are exact input substrings, canonical ints |
| `import_artifact` | `Engine::import_artifact` with arbitrary bytes | no panic; success implies inactive (decide misses) and export/re-import digest round-trip |
| `dsl_validate` | Rule/Candidate JSON + train-hash lists | no panic; identity-valid candidates have canonical provenance; valid rules execute safely |

Seed corpora live in `corpus/<target>/` (including one fully valid
exported artifact for `import_artifact`, scope
`billing/extract_invoice/1`). Crashes land in `artifacts/<target>/`
(gitignored); a crash is a defect -- add the minimized input to the
corpus and a regression test before closing it.

Run locally:

    cargo +nightly fuzz run vm_execute -- -max_total_time=120
    cargo +nightly fuzz run import_artifact -- -max_total_time=120
    cargo +nightly fuzz run dsl_validate -- -max_total_time=120
