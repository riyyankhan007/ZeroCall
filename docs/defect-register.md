# ZeroCall defect register (ZC-CONST-001 rev 1.0)

Update 2026-12-26 defect-fix candidate (base `51087e8`): D01-D07,D10,D11
fixes implemented with regression tests; local verification Rust 66,
Python 82, benchmarks 28, clippy clean, gitleaks clean. Closure still
requires CI green on the exact pushed candidate (see evidence/release/).
D08 multi-hour soak NOT_VERIFIED (bounded soak only); D09/RG-03 BLOCKED
(no real provider). Original snapshot below retained for history. **Release decision: NO-GO** (RG-03/RG-10/RG-11
BLOCKED, plus open defects below; constitution Art. 1.6/9: no known
defect in released scope).

Status vocabulary: `OPEN` = reproduced or directly inspected, unfixed;
`PARTIALLY_MITIGATED` = fix present in the dirty working tree but
incomplete and/or unverified against a rebuilt native module;
`NOT_VERIFIED` = no evidence either way in this pass. A defect closes
only when its closure test passes on the exact candidate commit and is
recorded in `evidence/` — not when code merely looks fixed.

| ID | Defect | Severity | Status | Constitution |
|---|---|---|---|---|
| ZC-D01 | Stale `Task` handles: mode cache, clear, resurrection after re-register | High | FIXED_LOCAL (incarnation token all methods; CI pending) | E10, L12, ZC-009 |
| ZC-D02 | Shadow with stale/cross-task candidate raises before callback (0 calls) | Critical | FIXED_LOCAL (route() callback exactly once; CI pending) | E03, E05 |
| ZC-D03 | Python owns routing/mode dispatch; two handles diverge | Medium | FIXED_LOCAL (atomic Rust route(); CI pending) | ZC-001, ZC-018 |
| ZC-D04 | FFI `label_source="gold"` defaults bypass ADR-010 | Critical | FIXED_LOCAL (required arg; CI pending) | L05, L08, ZC-007 |
| ZC-D05 | Requirements matrix: non-constitutional status vocab, stale identity | Medium | FIXED_LOCAL (constitutional vocab; CI pending) | Art. 1.5, Art. 11 |
| ZC-D06 | Strict compare gaps: shadow denominators, benchmark `==`, subclasses | High | FIXED_LOCAL (CI pending) | E06, L04, P05 |
| ZC-D07 | FFI fuzz absent; scope coercion, unwrap, allocation-before-limit | High | FIXED_LOCAL (cargo-fuzz + FFI hardening; CI pending) | P03, P06, E07 |
| ZC-D08 | Soak/concurrency evidence thin; GIL-bound, no 32-worker/RSS-growth data | Medium | OPEN (bounded soak only; multi-hour NOT_VERIFIED) | P02, RG-07 |
| ZC-D09 | Baseline inadequate: stub only, stale synthetic results file | High | OPEN (RG-03 BLOCKED, real provider needed) | ZC-014, RG-03/04/05 |
| ZC-D10 | Callback semantics: surrogate/shadow raise pre-callback, kwargs, forged ids | Critical | FIXED_LOCAL (CI pending) | E03, E05, E07, E11 |
| ZC-D11 | Miss explanations incomplete in SDK; stats denominators wrong | Medium | FIXED_LOCAL (explain+kill switch+denominators; CI pending) | E05, P05, Art. 5 |

## ZC-D01 — Stale Task handles

Reproduced (pre-fix `_api.py`, native built 2026-12-26 04:27 UTC):
after `task.clear()`, `task.mode`/`repr` still reported `serve`;
`task.stats()` raised `ZeroCallError: not found: task`; the serve
wrapper correctly missed with exactly one callback. After re-registering
the same scope, the **old handle resurrected**: `old.stats()` returned
the new task's stats and the old wrapper operated on the new task,
because a handle is only a scope dict — no incarnation/generation token
(the Rust core has `incarnation` internally, `registry.rs`, but never
exposes it to Python). Two handles for one scope also diverged:
`t2.set_mode("observe")` left `t.mode == "serve"` while native mode was
`observe`.

