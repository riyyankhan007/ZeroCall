#!/usr/bin/env python3
"""ZeroCall long soak (RG-07 memory-growth / stability evidence).

Synthetic invoice-layout workload only; NOT real-provider evidence
(RG-03 stays BLOCKED). Built to run for multiple hours unattended:

  * time-boxed (--duration-seconds, e.g. 14400 for 4h), not op-boxed;
  * mixed serving traffic through the public wrapper: ~90% hits on
    unseen inputs, ~10% misses (callback exactly once, counted);
  * RSS sampled every --sample-seconds (Linux /proc VmRSS; ru_maxrss
    peak elsewhere), with first/last/peak and a least-squares
    growth slope (MiB/hour) over the samples;
  * checkpoint JSONL appended + fsynced every --checkpoint-seconds,
    so a killed multi-hour run still yields its samples;
  * SIGTERM/SIGINT stop gracefully and still write the final JSON;
  * bounded script memory: counters + samples only, no per-op storage
    (latency is a fixed-size reservoir sample);
  * invariants checked continuously and at exit: hit results exact
    (sampled), callback calls == misses, stats hits/misses deltas ==
    counted hits/misses. Any violation -> exit 1 with the JSON still
    written and "invariants_ok": false.

Usage:
    PYTHONPATH=python python3 scripts/soak.py \
        --duration-seconds 14400 --threads 4 \
        --json-out evidence/soak.json \
        --checkpoint-out evidence/soak.checkpoint.jsonl
Exit 0 = duration completed (or graceful stop) with invariants held.
"""
import argparse
import json
import os
import platform
import random
import signal
import sys
import threading
import time
from pathlib import Path

sys.path.insert(0, os.path.join(os.path.dirname(__file__), "..", "python"))

STOP = threading.Event()


def rss_bytes():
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
    except Exception:  # noqa: BLE001
        return None


def ex(i, amt):
    return (f"Invoice: INV-{i}\nAmount paise: {amt}\n",
            {"invoice_id": f"INV-{i}", "amount_paise": amt})


