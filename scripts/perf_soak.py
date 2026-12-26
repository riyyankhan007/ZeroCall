#!/usr/bin/env python3
"""ZeroCall perf/soak measurement (RG-04/RG-05/RG-07 mechanics evidence).

Synthetic workload only: a locally approved invoice-layout rule served
through the Python SDK against a stub callback. This measures SDK-to-local
hit/miss mechanics on this host; it is NOT real-provider latency, cost, or
accuracy evidence (RG-03 stays BLOCKED without a real workload).

What runs (defaults):
  * latency sample: --latency-ops timed single-thread wrapper hits and
    misses (perf_counter_ns per op, timer overhead included), plus three
    labelled baselines on the same inputs: stub callback only, a
    hand-written parser for this layout, and an exact-input dict cache
    (repeated pool inputs, so cache hits are NOT comparable to unseen
    inputs -- included only to price dict lookup).
  * throughput/soak phases: --ops hit ops (default 1,000,000) and
    --miss-ops miss ops (default 100,000) at each concurrency level in
    --concurrency (default 1,8,32), Python threads sharing one task.
    NOTE: the PyO3 adapter detaches from the GIL around heavy pure-Rust
    core calls (fit/evaluate/import/export/approve, and decide only
    for inputs >= 4096 bytes; small-input decide stays attached --
    measured faster, see crates/zerocall-python/src/lib.rs). Python
    wrapper/conversion work remains GIL-bound, so thread scaling here
    measures SDK throughput, not pure native parallelism. See
    scripts/concurrency_bench.py.
  * optional --soak-seconds S: extra hit loop at 8 threads until the
    deadline, for RSS-growth observation.
  * RSS: VmRSS sampled before/after each phase and by a 50 ms sampler
    thread during phases (Linux /proc; ru_maxrss peak elsewhere).

Invariants (any violation -> exit 1, never silently reported as a number):
  hit phase callback calls == 0 and engine stats hits delta == ops;
  miss phase callback calls == miss-ops and stats misses delta == miss-ops;
  every 1024th result per worker is checked for exact value AND exact
  types (type(x) is int/str -- bool/float lookalikes fail).

Usage:
    PYTHONPATH=python python3 scripts/perf_soak.py \
        [--ops 1000000] [--miss-ops 100000] [--concurrency 1,8,32] \
        [--latency-ops 20000] [--soak-seconds 0] [--json-out PATH]
Exit 0 = invariants held, 1 = invariant broken / setup failed.
"""
import argparse
import hashlib
import json
import os
import platform
import sys
import threading
import time
from pathlib import Path

POOL_SIZE = 4096
FALLBACK = {"invoice_id": "UNKNOWN", "amount_paise": -1}


def example(i):
    return (f"Invoice: INV-{i}\nAmount paise: {70000 + i}\n",
            {"invoice_id": f"INV-{i}", "amount_paise": 70000 + i})


def rss_bytes():
    """Current RSS if the platform exposes it, else None."""
    try:
        for line in Path("/proc/self/status").read_text().splitlines():
            if line.startswith("VmRSS:"):
                return int(line.split()[1]) * 1024
    except OSError:
        pass
    return None


def peak_rss_bytes():
    try:
        import resource
        peak = resource.getrusage(resource.RUSAGE_SELF).ru_maxrss
        return peak if platform.system() == "Darwin" else peak * 1024
    except Exception:
        return None


class RssSampler(threading.Thread):
    def __init__(self):
        super().__init__(daemon=True)
        self.stop_event = threading.Event()
        self.peak = rss_bytes() or 0
        self.samples = 0

    def run(self):
        while not self.stop_event.wait(0.05):
            cur = rss_bytes()
            if cur:
                self.samples += 1
                self.peak = max(self.peak, cur)


