# ZeroCall

> **DISCONTINUED — 26 December 2026.** ZeroCall was an experimental research prototype, not a released product. Development, benchmarking for release, and publication are stopped. Stable-format and drift experiments did not demonstrate a material advantage over simpler handwritten extraction patterns, and the real-workload release gate remains blocked. The repository is retained as a historical record, not recommended for production use.
>
> **Final results and lessons:** [Project closeout](docs/PROJECT-CLOSEOUT.md). Active development has moved to [SpringBurst](https://github.com/riyyankhan007/springburst).

## Historical product description

Embedded adaptive inference-elimination engine: Rust core, thin Python SDK.
ZeroCall learns deterministic extraction rules from labeled examples, validates
them on an independent gold holdout, and — only after explicit approval —
computes new outputs locally for unseen inputs in the learned format.
Unsupported or ambiguous inputs fail closed to your original function, called
exactly once. No server, no telemetry, no network calls in the Rust core,
zero mandatory Python dependencies.

Historical status: unreleased v0.1 prototype. Final decision: **NO-GO**. See [project closeout](docs/PROJECT-CLOSEOUT.md) and the historical `docs/requirements-matrix.md`.

## Example

```python
from zerocall import Engine, Schema, Policy

engine = Engine(policy=Policy(mode="off"))
task = engine.task(namespace="billing-demo", name="extract_invoice", version="1",
                   schema=Schema({"invoice_id": "string", "amount_paise": "int"}))

@task.optimize
def extract_invoice(text: str) -> dict:
    return my_existing_llm_function(text)   # your callback, unchanged

candidate = task.fit(train_examples, label_source="gold")   # >=3 distinct labeled examples
report = task.evaluate(candidate, gold_holdout, label_source="gold")  # independent, no train overlap
task.approve(candidate, report)  # requires >=299 gold accepted, zero false accepts
task.set_mode("serve")
result = extract_invoice("Invoice: INV-9042\nAmount paise: 75600\n")
# -> {"invoice_id": "INV-9042", "amount_paise": 75600}, callback not invoked
print(task.stats())
```

## Modes

- `off` (default): callback only, nothing retained.
- `observe`: callback only; raw retention only with `Policy(retain_observed=True)`, bounded.
- `shadow`: candidate computed and compared, callback result returned.
- `serve`: approved rule hits return locally (zero callback calls); misses call back exactly once.

In every mode the callback result/exception is returned unchanged and the
callback runs exactly once, except a serve hit (zero times). Shadow or
observe bookkeeping failures never discard the result or force a retry.
The wrapped function takes a single text argument (positional or
`text=...`); extra arguments raise `TypeError` before any callback call.

## Stats, explain, kill switch

`task.stats()` counters have exactly-once denominators (no raw text or
outputs): `decisions == hits + misses + decisions_mode_not_serve`.
Over-limit and kill-switch misses are inside `misses`, with named
sub-buckets `misses_input_over_limit` / `misses_kill_switch` (already
included, like `conflicts` — do not add them again). `decide()` in
off/observe/shadow mode lands in `decisions_mode_not_serve`, not
`misses`. Shadow: `shadow_compared == shadow_agree + shadow_disagree +
shadow_abstain + shadow_invalid`; a callback result that is not an exact
schema-conforming dict (wrong/missing/extra fields, bool/float/subclass
values, non-dict) counts as `shadow_invalid`, never silently dropped.

`task.explain(text)` is the non-counting "why?" look: finite
`reason_code`, rule id/version, candidate digest and generation, in any
mode, without invoking the callback or polluting stats. `task.decide(text)`
is the counting low-level decision.

Emergency stop: `engine.engage_kill_switch()` stops all serving in every
scope, clears active snapshots, and blocks approve/rollback while
engaged; wrapped callbacks still run exactly once.
`engine.release_kill_switch()` does **not** resume serving — call
`task.rollback()` (or re-approve) per task. `engine.kill_switch_engaged`
reports the state.

`Candidate`/`Report` are read-only handles minted by
`fit()`/`import_artifact()`/`evaluate()` for one task (same engine +
scope). Forged, lookalike, subclass, cross-task and cross-engine handles
are rejected with `ZeroCallError`; pass the exact object you were given.

## Label provenance

Unlabeled data never silently becomes gold (see `docs/adr/ADR-010.md`):
`fit()` defaults to `label_source="teacher"` (model/provider labels;
propose/shadow only, can never approve serving), and `evaluate()` requires
an explicit `label_source` — `"gold"` asserts independently verified labels
and is the only source whose report can approve, `"teacher"` is diagnostic
only. `candidate.label_source` / `report.label_source` show the recorded
provenance. Callback results are always returned unchanged in
off/observe/shadow (bookkeeping failures never discard them), and `Engine`
snapshots its `Policy`, so mutating the caller's object afterwards —
including `retain_observed` — has no effect.

## Scope and limits (v0.1)

Pure synchronous single-text-input to fixed schema of `string` (ASCII token)
and `int` (canonical i64) fields. Full-input literal-layout rules only;
formatting changes miss safely. No decimals/nesting/arrays/OCR/async/chat.
Approval threshold: 299 independent gold accepted holdout cases with zero
false accepts (1% error budget, one-sided 95% bound). Teacher labels can
propose/shadow but never approve serving. Imported artifacts start inactive
and are bound to the exporting task's scope; exported artifacts contain the
learned rule literals, which may be sensitive — handle them accordingly.
`task.clear()` removes the task: the old handle then always misses (callback
called exactly once) and the scope can be re-registered fresh. Handles carry
a Rust incarnation token validated on every call, so a stale handle can
never act on or serve from a re-registered scope. Only a single exact-`str`
positional argument is routable: calls with kwargs/extra arguments,
str-subclass text, lone surrogates or over-limit text pass through to the
callback exactly once with their original arguments. Exact builtin types
only at the boundary — subclasses of `str`/`int`/`dict`/`list`/`tuple`
(including `bool`-as-int and `IntEnum`) are rejected by low-level methods,
never coerced.

## Historical build instructions (for research reproduction only)

```bash
cargo test --workspace
pip install maturin
maturin develop --release
python -m unittest discover -s tests/python -v
```

If the native module is already built in-tree (`python/zerocall/_native*.so`)
but the package is not installed, run the Python tests and the synthetic
benchmark with `PYTHONPATH=python` instead; without it they fail at import.
The benchmark (`benchmarks/run_benchmark.py`) is synthetic mechanics only —
a local stub callback on generated inputs — and is not evidence of real
provider savings, latency, or accuracy.

## Historical local checks, evidence and troubleshooting

Everything below is local and offline; nothing publishes or phones home.
Release is **NO-GO** until every RG gate in `docs/requirements-matrix.md`
passes on the exact candidate commit (RG-03 real-workload reduction,
RG-10 independent review and RG-11 namespace/founder approval remained
BLOCKED at discontinuation). No further release work is authorized. Known defects are tracked in `docs/defect-register.md`
— check it before trusting a behaviour not covered by tests.

```bash
# Tests (installed package, or PYTHONPATH=python with _native built in-tree)
PYTHONPATH=python python3 -m unittest discover -s tests/python -v

# Perf/soak mechanics: 1M hit ops + 100k miss ops at concurrency 1/8/32,
# RSS sampling, stub/manual-parser/exact-cache latency baselines.
# Synthetic only -- not provider latency/cost evidence.
PYTHONPATH=python python3 scripts/perf_soak.py --json-out evidence/perf-soak.json

# Security checks: unsafe/surface scan, FFI gold-default and scope
# coercion, secret patterns, licenses, cargo-audit (offline DB).
# Exit 1 = an open defect (see register); exit 2 = a check could not run.
python3 scripts/security_audit.py --json-out evidence/security-audit.json

# Malformed-input harness through the SDK + labelled _native probes.
PYTHONPATH=python python3 scripts/ffi_fuzz.py --json-out evidence/ffi-fuzz.json

# Synthetic benchmark + RSS (mechanics only, labelled in output)
PYTHONPATH=python python3 benchmarks/run_benchmark.py --json-out /tmp/bench.json
PYTHONPATH=python python3 scripts/measure_rss.py
scripts/audit.sh            # cargo-audit + licenses + gitleaks (pinned)
```

Evidence lives in `evidence/` with an honest classification per item:
`measured` (executed/inspected on this tree), `synthetic` (generated
workload, mechanics only), `blocked` (external input missing),
`not_verified` (claimed elsewhere, not re-run). Start at
`evidence/README.md` / `evidence/manifest.json`; never quote a number
without its classification and candidate identity.

Troubleshooting:

- `ModuleNotFoundError: No module named 'zerocall'` — the package is
  not installed. Run `maturin develop --release` inside an active venv,
  or prefix commands with `PYTHONPATH=python` if
  `python/zerocall/_native*.so` is already built. If the Python facade
  and `_native` are from different revisions you will get
  `AttributeError` on native methods — rebuild the native module; do
  not mix revisions.
- `evaluate() requires an explicit label_source` — by design (ADR-010).
  Pass `"gold"` only for independently verified labels; `"teacher"`
  can propose/shadow but can never approve serving. Never call the
  private `zerocall._native` module directly to bypass this.
- "Why did it miss?" — `task.explain(text)` returns a finite
  `reason_code` (`no_rule_match`, `input_over_limit`, `mode_not_serve`,
  `kill_switch`, …) plus rule id/version/digest/generation, without
  invoking your callback or counting toward stats. `task.decide(text)`
  is the counting version (see Stats above for the denominators).
- `invalid candidate/report` — handles are bound to the task that minted
  them; use the exact `Candidate`/`Report` from that task's
  `fit()`/`evaluate()`, not a copy, lookalike or another task's handle.
- Serving stopped everywhere — check `engine.kill_switch_engaged`;
  after releasing it, `task.rollback()` per task to resume.
- After `task.clear()` (or exiting the `with` block) do not reuse the
  handle, even if you re-register the same scope — create a fresh
  `Engine.task(...)`. Stale-handle behaviour is defect ZC-D01.
- Approval refused below 299 gold accepted / on any false accept is
  the constitutional gate working, not a bug: gather more independent
  gold holdout, or stay in shadow.

License: Apache-2.0. See `ZeroCall-CONSTITUTION.md` (ZC-CONST-001).