def slope_mib_per_hour(samples):
    """Least-squares RSS slope; samples = [(elapsed_s, rss_bytes)]."""
    pts = [(t, r) for t, r in samples if r]
    if len(pts) < 2:
        return None
    n = len(pts)
    mt = sum(t for t, _ in pts) / n
    mr = sum(r for _, r in pts) / n
    den = sum((t - mt) ** 2 for t, _ in pts)
    if den == 0:
        return None
    slope_bps = sum((t - mt) * (r - mr) for t, r in pts) / den
    return round(slope_bps * 3600 / (1024 * 1024), 4)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--duration-seconds", type=float, default=3600.0)
    ap.add_argument("--threads", type=int, default=4)
    ap.add_argument("--miss-fraction", type=float, default=0.1)
    ap.add_argument("--sample-seconds", type=float, default=5.0)
    ap.add_argument("--checkpoint-seconds", type=float, default=60.0)
    ap.add_argument("--max-rss-mib", type=float, default=0.0,
                    help="fail if sampled RSS exceeds this (0 = no cap)")
    ap.add_argument("--json-out")
    ap.add_argument("--checkpoint-out")
    args = ap.parse_args()

    def _stop(signum, _frame):
        STOP.set()
    signal.signal(signal.SIGTERM, _stop)
    signal.signal(signal.SIGINT, _stop)

    from zerocall import Engine, Policy, Schema
    engine = Engine(policy=Policy(mode="off"))
    task = engine.task(namespace="soak", name="extract_invoice",
                       version="1",
                       schema=Schema({"invoice_id": "string",
                                      "amount_paise": "int"}))
    cand = task.fit([ex(1001, 45000), ex(1002, 66000), ex(1003, 12000)],
                    label_source="gold")
    report = task.evaluate(
        cand, [ex(9000 + i, 1000 + i) for i in range(299)],
        label_source="gold")
    task.approve(cand, report)
    task.set_mode("serve")

    lock = threading.Lock()
    counters = {"hits": 0, "misses": 0, "callback_calls": 0, "errors": []}
    latency_ns = []  # reservoir, capped
    RESERVOIR = 4096

    @task.optimize
    def extract(text):
        with lock:
            counters["callback_calls"] += 1
        return {"invoice_id": "FROM-LLM", "amount_paise": -1}

    def worker(wid):
        rng = random.Random(1234 + wid)
        n = 0
        while not STOP.is_set():
            n += 1
            i = 100000 + wid * 10000000 + n
            if rng.random() < args.miss_fraction:
                text = f"Invoice: INV-{i}\nTotal paise: {i}\n"  # miss
                want_hit = False
            else:
                text, want = ex(i, 70000 + (i % 100000))
                want_hit = True
            t0 = time.perf_counter_ns()
            got = extract(text)
            dt = time.perf_counter_ns() - t0
            with lock:
                if want_hit:
                    counters["hits"] += 1
                    if n % 1024 == 0 and got != want:
                        counters["errors"].append(
                            f"worker {wid}: hit value {got} != {want}")
                else:
                    counters["misses"] += 1
                    if got != {"invoice_id": "FROM-LLM",
                               "amount_paise": -1}:
                        counters["errors"].append(
                            f"worker {wid}: miss passthrough {got}")
                if len(latency_ns) < RESERVOIR:
                    latency_ns.append(dt)
                elif rng.random() < RESERVOIR / max(n, 1):
                    latency_ns[rng.randrange(RESERVOIR)] = dt
            if counters["errors"]:
                STOP.set()
                return

    stats_before = task.stats()
    samples = []
    start = time.monotonic()
    deadline = start + args.duration_seconds
    pool = [threading.Thread(target=worker, args=(w,), daemon=True)
            for w in range(args.threads)]
    for t in pool:
        t.start()

    checkpoint = None
    if args.checkpoint_out:
        checkpoint = open(args.checkpoint_out, "a", buffering=1)
    last_checkpoint = 0.0
    stopped_early = False
    while True:
        now = time.monotonic()
        elapsed = now - start
        samples.append((round(elapsed, 3), rss_bytes()))
        if checkpoint and elapsed - last_checkpoint >= \
                args.checkpoint_seconds:
            last_checkpoint = elapsed
            with lock:
                snap = dict(counters)
                snap.pop("errors", None)
            checkpoint.write(json.dumps({
                "elapsed_seconds": round(elapsed, 3),
                "rss_bytes": samples[-1][1], **snap}) + "\n")
            checkpoint.flush()
            os.fsync(checkpoint.fileno())
        if STOP.is_set():
            stopped_early = elapsed < args.duration_seconds
            break
        if now >= deadline:
            break
        STOP.wait(min(args.sample_seconds, max(0.0, deadline - now)))
    STOP.set()
    for t in pool:
        t.join(timeout=30)
    elapsed = time.monotonic() - start
    if checkpoint:
        checkpoint.close()

    stats_after = task.stats()
    with lock:
        final = dict(counters)
    rss_vals = [r for _, r in samples if r]
    lat = sorted(latency_ns)

    def pct(p):
        if not lat:
            return None
        rank = max(1, -(-len(lat) * p // 100))
        return round(lat[min(len(lat), rank) - 1] / 1e6, 6)

    invariants_ok = (
        not final["errors"]
        and final["callback_calls"] == final["misses"]
        and stats_after["hits"] - stats_before["hits"] == final["hits"]
        and stats_after["misses"] - stats_before["misses"]
        == final["misses"])
    result = {
        "kind": "synthetic-soak",
        "synthetic": True,
        "real_provider_evidence": False,
        "host": {"platform": platform.platform(),
                 "python": platform.python_version(),
                 "cpu_count": os.cpu_count()},
        "requested_duration_seconds": args.duration_seconds,
        "elapsed_seconds": round(elapsed, 3),
        "stopped_early": stopped_early,
        "threads": args.threads,
        "miss_fraction": args.miss_fraction,
        "hits": final["hits"],
        "misses": final["misses"],
        "callback_calls": final["callback_calls"],
        "ops_per_second": round(
            (final["hits"] + final["misses"]) / elapsed)
        if elapsed else None,
        "latency_sample_ms": {"n": len(lat), "p50": pct(50),
                              "p95": pct(95), "p99": pct(99)},
        "rss": {
            "samples": len(samples),
            "sample_interval_seconds": args.sample_seconds,
            "first_mib": round(rss_vals[0] / 1048576, 3)
            if rss_vals else None,
            "last_mib": round(rss_vals[-1] / 1048576, 3)
            if rss_vals else None,
            "peak_sampled_mib": round(max(rss_vals) / 1048576, 3)
            if rss_vals else None,
            "peak_process_mib": round(peak_rss_bytes() / 1048576, 3)
            if peak_rss_bytes() else None,
            "growth_slope_mib_per_hour": slope_mib_per_hour(samples),
            # Warmup allocation inflates the full-run slope on short
            # runs; the second-half slope is the steadier signal.
            "growth_slope_second_half_mib_per_hour":
                slope_mib_per_hour(samples[len(samples) // 2:]),
            "series": [[t, round(r / 1048576, 3) if r else None]
                       for t, r in samples],
        },
        "invariants_ok": invariants_ok,
        "errors": final["errors"][:10],
        "limits": "Synthetic layout, stub callback, one host; a "
                  "bounded run does not prove multi-hour stability "
                  "-- rerun with --duration-seconds 14400+ for that.",
    }
    if args.max_rss_mib and rss_vals and \
            max(rss_vals) / 1048576 > args.max_rss_mib:
        result["invariants_ok"] = False
        result["errors"].append(
            f"RSS peak {max(rss_vals) / 1048576:.1f} MiB > cap "
            f"{args.max_rss_mib} MiB")
    text = json.dumps(result, indent=2)
    print(text)
    if args.json_out:
        Path(args.json_out).write_text(text + "\n")
    return 0 if result["invariants_ok"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
