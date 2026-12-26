#!/usr/bin/env python3
"""ZeroCall concurrency benchmark (P02 / RG-07 mechanics evidence).

Synthetic invoice-layout workload only. Measures Python-thread scaling
of the serving hit path (Task.decide and the optimize wrapper) and of
parallel fit+evaluate on distinct tasks. The PyO3 adapter detaches
from the GIL around pure-Rust core calls (fit/evaluate/decide/explain/
shadow_decide/import/export/approve), so thread scaling here is the
test of whether that detach actually buys parallelism on this host;
Python-side conversion/wrapper work remains GIL-bound and is included,
labelled, in the wrapper numbers. NOT real-provider evidence (RG-03
stays BLOCKED without a real workload).

Invariants (violation -> exit 1): every decide is a hit with the exact
expected value (checked on a per-worker sample, counted on all), the
wrapper callback is never called on hits, stats hits delta == ops.

Usage:
    PYTHONPATH=python python3 scripts/concurrency_bench.py \
        [--ops-per-thread 50000] [--threads 1,2,4,8] [--repeats 3] \
        [--json-out PATH]
"""
import argparse
import json
import os
import platform
import statistics
import sys
import threading
import time

sys.path.insert(0, os.path.join(os.path.dirname(__file__), "..", "python"))


def ex(i, amt):
    return (f"Invoice: INV-{i}\nAmount paise: {amt}\n",
            {"invoice_id": f"INV-{i}", "amount_paise": amt})


def approved_task(engine, name):
    from zerocall import Schema
    task = engine.task(namespace="bench", name=name, version="1",
                       schema=Schema({"invoice_id": "string",
                                      "amount_paise": "int"}))
    cand = task.fit([ex(1001, 45000), ex(1002, 66000), ex(1003, 12000)],
                    label_source="gold")
    report = task.evaluate(
        cand, [ex(9000 + i, 1000 + i) for i in range(299)],
        label_source="gold")
    task.approve(cand, report)
    task.set_mode("serve")
    return task


def run_decide(task, threads, ops_per_thread):
    inputs = [ex(20000 + i, 50000 + i) for i in range(1024)]
    errors = []

    def worker(wid):
        try:
            for n in range(ops_per_thread):
                text, want = inputs[(wid * 131 + n) % len(inputs)]
                d = task.decide(text)
                if d.get("kind") != "hit":
                    errors.append(f"worker {wid}: miss {d}")
                    return
                if n % 512 == 0 and d.get("value") != want:
                    errors.append(f"worker {wid}: wrong value {d}")
                    return
        except Exception as e:  # noqa: BLE001 - reported as invariant fail
            errors.append(f"worker {wid}: {e!r}")

    before = task.stats()["hits"]
    start = time.perf_counter()
    pool = [threading.Thread(target=worker, args=(w,))
            for w in range(threads)]
    for t in pool:
        t.start()
    for t in pool:
        t.join()
    elapsed = time.perf_counter() - start
    total = threads * ops_per_thread
    delta = task.stats()["hits"] - before
    if errors or delta != total:
        raise SystemExit(f"invariant broken: errors={errors[:3]} "
                         f"stats hits delta {delta} != ops {total}")
    return {"threads": threads, "ops": total, "seconds": round(elapsed, 4),
            "ops_per_second": round(total / elapsed)}


def run_wrapper(task, threads, ops_per_thread):
    calls = []
    lock = threading.Lock()

    @task.optimize
    def extract(text):
        with lock:
            calls.append(text)
        return {"invoice_id": "FROM-LLM", "amount_paise": -1}

    inputs = [ex(30000 + i, 60000 + i) for i in range(1024)]
    errors = []

    def worker(wid):
        try:
            for n in range(ops_per_thread):
                text, want = inputs[(wid * 131 + n) % len(inputs)]
                got = extract(text)
                if n % 512 == 0 and got != want:
                    errors.append(f"worker {wid}: wrong value {got}")
                    return
        except Exception as e:  # noqa: BLE001
            errors.append(f"worker {wid}: {e!r}")

    start = time.perf_counter()
    pool = [threading.Thread(target=worker, args=(w,))
            for w in range(threads)]
    for t in pool:
        t.start()
    for t in pool:
        t.join()
    elapsed = time.perf_counter() - start
    total = threads * ops_per_thread
    if errors or calls:
        raise SystemExit(f"invariant broken: errors={errors[:3]} "
                         f"callback calls {len(calls)} != 0")
    return {"threads": threads, "ops": total, "seconds": round(elapsed, 4),
            "ops_per_second": round(total / elapsed)}


