# Requirements traceability (ZC-CONST-001 rev 1.0)

Baseline candidate: `b5bd532` ("ZeroCall v0.1 vertical slice").
Reviewer: pending independent review. **Release decision: NO-GO** —
preview only, not published, until every RG gate passes with evidence
from the exact release candidate commit.

Status vocabulary (exactly one per row): `PASS` = evidenced at the stated
scope; `PARTIAL` = implemented/evidenced only in part, limits named;
`BLOCKED` = cannot complete without an external input/decision;
`NOT_RUN` = no evidence produced or re-verified in this pass.
A status without an evidence path is not a claim. Synthetic evidence is
labelled synthetic and never counts as real-workload evidence.

Evidence produced in the Python/docs pass (2026-12-26, Linux x86_64,
Python 3.12.3, native module prebuilt in-tree):

- `PYTHONPATH=python python3 -m unittest discover -s tests/python -v`
  → **57 tests ran: 48 passed, 9 expected failures, 0 failures/errors.**
  The 9 expected failures encode constitution behaviour for known SDK
  defects (listed under ZC-008/ZC-010 below); the suite is green only
  because those defects are still present. Bare
  `python3 -m unittest discover -s tests/python` without installing the
  package (or `PYTHONPATH=python`) fails at import with
  `ModuleNotFoundError: No module named 'zerocall'` — expected for an
  uninstalled tree, but it means the README build sequence
  (`maturin develop` first) is load-bearing.
- `PYTHONPATH=python python3 benchmarks/run_benchmark.py` (synthetic,
  seed 0, n=10000/phase/family) → invariants OK, exit 0. See ZC-014.
- Rust test suite, fmt/clippy, `cargo audit`, wheel rebuild and clean-venv
  install were **not re-run in this pass**; rows depending on them say so
  instead of inheriting earlier claims.

## ZC requirements

