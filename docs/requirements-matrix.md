# Requirements traceability (ZC-CONST-001 rev 1.0)

Candidate: integration commit on top of `084e0aa` (exact SHA in git log;
evidence below produced 2026-12-26 on Linux x86_64, Python 3.12.3,
rustc/cargo 1.101.0, native rebuilt release from this tree).
Full constitution ZC-CONST-001 rev 1.0 (founder-restored on GitHub main,
535 lines) read in full for this reconciliation; ZC/E/L/P/RG definitions
below are from it.
Reviewer: pending independent review. **Release decision: NO-GO** —
preview only, not published, until every RG gate passes with evidence
from the exact release candidate commit.

Status vocabulary (exactly one per row): `PASS` = evidenced at the stated
scope; `PARTIAL` = implemented/evidenced only in part, limits named;
`BLOCKED` = cannot complete without an external input/decision;
`NOT_RUN` = no evidence produced or re-verified in this pass.
A status without an evidence path is not a claim. Synthetic evidence is
labelled synthetic and never counts as real-workload evidence.

Evidence produced at integration (2026-12-26):

- `PYTHONPATH=python python3 -m unittest discover -s tests/python`
  -> **66 tests ran, all passed**. The former 9 expected failures are
  gone: those SDK defects were fixed in `084e0aa` and are now regression
  tests (`test_defect_*`). Bare `python3 -m unittest discover -s
  tests/python` without installing the package (or `PYTHONPATH=python`)
  fails at import with `ModuleNotFoundError: No module named 'zerocall'`
  -- expected for an uninstalled tree, but it means the README build
  sequence (`maturin develop` first) is load-bearing.
- `PYTHONPATH=python python3 benchmarks/run_benchmark.py` (synthetic,
  seed 0, n=10000/phase/family) → invariants OK, exit 0. See ZC-014.
- `cargo fmt --all -- --check` PASS; `cargo clippy --workspace
  --all-targets --locked -- -D warnings` PASS; `cargo test --workspace
  --locked` **60 passed** (49 adversarial + 11 integration), 0 failed.
- `benchmarks/test_real_workload.py`: 15 passed. Real-workload harness
  `--self-test` exit 0, labelled synthetic, RG-03 BLOCKED.
- Synthetic benchmark seed 0 n=10000/family: invariants OK, hit p95
  ~0.0032 ms, miss p95 ~0.0026 ms, 0 failures (stub callback only).
- Wheel rebuild/clean-venv/other platforms: CI-wired, not yet evidenced
  on GitHub for this candidate (macOS maturin-develop venv failure in
  run 51850017059 fixed in CI; awaiting run).
- Re-verified 2026-12-26 (resume run, Linux x86_64, Python 3.12.3,
  maturin 1.17.0) before pushing the complete tree in one commit:
  fmt PASS, clippy `-D warnings` PASS, cargo test 60 passed, cargo
  bench hit p95 0.78us / miss p95 0.55us, `maturin develop --release`
  in a venv, Python 66 + benchmark-harness 15 tests PASS, example
  callback calls 0, real-workload `--self-test`/`--check-dataset`
  PASS (synthetic, RG-03 BLOCKED), synthetic benchmark invariants
  PASS, licence gate PASS (33 packages), wheel
  `zerocall-0.1.0-cp310-abi3-manylinux_2_34_x86_64.whl` 431,736 bytes
  installed into a clean venv outside the tree with all 66 Python
  tests + example PASS there. Root cause of the overnight CI
  failures: GitHub main held an inconsistent intermediate tree (new
  learning/evaluation/registry code without the matching
  `dsl.rs`/`compiler.rs`, plus the old venv-less CI), so it did not
  compile; macOS/Windows jobs were cancelled by fail-fast, not
  independently failing. Also fixed `scripts/measure_rss.py`, which
  still called `evaluate()` without the now-mandatory explicit
  `label_source` (ADR-010) and would have failed CI; after the fix
  it reports peak RSS 13.61 MiB (synthetic, 10k hits/1k misses).
  Windows/macOS/other-CPython evidence remains CI-only until the
  pushed commit's run completes. `cargo audit --deny warnings`
  (cargo-audit 0.23.0, 1691 advisories) initially FAILED: pyo3
  0.24.2 carried RUSTSEC-2026-0176 and RUSTSEC-2026-0177 (patched
  >=0.29.0). Upgraded pyo3 to 0.29.3 (`downcast` -> `cast` in the
  FFI adapter); audit then PASS with zero vulnerabilities/warnings
  over 33 crate dependencies, and the full suite above was re-run
  on the upgraded tree.