Working-tree mitigation seen during inspection (`_cleared` flag,
`mode` re-read from native, `decide`/`explain` return
`stale_task_handle`): incomplete — `stats`/`fit`/`evaluate`/`approve`/
`set_mode`/`disable`/`rollback`/`export`/`import_artifact` have no
`_cleared` guard, so a cleared handle can still act on a re-registered
scope; `stale_task_handle` is a Python-invented reason outside the
core's finite `ExplainReason` set (`types.rs`); native module was not
yet rebuilt, so none of it is verified.

Closure: every `Task` method on a cleared handle fails closed (wrapper:
miss + exactly one callback) even after scope re-registration; mode
never stale; reason codes come from the core finite set; regression
tests for clear→re-register per method.

## ZC-D02 — Shadow stale candidate: callback invoked zero times

Reproduced: shadow mode + `set_shadow_candidate(...)`, then `clear()`;
the wrapper raised `ZeroCallError: not found: task` from
`shadow_decide` **before** calling the callback (callback count stayed
1 from the prior call). E03/E05 require the original callback exactly
once and its result returned; bookkeeping must never discard or prevent
it. Same shape for any `shadow_decide` error (candidate cleared,
mode changed by another handle, scope mismatch).

Closure: shadow wrapper always calls callback exactly once and returns
its result/exception unchanged, whatever shadow bookkeeping does;
regression tests: clear/mode-flip/candidate-swap mid-shadow.

## ZC-D03 — Python routing duplication

`python/zerocall/_api.py` owns mode dispatch (`off/observe/shadow/serve`
branching in `optimize`), shadow candidate state, and (pre-fix) the mode
cache, while `crates/zerocall-core/src/router.rs` is a 2-line re-export.
ZC-001 requires Rust to own routing; the matrix already rates ZC-001
PARTIAL for this. Working-tree change re-reads mode from native on
every wrapper call (extra FFI call per op — measure in
`scripts/perf_soak.py`; also a mode-flip race window between the mode
read and `decide`). Dispatch itself remains in Python.

Closure: routing decision (mode + candidate + snapshot) made atomically
in Rust behind one FFI call, or a founder-approved ADR narrowing ZC-001;
perf evidence that the hot path did not regress.

## ZC-D04 — FFI gold defaults bypass ADR-010

Reproduced via direct `_native` (private module, but shipped in the
wheel): `NativeEngine.fit(scope, examples)` and
`evaluate(scope, id, holdout)` default `label_source="gold"`
(`crates/zerocall-python/src/lib.rs:174,197`). With no gold assertion
anywhere, evaluation returned `meets_default_policy=True` with
`"label_source":"gold"` and `approve()` succeeded (generation 1). The
public SDK enforces ADR-010; the FFI layer silently undoes it for any
caller who touches `_native`. Detected by
`scripts/security_audit.py` check `ffi-gold-default` (FAIL) and
`scripts/ffi_fuzz.py` finding ZC-D04.

Closure: no gold default at any layer (required argument, or teacher
default like `fit` in the SDK); `security_audit.py` and `ffi_fuzz.py`
pass; regression test calling `_native` without `label_source`.

## ZC-D05 — Requirements matrix integrity

`docs/requirements-matrix.md` uses `PARTIAL`, which is not in the
constitution's status vocabulary (PASS/FAIL/BLOCKED/NOT_RUN/
NOT_APPLICABLE, Art. 1.5) — a PARTIAL row can be misread as progress
toward a gate that is in fact not PASS. Candidate identity is prose
("integration commit on top of `084e0aa`") while HEAD is `ca5ef9c` with
a dirty tree; several rows cite evidence "not re-run here" alongside
PASS; test counts (60 Rust / 66 Python / 15 harness) are asserted
without a machine-readable evidence bundle. This slice adds
`evidence/` (manifest + per-run JSON + classification) and a matrix
addendum; rows themselves were not rewritten here to avoid clobbering
the parallel lead's matrix edits.

Closure: every row uses constitutional vocabulary, exact candidate SHA
+ dirty/clean state, evidence path per PASS, reviewer named; PARTIAL
eliminated or founder-approved as a defined sub-status that never
counts toward RG PASS.

## ZC-D06 — Strict-compare gaps