| ID | Requirement (short) | Status | Evidence (path) | Limits / defects |
|---|---|---|---|---|
| ZC-001 | Rust owns routing/synthesis/compiler/VM/validation/registry/evaluation/limits/metrics | PARTIAL | `crates/zerocall-core/src/` (structure), `python/zerocall/_api.py` (thin facade) | Python facade still owns mode dispatch and shadow/observe bookkeeping, which is where the ZC-008 defects live. No line-by-line audit in this pass. |
| ZC-002 | Embedded, provider-neutral, no network | PARTIAL | `crates/zerocall-core/Cargo.toml` (deps: serde, serde_json, sha2 only); `tests/python/test_zerocall.py::PrivacyTelemetryTest` (no files written, no raw data in stats) | Dependency/code inspection only; no network-sandbox or binary audit run. |
| ZC-003 | Hit = 0 callback calls, miss = exactly 1 | PASS | `tests/python/test_zerocall.py` (`test_serve_unseen_hit_zero_callback_miss_once`, `test_miss_calls_callback_exactly_once_per_input`, oversized-miss, clear-miss, benchmark hit/miss callback counts) | Python SDK surface, synthetic layouts only. |
| ZC-004 | Learn reusable operations for unseen inputs, never answer caching | PARTIAL | `crates/zerocall-core/src/learning.rs`, `vm.rs`; unseen-value hits in Python tests + synthetic benchmark (3 families × 10k unseen) | Synthetic formats only; one literal-layout rule family. No real-workload generalisation evidence. |
| ZC-005 | Restricted data-only DSL | PARTIAL | `crates/zerocall-core/src/dsl.rs`, `compiler.rs`; import-tamper tests in `tests/python/test_zerocall.py::IsolationLifecycleTest` | Import validation evidenced from Python; DSL validator internals not re-audited in this pass. |
| ZC-006 | Fail closed | PASS | `tests/python/test_zerocall.py::FailClosedTest` (14 layout deviations, i64 bounds, oversized, non-canonical ints all miss); `crates/zerocall-core/tests/integration.rs::misses_fail_closed` (not re-run here) | Python-level evidence at baseline; conflict-abstain evidenced only in Rust test, NOT_RUN here. |
| ZC-007 | Independent gold holdout + explicit promotion, default OFF, ≥299 gold accepted, zero false accepts | PASS | `tests/python/test_zerocall.py::GoldGateTest` (298 rejected, 299 accepted, 299+abstains accepted, 1 false accept rejected, train-overlap/duplicate/empty holdout rejected, teacher propose-only, report↔candidate binding, default mode off) | Synthetic gold generated from the same layout as training; independence is procedural (no overlap), not distributional. |
| ZC-008 | Callback semantics preserved; exceptions propagate unchanged; bool != int | PARTIAL | Passing: exception identity + single call in all 4 modes, BaseException propagation, result-identity passthrough, bool rejected in fit. Failing (expected-failure tests): shadow/observe bookkeeping raises `ZeroCallError` **after** the callback ran for bool/float/huge-int/None field values and for oversized retained inputs, discarding the callback result; `Policy(max_input_bytes=True)` accepted; `Engine` leaks raw `ValueError`/`OverflowError`; `decide`/`import_artifact` leak PyO3 `TypeError`; garbage candidate/report leaks `AttributeError` | Defects are in `python/zerocall/_api.py` / `_types.py`; not fixed in this pass (report-only scope). A caller retrying after the post-callback raise would invoke the provider twice. |
| ZC-009 | Scope/tenant isolation, clear | PARTIAL | `tests/python/test_zerocall.py::IsolationLifecycleTest` (namespace/name/version/schema_version/policy_revision isolation, scope-bound artifact import, clear → miss + exactly-one callback, re-registration clean) | After `clear()`, the old handle's `stats()`/`fit()`/`set_mode()` raise "not found" and `task.mode` is stale (still reports pre-clear mode); fail-closed but inconsistent. Single-process only. |
| ZC-010 | No telemetry; no retention by default | PARTIAL | `PrivacyTelemetryTest` (no files, no raw input/output in `stats()`); observe retains 0 by default, counted when explicitly enabled | Defect: mutating the caller's `Policy.retain_observed` to `True` after `Engine` creation silently enables raw retention (expected-failure test). No network audit (see ZC-002). Exported artifacts contain rule literals by design — documented in `Task.export` docstring, not in README until this pass. |
| ZC-011 | Bounded everything | PARTIAL | `crates/zerocall-core/src/policy.rs`; Python tests: exact byte-limit boundary, oversized miss/fit rejection, i64 capture bounds | Only `max_input_bytes` is exposed/tested from Python; other limits (rules, candidates, retained examples, holdout size) not evidenced from the SDK in this pass. |
| ZC-012 | Immutable snapshots, no unsafe in core | PARTIAL | `crates/zerocall-core/src/lib.rs` (`#![forbid(unsafe_code)]`); Python `ConcurrencyTest` (8 threads × 200 hits, 1600/1600, stats consistent) | Snapshot/lock design not re-audited; PyO3 adapter crate is outside the `forbid(unsafe_code)` core. |
| ZC-013 | Tests pass | PARTIAL | Python: 57 ran, 48 pass, 9 expected failures (command above). Rust: 11 integration tests existed at `b5bd532` in `crates/zerocall-core/tests/integration.rs` | Rust suite NOT_RUN in this pass, so no combined pass claim. 9 expected failures = known defects, not coverage. |
| ZC-014 | Honest reproducible benchmarks incl. overhead | PARTIAL | `benchmarks/run_benchmark.py` (synthetic, labelled in output: `kind: synthetic-mechanics-only`, `real_provider_evidence: false`; hit/miss/baseline p50/p95/p99 nearest-rank, callback counts, failures, seed, host, git commit). Run at seed 0, n=10000: hit p95 ≈ 0.0030 ms, miss p95 ≈ 0.0025 ms, callback-only baseline p95 ≈ 0.0002 ms, 0 failures, hit callbacks 0, miss callbacks 10000/family | Synthetic stub callback only — **no real provider, workload, cost or accuracy evidence; that part is BLOCKED** on a real repetitive workload + provider budget. Committed `benchmarks/results-synthetic.json` predates the current script schema; regenerate with `--json-out` rather than quoting it. |
| ZC-015 | Zero mandatory Python deps; wheel | PARTIAL | `pyproject.toml` (`dependencies = []`, maturin abi3-py310); prebuilt `target/wheels/zerocall-0.1.0-cp310-abi3-manylinux_2_34_x86_64.whl` = 410,961 bytes | Wheel not rebuilt or clean-venv-installed in this pass (earlier claim unverified here). Linux x86_64 only; Windows/macOS/other CPython NOT_RUN. |
| ZC-016 | No unauthorised publishing | PASS | Local git only; README states not published | Process claim; no registry check performed. |
| ZC-017 | Correctness over coverage/speed/size | PARTIAL | Abstention/fail-closed design + `FailClosedTest`; gold gate rejects on any false accept | Design intent evidenced by tests above; ZC-008 defects show semantics are not yet fully protected. |
| ZC-018 | One engine, thin adapters | PARTIAL | Repo structure: `crates/zerocall-core` + `crates/zerocall-python` + `python/zerocall/` | Only one adapter (Python) exists; "across languages" is unproven. Python facade carries mode/bookkeeping logic (see ZC-001). |