## ZC requirements

| ID | Requirement (short) | Status | Evidence (path) | Limits / defects |
|---|---|---|---|---|
| ZC-001 | Rust owns routing/synthesis/compiler/VM/validation/registry/evaluation/limits/metrics | PARTIAL | `crates/zerocall-core/src/` (structure), `python/zerocall/_api.py` (thin facade) | Python facade still owns mode dispatch and shadow/observe bookkeeping (ZC-008 defects there fixed in `084e0aa`). No line-by-line audit in this pass. |
| ZC-002 | Embedded, provider-neutral, no network | PARTIAL | `crates/zerocall-core/Cargo.toml` (deps: serde, serde_json, sha2 only); `tests/python/test_zerocall.py::PrivacyTelemetryTest` (no files written, no raw data in stats) | Dependency/code inspection only; no network-sandbox or binary audit run. |
| ZC-003 | Hit = 0 callback calls, miss = exactly 1 | PASS | `tests/python/test_zerocall.py` (`test_serve_unseen_hit_zero_callback_miss_once`, `test_miss_calls_callback_exactly_once_per_input`, oversized-miss, clear-miss, benchmark hit/miss callback counts) | Python SDK surface, synthetic layouts only. |
| ZC-004 | Learn reusable operations for unseen inputs, never answer caching | PARTIAL | `crates/zerocall-core/src/learning.rs`, `vm.rs`; unseen-value hits in Python tests + synthetic benchmark (3 families × 10k unseen) | Synthetic formats only; one literal-layout rule family. No real-workload generalisation evidence. |
| ZC-005 | Restricted data-only DSL | PARTIAL | `crates/zerocall-core/src/dsl.rs`, `compiler.rs`; import-tamper tests in `tests/python/test_zerocall.py::IsolationLifecycleTest` | Import validation evidenced from Python; DSL validator internals not re-audited in this pass. |
| ZC-006 | Fail closed | PASS | `tests/python/test_zerocall.py::FailClosedTest` (14 layout deviations, i64 bounds, oversized, non-canonical ints all miss); `crates/zerocall-core/tests/integration.rs::misses_fail_closed` (not re-run here) | Python-level evidence at baseline; conflict-abstain evidenced only in Rust test, NOT_RUN here. |
| ZC-007 | Independent gold holdout + explicit promotion, default OFF, ≥299 gold accepted, zero false accepts | PASS | `tests/python/test_zerocall.py::GoldGateTest` (298 rejected, 299 accepted, 299+abstains accepted, 1 false accept rejected, train-overlap/duplicate/empty holdout rejected, teacher propose-only, report↔candidate binding, default mode off; ADR-010: fit defaults teacher, evaluate requires explicit label_source, `LabelProvenanceDxTest`) | Synthetic gold generated from the same layout as training; independence is procedural (no overlap), not distributional. |
| ZC-008 | Callback semantics preserved; exceptions propagate unchanged; bool != int | PARTIAL | Passing Python tests: exception identity + single call in all 4 modes, BaseException propagation, result-identity passthrough, bool rejected in fit and in `Policy(max_input_bytes=True)`, typed `ZeroCallError` from Engine/decide/import/garbage candidate-report, shadow/observe bookkeeping never discards callback result (bool/float/huge-int/None fields, oversized retained input) -- defects fixed in `084e0aa`, now regression tests | Python SDK surface only in this pass; Rust suite NOT_RUN here, pending integration. |
| ZC-009 | Scope/tenant isolation, clear | PARTIAL | `tests/python/test_zerocall.py::IsolationLifecycleTest` (namespace/name/version/schema_version/policy_revision isolation, scope-bound artifact import, clear → miss + exactly-one callback, re-registration clean) | After `clear()`, the old handle's `stats()`/`fit()`/`set_mode()` raise "not found" and `task.mode` is stale (still reports pre-clear mode); fail-closed but inconsistent. Single-process only. |
| ZC-010 | No telemetry; no retention by default | PARTIAL | `PrivacyTelemetryTest` (no files, no raw input/output in `stats()`); observe retains 0 by default, counted when explicitly enabled; `Engine` snapshots `Policy` so post-creation mutation cannot enable retention (fixed `084e0aa`, regression test); README documents export literals | No network audit (see ZC-002). Exported artifacts contain rule literals by design. |
| ZC-011 | Bounded everything | PARTIAL | `crates/zerocall-core/src/policy.rs`; Python tests: exact byte-limit boundary, oversized miss/fit rejection, i64 capture bounds | Only `max_input_bytes` is exposed/tested from Python; other limits (rules, candidates, retained examples, holdout size) not evidenced from the SDK in this pass. |
| ZC-012 | Immutable snapshots, no unsafe in core | PARTIAL | `crates/zerocall-core/src/lib.rs` (`#![forbid(unsafe_code)]`); Python `ConcurrencyTest` (8 threads × 200 hits, 1600/1600, stats consistent) | Snapshot/lock design not re-audited; PyO3 adapter crate is outside the `forbid(unsafe_code)` core. |
| ZC-013 | Tests pass | PARTIAL | Python: 66 ran, all passed (command above; pending integration re-verification). Rust: adversarial/integration suites exist at `084e0aa` | Rust suite NOT_RUN in this pass, so no combined pass claim; final counts pending integration on exact candidate commit. |
| ZC-014 | Honest reproducible benchmarks incl. overhead | PARTIAL | `benchmarks/run_benchmark.py` (synthetic, labelled in output: `kind: synthetic-mechanics-only`, `real_provider_evidence: false`; hit/miss/baseline p50/p95/p99 nearest-rank, callback counts, failures, seed, host, git commit). Run at seed 0, n=10000 (pre-`084e0aa` pass; pending integration re-run): hit p95 ≈ 0.0030 ms, miss p95 ≈ 0.0025 ms, callback-only baseline p95 ≈ 0.0002 ms, 0 failures, hit callbacks 0, miss callbacks 10000/family | Synthetic stub callback only — **no real provider, workload, cost or accuracy evidence; that part is BLOCKED** on a real repetitive workload + provider budget. Committed `benchmarks/results-synthetic.json` predates the current script schema; regenerate with `--json-out` rather than quoting it. |
| ZC-015 | Zero mandatory Python deps; wheel | PARTIAL | `pyproject.toml` (`dependencies = []`, maturin abi3-py310); prebuilt `target/wheels/zerocall-0.1.0-cp310-abi3-manylinux_2_34_x86_64.whl` = 431,736 bytes (2026-12-26 rebuild) | Rebuilt and clean-venv-installed 2026-12-26 (Linux x86_64, Python 3.12); Windows/macOS/other CPython CI-only, NOT_RUN locally. |
| ZC-016 | No unauthorised publishing | PASS | Local git only; README states not published | Process claim; no registry check performed. |
| ZC-017 | Correctness over coverage/speed/size | PARTIAL | Abstention/fail-closed design + `FailClosedTest`; gold gate rejects on any false accept | Design intent evidenced by tests above; not yet evidenced beyond synthetic layouts. |
| ZC-018 | One engine, thin adapters | PARTIAL | Repo structure: `crates/zerocall-core` + `crates/zerocall-python` + `python/zerocall/` | Only one adapter (Python) exists; "across languages" is unproven. Python facade carries mode/bookkeeping logic (see ZC-001). |

