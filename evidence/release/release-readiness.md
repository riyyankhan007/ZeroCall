# Release readiness

Decision: **NO-GO** (generated 2026-12-26T11:21:58Z, candidate
`51087e8645ce7738a9fdf08f96b3bfc6f2574758`, working tree dirty: True). Nothing is
published; publishing requires founder GO for an exact
commit/artifact (RG-11).

## Gates (from evidence/release-gates.json)

| Gate | Name | Status | Evidence |
|---|---|---|---|
| RG-01 | Accuracy and behavior | NOT_RUN | 68 Python + 28 harness tests pass locally; zero false accepts on synthetic gold only; open defects ZC-D02/D04/D06/D10; no real gold suite |
| RG-02 | Rust quality | NOT_RUN | fmt/clippy/cargo test not run in slice C (moving tree); cargo-audit offline + licenses PASS in evidence/security-audit.json; known open defects remain |
| RG-03 | Net inference reduction >=70% real workload | BLOCKED | No real workload/gold labels/provider budget; synthetic mechanics only (evidence/perf-soak.json, synthetic-benchmark.json) |
| RG-04 | Hot hit p95 <1ms | NOT_RUN | Synthetic SDK hit p95 0.008092 ms (n=20000, this host) -- under target synthetically; declared reference host + real workload pending |
| RG-05 | Miss overhead p95 <1ms | NOT_RUN | Synthetic miss p95 0.00648 ms vs stub baseline p95 0.000361 ms; reference host pending |
| RG-06 | Wheel <2MiB per platform | NOT_RUN | Local Linux wheel 431736 bytes but stale vs rebuilt native (866856 bytes); per-platform wheels not evidenced locally |
| RG-07 | Resources/RSS | NOT_RUN | 3M hits + 300k misses at 1/8/32 + 1.8M-op 10s soak, invariants held, sampled RSS peak 24.59 MiB phases / 24.95 MiB soak; caps/concurrency on other platforms pending |
| RG-08 | Clean wheel/CPython/platform integration | NOT_RUN | In-tree module only in slice C; clean-venv/multi-platform CI-wired, not evidenced here |
| RG-09 | Security/privacy | FAIL | evidence/security-audit.json FAIL: FFI gold defaults (ZC-D04), scope coercion + unwrap (ZC-D07); gitleaks not_run; licenses/cargo-audit/secret-patterns/unsafe/surface pass |
| RG-10 | Documentation/independent review | BLOCKED | Matrix/defect register/evidence updated in slice C; independent review pending (no reviewer assigned/available in this slice) |
| RG-11 | Publication authority | BLOCKED | Package namespace/ownership unverified; no founder GO for any exact commit/artifact; nothing published in this slice |

## Blockers (honest, exhaustive at generation time)

- RG-01 NOT_RUN: 68 Python + 28 harness tests pass locally; zero false accepts on synthetic gold only; open defects ZC-D02/D04/D06/D10; no real gold suite
- RG-02 NOT_RUN: fmt/clippy/cargo test not run in slice C (moving tree); cargo-audit offline + licenses PASS in evidence/security-audit.json; known open defects remain
- RG-03 BLOCKED: No real workload/gold labels/provider budget; synthetic mechanics only (evidence/perf-soak.json, synthetic-benchmark.json)
- RG-04 NOT_RUN: Synthetic SDK hit p95 0.008092 ms (n=20000, this host) -- under target synthetically; declared reference host + real workload pending
- RG-05 NOT_RUN: Synthetic miss p95 0.00648 ms vs stub baseline p95 0.000361 ms; reference host pending
- RG-06 NOT_RUN: Local Linux wheel 431736 bytes but stale vs rebuilt native (866856 bytes); per-platform wheels not evidenced locally
- RG-07 NOT_RUN: 3M hits + 300k misses at 1/8/32 + 1.8M-op 10s soak, invariants held, sampled RSS peak 24.59 MiB phases / 24.95 MiB soak; caps/concurrency on other platforms pending
- RG-08 NOT_RUN: In-tree module only in slice C; clean-venv/multi-platform CI-wired, not evidenced here
- RG-09 FAIL: evidence/security-audit.json FAIL: FFI gold defaults (ZC-D04), scope coercion + unwrap (ZC-D07); gitleaks not_run; licenses/cargo-audit/secret-patterns/unsafe/surface pass
- RG-10 BLOCKED: Matrix/defect register/evidence updated in slice C; independent review pending (no reviewer assigned/available in this slice)
- RG-11 BLOCKED: Package namespace/ownership unverified; no founder GO for any exact commit/artifact; nothing published in this slice
- ZC-D01 (High, FIXED_LOCAL (incarnation token all methods; CI pending)): Stale `Task` handles: mode cache, clear, resurrection after re-register
- ZC-D02 (Critical, FIXED_LOCAL (route() callback exactly once; CI pending)): Shadow with stale/cross-task candidate raises before callback (0 calls)
- ZC-D03 (Medium, FIXED_LOCAL (atomic Rust route(); CI pending)): Python owns routing/mode dispatch; two handles diverge
- ZC-D04 (Critical, FIXED_LOCAL (required arg; CI pending)): FFI `label_source="gold"` defaults bypass ADR-010
- ZC-D05 (Medium, FIXED_LOCAL (constitutional vocab; CI pending)): Requirements matrix: non-constitutional status vocab, stale identity
- ZC-D06 (High, FIXED_LOCAL (CI pending)): Strict compare gaps: shadow denominators, benchmark `==`, subclasses
- ZC-D07 (High, FIXED_LOCAL (cargo-fuzz + FFI hardening; CI pending)): FFI fuzz absent; scope coercion, unwrap, allocation-before-limit
- ZC-D08 (Medium, OPEN (bounded soak only; multi-hour NOT_VERIFIED)): Soak/concurrency evidence thin; GIL-bound, no 32-worker/RSS-growth data
- ZC-D09 (High, OPEN (RG-03 BLOCKED, real provider needed)): Baseline inadequate: stub only, stale synthetic results file
- ZC-D10 (Critical, FIXED_LOCAL (CI pending)): Callback semantics: surrogate/shadow raise pre-callback, kwargs, forged ids
- ZC-D11 (Medium, FIXED_LOCAL (explain+kill switch+denominators; CI pending)): Miss explanations incomplete in SDK; stats denominators wrong
- Working tree dirty: evidence describes an uncommitted tree, not a clean candidate commit; re-run on the exact committed candidate before any release claim.
- RG-03: no real repetitive workload with independent gold labels and no authorized provider budget/credentials; synthetic reduction must never be quoted as real.
- RG-10: independent review not performed (no reviewer assigned); RG-11: namespace ownership unverified and no founder GO for an exact commit/artifact.

## What would change the decision

Every RG gate PASS with evidence from the exact committed
candidate, zero open defects in released scope, independent review
recorded in `independent-review.md`, and founder GO. PARTIAL,
synthetic, stale, or CI-wired-but-unrun evidence never counts.
