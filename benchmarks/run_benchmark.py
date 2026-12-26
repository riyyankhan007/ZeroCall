"""Synthetic mechanics benchmark (NOT real provider savings evidence).

Measures, per synthetic workload family, on unseen inputs:
  * hit phase  -- approved rule serves locally; callback must run 0 times
  * miss phase -- unknown format fails closed; callback must run exactly
                  once per input and its result is returned
  * callback-only baseline -- direct call overhead for comparison
Reports p50/p95/p99 latency (nearest-rank), correct/incorrect counts,
callback counts and failures (exceptions during a phase). Inputs are
deterministically generated from --seed; there is no randomness in the
workload itself, so runs with the same seed/host are comparable.

This says nothing about real provider cost, latency, or accuracy: the
callback here is a local stub and all data is synthetic. Real-workload
evidence (ZC-014 / RG-03) remains BLOCKED until measured on a real
repetitive workload with a real provider.

Usage:
    PYTHONPATH=python python3 benchmarks/run_benchmark.py [--n 10000]
        [--seed 0] [--warmup 200] [--json-out PATH]
Without --json-out nothing is written; results go to stdout as JSON.
"""
import argparse
import importlib.util
import json
import os
import platform
import subprocess
import sys
import time

from zerocall import Engine, Policy, Schema, __version__ as zerocall_version

# Strict schema-aware comparison: == would count True==1 / 1.0==1 as a
# correct hit. Loaded by path (script / import / discovery alike).
_sc_spec = importlib.util.spec_from_file_location(
    "strict_compare",
    os.path.join(os.path.dirname(os.path.abspath(__file__)),
                 "strict_compare.py"))
_strict = importlib.util.module_from_spec(_sc_spec)
_sc_spec.loader.exec_module(_strict)
strict_equal = _strict.strict_equal

# Each family: (name, schema, generator). generator(i) -> (input, expected)
# with values unseen in training (train uses 1000s, gold 9000s, bench 50000s
# offset by the seed), so hits prove rule generalisation, not answer caching.
FAMILIES = [
    ("invoice", {"invoice_id": "string", "amount_paise": "int"},
     lambda i: (f"Invoice: INV-{i}\nAmount paise: {70000 + i}\n",
                {"invoice_id": f"INV-{i}", "amount_paise": 70000 + i})),
    ("log", {"request_id": "string", "status": "int"},
     lambda i: (f"req=REQ-{i} status={200 + i % 50}\n",
                {"request_id": f"REQ-{i}", "status": 200 + i % 50})),
    ("support", {"ticket_id": "string", "priority": "int"},
     lambda i: (f"Ticket TKT-{i} priority {77 + i % 5}\n",
                {"ticket_id": f"TKT-{i}", "priority": 77 + i % 5})),
]

FALLBACK = {"__fallback__": True}