## Executable invariants (E01-E11, L01-L12, P01-P06)

Evidence: `crates/zerocall-core/tests/{adversarial,integration}.rs`
(60 Rust tests) + `tests/python/test_zerocall.py` (66) +
`benchmarks/test_real_workload.py` (15), all passing at integration.
PARTIAL = evidenced on synthetic layouts / single platform only.

| ID | Status | Evidence / limits |
|---|---|---|
| E01 OFF once, no retain, original value/error | PASS | Python mode/exception tests |
| E02 OBSERVE no substitute, retention explicit+bounded | PASS | Python observe/privacy tests; global retained cap Rust test |
| E03 SHADOW compare, never serve, no duplicate call | PASS | Python shadow tests, bookkeeping never discards result |
| E04 SERVE approved only, hit callback=0 | PASS | Python+Rust unseen hit tests |
| E05 Miss exactly one callback, finite reason | PASS | Python miss tests; core explain() finite reasons (not yet in Python SDK) |
| E06 Exact keys/types, bool!=int, i64 overflow | PASS | FailClosed + adversarial |
| E07 UTF-8/NUL/CRLF/Unicode/injected/appended, no trim | PARTIAL | Adversarial table; malformed decoding at FFI boundary limited |
| E08 Full-input match, no prefix/partial/overlong | PASS | FailClosed/adversarial |
| E09 Deterministic, same-output tie-break, conflict abstain | PASS | Rust conflict tests |
| E10 Disable/rollback atomic, kill switch | PASS | Rust generation/kill-switch tests; Python disable/rollback |
| E11 Core no callback/network, exceptions preserved | PARTIAL | Deps/code inspection + Python exception identity; no sandbox audit |
| L01 Scope/schema/provenance, >=3 distinct, ambiguous reject | PASS | ADR-010 defaults; Rust learning tests |
| L02 Real synthesis, unseen/changed formats miss reported | PARTIAL | Synthetic families only; no real workload |
| L03 Independent splits, leakage invalid | PARTIAL | Train-hash provenance in artifact v2, imported leakage rejected; grouping by source/time is caller/harness duty |
| L04 Evaluation never activates, full report | PASS | Report fields incl per-rule, evaluator version, generations |
| L05 Gold required, teacher shadow-only | PASS | GoldGate + ADR-010 |
| L06 Zero false accepts, 299/rule-format, any mismatch rejects | PASS | Per-rule 299 Rust test; 298 rejected |
| L07 Empirical bounds, no invented confidence | PASS | error_upper_bound_95 only |
| L08 Approval binds candidate/scope/dataset/evaluator/policy/generation | PASS | Rust approval-binding tests |
| L09 Rollback only prior approved compatible; revalidate on change | PARTIAL | Generation/active binding forces re-evaluate; schema/model revision via scope |
| L10 No silent audit double calls, audit budget 0 default | PARTIAL | max_audit_events=0 enforced; audit sampling not implemented (explicit harness audit only) |
| L11 Import untrusted/inactive/validated, v1 rejected | PASS | Strict persistence + tamper table |
| L12 Cross-tenant separation, clear, no literal leak in diagnostics | PASS | Isolation tests; hashes-only provenance (low-entropy dictionary risk documented) |
| P01 Hot path no network/disk/fit/spawn, miss overhead measured | PARTIAL | Synthetic miss p95 ~0.0026 ms; no allocation profiling |
| P02 Short lock, no callback under lock, concurrency | PARTIAL | Rust+Python concurrency; GIL detach not claimed |
| P03 Limits before allocation, caps, no silent eviction | PASS | Limits-table test exact constitution defaults; fit concurrency 1/task 2/engine |
| P04 Clean import, no keys/GPU/deps/internet | PARTIAL | Linux only evidenced; CI matrix pending run |
| P05 Counters honest, saturating, shadow not saved | PASS | Stats tests; harness accounting tests |
| P06 No unsafe core, FFI malformed no crash | PARTIAL | forbid(unsafe_code); FFI fuzz not run |