def run_fit_evaluate(engine, threads, rounds):
    """Parallel fit+evaluate(299 gold) on distinct tasks per round."""
    errors = []

    def worker(wid):
        try:
            for r in range(rounds):
                approved_task(engine, f"fit-{wid}-{r}")
        except Exception as e:  # noqa: BLE001
            errors.append(f"worker {wid}: {e!r}")

    start = time.perf_counter()
    pool = [threading.Thread(target=worker, args=(w,))
            for w in range(threads)]
    for t in pool:
        t.start()
    for t in pool:
        t.join()
    elapsed = time.perf_counter() - start
    if errors:
        raise SystemExit(f"invariant broken: {errors[:3]}")
    total = threads * rounds
    return {"threads": threads, "fit_evaluate_cycles": total,
            "seconds": round(elapsed, 4),
            "cycles_per_second": round(total / elapsed, 2)}


def median_run(fn, repeats):
    runs = [fn() for _ in range(repeats)]
    key = "ops_per_second" if "ops_per_second" in runs[0] \
        else "cycles_per_second"
    med = dict(runs[0])
    med[key] = statistics.median(r[key] for r in runs)
    med["repeats"] = repeats
    med["all_" + key] = [r[key] for r in runs]
    return med


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--ops-per-thread", type=int, default=50000)
    ap.add_argument("--threads", default="1,2,4,8")
    ap.add_argument("--repeats", type=int, default=3)
    ap.add_argument("--fit-rounds", type=int, default=10)
    ap.add_argument("--json-out")
    args = ap.parse_args()
    thread_counts = [int(x) for x in args.threads.split(",") if x]

    from zerocall import Engine, Policy
    engine = Engine(policy=Policy(mode="off"))
    task = approved_task(engine, "extract_invoice")

    # Warm up JIT-free paths / allocator before timing.
    run_decide(task, 1, 2000)

    result = {
        "kind": "synthetic-concurrency-benchmark",
        "synthetic": True,
        "real_provider_evidence": False,
        "host": {"platform": platform.platform(),
                 "python": platform.python_version(),
                 "cpu_count": os.cpu_count()},
        "gil_detach": "py.detach around fit/evaluate/import_artifact/"
                      "export_candidate/approve always, decide/explain/"
                      "shadow_decide only for inputs >= 4096 bytes "
                      "(unconditional decide detach measured worse: "
                      "GIL reacquire contention > ~1us Rust work); "
                      "Python conversion stays under the GIL",
        "decide": [], "wrapper": [], "fit_evaluate": [],
        "invariants_ok": True,
    }
    for t in thread_counts:
        result["decide"].append(median_run(
            lambda t=t: run_decide(task, t, args.ops_per_thread),
            args.repeats))
        result["wrapper"].append(median_run(
            lambda t=t: run_wrapper(task, t, args.ops_per_thread),
            args.repeats))
        result["fit_evaluate"].append(median_run(
            lambda t=t: run_fit_evaluate(engine, t, args.fit_rounds),
            args.repeats))
    for section in ("decide", "wrapper", "fit_evaluate"):
        rows = result[section]
        key = "ops_per_second" if "ops_per_second" in rows[0] \
            else "cycles_per_second"
        base = rows[0][key]
        for row in rows:
            row["scaling_vs_1_thread"] = round(row[key] / base, 3) \
                if base else None
    text = json.dumps(result, indent=2)
    print(text)
    if args.json_out:
        with open(args.json_out, "w") as f:
            f.write(text + "\n")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
