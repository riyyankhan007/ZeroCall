#!/usr/bin/env python3
"""Generate the ZeroCall release evidence bundle (exactly 19 files).

Reads the committed evidence inputs (evidence/*.json,
docs/requirements-matrix.md, docs/defect-register.md, benchmark
fixtures) plus optional fresh run outputs (--concurrency-json from
scripts/concurrency_bench.py, --soak-json from scripts/soak.py) and
writes the bundle to --out (default evidence/release/).

Honesty rules enforced here, not by convention:
  * The bundle directory contains EXACTLY the 19 named files; stale
    files in --out are removed and the final set is verified.
  * Missing inputs become BLOCKED / NOT_RUN entries with the blocker
    named -- never zeros, never PASS.
  * Synthetic results stay labelled synthetic; provider usage is
    zero because no provider was called (RG-03 BLOCKED), not because
    reduction was measured.
  * Release decision is NO-GO unless every RG gate in
    evidence/release-gates.json is PASS and no defect is open; this
    script can never upgrade a gate, only report it.
  * artifact-checksums.json hashes the source tree files that define
    the candidate plus the other bundle files (it cannot hash
    itself; that exclusion is stated in the file).

Usage:
    python3 scripts/make_evidence.py [--out evidence/release] \
        [--concurrency-json PATH] [--soak-json PATH] \
        [--gitleaks-result clean|findings|not_run]
"""
import argparse
import hashlib
import json
import os
import platform
import re
import subprocess
import sys
from datetime import datetime, timezone
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent

BUNDLE_FILES = [
    "release-candidate.json",
    "test-manifest.json",
    "requirements-traceability.json",
    "defect-register.json",
    "benchmark-manifest.json",
    "dataset-provenance.json",
    "baseline-results.json",
    "optimized-results.json",
    "provider-usage.json",
    "accuracy-per-rule.json",
    "performance-results.json",
    "concurrency-results.json",
    "memory-growth-results.json",
    "security-audit.json",
    "platform-matrix.json",
    "artifact-checksums.json",
    "reproduction-instructions.md",
    "independent-review.md",
    "release-readiness.md",
]

# Source files whose hashes pin the candidate the evidence describes.
CANDIDATE_FILES = [
    "Cargo.toml", "Cargo.lock", "pyproject.toml", ".gitleaks.toml",
    ".github/workflows/ci.yml",
    "crates/zerocall-core/Cargo.toml",
    "crates/zerocall-python/Cargo.toml",
    "crates/zerocall-python/src/lib.rs",
    "python/zerocall/_api.py", "python/zerocall/_types.py",
    "python/zerocall/__init__.py",
    "scripts/concurrency_bench.py", "scripts/soak.py",
    "scripts/make_evidence.py", "scripts/perf_soak.py",
    "scripts/security_audit.py", "scripts/ffi_fuzz.py",
    "fuzz/Cargo.toml",
    "docs/requirements-matrix.md", "docs/defect-register.md",
    "evidence/manifest.json", "evidence/release-gates.json",
]


