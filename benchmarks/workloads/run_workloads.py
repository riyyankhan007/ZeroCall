#!/usr/bin/env python3
"""Three-family workload mechanics benchmark: exact-cache vs handwritten
regex vs ZeroCall, >=10k unseen serve records per family.

HONESTY: all data is generated in families.py (seeded, gold by
construction, no external dataset / no third-party licence), and the
fallback callback is a deterministic parser simulating a provider
call. No real provider, no charges. This measures mechanics only;
RG-03 (70% net reduction on a real repetitive workload with a real
provider) remains BLOCKED. Correctness counting is strict and
schema-aware (../strict_compare.py): bool != int, float != int,
missing != null, extra/nested exact.

Per family: train 90 (30/format x 3 known formats), independent gold
holdout 960 (320/format), serve 10,000 unseen (8,000 known formats /
1,000 untrained new format / 1,000 corrupted), audit 200 served hits.
Exact inputs are deduplicated across every split, so serve records are
genuinely unseen and an exact cache cannot hit by construction -- that
is the point of the comparison, and it is reported, not hidden.

Usage (from repo root):
    PYTHONPATH=python python3 benchmarks/workloads/run_workloads.py
Writes results.json + REPORT.md next to this file; prints JSON summary.
"""
import hashlib
import importlib.util
import json
import os
import platform
import random
import resource
import statistics
import subprocess
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))

from families import FAMILIES, corrupt  # noqa: E402

_sc_spec = importlib.util.spec_from_file_location(
    "strict_compare", HERE.parent / "strict_compare.py")
_strict = importlib.util.module_from_spec(_sc_spec)
_sc_spec.loader.exec_module(_strict)
strict_equal = _strict.strict_equal

from zerocall import Engine, Policy, Schema  # noqa: E402
import zerocall  # noqa: E402

SEED = 20261226
TRAIN_PER_FORMAT = 30
HOLDOUT_PER_FORMAT = 320
SERVE_KNOWN, SERVE_NEW, SERVE_CORRUPT = 8000, 1000, 1000
AUDIT_N = 200


