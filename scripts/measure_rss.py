#!/usr/bin/env python3
"""Resource/RSS measurement (RG-07 evidence, synthetic workload).

Builds an approved task, serves 10,000 hits and 1,000 misses against a
stub callback, and reports process RSS before/after plus peak RSS.
This is a synthetic mechanics measurement, not real-workload evidence.
The --max-rss-mib bound is a CI regression guard, not an RG-07 threshold
(the constitution gate is assessed by the founder from measurements
like this one, per platform).
Exit 0 = measured within guard, 1 = guard exceeded / invariant broken.
"""
import argparse
import json
import platform
import sys


def current_rss_bytes():
    system = platform.system()
    if system == "Windows":
        import ctypes
        from ctypes import wintypes

        class PROCESS_MEMORY_COUNTERS(ctypes.Structure):
            _fields_ = [
                ("cb", wintypes.DWORD),
                ("PageFaultCount", wintypes.DWORD),
                ("PeakWorkingSetSize", ctypes.c_size_t),
                ("WorkingSetSize", ctypes.c_size_t),
                ("QuotaPeakPagedPoolUsage", ctypes.c_size_t),
                ("QuotaPagedPoolUsage", ctypes.c_size_t),
                ("QuotaPeakNonPagedPoolUsage", ctypes.c_size_t),
                ("QuotaNonPagedPoolUsage", ctypes.c_size_t),
                ("PagefileUsage", ctypes.c_size_t),
                ("PeakPagefileUsage", ctypes.c_size_t),
            ]

        counters = PROCESS_MEMORY_COUNTERS()
        counters.cb = ctypes.sizeof(counters)
        # Declare pointer-sized signatures: without argtypes/restype,
        # ctypes defaults to C int, truncating the 64-bit HANDLE.
        kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
        psapi = ctypes.WinDLL("psapi", use_last_error=True)
        kernel32.GetCurrentProcess.argtypes = []
        kernel32.GetCurrentProcess.restype = wintypes.HANDLE
        psapi.GetProcessMemoryInfo.argtypes = [
            wintypes.HANDLE,
            ctypes.POINTER(PROCESS_MEMORY_COUNTERS),
            wintypes.DWORD,
        ]
        psapi.GetProcessMemoryInfo.restype = wintypes.BOOL
        handle = kernel32.GetCurrentProcess()
        if not psapi.GetProcessMemoryInfo(
                handle, ctypes.byref(counters), counters.cb):
            raise ctypes.WinError(ctypes.get_last_error())
        return counters.WorkingSetSize, counters.PeakWorkingSetSize
    import resource
    peak = resource.getrusage(resource.RUSAGE_SELF).ru_maxrss
    # ru_maxrss is KiB on Linux, bytes on macOS.
    peak_bytes = peak if system == "Darwin" else peak * 1024
    return None, peak_bytes


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--hits", type=int, default=10_000)
    parser.add_argument("--misses", type=int, default=1_000)
    parser.add_argument("--max-rss-mib", type=float, default=256.0,
                        help="CI regression guard for peak RSS (MiB)")
    args = parser.parse_args(argv)
    if args.hits <= 0 or args.misses < 0 or args.max_rss_mib <= 0:
        parser.error("--hits/--max-rss-mib must be > 0, --misses >= 0")

    from zerocall import Engine, Policy, Schema

    rss_before, _ = current_rss_bytes()
    engine = Engine(policy=Policy(mode="off"))
    task = engine.task(namespace="rss-bench", name="invoice", version="1",
                       schema=Schema({"invoice_id": "string",
                                      "amount_paise": "int"}))
    calls = {"n": 0}

    @task.optimize
    def extract(text):
        calls["n"] += 1
        return {"invoice_id": "UNKNOWN", "amount_paise": -1}

    def example(i):
        return (f"Invoice: INV-{i}\nAmount paise: {70000 + i}\n",
                {"invoice_id": f"INV-{i}", "amount_paise": 70000 + i})

    # Labels are generated deterministically above (not model output), so
    # they are gold for this synthetic measurement; evaluate() has no
    # silent gold default (ADR-010).
    candidate = task.fit([example(1000 + i) for i in range(3)],
                         label_source="gold")
    report = task.evaluate(candidate,
                           [example(9000 + i) for i in range(299)],
                           label_source="gold")
    if not report.meets_default_policy:
        print("FAIL rss measurement: synthetic gold gate not met", file=sys.stderr)
        return 1
    task.approve(candidate, report)
    task.set_mode("serve")

    correct = 0
    for i in range(args.hits):
        text, expected = example(50000 + i)
        correct += extract(text) == expected
    hit_calls = calls["n"]
    for i in range(args.misses):
        extract(f"unrecognised format {i}\n")
    miss_calls = calls["n"] - hit_calls

    rss_after, peak = current_rss_bytes()
    mib = 1024 * 1024
    result = {
        "kind": "synthetic-rss-measurement",
        "real_provider_evidence": False,
        "platform": platform.platform(),
        "python": sys.version.split()[0],
        "hits": args.hits,
        "hit_correct": correct,
        "hit_callback_calls": hit_calls,
        "misses": args.misses,
        "miss_callback_calls": miss_calls,
        "rss_before_mib": round(rss_before / mib, 2) if rss_before else None,
        "rss_after_mib": round(rss_after / mib, 2) if rss_after else None,
        "peak_rss_mib": round(peak / mib, 2),
        "max_rss_mib_guard": args.max_rss_mib,
    }
    print(json.dumps(result, indent=2))
    if correct != args.hits or hit_calls != 0 or miss_calls != args.misses:
        print("FAIL rss measurement: hit/miss invariants broken", file=sys.stderr)
        return 1
    if peak / mib > args.max_rss_mib:
        print(f"FAIL rss measurement: peak {peak / mib:.1f} MiB exceeds "
              f"CI guard {args.max_rss_mib} MiB", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
