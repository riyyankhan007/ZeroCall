# ZeroCall evidence bundle

Honest evidence for ZC-CONST-001 rev 1.0. **Release decision: NO-GO**
(RG-03/RG-10/RG-11 BLOCKED, RG-09 FAIL, rest not PASS — see
`release-gates.json`). Nothing here is published; no number may be
quoted without its classification and candidate identity.

## Classification vocabulary

| Classification | Meaning |
|---|---|
| `measured` | Executed or inspected on this tree/host; result recorded verbatim, including failures |
| `synthetic` | Generated workload / stub callback. Mechanics only — never real-provider latency, cost, accuracy, or inference-reduction evidence |
| `blocked` | Cannot complete without an external input/decision; the blocker is named exactly |
| `not_verified` | Claimed elsewhere, stale, or not re-run in this slice. Not a pass |

Gate statuses use the constitution vocabulary only
(PASS/FAIL/BLOCKED/NOT_RUN/NOT_APPLICABLE). `PARTIAL` in
`docs/requirements-matrix.md` is defect ZC-D05 — read it as not PASS.

## Candidate identity

`manifest.json` pins git HEAD, the dirty-path list, and SHA-256 of the
key source/native files at capture time. The tree was being edited by a
parallel lead during capture, so this bundle evidences **those hashes**,
not a clean commit. Re-run everything on the exact release candidate
before any gate is claimed PASS. The wheel under `target/wheels/`
predates the rebuilt native module and is stale for this tree.

## Contents

| File | Classification | What it is |
|---|---|---|
| `manifest.json` | measured | Index: candidate, host, commands, exit codes, summaries, limits |
| `release-gates.json` | measured/blocked | RG-01..RG-11 status with evidence/blocker per gate |
| `perf-soak.json` | synthetic | 1M hit + 100k miss ops at concurrency 1/8/32, 10 s soak, RSS, stub/manual-parser/exact-cache baselines (`scripts/perf_soak.py`) |
| `security-audit.json` | measured | Static/supply-chain checks (`scripts/security_audit.py`); FAIL today — open defects ZC-D04/ZC-D07, gitleaks not_run |
| `ffi-fuzz.json` | synthetic | Seeded malformed-input harness (`scripts/ffi_fuzz.py`); findings ZC-D04/D07/D10; not coverage-guided fuzzing |
| `synthetic-benchmark.json` | synthetic | 3 families × 10k hit/miss, stub baseline (`benchmarks/run_benchmark.py`) |
| `rss.json` | synthetic | One-shot RSS (`scripts/measure_rss.py`) |

Defects: `docs/defect-register.md` (ZC-D01..ZC-D11). Requirements:
`docs/requirements-matrix.md`.

## Regenerate

```bash
PYTHONPATH=python python3 scripts/perf_soak.py --soak-seconds 10 \
    --json-out evidence/perf-soak.json
python3 scripts/security_audit.py --json-out evidence/security-audit.json
PYTHONPATH=python python3 scripts/ffi_fuzz.py --seed 0 \
    --json-out evidence/ffi-fuzz.json
PYTHONPATH=python python3 benchmarks/run_benchmark.py --n 10000 --seed 0 \
    --json-out evidence/synthetic-benchmark.json
PYTHONPATH=python python3 scripts/measure_rss.py > evidence/rss.json
PYTHONPATH=python python3 -m unittest discover -s tests/python
PYTHONPATH=python python3 -m unittest discover -s benchmarks -p 'test_*.py'
```

Exit codes are part of the evidence: `security_audit.py` and
`ffi_fuzz.py` exit 1 while their defects are open. Fix the defect, not
the check. After regenerating, update `manifest.json` hashes/summaries
and `release-gates.json` — stale evidence presented as current is a
defect (ZC-D05/ZC-D09).