def pct(times_ns, p):
    s = sorted(times_ns)
    rank = max(1, -(-len(s) * p // 100))
    return round(s[min(len(s), rank) - 1] / 1e6, 4)


def lat(times_ns):
    if not times_ns:
        return {"n": 0, "p50_ms": None, "p95_ms": None, "p99_ms": None}
    return {"n": len(times_ns), "p50_ms": pct(times_ns, 50),
            "p95_ms": pct(times_ns, 95), "p99_ms": pct(times_ns, 99),
            "mean_ms": round(statistics.mean(times_ns) / 1e6, 4)}


def run_family(fam, seed):
    rng = random.Random(seed)
    seen = set()
    train, holdout = [], []
    for fmt in fam.known_formats:
        train += fam.generate(fmt, TRAIN_PER_FORMAT, rng, seen)
        holdout += fam.generate(fmt, HOLDOUT_PER_FORMAT, rng, seen)
    serve = []
    per = SERVE_KNOWN // 3
    for i, fmt in enumerate(fam.known_formats):
        n = per + (SERVE_KNOWN - 3 * per if i == 0 else 0)
        serve += [(t, r, "known") for t, r in fam.generate(fmt, n, rng, seen)]
    serve += [(t, r, "new-format") for t, r in fam.generate("new", SERVE_NEW, rng, seen)]
    corrupt_src = []
    for i, fmt in enumerate(fam.known_formats):
        n = SERVE_CORRUPT // 3 + (SERVE_CORRUPT % 3 if i == 0 else 0)
        corrupt_src += fam.generate(fmt, n, rng, seen)
    # Corrupted text must also be unseen; regenerate source on collision
    # is unnecessary (prefix/note makes collision practically impossible
    # and seen-check below asserts it).
    for text, record in corrupt_src:
        corrupted = corrupt(text, rng)
        assert corrupted not in seen, "corrupted serve input collides"
        seen.add(corrupted)
        serve.append((corrupted, record, "corrupted"))
    rng.shuffle(serve)
    assert len(serve) == SERVE_KNOWN + SERVE_NEW + SERVE_CORRUPT

    # --- baseline A: exact cache over train+holdout inputs ---------------
    cache = {t: r for t, r in train + holdout}
    cache_hits = cache_correct = 0
    cache_times = []
    for text, expected, _kind in serve:
        t0 = time.perf_counter_ns()
        hit = cache.get(text)
        cache_times.append(time.perf_counter_ns() - t0)
        if hit is not None:
            cache_hits += 1
            cache_correct += strict_equal(hit, expected, fam.schema)

    # --- baseline B: handwritten regex (known formats only) --------------
    rx = {"correct": 0, "incorrect": 0, "abstained": 0}
    rx_by_kind = {}
    rx_times = []
    for text, expected, kind in serve:
        t0 = time.perf_counter_ns()
        out = fam.regex_parse(text)
        rx_times.append(time.perf_counter_ns() - t0)
        k = rx_by_kind.setdefault(kind, {"n": 0, "correct": 0,
                                         "incorrect": 0, "abstained": 0})
        k["n"] += 1
        if out is None:
            rx["abstained"] += 1
            k["abstained"] += 1
        elif strict_equal(out, expected, fam.schema):
            rx["correct"] += 1
            k["correct"] += 1
        else:
            rx["incorrect"] += 1
            k["incorrect"] += 1

    # --- ZeroCall ---------------------------------------------------------
    calls = {"n": 0}

    def callback(text):
        calls["n"] += 1
        return fam.provider_parse(text)

    engine = Engine(policy=Policy(mode="off"))
    task = engine.task(namespace="workloads", name=fam.name, version="1",
                       schema=Schema(fam.schema))
    extract = task.optimize(callback)

    t0 = time.perf_counter_ns()
    candidate = task.fit(train, label_source="gold")
    fit_ms = (time.perf_counter_ns() - t0) / 1e6
    t0 = time.perf_counter_ns()
    report = task.evaluate(candidate, holdout, label_source="gold")
    eval_ms = (time.perf_counter_ns() - t0) / 1e6

    zc = {"approved": False, "hits": 0, "misses": 0, "hit_correct": 0,
          "hit_incorrect": 0, "miss_correct": 0, "miss_incorrect": 0,
          "failures": 0, "by_kind": {}}
    hit_times, miss_times, hit_records = [], [], []
    audit = {"n": 0, "agree_with_served": 0, "callback_calls": 0}
    if report.meets_default_policy:
        task.approve(candidate, report)
        task.set_mode("serve")
        zc["approved"] = True
        serve_start_calls = calls["n"]
        for text, expected, kind in serve:
            before = calls["n"]
            t0 = time.perf_counter_ns()
            try:
                result, error = extract(text), None
            except Exception as exc:  # provider failure propagates
                result, error = None, exc
            elapsed = time.perf_counter_ns() - t0
            delta = calls["n"] - before
            k = zc["by_kind"].setdefault(
                kind, {"n": 0, "hits": 0, "misses": 0,
                       "correct": 0, "incorrect": 0})
            k["n"] += 1
            if error is not None:
                zc["failures"] += 1
                zc["misses"] += 1
                k["misses"] += 1
                k["incorrect"] += 1
                miss_times.append(elapsed)
            elif delta == 0:
                zc["hits"] += 1
                k["hits"] += 1
                hit_times.append(elapsed)
                hit_records.append((text, result))
                if strict_equal(result, expected, fam.schema):
                    zc["hit_correct"] += 1
                    k["correct"] += 1
                else:
                    zc["hit_incorrect"] += 1  # false accept: critical
                    k["incorrect"] += 1
            else:
                assert delta == 1, f"callback called {delta} times on a miss"
                zc["misses"] += 1
                k["misses"] += 1
                miss_times.append(elapsed)
                if strict_equal(result, expected, fam.schema):
                    zc["miss_correct"] += 1
                    k["correct"] += 1
                else:
                    zc["miss_incorrect"] += 1
                    k["incorrect"] += 1
        zc["serve_callback_calls"] = calls["n"] - serve_start_calls
        for text, served in hit_records[:AUDIT_N]:
            if strict_equal(callback(text), served, fam.schema):
                audit["agree_with_served"] += 1
            audit["n"] += 1
        audit["callback_calls"] = audit["n"]

    n_serve = len(serve)
    total_calls = calls["n"]
    label_calls = len(train) + len(holdout)
    # A run with failures (e.g. engine/native mismatch) must not report
    # a net-reduction figure: 0 calls because everything raised is not
    # savings. Net fields become null and "valid" is False.
    valid = zc["approved"] and zc["failures"] == 0
    net = n_serve - total_calls if valid else None
    return {
        "family": fam.name,
        "schema": fam.schema,
        "seed": seed,
        "dataset": {"train": len(train), "holdout": len(holdout),
                    "serve_unseen": n_serve,
                    "serve_mix": {"known": SERVE_KNOWN,
                                  "new_format": SERVE_NEW,
                                  "corrupted": SERVE_CORRUPT},
                    "exact_input_dedup_across_splits": True},
        "exact_cache_baseline": {
            "cache_entries_train_plus_holdout": len(cache),
            "serve_hits": cache_hits, "serve_correct": cache_correct,
            "serve_misses_would_call_provider": n_serve - cache_hits,
            "latency_lookup": lat(cache_times),
            "note": "unseen values by construction; exact cache cannot "
                    "compute new outputs"},
        "handwritten_regex_baseline": {
            **rx, "by_kind": rx_by_kind, "latency": lat(rx_times),
            "note": "anchored patterns for the 3 known formats only; "
                    "abstains on new/corrupted (a human would then pay "
                    "for a provider call or write more patterns)"},
        "zerocall": {
            "candidate_rules": candidate.rules,
            "candidate_support": candidate.support,
            "fit_ms": round(fit_ms, 3),
            "holdout": {"total": report.total,
                        "accepted_correct": report.accepted_correct,
                        "accepted_incorrect": report.accepted_incorrect,
                        "abstained": report.abstained,
                        "meets_default_policy": report.meets_default_policy,
                        "error_upper_bound_95": report.error_upper_bound_95,
                        "duration_ms": round(eval_ms, 3)},
            **zc,
            "false_accepts": zc["hit_incorrect"],
            "audit": audit,
            "latency_hit": lat(hit_times),
            "latency_miss_incl_simulated_callback": lat(miss_times),
            "accounting": {
                "baseline_provider_calls_serve": n_serve,
                "actual_callback_calls_misses_plus_audit": total_calls,
                "valid": valid,
                "net_calls_saved_serve_phase": net,
                "net_reduction_pct_serve_phase": (
                    round(100 * net / n_serve, 2) if valid else None),
                "hypothetical_label_calls_train_plus_holdout": label_calls,
                "net_reduction_pct_incl_labels": (
                    round(100 * (net - label_calls) / n_serve, 2)
                    if valid else None)},
            "engine_stats": task.stats()},
    }


def host_info():
    native = Path(zerocall.__file__).resolve().parent
    native_hashes = {}
    for so in sorted(native.glob("_native*.so")):
        native_hashes[so.name] = hashlib.sha256(so.read_bytes()).hexdigest()
    git = None
    try:
        git = subprocess.run(["git", "rev-parse", "HEAD"], capture_output=True,
                             text=True, timeout=5,
                             cwd=str(HERE)).stdout.strip() or None
    except Exception:
        git = None
    cpu = None
    try:
        for line in Path("/proc/cpuinfo").read_text().splitlines():
            if line.startswith("model name"):
                cpu = line.split(":", 1)[1].strip()
                break
    except OSError:
        pass
    return {"platform": platform.platform(), "machine": platform.machine(),
            "cpu": cpu, "cpu_count": os.cpu_count(),
            "python": sys.version.split()[0],
            "zerocall_version": zerocall.__version__,
            "zerocall_package_path": str(Path(zerocall.__file__).resolve()),
            "native_sha256": native_hashes,
            "git_commit": git,
            "peak_rss_mib": round(
                resource.getrusage(resource.RUSAGE_SELF).ru_maxrss / 1024, 1)}


def write_report(payload):
    lines = [
        "# ZeroCall workload families — mechanics benchmark report",
        "",
        f"Seed {payload['seed']} · generated data only (families.py, gold by "
        "construction, no external dataset, no third-party licence) · "
        "simulated provider callback (deterministic parser) · no real "
        "provider, no charges · **RG-03 BLOCKED** (needs a real repetitive "
        "workload + real provider; see ../README.md).",
        "",
        "Per family: train 90, gold holdout 960, serve 10,000 unseen "
        "(8,000 known / 1,000 new format / 1,000 corrupted), audit 200. "
        "Exact inputs deduplicated across splits. Correctness is strict "
        "schema-aware comparison (bool != int, float != int, missing != "
        "null, extra exact). Raw numbers: results.json.",
        "",
        "| Family | Method | Correct | Incorrect | Abstain/miss | Provider calls | p95 ms |",
        "|---|---|---:|---:|---:|---:|---:|",
    ]
    for fam in payload["families"]:
        n = fam["dataset"]["serve_unseen"]
        cache = fam["exact_cache_baseline"]
        rx = fam["handwritten_regex_baseline"]
        zc = fam["zerocall"]
        lines.append(
            f"| {fam['family']} | exact cache | {cache['serve_correct']} | 0 | "
            f"{cache['serve_misses_would_call_provider']} | "
            f"{cache['serve_misses_would_call_provider']} | "
            f"{cache['latency_lookup']['p95_ms']} |")
        lines.append(
            f"| {fam['family']} | handwritten regex | {rx['correct']} | "
            f"{rx['incorrect']} | {rx['abstained']} | {rx['abstained']}* | "
            f"{rx['latency']['p95_ms']} |")
        lines.append(
            f"| {fam['family']} | ZeroCall (end-to-end) | "
            f"{zc['hit_correct'] + zc['miss_correct']} | "
            f"{zc['hit_incorrect'] + zc['miss_incorrect']} | "
            f"{zc['misses']} misses | "
            f"{zc['accounting']['actual_callback_calls_misses_plus_audit']} | "
            f"hit {zc['latency_hit']['p95_ms']} |")
        lines.append(
            f"| {fam['family']} | ZeroCall hits only | {zc['hit_correct']} | "
            f"{zc['hit_incorrect']} false accepts | — | 0 | "
            f"{zc['latency_hit']['p95_ms']} |")
        _ = n
    lines += ["", "\\* Regex abstentions counted as would-call-provider for "
              "comparability; a regex-only deployment would instead need "
              "new patterns written by a human.", ""]
    for fam in payload["families"]:
        zc = fam["zerocall"]
        acc = zc["accounting"]
        lines += [
            f"## {fam['family']}",
            "",
            f"- Rules learned: {zc['candidate_rules']} "
            f"(support {zc['candidate_support']}/90); holdout "
            f"{zc['holdout']['accepted_correct']} accepted-correct, "
            f"{zc['holdout']['accepted_incorrect']} accepted-incorrect, "
            f"{zc['holdout']['abstained']} abstained; approved: "
            f"{zc['approved']}.",
            f"- Serve hits {zc['hits']}/10,000 "
            f"(known {zc['by_kind'].get('known', {}).get('hits', 0)}/8,000, "
            f"new-format {zc['by_kind'].get('new-format', {}).get('hits', 0)}/1,000, "
            f"corrupted {zc['by_kind'].get('corrupted', {}).get('hits', 0)}/1,000); "
            f"false accepts {zc['false_accepts']}; audit "
            f"{zc['audit']['agree_with_served']}/{zc['audit']['n']} agree.",
            f"- Net call reduction serve phase "
            f"{acc['net_reduction_pct_serve_phase']}% "
            f"({acc['actual_callback_calls_misses_plus_audit']} calls vs "
            f"{acc['baseline_provider_calls_serve']} baseline, incl. 200 "
            f"audit); {acc['net_reduction_pct_incl_labels']}% including "
            f"hypothetical {acc['hypothetical_label_calls_train_plus_holdout']} "
            "label calls. Simulated calls only — not provider savings.",
            f"- Hit latency p50 {zc['latency_hit']['p50_ms']} ms, "
            f"p95 {zc['latency_hit']['p95_ms']} ms, "
            f"p99 {zc['latency_hit']['p99_ms']} ms.",
            "",
        ]
    lines += [
        "## Honest limits",
        "",
        "- Generated, stable-format data with single-token field values; "
        "messy real text (free-text fields, decimals, nested data) is out "
        "of v0.1 scope and unmeasured here.",
        "- The simulated provider is perfect by construction, so "
        "end-to-end correctness on misses proves accounting, not provider "
        "accuracy. Zero false accepts is a mechanics result on this "
        "generated distribution, not a universal accuracy claim.",
        "- Exact cache scores 0 because serve inputs are unseen by "
        "construction; on repeat-heavy traffic it would do better and "
        "ZeroCall's advantage would shrink. Handwritten regex matches "
        "ZeroCall coverage on known formats — ZeroCall's value is "
        "learning them from labels instead of a human writing/maintaining "
        "patterns, plus fail-closed abstention.",
        "- **RG-03 remains BLOCKED**: no real dataset, no real provider, "
        "no actual savings measured. Release NO-GO.",
        "",
    ]
    (HERE / "REPORT.md").write_text("\n".join(lines), encoding="utf-8")


def main():
    families = [run_family(fam, SEED + i) for i, fam in enumerate(FAMILIES)]
    payload = {
        "kind": "generated-workload-families-mechanics-only",
        "synthetic_data": True,
        "external_dataset": None,
        "data_licence": "none required: generated in families.py",
        "real_provider_evidence": False,
        "rg03_status": "BLOCKED (no real dataset/provider)",
        "seed": SEED,
        "comparison": "strict schema-aware (../strict_compare.py)",
        "host": host_info(),
        "families": families,
    }
    (HERE / "results.json").write_text(
        json.dumps(payload, indent=2) + "\n", encoding="utf-8")
    write_report(payload)
    for fam in families:
        zc = fam["zerocall"]
        print(f"{fam['family']}: rules={zc['candidate_rules']} "
              f"hits={zc['hits']}/10000 false_accepts={zc['false_accepts']} "
              f"net%={zc['accounting']['net_reduction_pct_serve_phase']} "
              f"regex_correct={fam['handwritten_regex_baseline']['correct']} "
              f"cache_hits={fam['exact_cache_baseline']['serve_hits']}")
    ok = all(f["zerocall"]["approved"] and f["zerocall"]["false_accepts"] == 0
             and f["zerocall"]["failures"] == 0 for f in families)
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