Core evaluation/shadow compare is strict (`BTreeMap` equality after
schema validation, bool rejected at FFI). The gaps are around it:

- Shadow denominators: callback results that are float/bool/extra-key/
  non-dict are silently **not counted** — reproduced: `shadow_compared`
  stayed 0 for all four, so disagreement/invalid-output rates are
  understated (P05 honest denominators). Result is correctly returned
  unchanged; the accounting is wrong.
- Benchmark correctness uses Python `==`
  (`benchmarks/run_benchmark.py` `run_phase`), where `True == 1` and
  `1.0 == 1`; a typed-wrong result would count correct.
- Subclasses accepted as exact types: `IntEnum`/`str` subclass values
  passed `fit` (FFI `extract::<i64/String>`), so "exact types" (E06)
  holds for bool/float but not subclasses. Decide and document.
- Forged handles: any object with a matching `.id` string is accepted
  as a `Candidate` (`_require_id` checks only the id); `Candidate._task`
  is stored but never validated. Core scope checks still apply
  (cross-task evaluate correctly raised `not found: candidate`), so
  this is an API-integrity issue, not yet a scope bypass.

Closure: invalid shadow outputs counted in a named bucket; benchmark
uses strict value+type compare (a `benchmarks/strict_compare.py`
appeared in the dirty tree during inspection — unverified here);
subclass policy tested; handle type/ownership validated.

## ZC-D07 — FFI fuzzing and boundary hardening

No coverage-guided fuzz target exists (no `fuzz/`, no cargo-fuzz/
Atheris in CI); Rust adversarial tests fuzz the VM in-process
(`prop_hit_implies_exact_reconstruction_under_fuzz`) but not the FFI
conversion layer, artifact import via Python, or example conversion.
Boundary defects inspected/reproduced:

- `scope_from` coerces wrong-typed `schema_version`/`policy_revision`
  to `"1"` (`lib.rs:25`) — reproduced: `123`/`None` registered fine.
- `serde_json::to_string(...).unwrap()` at `lib.rs:214,307` — panic
  across PyO3 surfaces as `PanicException`, not a typed error (P06).
- Allocation before limit: `decide`/`import_artifact`/`examples_from`
  fully convert/copy Python strings and example lists before core size
  limits apply (P03); a 2 MB input correctly misses
  `input_over_limit`, but only after FFI conversion. Holdout/example
  count caps are checked in core after the whole list is converted.
- Malformed artifacts themselves fail closed correctly (truncated,
  NaN, duplicate keys, oversized, wrong types all typed errors —
  verified in `scripts/ffi_fuzz.py`).

This slice adds `scripts/ffi_fuzz.py` (seeded malformed-input harness);
it is not a substitute for coverage-guided fuzzing.

Closure: scope coercion and unwrap removed (`security_audit.py` pass);
FFI conversion bounded before allocation or documented with measured
worst case; cargo-fuzz/Atheris target in CI with corpus + seed recorded.

## ZC-D08 — Soak / concurrency evidence

Existing evidence: Python 8 threads × 200 hits; Rust 8 × 500 decide
with lifecycle hammering; RSS script 10k hits/1k misses one-shot. No
32-worker run, no long soak, no RSS-growth-over-time, no registry
update-while-serving at SDK level, and the PyO3 adapter never detaches
from the GIL, so Python-thread scaling is GIL-bound by construction
(P02 detach is "not claimed" in the matrix). This slice adds
`scripts/perf_soak.py` (1M hit ops + 100k miss ops at concurrency
1/8/32, RSS sampling, optional soak loop); results in
`evidence/perf-soak.json` are synthetic mechanics on one host.

Closure: perf/soak evidence on the exact candidate across claimed
platforms, RSS growth bounded over a stated soak duration, GIL/detach
position documented with measurements.

## ZC-D09 — Baseline inadequacy