IDs ZC-008 and ZC-013 appear in this matrix but are only summarised, not
spelled out, in the in-repo `ZeroCall-CONSTITUTION.md`; likewise there are
**no E-, L- or P-series requirement IDs anywhere in this repository**
(checked: constitution, docs, ADRs, README). E/L/P status is therefore
`NOT_RUN` — absent from the repo, not silently passed. If the full
constitution defines them, they need rows here with evidence before any
release claim.

## Release gates (RG-01..RG-11)

Gate definitions are not in the in-repo constitution file (only
"RG-01..RG-11 must all PASS with evidence from exact candidate commit;
otherwise NO-GO"), so definitions are not invented here. Statuses below
reflect evidence available in-repo / produced in this pass; earlier
un-evidenced claims were downgraded to `NOT_RUN` rather than carried.

| ID | Status | Evidence / blocker |
|---|---|---|
| RG-01 | PARTIAL | Synthetic gold only (`GoldGateTest`, benchmark); no real gold holdout. |
| RG-02 | NOT_RUN | fmt/clippy/cargo-test/`cargo audit` not run in this pass; no evidence artifact in repo. |
| RG-03 | BLOCKED | No real repetitive workload or provider budget; synthetic benchmark is not a substitute (ZC-014). |
| RG-04 | PARTIAL | Synthetic local latency only: hit p95 ≈ 0.0030 ms (Python, n=10000/family, seed 0). No real-provider comparison. |
| RG-05 | PARTIAL | Synthetic correctness only: 10000/10000 correct per family/phase, 0 failures. |
| RG-06 | PARTIAL | Prebuilt Linux wheel 410,961 bytes (< 2 MiB); not rebuilt in this pass, other platforms NOT_RUN. |
| RG-07 | NOT_RUN | No definition or evidence in repo. |
| RG-08 | PARTIAL | Linux x86_64 / Python 3.12 only; Windows, macOS, other CPython versions NOT_RUN. |
| RG-09 | NOT_RUN | No dependency audit or secret scan run in this pass. |
| RG-10 | BLOCKED | Independent review pending. |
| RG-11 | BLOCKED | Namespace/trademark unverified; no founder publish GO. |

**Release decision: NO-GO.** Preview only. Known SDK defects (ZC-008,
ZC-009, ZC-010) are encoded as expected-failure tests in
`tests/python/test_zerocall.py`; each must become a passing test, and
every RG row must reach PASS with exact-commit evidence, before release.