## Release gates (RG-01..RG-11, definitions per constitution Art. 9)

| ID | Gate | Status | Evidence / blocker |
|---|---|---|---|
| RG-01 | Accuracy/behavior | PARTIAL | 141 tests pass, zero false accepts synthetic gold; no real gold suite |
| RG-02 | Rust quality | PARTIAL | fmt/clippy/test PASS exact tree; cargo-audit/license CI-wired, local result in handoff |
| RG-03 | >=70% real net reduction | BLOCKED | Harness ready (`benchmarks/real_workload.py`); no real workload/provider budget |
| RG-04 | Hit p95 <1ms | PARTIAL | Synthetic Python hit p95 ~0.0032 ms; reference-host/real workload pending |
| RG-05 | Miss overhead p95 <1ms | PARTIAL | Synthetic miss p95 ~0.0026 ms |
| RG-06 | Wheel <2MiB/platform | PARTIAL | Linux wheel 431,736 B; per-platform CI assert wired, run pending |
| RG-07 | Resources/RSS | PARTIAL | Caps/concurrency/malformed tests pass; RSS script CI-wired, no growth study |
| RG-08 | Clean wheel/CPython/platform | PARTIAL | Linux 3.12 local clean-venv PASS 2026-12-26; CI 3 OS x 3.10-3.13 + clean venv wired, run pending (venv fix for run 51850017059) |
| RG-09 | Security/privacy | PARTIAL | Privacy tests, gitleaks+cargo-audit+license CI gates; local audit per handoff |
| RG-10 | Docs/independent review | BLOCKED | Matrix/ADR-010 updated; independent review pending |
| RG-11 | Namespace/founder GO | BLOCKED | Namespace unverified; no publish GO |