def percentile_ms(sorted_ns, p):
    if not sorted_ns:
        return None
    rank = max(1, -(-len(sorted_ns) * p // 100))  # nearest-rank ceil
    return round(sorted_ns[min(len(sorted_ns), rank) - 1] / 1e6, 6)


def latency_summary(times_ns):
    s = sorted(times_ns)
    return {
        "n": len(s),
        "p50_ms": percentile_ms(s, 50),
        "p95_ms": percentile_ms(s, 95),
        "p99_ms": percentile_ms(s, 99),
        "min_ms": round(s[0] / 1e6, 6) if s else None,
        "max_ms": round(s[-1] / 1e6, 6) if s else None,
    }


def strict_equal(out, expected):
    return (isinstance(out, dict) and set(out) == set(expected)
            and type(out["invoice_id"]) is str
            and type(out["amount_paise"]) is int
            and out == expected)


def manual_parse(text):
    """Hand-written parser baseline for exactly this layout."""
    lines = text.split("\n")
    return {"invoice_id": lines[0][len("Invoice: "):],
            "amount_paise": int(lines[1][len("Amount paise: "):])}


def build_task():
    from zerocall import Engine, Policy, Schema
    engine = Engine(policy=Policy(mode="off"))
    task = engine.task(namespace="perf-soak", name="invoice", version="1",
                       schema=Schema({"invoice_id": "string",
                                      "amount_paise": "int"}))
    state = {"calls": 0}
    lock = threading.Lock()

    @task.optimize
    def extract(text):
        with lock:
            state["calls"] += 1
        return dict(FALLBACK)

    candidate = task.fit([example(1000 + i) for i in range(3)],
                         label_source="gold")
    report = task.evaluate(candidate,
                           [example(9000 + i) for i in range(299)],
                           label_source="gold")
    if not report.meets_default_policy:
        raise RuntimeError(f"synthetic gold gate failed: {report}")
    task.approve(candidate, report)
    task.set_mode("serve")
    return task, extract, state


def run_phase(fn, pool, total_ops, workers, expected_of, label):
    """Run total_ops calls split across workers; verify sampled results."""
    per = [total_ops // workers + (1 if w < total_ops % workers else 0)
           for w in range(workers)]
    errors = []
    checked = [0] * workers
    barrier = threading.Barrier(workers)

    def work(w):
        n = per[w]
        offset = (w * 7919) % len(pool)
        try:
            barrier.wait(timeout=60)
            for i in range(n):
                text, expected = pool[(offset + i) % len(pool)]
                out = fn(text)
                if i % 1024 == 0 or i == n - 1:
                    checked[w] += 1
                    if not strict_equal(out, expected_of(expected)):
                        errors.append(f"{label} worker {w} op {i}: "
                                      f"wrong result {out!r}")
                        return
        except Exception as exc:  # counted, reported, exit 1 -- not hidden
            errors.append(f"{label} worker {w}: {type(exc).__name__}: {exc}")

    sampler = RssSampler()
    rss_before = rss_bytes()
    sampler.start()
    threads = [threading.Thread(target=work, args=(w,))
               for w in range(workers)]
    t0 = time.perf_counter()
    for t in threads:
        t.start()
    for t in threads:
        t.join()
    wall = time.perf_counter() - t0
    sampler.stop_event.set()
    sampler.join(timeout=2)
    rss_after = rss_bytes()
    mib = 1024 * 1024
    return {
        "label": label,
        "ops": total_ops,
        "workers": workers,
        "wall_seconds": round(wall, 4),
        "ops_per_second": round(total_ops / wall) if wall > 0 else None,
        "mean_us_per_op": round(wall * 1e6 / total_ops, 3),
        "sampled_results_checked": sum(checked),
        "errors": errors[:10],
        "rss_before_mib": round(rss_before / mib, 2) if rss_before else None,
        "rss_after_mib": round(rss_after / mib, 2) if rss_after else None,
        "rss_peak_sampled_mib": round(sampler.peak / mib, 2) if sampler.peak else None,
        "rss_samples": sampler.samples,
    }


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--ops", type=int, default=1_000_000,
                        help="hit ops per concurrency level")
    parser.add_argument("--miss-ops", type=int, default=100_000,
                        help="miss ops per concurrency level")
    parser.add_argument("--concurrency", default="1,8,32")
    parser.add_argument("--latency-ops", type=int, default=20_000)
    parser.add_argument("--soak-seconds", type=float, default=0.0,
                        help="extra 8-thread hit loop duration (0 = skip)")
    parser.add_argument("--json-out", default=None)
    args = parser.parse_args(argv)
    try:
        levels = [int(x) for x in args.concurrency.split(",") if x.strip()]
    except ValueError:
        parser.error("--concurrency must be comma-separated ints")
    if args.ops <= 0 or args.miss_ops < 0 or args.latency_ops <= 0 \
            or not levels or any(w <= 0 for w in levels) \
            or args.soak_seconds < 0:
        parser.error("--ops/--latency-ops/--concurrency must be positive")

    try:
        task, extract, state = build_task()
    except Exception as exc:
        print(f"FAIL perf_soak setup: {type(exc).__name__}: {exc}\n"
              "hint: build the native module (maturin develop --release) "
              "or run with PYTHONPATH=python if _native is built in-tree",
              file=sys.stderr)
        return 1

    hit_pool = [example(50000 + i) for i in range(POOL_SIZE)]
    miss_pool = [(f"unrecognised format {i}\n", FALLBACK)
                 for i in range(POOL_SIZE)]

    # Warmup (uncounted): first-touch native/allocator paths.
    for text, _ in hit_pool[:200]:
        extract(text)

    failures = []

    # --- latency sample (single thread, per-op timer) ---
    def timed(fn, pool, n):
        times, bad = [], 0
        for i in range(n):
            text, expected = pool[i % len(pool)]
            t0 = time.perf_counter_ns()
            out = fn(text)
            times.append(time.perf_counter_ns() - t0)
            if not strict_equal(out, expected):
                bad += 1
        return latency_summary(times), bad

    state["calls"] = 0
    hit_lat, hit_bad = timed(extract, hit_pool, args.latency_ops)
    hit_lat_calls = state["calls"]
    state["calls"] = 0
    miss_lat, miss_bad = timed(extract, miss_pool, args.latency_ops)
    miss_lat_calls = state["calls"]

    def stub(text):
        return dict(FALLBACK)
    stub_lat, _ = timed(stub, miss_pool, args.latency_ops)
    manual_lat, manual_bad = timed(manual_parse, hit_pool, args.latency_ops)
    cache = {text: dict(exp) for text, exp in hit_pool}
    cache_lat, cache_bad = timed(lambda t: dict(cache[t]), hit_pool,
                                 args.latency_ops)
    if hit_bad or hit_lat_calls != 0:
        failures.append(f"latency hit: {hit_bad} wrong, "
                        f"{hit_lat_calls} callback calls (want 0)")
    if miss_bad or miss_lat_calls != args.latency_ops:
        failures.append(f"latency miss: {miss_bad} wrong, "
                        f"{miss_lat_calls} callback calls "
                        f"(want {args.latency_ops})")
    if manual_bad or cache_bad:
        failures.append("baseline parser/cache produced wrong results")

    # --- throughput phases per concurrency level ---
    phases = []
    for workers in levels:
        stats0 = task.stats()
        state["calls"] = 0
        hit = run_phase(extract, hit_pool, args.ops, workers,
                        lambda e: e, f"hit@{workers}")
        hit["callback_calls"] = state["calls"]
        stats1 = task.stats()
        hit["stats_hits_delta"] = stats1["hits"] - stats0["hits"]
        if hit["errors"] or hit["callback_calls"] != 0 \
                or hit["stats_hits_delta"] != args.ops:
            failures.append(f"hit@{workers}: errors={hit['errors']} "
                            f"callback={hit['callback_calls']} "
                            f"stats_hits_delta={hit['stats_hits_delta']} "
                            f"(want 0 errors, 0 calls, {args.ops} hits)")
        phases.append(hit)
        if args.miss_ops:
            stats0 = task.stats()
            state["calls"] = 0
            miss = run_phase(extract, miss_pool, args.miss_ops, workers,
                             lambda e: e, f"miss@{workers}")
            miss["callback_calls"] = state["calls"]
            stats1 = task.stats()
            miss["stats_misses_delta"] = stats1["misses"] - stats0["misses"]
            if miss["errors"] or miss["callback_calls"] != args.miss_ops \
                    or miss["stats_misses_delta"] != args.miss_ops:
                failures.append(
                    f"miss@{workers}: errors={miss['errors']} "
                    f"callback={miss['callback_calls']} "
                    f"stats_misses_delta={miss['stats_misses_delta']} "
                    f"(want 0 errors, {args.miss_ops} calls/misses)")
            phases.append(miss)

    soak = None
    if args.soak_seconds > 0:
        # Reuse run_phase in chunks until the deadline; chunk size keeps
        # the overshoot bounded and RSS is sampled per chunk.
        deadline = time.perf_counter() + args.soak_seconds
        total, chunks, state["calls"] = 0, [], 0
        stats0 = task.stats()
        while time.perf_counter() < deadline:
            chunk = run_phase(extract, hit_pool, 200_000, 8,
                              lambda e: e, "soak-hit@8")
            chunks.append(chunk)
            total += chunk["ops"]
            if chunk["errors"]:
                failures.append(f"soak: {chunk['errors']}")
                break
        stats1 = task.stats()
        soak = {
            "requested_seconds": args.soak_seconds,
            "ops": total,
            "chunks": len(chunks),
            "callback_calls": state["calls"],
            "stats_hits_delta": stats1["hits"] - stats0["hits"],
            "rss_first_mib": chunks[0]["rss_before_mib"] if chunks else None,
            "rss_last_mib": chunks[-1]["rss_after_mib"] if chunks else None,
            "rss_peak_sampled_mib": max(
                (c["rss_peak_sampled_mib"] or 0) for c in chunks) or None,
        }
        if soak["callback_calls"] != 0 or soak["stats_hits_delta"] != total:
            failures.append(f"soak invariants: {soak}")

    mib = 1024 * 1024
    peak = peak_rss_bytes()
    native = Path(__file__).resolve().parent.parent / "python" / "zerocall"
    native_files = sorted(native.glob("_native*.so")) + \
        sorted(native.glob("_native*.pyd"))
    payload = {
        "kind": "synthetic-perf-soak",
        "classification": "synthetic",
        "measured_locally": True,
        "real_provider_evidence": False,
        "note": "Stub callback, generated invoice layout, Python threads "
                "(small-input decide GIL-attached by measurement; wrapper GIL-bound). Mechanics "
                "only -- not provider latency/cost/accuracy (RG-03).",
        "host": {
            "platform": platform.platform(),
            "machine": platform.machine(),
            "python": sys.version.split()[0],
            "cpu_count": os.cpu_count(),
        },
        "native_module": [
            {"path": str(p.relative_to(native.parent.parent)),
             "bytes": p.stat().st_size,
             "sha256": hashlib.sha256(p.read_bytes()).hexdigest()}
            for p in native_files
        ],
        "config": {
            "ops_per_level": args.ops,
            "miss_ops_per_level": args.miss_ops,
            "concurrency": levels,
            "latency_ops": args.latency_ops,
            "soak_seconds": args.soak_seconds,
            "pool_size": POOL_SIZE,
            "percentile_method": "nearest-rank",
            "verification": "exact value+type on every 1024th result per "
                            "worker; callback/stats invariants on all ops",
        },
        "latency": {
            "hit": hit_lat,
            "miss": miss_lat,
            "baseline_stub_callback_only": stub_lat,
            "baseline_manual_parser": manual_lat,
            "baseline_exact_cache_repeated_pool": cache_lat,
        },
        "phases": phases,
        "soak": soak,
        "peak_rss_mib_process": round(peak / mib, 2) if peak else None,
        "invariants_ok": not failures,
        "failures": failures,
    }
    text = json.dumps(payload, indent=2)
    print(text)
    if args.json_out:
        Path(args.json_out).write_text(text + "\n", encoding="utf-8")
    if failures:
        print("FAIL perf_soak invariants: " + "; ".join(failures),
              file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