Constitution Part II §10 requires baselines A–F (direct provider, exact
cache, semantic cache where suitable, manual parser, build-time
extractor, ZeroCall). Current `benchmarks/run_benchmark.py` baseline is
a stub returning a constant dict, run on **miss** inputs, with trivial
correctness — it prices a Python function call, nothing else. No manual
parser, exact-cache, or provider baseline exists in the benchmark;
`benchmarks/results-synthetic.json` predates the current script schema
(no host/seed/miss/baseline fields) and must not be quoted.
`scripts/perf_soak.py` adds labelled stub/manual-parser/exact-cache
latency baselines (synthetic, repeated-pool caveat for cache), which
does not close the provider/real-workload gap: RG-03 remains BLOCKED.

Closure: benchmark baselines per Part II §10 on locked datasets/host,
stale results file regenerated or removed, real-workload RG-03 evidence
or continued BLOCKED with the exact missing input named.

## ZC-D10 — Callback semantics

Verified good: exception identity + single call in all modes,
`BaseException` propagation, result identity passthrough (existing
tests). Defects:

- Lone-surrogate text in serve mode raises `ZeroCallError` from FFI
  UTF-8 conversion **before** the callback (0 calls) — reproduced for
  `"\ud800"` and surrogate-in-layout. E05/E07: malformed input is a
  safe miss → callback exactly once. `decide()` likewise raises
  instead of returning a finite miss reason.
- Shadow pre-callback raise: ZC-D02.
- Wrapper accepts exactly one positional arg; kwargs/extra args raise
  `TypeError` before any mode logic. v0.1 scope is single-text, but the
  failure mode for a wrapped function with defaults/kwargs is
  undocumented in README.
- Recursive callback on miss re-enters `decide` per level (3 nested
  calls → 3 misses counted); no re-entrancy guard or documentation.
  Clear-during-callback is safe in observe/shadow/serve (verified:
  result returned, 1 call).

Closure: malformed-text miss path calls callback exactly once with a
finite reason available; kwargs/re-entrancy behaviour documented and
tested; `ffi_fuzz.py` wrapper-text findings zero.

## ZC-D11 — Miss explanations and stats denominators

Core has finite `ExplainReason` codes and `Engine::explain` (rule id/
version, digest, generation, no stats pollution). Pre-fix Python SDK
exposed neither `explain()` nor the kill switch, and `optimize`
discarded the miss reason entirely — a user could not learn why a call
missed. Working tree adds `Task.explain` (unverified, native not
rebuilt; stale-handle reason invented in Python, see ZC-D01); kill
switch still not exposed in Python. Stats denominators are wrong in
both directions, reproduced: over-limit decide miss **not counted**
(early return in `decide_inner` before stats), while `decide()` in
`off` mode **counts as a miss** — so hit/miss rates from `stats()`
cannot be trusted as serving denominators (P05).

Closure: `explain` + kill switch in SDK backed by core finite reasons;
every decide outcome counted exactly once in a named bucket (or
explain-only paths explicitly excluded and documented); denominator
tests per reason code.

## Update — re-probed after native rebuild (2026-12-26 10:15 UTC)

Native module rebuilt by the parallel lead (`_native.abi3.so` 866,856
bytes, sha256 `6394b961…b7858c5`; `_api.py` sha256 `c6a1acfa…d2657`).
Re-running the same probes against this pair:

- ZC-D01: `mode`/`repr`/`decide`/wrapper after `clear()` now fail
  closed correctly (`mode='off'`, reason `stale_task_handle`, callback
  exactly once); two live handles agree on mode. **Still open:**
  `old.stats()` after scope re-registration returns the new task's
  stats (resurrection via unguarded methods).
- ZC-D02: shadow-after-clear now calls back exactly once. **Still
  open:** shadow with a cross-task candidate raises
  `ZeroCallError: not found: candidate` with callback count 0.
- ZC-D04, ZC-D06 (shadow denominators), ZC-D07 (scope coercion),
  ZC-D10 (surrogate, kwargs), ZC-D11 (stats denominators: over-limit
  miss uncounted, off-mode decide counted; no Python kill switch):
  all reproduced unchanged. `Task.explain()` now exists and returns
  finite reason + rule id/version + digest + generation without
  polluting stats (verified hit and miss).
- Test counts on this pair: Python 68 passed, benchmark harness 28
  passed (`PYTHONPATH=python python3 -m unittest discover ...`).
  Rust suite not run in this slice (parallel lead owns the tree).
