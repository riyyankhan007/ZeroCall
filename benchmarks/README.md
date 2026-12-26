# ZeroCall benchmarks

Two different things live here. Do not mix them up:

| Script | Data | Callback | Evidence value |
|---|---|---|---|
| `run_benchmark.py` | generated (synthetic) | local stub | mechanics only (hit = 0 calls, miss = 1, local latency). **Not** provider savings/accuracy evidence. |
| `real_workload.py --self-test` | generated (synthetic) | in-process stub | harness smoke test. **Not** real evidence; RG-03 stays BLOCKED. |
| `real_workload.py` (real mode) | **your** dataset | **your** function | user-attested real-workload measurement. Still not independently verified; RG-03 needs founder/independent review. |
| `workloads/run_workloads.py` | generated (synthetic, 3 families x 10k unseen) | deterministic parser simulating a provider | mechanics only: exact-cache vs handwritten-regex vs ZeroCall coverage/accounting. **Not** provider evidence; RG-03 BLOCKED. |

Correctness counting everywhere in this directory is strict and
schema-aware (`strict_compare.py`): `bool != int`, `float != int`
(`1.0 != 1`), missing field != null, extra fields and nested values
exact. Python `==` is never used to count a result correct, because
`True == 1` would hide a wrong-typed false accept.

Release status is **NO-GO** (preview, not published) until every RG gate
passes with evidence from the exact candidate commit. In particular
**RG-03 (≥70% real net call reduction) is BLOCKED** without a real
repetitive workload and a provider budget. No synthetic number in this
directory counts toward it.

## Real-workload harness

`real_workload.py` itself makes **no network calls** and imports no
provider SDK. It loads a callback you name (`module:callable` or
`path/to/file.py:callable`) — that executes your code, exactly as importing
it in your own app would, and your callback may incur real provider cost.
Only point it at code you trust.

### Dataset format (JSONL)

One JSON object per line; file order is preserved within each split
(deterministic, never shuffled):

```json
{"input": "Invoice: INV-1001\nAmount paise: 45000\n", "expected": {"invoice_id": "INV-1001", "amount_paise": 45000}, "split": "train"}
{"input": "...", "expected": {"invoice_id": "...", "amount_paise": 0}, "split": "holdout"}
{"input": "...", "expected": {"invoice_id": "...", "amount_paise": 0}, "split": "live"}
```

Rules enforced before any callback is loaded:

- `split` is `train` (≥3), `holdout` (≥1; approval needs ≥299 gold
  accepted, zero false accepts) or `live` (≥1). Exact duplicate inputs
  anywhere are rejected, so splits are structurally independent.
- `expected` must match the schema exactly: `string`/`int` fields only
  (bool is not int, ints must fit i64). Pass `--schema-json` /
  `--schema-file`, or omit both to infer from the first record.
- Optional keys: `id` (unique short string), `label_source`
  (`gold`/`teacher`, train/holdout only; holdout must be gold — teacher
  labels can propose/shadow but never approve). Unknown keys are rejected
  so stray PII fields cannot ride along. Records marked
  `"synthetic": true` are rejected in real mode.
- Bounds (all adjustable only via explicit flags): file ≤64 MiB,
  ≤100,000 records, line ≤1 MiB, input ≤65,536 bytes by default.

`fixtures/real_workload_tiny.jsonl` + `fixtures/invoice_schema.json` show
the format. The fixture holdout has 3 records, so it can **never** be
approved — it is a format example, not evidence. `fixtures/stub_callback.py`
shows the callback shape; real mode refuses to load callbacks from
`fixtures/`, so a stub cannot be passed off as a provider.

### Commands

Validate a dataset only (no callback loaded or called):

```bash
python benchmarks/real_workload.py --check-dataset \
  --dataset benchmarks/fixtures/real_workload_tiny.jsonl \
  --schema-file benchmarks/fixtures/invoice_schema.json
```

Synthetic harness smoke test (stub callback, generated 3/299/100 data;
needs an installed/built `zerocall`):

```bash
python benchmarks/real_workload.py --self-test
```

Real measurement (all guards are mandatory):