def sha256(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def load_json(rel):
    p = ROOT / rel
    if not p.exists():
        return None
    try:
        return json.loads(p.read_text())
    except (OSError, ValueError):
        return None


def git(*args):
    try:
        out = subprocess.run(["git", "-C", str(ROOT), *args],
                             capture_output=True, text=True, timeout=30)
        return out.stdout.strip() if out.returncode == 0 else None
    except (OSError, subprocess.TimeoutExpired):
        return None


def parse_matrix():
    rows = []
    text = (ROOT / "docs/requirements-matrix.md").read_text() \
        if (ROOT / "docs/requirements-matrix.md").exists() else ""
    for line in text.splitlines():
        m = re.match(r"\|\s*([A-Z]+-\d+)\s*\|([^|]*)\|\s*([A-Z_]+)\s*\|"
                     r"([^|]*)\|?([^|]*)\|?\s*$", line)
        if m:
            rows.append({
                "id": m.group(1),
                "requirement": m.group(2).strip(),
                "status": m.group(3).strip(),
                "evidence": m.group(4).strip(),
                "limits": m.group(5).strip(),
                "note": "PARTIAL is not a constitutional PASS "
                        "(Art. 1.5); it never counts toward a gate."
                if m.group(3).strip() == "PARTIAL" else None,
            })
    return rows


def parse_defects():
    rows = []
    text = (ROOT / "docs/defect-register.md").read_text() \
        if (ROOT / "docs/defect-register.md").exists() else ""
    for line in text.splitlines():
        m = re.match(r"\|\s*(ZC-D\d+)\s*\|([^|]*)\|\s*([^|]*)\|"
                     r"\s*([^|]*)\|\s*([^|]*)\|", line)
        if m:
            rows.append({
                "id": m.group(1),
                "defect": m.group(2).strip(),
                "severity": m.group(3).strip(),
                "status": m.group(4).strip(),
                "constitution": m.group(5).strip(),
            })
    return rows


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", default="evidence/release")
    ap.add_argument("--concurrency-json")
    ap.add_argument("--soak-json")
    ap.add_argument("--gitleaks-result",
                    choices=["clean", "findings", "not_run"],
                    default="not_run",
                    help="result of `gitleaks detect` on this tree; "
                         "default not_run (never assumed clean)")
    args = ap.parse_args()

    out = (ROOT / args.out).resolve() \
        if not Path(args.out).is_absolute() else Path(args.out)
    if out in (ROOT, Path.home(), Path("/")):
        raise SystemExit(f"refusing dangerous --out: {out}")
    out.mkdir(parents=True, exist_ok=True)
    # Remove only stale bundle files; anything else in --out makes
    # the final exactly-19 verification fail loudly instead of being
    # silently deleted.
    for stale in out.iterdir():
        if stale.is_file() and stale.name in BUNDLE_FILES:
            stale.unlink()

    now = datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    head = git("rev-parse", "HEAD")
    dirty = git("status", "--porcelain")
    dirty_paths = [ln[3:] for ln in dirty.splitlines()] if dirty else []
    host = {"platform": platform.platform(),
            "python": platform.python_version(),
            "machine": platform.machine(),
            "cpu_count": os.cpu_count()}

    manifest = load_json("evidence/manifest.json") or {}
    gates_doc = load_json("evidence/release-gates.json") or {}
    gates = gates_doc.get("gates", [])
    perf = load_json("evidence/perf-soak.json") or {}
    synth = load_json("evidence/synthetic-benchmark.json") or {}
    sec = load_json("evidence/security-audit.json") or {}
    ffi = load_json("evidence/ffi-fuzz.json") or {}
    rss = load_json("evidence/rss.json") or {}
    concurrency = None
    if args.concurrency_json and Path(args.concurrency_json).exists():
        concurrency = json.loads(Path(args.concurrency_json).read_text())
    soak = None
    if args.soak_json and Path(args.soak_json).exists():
        soak = json.loads(Path(args.soak_json).read_text())

    requirements = parse_matrix()
    defects = parse_defects()
    open_defects = [d for d in defects
                    if not d["status"].upper().startswith("CLOSED")]
    blocked_gates = [g for g in gates if g.get("status") != "PASS"]
    release_decision = "GO" if gates and not blocked_gates \
        and not open_defects else "NO-GO"

    blockers = []
    for g in blocked_gates:
        blockers.append(f"{g.get('id')} {g.get('status')}: "
                        f"{g.get('evidence', g.get('name', ''))}")
    for d in open_defects:
        blockers.append(f"{d['id']} ({d['severity']}, {d['status']}): "
                        f"{d['defect']}")
    if dirty_paths:
        blockers.append(
            "Working tree dirty: evidence describes an uncommitted "
            "tree, not a clean candidate commit; re-run on the exact "
            "committed candidate before any release claim.")
    blockers.append(
        "RG-03: no real repetitive workload with independent gold "
        "labels and no authorized provider budget/credentials; "
        "synthetic reduction must never be quoted as real.")
    blockers.append(
        "RG-10: independent review not performed (no reviewer "
        "assigned); RG-11: namespace ownership unverified and no "
        "founder GO for an exact commit/artifact.")

    def doc(kind, **kw):
        base = {"schema": f"zerocall-{kind}/1",
                "generated_at_utc": now,
                "candidate_git_head": head,
                "working_tree_dirty": bool(dirty_paths),
                "host": host,
                "release_decision": release_decision}
        base.update(kw)
        return base

    files = {}

    files["release-candidate.json"] = doc(
        "release-candidate",
        version="0.1.0",
        constitution="ZC-CONST-001 rev 1.0",
        dirty_paths=dirty_paths,
        candidate_file_sha256={
            rel: sha256(ROOT / rel) for rel in CANDIDATE_FILES
            if (ROOT / rel).exists()},
        missing_candidate_files=[rel for rel in CANDIDATE_FILES
                                 if not (ROOT / rel).exists()],
        gates=[{"id": g.get("id"), "name": g.get("name"),
                "status": g.get("status")} for g in gates],
        blockers=blockers,
        note="NO-GO is the honest state until every RG gate passes "
             "on the exact committed candidate with independent "
             "review and founder GO. Nothing is published.")

    items = manifest.get("items", [])
    files["test-manifest.json"] = doc(
        "test-manifest",
        suites=[{"id": i.get("id"), "command": i.get("command"),
                 "exit_code": i.get("exit_code"),
                 "classification": i.get("classification"),
                 "summary": i.get("summary"),
                 "limits": i.get("limits")} for i in items],
        fuzz={
            "targets": ["vm_execute", "import_artifact",
                        "dsl_validate"],
            "corpus": "fuzz/corpus/<target>/ (committed seeds)",
            "ci_job": "fuzz (nightly cargo-fuzz, 120s/target bound)",
            "local_bounded_run": "seed corpus + 15s/target libFuzzer "
                                 "(debug, no sanitizer) clean at "
                                 "slice-C time; sanitizer coverage "
                                 "run is CI/nightly evidence, "
                                 "NOT_RUN locally",
            "ffi_seeded_harness": {
                "result": ffi.get("result"),
                "cases": ffi.get("cases"),
                "findings": ffi.get("findings")},
        },
        note="Counts are from evidence/manifest.json items; a suite "
             "with exit_code null was NOT_RUN in that slice and is "
             "not claimed here.")

    files["requirements-traceability.json"] = doc(
        "requirements-traceability",
        source="docs/requirements-matrix.md",
        requirements=requirements,
        status_counts={s: sum(1 for r in requirements
                               if r["status"] == s)
                       for s in sorted({r["status"]
                                        for r in requirements})},
        note="PARTIAL never counts as PASS toward any RG gate.")

    files["defect-register.json"] = doc(
        "defect-register",
        source="docs/defect-register.md",
        defects=defects,
        open_count=len(open_defects),
        note="A defect closes only when its closure test passes on "
             "the exact candidate and is recorded in evidence/.")

    files["benchmark-manifest.json"] = doc(
        "benchmark-manifest",
        benchmarks=[
            {"id": "synthetic", "path": "benchmarks/run_benchmark.py",
             "classification": "synthetic",
             "invariants_ok": synth.get("invariants_ok"),
             "families": sorted((synth.get("families") or {}).keys())},
            {"id": "perf-soak", "path": "scripts/perf_soak.py",
             "classification": "synthetic",
             "invariants_ok": perf.get("invariants_ok")},
            {"id": "concurrency",
             "path": "scripts/concurrency_bench.py",
             "classification": "synthetic",
             "invariants_ok": (concurrency or {}).get(
                 "invariants_ok") if concurrency else None,
             "status": "measured" if concurrency else "NOT_RUN"},
            {"id": "soak", "path": "scripts/soak.py",
             "classification": "synthetic",
             "invariants_ok": (soak or {}).get("invariants_ok")
             if soak else None,
             "status": "measured" if soak else "NOT_RUN"},
            {"id": "real-workload",
             "path": "benchmarks/real_workload.py",
             "classification": "blocked",
             "status": "BLOCKED",
             "blocker": "no real workload + provider budget "
                        "(RG-03)"},
        ],
        note="All measured benchmarks are synthetic mechanics "
             "evidence only.")

    fixtures = []
    for rel in ["benchmarks/fixtures/real_workload_tiny.jsonl",
                "benchmarks/fixtures/invoice_schema.json",
                "benchmarks/fixtures/stub_callback.py",
                "benchmarks/workloads/results.json"]:
        p = ROOT / rel
        fixtures.append({"path": rel, "exists": p.exists(),
                         "sha256": sha256(p) if p.exists() else None,
                         "bytes": p.stat().st_size if p.exists()
                         else None})
    files["dataset-provenance.json"] = doc(
        "dataset-provenance",
        datasets=fixtures,
        real_dataset={"status": "BLOCKED",
                      "blocker": "no real repetitive workload with "
                                 "independent gold labels supplied; "
                                 "fixtures above are synthetic/"
                                 "generated and labelled as such"},
        note="Synthetic fixtures prove mechanics, never accuracy or "
             "net reduction on real traffic.")

    files["baseline-results.json"] = doc(
        "baseline-results",
        classification="synthetic",
        synthetic_families={
            name: {"callback_only_baseline": fam.get(
                "callback_only_baseline")}
            for name, fam in (synth.get("families") or {}).items()},
        perf_soak_latency=perf.get("latency"),
        limits="Stub/manual-parser/exact-cache baselines only "
               "(ZC-D09); no provider baseline exists. Baseline "
               "numbers price local mechanics, not provider calls.")

    files["optimized-results.json"] = doc(
        "optimized-results",
        classification="synthetic",
        synthetic_families={
            name: {"hit": fam.get("hit"), "miss": fam.get("miss")}
            for name, fam in (synth.get("families") or {}).items()},
        invariants_ok=synth.get("invariants_ok"),
        limits="Hit = zero callback calls on synthetic layouts; "
               "not a real-workload reduction claim (RG-03 "
               "BLOCKED).")

    files["provider-usage.json"] = doc(
        "provider-usage",
        status="BLOCKED",
        provider_calls=0,
        provider_cost=None,
        blocker="No provider was called: no authorized provider "
                "budget/credentials and no real workload. Zero "
                "usage is absence of evidence, not measured "
                "savings; RG-03 (>=70% real net reduction) is "
                "unmeasured.")

    files["accuracy-per-rule.json"] = doc(
        "accuracy-per-rule",
        status="NOT_RUN" if not synth else "synthetic-only",
        per_rule=None,
        synthetic_family_correctness={
            name: {"hit_correct": (fam.get("hit") or {}).get(
                       "correct"),
                   "hit_n": (fam.get("hit") or {}).get("n"),
                   "miss_correct": (fam.get("miss") or {}).get(
                       "correct"),
                   "miss_n": (fam.get("miss") or {}).get("n")}
            for name, fam in (synth.get("families") or {}).items()},
        blocker="Per-rule accepted/incorrect counts come from a "
                "gold evaluation report on a real holdout; none "
                "exists yet. Synthetic family correctness above "
                "is not per-rule accuracy.")

    files["performance-results.json"] = doc(
        "performance-results",
        classification="synthetic",
        perf_soak_latency=perf.get("latency"),
        perf_soak_phases=perf.get("phases"),
        rss=rss or None,
        limits="One host, synthetic layout, stub callback; "
               "reference-host and real-workload latency pending "
               "(RG-04/RG-05 not PASS).")

    files["concurrency-results.json"] = doc(
        "concurrency-results",
        classification="synthetic",
        status="measured" if concurrency else "NOT_RUN",
        result=concurrency,
        perf_soak_phases=perf.get("phases"),
        gil_detach="fit/evaluate/import/export/approve always "
                   "detach; decide/explain/shadow detach only for "
                   "inputs >= 4096 bytes (unconditional decide "
                   "detach measured worse; see "
                   "crates/zerocall-python/src/lib.rs)",
        blocker=None if concurrency else
        "run scripts/concurrency_bench.py and pass "
        "--concurrency-json")

    files["memory-growth-results.json"] = doc(
        "memory-growth-results",
        classification="synthetic",
        status="measured" if soak else "NOT_RUN",
        soak=soak,
        perf_soak_soak=perf.get("soak"),
        rss=rss or None,
        blocker=None if soak else
        "run scripts/soak.py (multi-hour capable; bounded run "
        "does not prove multi-hour stability) and pass --soak-json",
        limits="A bounded soak (minutes) bounds growth only over "
               "that window; multi-hour RG-07 evidence requires "
               "a multi-hour run on the exact candidate.")

    files["security-audit.json"] = doc(
        "security-audit",
        audit_result=sec.get("result"),
        checks=sec.get("checks"),
        summary=sec.get("summary"),
        gitleaks={
            "result": args.gitleaks_result,
            "config": ".gitleaks.toml (rule-scoped AND allowlist: "
                      "generic-api-key + evidence/*.json path + "
                      "64-hex SHA-256 shape only; checksums are "
                      "digests, not credentials)",
            "note": "clean only when the caller actually ran "
                    "`gitleaks detect` on this tree/history and "
                    "passed --gitleaks-result clean"},
        ffi_fuzz_result=ffi.get("result"),
        note="Static checks do not prove absence of "
             "vulnerabilities; open audit FAILs keep RG-09 from "
             "PASS.")

    files["platform-matrix.json"] = doc(
        "platform-matrix",
        measured_locally=[{"platform": host["platform"],
                           "python": host["python"],
                           "machine": host["machine"],
                           "classification": "measured"}],
        ci_wired_not_verified=[
            {"os": os_name, "python": py,
             "status": "NOT_RUN",
             "note": "CI matrix wired; no run evidence attached "
                     "to this bundle"}
            for os_name in ["ubuntu-latest", "windows-latest",
                            "macos-latest"]
            for py in ["3.10", "3.11", "3.12", "3.13"]],
        wheel={"status": "NOT_RUN",
               "note": "per-platform wheel size/hash and clean-venv "
                       "install are CI evidence (RG-06/RG-08), "
                       "not attached here"},
        note="Only the local platform above is measured in this "
             "bundle; everything else is explicitly not verified.")

    # Markdown files (checksums computed after all content exists).
    gate_lines = "\n".join(
        f"| {g.get('id')} | {g.get('name')} | {g.get('status')} | "
        f"{g.get('evidence', '')} |" for g in gates) or \
        "| - | no gates file | NOT_RUN | evidence/release-gates.json missing |"
    blocker_lines = "\n".join(f"- {b}" for b in blockers)

    files["reproduction-instructions.md"] = f"""# Reproduction instructions

Candidate: git HEAD `{head}` (working tree dirty: {bool(dirty_paths)}),
generated {now} on {host['platform']}, Python {host['python']}.

```bash
# Rust quality + tests
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo bench --workspace --locked

# Python (venv required for maturin develop)
python3 -m venv .venv && . .venv/bin/activate
pip install "maturin==1.17.0"
maturin develop --release --locked
PYTHONPATH=python python3 -m unittest discover -s tests/python -v
PYTHONPATH=python python3 -m unittest discover -s benchmarks -p 'test_*.py' -v
python3 examples/invoice.py   # expect: callback calls: 0

# Benchmarks / concurrency / soak (synthetic mechanics only)
PYTHONPATH=python python3 benchmarks/run_benchmark.py --n 10000 --seed 0
PYTHONPATH=python python3 scripts/concurrency_bench.py \\
    --json-out /tmp/concurrency.json
PYTHONPATH=python python3 scripts/soak.py --duration-seconds 600 \\
    --json-out /tmp/soak.json
# Multi-hour RG-07 run: --duration-seconds 14400 (checkpoint JSONL
# survives a kill; SIGTERM still writes the final JSON).

# Fuzz (nightly + cargo-fuzz; bounded CI runs are 120s/target)
cargo +nightly fuzz run vm_execute -- -max_total_time=120
cargo +nightly fuzz run import_artifact -- -max_total_time=120
cargo +nightly fuzz run dsl_validate -- -max_total_time=120

# Security
gitleaks detect --no-banner --redact   # uses .gitleaks.toml
cargo audit --deny warnings
python3 scripts/check_licenses.py
PYTHONPATH=python python3 scripts/security_audit.py
PYTHONPATH=python python3 scripts/ffi_fuzz.py --seed 0

# Regenerate this bundle (exactly 19 files)
python3 scripts/make_evidence.py --out evidence/release \\
    --concurrency-json /tmp/concurrency.json \\
    --soak-json /tmp/soak.json --gitleaks-result clean
```

Release decision at generation time: **{release_decision}**.
Synthetic results never count as real-workload evidence (RG-03).
"""

    files["independent-review.md"] = f"""# Independent review

Status: **BLOCKED -- not performed.** No independent reviewer was
assigned or available for this bundle (generated {now}, candidate
`{head}`, dirty: {bool(dirty_paths)}). RG-10 cannot PASS without it,
and this file must not be read as a review.

Reviewer checklist when assigned:

- [ ] Reproduce from `reproduction-instructions.md` on the exact
      committed candidate; confirm `artifact-checksums.json`.
- [ ] Requirements traceability: every PASS row evidenced, no
      PARTIAL counted toward a gate.
- [ ] Defect register: open defects reproduced or closed with
      closure tests on the exact candidate.
- [ ] RG-03: real workload, independent gold labels, provider
      usage/cost accounting -- or BLOCKED stays.
- [ ] Security: gitleaks/cargo-audit/license/fuzz evidence on the
      exact candidate; FFI boundary (gold defaults, coercion,
      unwrap, allocation-before-limit) re-probed.
- [ ] Platform matrix: per-OS/CPython wheel hashes + clean-venv
      installs attached, not just CI-wired.
- [ ] Founder GO for the exact commit/artifact recorded (RG-11)
      before any publishing.
"""

    files["release-readiness.md"] = f"""# Release readiness

Decision: **{release_decision}** (generated {now}, candidate
`{head}`, working tree dirty: {bool(dirty_paths)}). Nothing is
published; publishing requires founder GO for an exact
commit/artifact (RG-11).

## Gates (from evidence/release-gates.json)

| Gate | Name | Status | Evidence |
|---|---|---|---|
{gate_lines}

## Blockers (honest, exhaustive at generation time)

{blocker_lines}

## What would change the decision

Every RG gate PASS with evidence from the exact committed
candidate, zero open defects in released scope, independent review
recorded in `independent-review.md`, and founder GO. PARTIAL,
synthetic, stale, or CI-wired-but-unrun evidence never counts.
"""

    # Write everything except checksums, then hash bundle + sources.
    for name, content in files.items():
        path = out / name
        if name.endswith(".json"):
            path.write_text(json.dumps(content, indent=2) + "\n")
        else:
            path.write_text(content)
    checksums = doc(
        "artifact-checksums",
        bundle_file_sha256={
            name: sha256(out / name) for name in sorted(files)},
        candidate_file_sha256={
            rel: sha256(ROOT / rel) for rel in CANDIDATE_FILES
            if (ROOT / rel).exists()},
        note="artifact-checksums.json cannot contain its own hash; "
             "every other bundle file and the candidate source "
             "files above are hashed. Verify with sha256sum.")
    (out / "artifact-checksums.json").write_text(
        json.dumps(checksums, indent=2) + "\n")

    produced = sorted(p.name for p in out.iterdir() if p.is_file())
    if produced != sorted(BUNDLE_FILES):
        raise SystemExit(
            f"bundle mismatch: produced {produced} != "
            f"expected {sorted(BUNDLE_FILES)}")
    print(f"wrote {len(produced)} files to {out} "
          f"(release decision: {release_decision})")
    for name in BUNDLE_FILES:
        print(f"  {name}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