**Release decision: NO-GO.** Preview only until every RG PASS with
exact-commit evidence + founder approval.

## Slice-C addendum (2026-12-26, evidence/defect/DX)

Added by the evidence slice; rows above unchanged (parallel lead owns
core/Python/benchmark edits). Candidate identity at inspection: HEAD
`ca5ef9ca1585fd272925b6d245b470214e509ef5`, working tree **dirty**
(core, Python facade, benchmarks, CI, constitution and this matrix all
modified; `_native.abi3.so` built 2026-12-26 04:27 UTC predates the
facade edits, so runtime evidence in `evidence/` is pinned to file
hashes in `evidence/manifest.json`, not to a clean commit). No status
above is upgraded by this addendum.

- Defect register: `docs/defect-register.md` (ZC-D01..ZC-D11: stale
  handles, shadow pre-callback raise, Python routing, FFI gold
  defaults, matrix vocabulary, strict compare, FFI fuzz, soak,
  baseline, callback semantics, miss explanations/stats denominators).
  Several are PARTIALLY_MITIGATED in the dirty tree, unverified.
- Evidence bundle: `evidence/` (`README.md`, `manifest.json`,
  `release-gates.json`, per-run JSON). Classifications: `measured` /
  `synthetic` / `blocked` / `not_verified`. Synthetic mechanics never
  count as real-workload evidence.
- New runnable checks: `scripts/perf_soak.py` (1M hit ops + 100k miss
  ops at concurrency 1/8/32, RSS, labelled baselines),
  `scripts/security_audit.py` (exit 1 today: FFI gold defaults ZC-D04,
  scope coercion + unwrap ZC-D07; gitleaks NOT_RUN locally),
  `scripts/ffi_fuzz.py` (seeded malformed-input harness; not
  coverage-guided fuzzing).
- Vocabulary defect (ZC-D05): `PARTIAL` above is not a constitutional
  status (Art. 1.5: PASS/FAIL/BLOCKED/NOT_RUN/NOT_APPLICABLE). Until
  rows are rewritten, read every PARTIAL as **not PASS** for gate
  purposes.
- RG-03, RG-10, RG-11 remain BLOCKED. **Release decision: NO-GO.**