```bash
python benchmarks/real_workload.py \
  --dataset /path/to/your-workload.jsonl \
  --schema-file /path/to/schema.json \
  --callback your_module:your_existing_function \
  --i-understand-real-data \
  --workload-description "what this traffic is" \
  --provider-description "what the callback calls" \
  --candidate-commit <exact-candidate-sha> \
  --shadow-count 200 --audit-count 50 \
  --declared-label-calls 1200 \
  --max-callback-calls 10000 \
  --json-out report.json
```

- `--i-understand-real-data` attests the dataset is a real workload and
  the callback is your real function. Without it the harness refuses to
  run; synthetic data belongs in `--self-test` / `run_benchmark.py`.
- `--max-callback-calls` is your provider budget cap. It must cover the
  worst case (`live records + audit re-checks`) or the run is refused
  before any call, so a measurement never stops half-way after incurring
  partial cost. The counting wrapper also hard-stops at the cap.
- `--declared-label-calls` is the provider calls you spent obtaining
  train+holdout labels. Fit/evaluate invoke the callback zero times, but
  label acquisition is real cost: if you do not declare it, the report
  says `NOT_DECLARED` and RG-03 cannot reach the threshold-met state.
- Descriptions are recorded verbatim in the report — **no secrets, keys
  or customer data in them**.
- `--callback-timeout-seconds` (Unix, main thread, SIGALRM) is off by
  default. A timed-out call may still have cost money and is counted as a
  failure; it is never retried.

### What is measured

Phases, in order: **fit** (train) → **evaluate** (gold holdout) →
optional **shadow** (first `--shadow-count` live records; callback always
called, local output only compared, never served) → **approve** (only if
the gold gate is met; otherwise serve is not run and no net figure is
claimed) → **serve** (remaining live records; hit = 0 callback calls,
miss = exactly 1) → optional **audit** (direct callback re-check of the
first `--audit-count` served hits).

The report (stdout JSON, optionally `--json-out`) contains counts,
SHA-256 hashes, latencies and exception **type names** only — never raw
inputs, expected values, callback outputs or exception messages. Hashes
of low-entropy inputs can still be confirmed by guessing, so treat
reports as sensitive. Included: per-phase callback counts, correctness
vs `expected` (incorrect served hits = false accepts, reported
prominently), failures by category with truncated input hashes,
p50/p95/p99 (nearest-rank) for hit / miss / callback latency, engine
stats, and the accounting below. No warmup calls are made (they would
incur real cost), so first-call effects are included in latencies.

### Accounting (net calls saved)

```
baseline  = live records                     (1 callback call each, no ZeroCall)
actual    = shadow calls + serve miss calls + audit calls
net saved = baseline - actual = serve hits - audit calls
net %     = 100 * net saved / baseline
```

Shadow records are part of the live set and save nothing while shadowing;
audit re-checks are extra calls beyond baseline and are subtracted. A
second figure additionally subtracts `--declared-label-calls`. RG-03
requires **≥70%** on the stricter figure with zero false accepts and zero
failures — and even then this harness only reports
`MEASURED_THRESHOLD_MET_PENDING_INDEPENDENT_REVIEW`, never PASS, because
it cannot verify dataset representativeness or provider billing.

### Exit codes

`0` approved and measured cleanly · `1` invariant violation, false accept
or measurement failure (report still printed) · `2` usage/dataset/schema/
callback error (no callback called) · `3` approval blocked, serve not run.

### Harness tests

```bash
python -m unittest discover -s benchmarks -p 'test_*.py' -v
```

These use a fake engine and synthetic data to test accounting, guards and
report privacy. They are not workload evidence.

## Synthetic benchmark

```bash
PYTHONPATH=python python3 benchmarks/run_benchmark.py [--n 10000] [--seed 0]
```

(Or install the wheel / `maturin develop` in a venv and drop `PYTHONPATH`.)
Output is labelled `kind: synthetic-mechanics-only`,
`real_provider_evidence: false`. `results-synthetic.json` is an older
synthetic snapshot; regenerate with `--json-out` rather than quoting it.