def percentile_ms(sorted_ns, p):
    """Nearest-rank percentile, returned in milliseconds."""
    if not sorted_ns:
        return None
    rank = max(1, -(-len(sorted_ns) * p // 100))  # ceil(n*p/100)
    return sorted_ns[min(len(sorted_ns), rank) - 1] / 1e6


def summarise(times_ns, n, correct, callback_calls, failures):
    times_ns = sorted(times_ns)
    return {
        "n": n,
        "correct": correct,
        "incorrect": n - correct - failures,
        "failures": failures,
        "callback_calls": callback_calls,
        "p50_ms": percentile_ms(times_ns, 50),
        "p95_ms": percentile_ms(times_ns, 95),
        "p99_ms": percentile_ms(times_ns, 99),
        "min_ms": times_ns[0] / 1e6 if times_ns else None,
        "max_ms": times_ns[-1] / 1e6 if times_ns else None,
    }


def run_phase(fn, cases, expected_of, schema=None):
    """Time fn(text) over cases; count correct results and exceptions.

    expected_of(case) gives the value fn must return for a correct count.
    Exceptions are counted as failures, never silently swallowed: they are
    reported in the summary and make the run exit non-zero (see main).
    """
    times, correct, failures = [], 0, 0
    for case in cases:
        text = case[0]
        t0 = time.perf_counter_ns()
        try:
            out = fn(text)
        except Exception:
            failures += 1
            times.append(time.perf_counter_ns() - t0)
            continue
        times.append(time.perf_counter_ns() - t0)
        correct += strict_equal(out, expected_of(case), schema)
    return times, correct, failures


def benchmark_family(name, schema, gen, n, seed, warmup):
    engine = Engine(policy=Policy(mode="off"))
    task = engine.task(namespace="bench", name=name, version="1", schema=Schema(schema))
    calls = {"n": 0}

    @task.optimize
    def fn(text):
        calls["n"] += 1
        return dict(FALLBACK)

    candidate = task.fit([gen(1000 + i) for i in range(3)], label_source="gold")
    report = task.evaluate(candidate, [gen(9000 + i) for i in range(299)], label_source="gold")
    if not report.meets_default_policy:
        raise RuntimeError(f"{name}: synthetic gold gate failed: {report}")
    task.approve(candidate, report)
    task.set_mode("serve")

    hit_cases = [gen(50000 + seed + i) for i in range(n)]
    # Miss inputs match no learned layout; callback must run exactly once each.
    miss_cases = [(f"unrecognised format {seed}-{i}\n", FALLBACK) for i in range(n)]

    for text, _ in hit_cases[:warmup]:  # warm caches/JIT-free paths, uncounted
        fn(text)

    calls["n"] = 0
    times, correct, failures = run_phase(fn, hit_cases, lambda case: case[1], schema)
    hit = summarise(times, n, correct, calls["n"], failures)
    hit["expected_callback_calls"] = 0

    calls["n"] = 0
    times, correct, failures = run_phase(fn, miss_cases, lambda case: FALLBACK)
    miss = summarise(times, n, correct, calls["n"], failures)
    miss["expected_callback_calls"] = n

    # Baseline: the same stub callback invoked directly, no ZeroCall routing.
    def stub(text):
        return dict(FALLBACK)

    times, correct, failures = run_phase(stub, miss_cases, lambda case: FALLBACK)
    baseline = summarise(times, n, correct, n, failures)

    stats = task.stats()
    return {
        "hit": hit,
        "miss": miss,
        "callback_only_baseline": baseline,
        "engine_stats": {k: stats[k] for k in
                         ("hits", "misses", "conflicts", "generation", "active_candidate")},
    }


def host_info():
    git_commit = None
    try:
        git_commit = subprocess.run(
            ["git", "rev-parse", "HEAD"], capture_output=True, text=True,
            timeout=5, cwd=os.path.dirname(os.path.abspath(__file__)),
        ).stdout.strip() or None
    except Exception:
        git_commit = None
    return {
        "platform": platform.platform(),
        "machine": platform.machine(),
        "python": sys.version.split()[0],
        "cpu_count": os.cpu_count(),
        "zerocall_version": zerocall_version,
        "git_commit": git_commit,  # null if not run inside a git checkout
    }


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--n", type=int, default=10000, help="inputs per phase/family")
    parser.add_argument("--seed", type=int, default=0,
                        help="deterministic input offset (workload has no randomness)")
    parser.add_argument("--warmup", type=int, default=200, help="uncounted warmup hits")
    parser.add_argument("--json-out", default=None, help="also write JSON results here")
    args = parser.parse_args(argv)
    if args.n <= 0 or args.warmup < 0:
        parser.error("--n must be > 0 and --warmup >= 0")

    families = {}
    ok = True
    for name, schema, gen in FAMILIES:
        result = benchmark_family(name, schema, gen, args.n, args.seed,
                                  min(args.warmup, args.n))
        families[name] = result
        hit, miss = result["hit"], result["miss"]
        # Mechanics invariants: any violation is a benchmark failure, not a
        # number to report quietly.
        ok &= (hit["callback_calls"] == 0 and hit["correct"] == args.n
               and hit["failures"] == 0)
        ok &= (miss["callback_calls"] == args.n and miss["correct"] == args.n
               and miss["failures"] == 0)

    payload = {
        "kind": "synthetic-mechanics-only",
        "synthetic": True,
        "real_provider_evidence": False,
        "note": "Local stub callback, generated inputs. Not evidence of real "
                "provider savings, latency, or accuracy (ZC-014/RG-03 BLOCKED).",
        "seed": args.seed,
        "n_per_phase": args.n,
        "warmup": args.warmup,
        "percentile_method": "nearest-rank",
        "comparison": "strict schema-aware (strict_compare.py)",
        "host": host_info(),
        "invariants_ok": bool(ok),
        "families": families,
    }
    text = json.dumps(payload, indent=2)
    print(text)
    if args.json_out:
        with open(args.json_out, "w", encoding="utf-8") as fh:
            fh.write(text + "\n")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
