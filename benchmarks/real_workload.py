#!/usr/bin/env python3
"""Real-workload measurement harness for ZeroCall (ZC-014 / RG-03).

This harness measures ZeroCall on a *user-supplied* dataset with a
*user-supplied* callback. The harness itself performs no network I/O and
imports no provider SDK: the callback is the user's own function, loaded
from a module or file the user names on the command line, and it may incur
real provider cost. That is why real mode refuses to run without
``--i-understand-real-data``, provenance descriptions, and an explicit
``--max-callback-calls`` budget cap that covers the worst case.

Honesty rules enforced here:

* Synthetic data can never be labelled real. ``--self-test`` uses a stub
  callback on generated data and is labelled NOT real evidence; real mode
  rejects records marked ``"synthetic": true`` and stub callbacks shipped
  under ``benchmarks/fixtures/``.
* A user attestation is not independent verification. Even a real-mode run
  that measures >= 70% net call reduction reports RG-03 as
  ``MEASURED_THRESHOLD_MET_PENDING_INDEPENDENT_REVIEW``, never PASS, and
  the release decision stays NO-GO until the founder gates pass.
* The report contains counts, hashes, latencies and exception *type names*
  only -- never raw inputs, expected values, callback outputs, or exception
  messages (which can embed provider payloads). Hashes of low-entropy
  inputs are still confirmable by guessing, so treat reports as sensitive.

Dataset: JSONL, one object per line::

    {"input": "...", "expected": {"field": "value", "n": 1},
     "split": "train" | "holdout" | "live"}

See benchmarks/README.md for the full format, accounting formula and
exit codes.
"""

import argparse
import hashlib
import importlib
import importlib.util
import json
import math
import os
import platform
import signal
import sys
import threading
import time
from collections import Counter
from dataclasses import dataclass, field
from pathlib import Path

# Strict schema-aware comparison (bool != int, float != int, missing !=
# null, extra/nested exact). Loaded by path so this file works as a
# script, as an imported module, and under unittest discovery alike.
_sc_spec = importlib.util.spec_from_file_location(
    "strict_compare", Path(__file__).resolve().parent / "strict_compare.py")
_strict = importlib.util.module_from_spec(_sc_spec)
_sc_spec.loader.exec_module(_strict)
compare_strict = _strict.compare_strict
strict_equal = _strict.strict_equal

# --- bounds (ZC-011: bounded everything) -----------------------------------
DEFAULT_MAX_FILE_BYTES = 64 * 1024 * 1024
DEFAULT_MAX_RECORDS = 100_000
DEFAULT_MAX_LINE_BYTES = 1024 * 1024
DEFAULT_MAX_INPUT_BYTES = 65_536
HARD_MAX_INPUT_BYTES = 1_048_576
MAX_SCHEMA_FIELDS = 16
MAX_EXPECTED_STRING_CHARS = 4096
MAX_ID_CHARS = 128
MAX_PROVENANCE_CHARS = 500
I64_MIN, I64_MAX = -(2**63), 2**63 - 1
GOLD_MIN_ACCEPTED = 299
RG03_NET_REDUCTION_PCT = 70.0
SPLITS = ("train", "holdout", "live")
RECORD_KEYS = {"input", "expected", "split", "id", "label_source", "synthetic"}

EXIT_OK = 0
EXIT_MEASUREMENT_FAILURE = 1  # invariant violation / false accept / failure
EXIT_USAGE = 2                # bad arguments, dataset, schema or callback spec
EXIT_APPROVAL_BLOCKED = 3     # gold gate not met; serve phase not run


class HarnessError(Exception):
    """Usage/dataset error. Messages must never contain raw record data."""


@dataclass
class Record:
    text: str
    expected: dict
    split: str
    line_no: int
    input_hash: str  # full sha256 hex of the input's UTF-8 bytes
    label_source: str = "gold"


@dataclass
class Config:
    kind: str  # "real" | "self-test"
    namespace: str = "zerocall-bench"
    name: str = "real-workload"
    version: str = "1"
    shadow_count: int = 0
    audit_count: int = 0
    declared_label_calls: object = None  # int, or None = not declared
    max_callback_calls: object = None    # int cap, or None (self-test sets it)
    max_input_bytes: int = DEFAULT_MAX_INPUT_BYTES
    callback_timeout_seconds: float = 0.0
    provenance: dict = field(default_factory=dict)


# --- small helpers ----------------------------------------------------------

def _hash_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def percentile_ms(sorted_ns, p):
    """Nearest-rank percentile in milliseconds (same method as run_benchmark)."""
    if not sorted_ns:
        return None
    rank = max(1, -(-len(sorted_ns) * p // 100))  # ceil(n*p/100)
    return sorted_ns[min(len(sorted_ns), rank) - 1] / 1e6


def latency_summary(times_ns):
    ordered = sorted(times_ns)
    return {
        "n": len(ordered),
        "p50_ms": percentile_ms(ordered, 50),
        "p95_ms": percentile_ms(ordered, 95),
        "p99_ms": percentile_ms(ordered, 99),
        "min_ms": ordered[0] / 1e6 if ordered else None,
        "max_ms": ordered[-1] / 1e6 if ordered else None,
    }


def _is_int(value):
    return isinstance(value, int) and not isinstance(value, bool)


# --- dataset loading / validation ------------------------------------------

def _reject_constant(name):
    raise HarnessError(f"non-finite JSON constant {name!r} is not allowed")


def _object_no_duplicates(pairs):
    obj = {}
    for key, value in pairs:
        if key in obj:
            raise HarnessError(f"duplicate JSON key {key!r}")
        obj[key] = value
    return obj


def validate_schema(schema):
    if not isinstance(schema, dict) or not schema:
        raise HarnessError("schema must be a non-empty JSON object")
    if len(schema) > MAX_SCHEMA_FIELDS:
        raise HarnessError(f"schema exceeds {MAX_SCHEMA_FIELDS} fields")
    for name, kind in schema.items():
        if not isinstance(name, str) or not name or len(name) > MAX_ID_CHARS:
            raise HarnessError("schema field names must be short non-empty strings")
        if kind not in ("string", "int"):
            raise HarnessError(
                f"schema field {name!r}: only 'string'/'int' are supported in v0.1")
    return dict(schema)


def infer_schema(expected):
    schema = {}
    for name, value in expected.items():
        if isinstance(value, str):
            schema[name] = "string"
        elif _is_int(value):
            schema[name] = "int"
        else:
            raise HarnessError(
                f"cannot infer schema: field {name!r} is not string/int "
                "(bool/float/null/nested values are unsupported in v0.1)")
    return validate_schema(schema)


def validate_expected(expected, schema, line_no):
    if not isinstance(expected, dict):
        raise HarnessError(f"line {line_no}: 'expected' must be an object")
    if set(expected) != set(schema):
        raise HarnessError(
            f"line {line_no}: 'expected' fields do not match the schema fields")
    for name, kind in schema.items():
        value = expected[name]
        if kind == "string":
            if not isinstance(value, str) or len(value) > MAX_EXPECTED_STRING_CHARS:
                raise HarnessError(
                    f"line {line_no}: field {name!r} must be a string of "
                    f"at most {MAX_EXPECTED_STRING_CHARS} characters")
        else:
            if not _is_int(value) or not I64_MIN <= value <= I64_MAX:
                raise HarnessError(
                    f"line {line_no}: field {name!r} must be an i64 integer "
                    "(bool is not int)")


def load_dataset(path, *, max_file_bytes, max_records, max_line_bytes,
                 max_input_bytes, schema=None, forbid_synthetic=False):
    """Stream-parse and validate a JSONL dataset. Returns (records, meta).

    Deterministic: file order is preserved within each split; nothing is
    shuffled. Exact duplicate inputs anywhere in the file are rejected so
    train/holdout/live independence is structural, not assumed.
    """
    path = Path(path)
    try:
        size = path.stat().st_size
    except OSError as exc:
        raise HarnessError(f"cannot read dataset: {exc.strerror or exc}") from None
    if size > max_file_bytes:
        raise HarnessError(
            f"dataset is {size} bytes, over the {max_file_bytes}-byte bound "
            "(raise --max-file-bytes deliberately if this is intended)")

    records = []
    seen_hashes = {}
    seen_ids = set()
    file_hasher = hashlib.sha256()
    resolved_schema = validate_schema(schema) if schema is not None else None

    with open(path, "rb") as handle:
        for line_no, raw_line in enumerate(handle, start=1):
            file_hasher.update(raw_line)
            if len(raw_line) > max_line_bytes:
                raise HarnessError(
                    f"line {line_no}: exceeds the {max_line_bytes}-byte line bound")
            if not raw_line.strip():
                continue  # blank lines are ignored, not records
            if len(records) >= max_records:
                raise HarnessError(
                    f"dataset exceeds the {max_records}-record bound "
                    "(raise --max-records deliberately if this is intended)")
            try:
                obj = json.loads(
                    raw_line.decode("utf-8"),
                    object_pairs_hook=_object_no_duplicates,
                    parse_constant=_reject_constant,
                )
            except HarnessError:
                raise
            except (UnicodeDecodeError, json.JSONDecodeError):
                raise HarnessError(f"line {line_no}: not valid UTF-8 JSON") from None
            if not isinstance(obj, dict):
                raise HarnessError(f"line {line_no}: each line must be a JSON object")
            unknown = set(obj) - RECORD_KEYS
            if unknown:
                raise HarnessError(
                    f"line {line_no}: unknown keys {sorted(unknown)}; allowed "
                    f"keys are {sorted(RECORD_KEYS)}")
            if forbid_synthetic and obj.get("synthetic") is True:
                raise HarnessError(
                    f"line {line_no}: record is marked synthetic; synthetic data "
                    "cannot be measured as real workload evidence")
            text, expected, split = obj.get("input"), obj.get("expected"), obj.get("split")
            if not isinstance(text, str):
                raise HarnessError(f"line {line_no}: 'input' must be a string")
            if len(text.encode("utf-8")) > max_input_bytes:
                raise HarnessError(
                    f"line {line_no}: input exceeds the {max_input_bytes}-byte bound")
            if split not in SPLITS:
                raise HarnessError(f"line {line_no}: 'split' must be one of {SPLITS}")
            label_source = obj.get("label_source", "gold")
            if label_source not in ("gold", "teacher"):
                raise HarnessError(
                    f"line {line_no}: 'label_source' must be 'gold' or 'teacher'")
            if split == "holdout" and label_source != "gold":
                raise HarnessError(
                    f"line {line_no}: holdout labels must be gold; teacher labels "
                    "can propose/shadow but never approve serving")
            if split == "live" and "label_source" in obj:
                raise HarnessError(
                    f"line {line_no}: 'label_source' is only for train/holdout")
            record_id = obj.get("id")
            if record_id is not None:
                if not isinstance(record_id, str) or not record_id \
                        or len(record_id) > MAX_ID_CHARS:
                    raise HarnessError(f"line {line_no}: 'id' must be a short string")
                if record_id in seen_ids:
                    raise HarnessError(f"line {line_no}: duplicate 'id'")
                seen_ids.add(record_id)
            if resolved_schema is None:
                if not isinstance(expected, dict) or not expected:
                    raise HarnessError(
                        f"line {line_no}: 'expected' must be a non-empty object")
                resolved_schema = infer_schema(expected)
            validate_expected(expected, resolved_schema, line_no)
            input_hash = _hash_bytes(text.encode("utf-8"))
            if input_hash in seen_hashes:
                raise HarnessError(
                    f"line {line_no}: duplicate input (first seen on line "
                    f"{seen_hashes[input_hash]}, sha256:{input_hash[:16]}...); "
                    "splits must be independent")
            seen_hashes[input_hash] = line_no
            records.append(Record(text, expected, split, line_no, input_hash,
                                  label_source))

    counts = Counter(r.split for r in records)
    if counts["train"] < 3:
        raise HarnessError("need at least 3 train records to fit a candidate")
    if counts["holdout"] < 1:
        raise HarnessError("need at least 1 holdout record to evaluate")
    if counts["live"] < 1:
        raise HarnessError("need at least 1 live record to measure")
    train_sources = {r.label_source for r in records if r.split == "train"}
    if len(train_sources) > 1:
        raise HarnessError("train label_source must be uniform (all gold or all teacher)")

    split_hashes = {}
    for split in SPLITS:
        hasher = hashlib.sha256()
        for record in records:
            if record.split == split:
                hasher.update(bytes.fromhex(record.input_hash))
        split_hashes[split] = hasher.hexdigest()
    meta = {
        "file_sha256": file_hasher.hexdigest(),
        "file_bytes": size,
        "records": len(records),
        "counts": {split: counts[split] for split in SPLITS},
        "split_input_sha256": split_hashes,
        "schema": resolved_schema,
        "schema_source": "explicit" if schema is not None else "inferred-from-first-record",
        "train_label_source": next(iter(train_sources)),
    }
    return records, meta


# --- callback handling ------------------------------------------------------

class CallbackBudgetExceeded(Exception):
    """Raised before invoking the callback beyond the declared cap."""


class CallbackTimeout(Exception):
    """Raised when --callback-timeout-seconds fires (never retried)."""


class CountingCallback:
    """Wraps the user callback: counts calls, times each, caps the budget.

    Exception messages are never recorded (they may embed raw data); only
    the exception type name is kept. BaseExceptions are counted and
    re-raised so Ctrl-C still aborts the run.
    """

    def __init__(self, fn, *, max_calls=None, timeout_seconds=0.0):
        self._fn = fn
        self._max_calls = max_calls
        self._timeout = timeout_seconds
        self.calls = 0
        self.times_ns = []
        self.exception_types = Counter()

    def __call__(self, text):
        if self._max_calls is not None and self.calls >= self._max_calls:
            raise CallbackBudgetExceeded(
                f"callback budget cap of {self._max_calls} reached; "
                "refusing further calls")
        self.calls += 1
        use_timer = (
            self._timeout > 0
            and hasattr(signal, "setitimer")
            and threading.current_thread() is threading.main_thread()
        )
        previous_handler = None
        if use_timer:
            def _raise_timeout(signum, frame):
                raise CallbackTimeout(
                    f"callback exceeded {self._timeout}s timeout")
            previous_handler = signal.signal(signal.SIGALRM, _raise_timeout)
            signal.setitimer(signal.ITIMER_REAL, self._timeout)
        start = time.perf_counter_ns()
        try:
            return self._fn(text)
        except BaseException as exc:
            self.exception_types[type(exc).__name__] += 1
            raise
        finally:
            self.times_ns.append(time.perf_counter_ns() - start)
            if use_timer:
                signal.setitimer(signal.ITIMER_REAL, 0)
                signal.signal(signal.SIGALRM, previous_handler)


def load_callback(spec, *, forbidden_dir=None):
    """Load ``module:callable`` or ``path/to/file.py:callable``.

    This executes user code by design -- that is the point of the harness --
    so only ever point it at code you trust, exactly as you would import it
    in your own application.
    """
    if ":" not in spec:
        raise HarnessError(
            "callback must be 'module:callable' or 'path/to/file.py:callable'")
    target, _, attr = spec.rpartition(":")
    if not target or not attr:
        raise HarnessError(
            "callback must be 'module:callable' or 'path/to/file.py:callable'")
    if target.endswith(".py") or "/" in target or "\\" in target:
        path = Path(target).expanduser()
        if forbidden_dir is not None:
            try:
                path.resolve().relative_to(Path(forbidden_dir).resolve())
            except ValueError:
                pass
            else:
                raise HarnessError(
                    "refusing to run a shipped fixture/stub callback as a real "
                    "provider callback; point --callback at your own function")
        if not path.is_file():
            raise HarnessError(f"callback file not found: {target}")
        module_spec = importlib.util.spec_from_file_location(
            "_zerocall_user_callback", path)
        module = importlib.util.module_from_spec(module_spec)
        try:
            module_spec.loader.exec_module(module)
        except Exception as exc:
            raise HarnessError(
                f"callback module failed to load ({type(exc).__name__})") from None
    else:
        try:
            module = importlib.import_module(target)
        except Exception as exc:
            raise HarnessError(
                f"callback module failed to import ({type(exc).__name__})") from None
    obj = module
    for part in attr.split("."):
        obj = getattr(obj, part, None)
        if obj is None:
            raise HarnessError(f"callback attribute {attr!r} not found")
    if not callable(obj):
        raise HarnessError(f"callback {attr!r} is not callable")
    return obj


# --- measurement ------------------------------------------------------------

def _safe_stats(task):
    try:
        stats = task.stats()
    except Exception:
        return {}
    if not isinstance(stats, dict):
        return {}
    return {k: v for k, v in stats.items()
            if isinstance(v, (int, str, bool)) or v is None
            or (isinstance(v, float) and math.isfinite(v))}


def _stats_diff(before, after, keys):
    diff = {}
    for key in keys:
        if _is_int(before.get(key)) and _is_int(after.get(key)):
            diff[key] = after[key] - before[key]
    return diff


def run_measurement(records, schema, callback, config, task_factory):
    """Run train/evaluate/[shadow]/approve/serve/[audit] and build a report.

    ``task_factory(schema, config)`` returns a ZeroCall Task (or a test
    double with the same surface). Live records are partitioned
    deterministically in file order: the first ``shadow_count`` run in
    shadow mode (callback always called, local output never served), the
    rest run in serve mode after approval. The audit phase re-calls the
    callback directly on the first ``audit_count`` served hits; those are
    extra calls beyond the no-ZeroCall baseline and are subtracted.
    """
    train = [r for r in records if r.split == "train"]
    holdout = [r for r in records if r.split == "holdout"]
    live = [r for r in records if r.split == "live"]
    if config.shadow_count < 0 or config.audit_count < 0:
        raise HarnessError("shadow/audit counts must be >= 0")
    if config.shadow_count >= len(live):
        raise HarnessError(
            "shadow-count must leave at least one live record for the serve phase")
    worst_case_calls = len(live) + config.audit_count
    if config.max_callback_calls is not None \
            and config.max_callback_calls < worst_case_calls:
        raise HarnessError(
            f"--max-callback-calls {config.max_callback_calls} is below the "
            f"worst case {worst_case_calls} (live {len(live)} + audit "
            f"{config.audit_count}); refusing to start a run that would stop "
            "mid-measurement after incurring partial provider cost")

    counting = CountingCallback(
        callback,
        max_calls=config.max_callback_calls,
        timeout_seconds=config.callback_timeout_seconds,
    )
    task = task_factory(schema, config)
    wrapped = task.optimize(counting)

    failures = Counter()       # (phase, category, exception_type) -> count
    failure_hashes = []        # truncated input hashes, capped
    violations = []
    mismatch_categories = Counter()  # strict-compare reasons, no raw values

    def is_correct(result, expected):
        """Schema-aware strict match; == would count True==1 / 1.0==1."""
        reasons = compare_strict(result, expected, schema)
        for reason in reasons:
            # "$.field: category ..." -> "field:category" (path+category
            # only; reasons never contain values by construction).
            path, _, rest = reason.partition(": ")
            mismatch_categories[f"{path}:{rest.split(' ')[0]}"] += 1
        return not reasons

    def record_failure(phase, category, record, exc=None):
        failures[(phase, category, type(exc).__name__ if exc else None)] += 1
        if len(failure_hashes) < 20:
            failure_hashes.append(
                {"phase": phase, "category": category,
                 "input_sha256_prefix": record.input_hash[:16]})

    # Phase 1: fit on train labels (callback not invoked).
    start = time.perf_counter_ns()
    candidate = task.fit([(r.text, r.expected) for r in train],
                         label_source=train[0].label_source)
    fit_ms = (time.perf_counter_ns() - start) / 1e6

    # Phase 2: evaluate on the independent gold holdout (callback not invoked).
    start = time.perf_counter_ns()
    report = task.evaluate(candidate, [(r.text, r.expected) for r in holdout],
                           label_source="gold")
    evaluate_ms = (time.perf_counter_ns() - start) / 1e6
    evaluation = {
        "total": getattr(report, "total", None),
        "accepted_correct": getattr(report, "accepted_correct", None),
        "accepted_incorrect": getattr(report, "accepted_incorrect", None),
        "abstained": getattr(report, "abstained", None),
        "meets_default_policy": bool(getattr(report, "meets_default_policy", False)),
        "error_upper_bound_95": getattr(report, "error_upper_bound_95", None),
        "duration_ms": evaluate_ms,
    }

    # Phase 3 (optional): shadow on the first live records. The callback
    # result is what would be returned; the local candidate is only compared
    # (engine shadow_* stats), never served.
    shadow_records = live[:config.shadow_count]
    serve_records = live[config.shadow_count:]
    shadow = {"configured": config.shadow_count, "n": 0, "callback_calls": 0,
              "correct": 0, "incorrect": 0, "failures": 0}
    shadow_times = []
    if shadow_records:
        task.set_shadow_candidate(candidate)
        task.set_mode("shadow")
        stats_before = _safe_stats(task)
        calls_before = counting.calls
        for record in shadow_records:
            delta_before = counting.calls
            t0 = time.perf_counter_ns()
            try:
                result = wrapped(record.text)
            except Exception as exc:
                shadow["failures"] += 1
                record_failure("shadow", "exception", record, exc)
            else:
                if is_correct(result, record.expected):
                    shadow["correct"] += 1
                else:
                    shadow["incorrect"] += 1
            finally:
                shadow_times.append(time.perf_counter_ns() - t0)
            if counting.calls - delta_before != 1:
                violations.append("shadow_callback_not_exactly_once")
        shadow["n"] = len(shadow_records)
        shadow["callback_calls"] = counting.calls - calls_before
        shadow["engine_stats_diff"] = _stats_diff(
            stats_before, _safe_stats(task),
            ("shadow_compared", "shadow_agree", "shadow_disagree", "shadow_abstain"))
    shadow["latency"] = latency_summary(shadow_times)

    # Phase 4: explicit approval, only if the gold gate is met.
    approval = {"approved": False, "duration_ms": None, "blocked_reasons": []}
    if evaluation["meets_default_policy"]:
        start = time.perf_counter_ns()
        try:
            task.approve(candidate, report)
            approval["approved"] = True
        except Exception as exc:
            approval["blocked_reasons"].append(
                f"approve() raised {type(exc).__name__}")
        approval["duration_ms"] = (time.perf_counter_ns() - start) / 1e6
    else:
        if (evaluation["accepted_correct"] or 0) < GOLD_MIN_ACCEPTED:
            approval["blocked_reasons"].append(
                f"gold accepted_correct {evaluation['accepted_correct']} < "
                f"{GOLD_MIN_ACCEPTED} required")
        if (evaluation["accepted_incorrect"] or 0) > 0:
            approval["blocked_reasons"].append(
                f"gold accepted_incorrect {evaluation['accepted_incorrect']} > 0")
        if not approval["blocked_reasons"]:
            approval["blocked_reasons"].append("default policy not met")

    # Phase 5: serve the remaining live records. Hit = 0 callback calls,
    # miss = exactly 1 (ZC-003), classified by the counting wrapper.
    serve = {"n": 0, "hits": 0, "misses": 0, "failures": 0,
             "hit_correct": 0, "hit_incorrect": 0,
             "miss_correct": 0, "miss_incorrect": 0, "callback_calls": 0}
    hit_times, miss_times = [], []
    callback_times_before_serve = len(counting.times_ns)
    hit_results = []  # (record, served result) for the audit phase
    if approval["approved"]:
        task.set_mode("serve")
        calls_before = counting.calls
        for record in serve_records:
            delta_before = counting.calls
            t0 = time.perf_counter_ns()
            result, error = None, None
            try:
                result = wrapped(record.text)
            except Exception as exc:  # callback failure or engine failure
                error = exc
            elapsed = time.perf_counter_ns() - t0
            delta = counting.calls - delta_before
            if delta > 1:
                violations.append("callback_called_more_than_once")
            if error is not None:
                serve["failures"] += 1
                if delta == 1:
                    serve["misses"] += 1
                    miss_times.append(elapsed)
                    record_failure("serve", "miss_callback_exception", record, error)
                else:
                    record_failure("serve", "exception_without_callback", record, error)
            elif delta == 0:
                serve["hits"] += 1
                hit_times.append(elapsed)
                if is_correct(result, record.expected):
                    serve["hit_correct"] += 1
                else:
                    serve["hit_incorrect"] += 1  # false accept: critical
                hit_results.append((record, result))
            else:
                serve["misses"] += 1
                miss_times.append(elapsed)
                if is_correct(result, record.expected):
                    serve["miss_correct"] += 1
                else:
                    serve["miss_incorrect"] += 1
        serve["n"] = len(serve_records)
        serve["callback_calls"] = counting.calls - calls_before
    serve_callback_times = counting.times_ns[callback_times_before_serve:]

    # Phase 6 (optional): audit served hits by re-calling the callback
    # directly. Audit calls are overhead beyond baseline and are subtracted
    # in the accounting below.
    audit = {"configured": config.audit_count, "performed": 0,
             "callback_calls": 0, "agree_with_served": 0,
             "callback_correct": 0, "callback_incorrect": 0, "failures": 0}
    audit_times = []
    if approval["approved"] and config.audit_count > 0:
        calls_before = counting.calls
        for record, served in hit_results[:config.audit_count]:
            t0 = time.perf_counter_ns()
            try:
                result = counting(record.text)
            except Exception as exc:
                audit["failures"] += 1
                record_failure("audit", "exception", record, exc)
            else:
                if strict_equal(result, served, schema):
                    audit["agree_with_served"] += 1
                if is_correct(result, record.expected):
                    audit["callback_correct"] += 1
                else:
                    audit["callback_incorrect"] += 1
            finally:
                audit_times.append(time.perf_counter_ns() - t0)
            audit["performed"] += 1
        audit["callback_calls"] = counting.calls - calls_before
        if audit["callback_calls"] != audit["performed"]:
            violations.append("audit_callback_not_exactly_once")
    audit["latency"] = latency_summary(audit_times)

    # --- accounting ---------------------------------------------------------
    # Baseline: one callback call per live record with no ZeroCall.
    # Actual: shadow calls + serve miss calls + audit calls.
    # Net saved = baseline - actual = serve hits - audit calls.
    # Fit/evaluate invoke the callback zero times; the historical cost of
    # obtaining train/holdout labels is NOT measured here and is only
    # subtracted when the user declares it via --declared-label-calls.
    accounting = {
        "baseline_callback_calls": len(live),
        "shadow_callback_calls": shadow["callback_calls"],
        "serve_callback_calls": serve["callback_calls"],
        "audit_callback_calls": audit["callback_calls"],
        "total_callback_calls": counting.calls,
        "worst_case_callback_calls": worst_case_calls,
        "declared_label_calls": config.declared_label_calls,
        "label_acquisition_cost": (
            "user-declared, unverified" if config.declared_label_calls is not None
            else "NOT_DECLARED: excluded from net figures below"),
    }
    if approval["approved"]:
        net = len(live) - counting.calls
        accounting["net_calls_saved_live_phase"] = net
        accounting["net_reduction_pct_live_phase"] = (
            round(100.0 * net / len(live), 4) if live else None)
        if config.declared_label_calls is not None:
            net_incl = net - config.declared_label_calls
            accounting["net_calls_saved_incl_declared_label_calls"] = net_incl
            accounting["net_reduction_pct_incl_declared_label_calls"] = (
                round(100.0 * net_incl / len(live), 4) if live else None)
    else:
        accounting["net_calls_saved_live_phase"] = None
        accounting["net_reduction_pct_live_phase"] = None
        accounting["note"] = ("serve phase not run (approval blocked); "
                              "no net-reduction figure is claimed")

    total_failures = shadow["failures"] + serve["failures"] + audit["failures"]
    rg03_reasons = []
    if config.kind != "real":
        rg03_status = "BLOCKED"
        rg03_reasons.append("synthetic/self-test data is not real-workload evidence")
    elif not approval["approved"]:
        rg03_status = "BLOCKED"
        rg03_reasons.append("candidate not approved; serve phase not measured")
    else:
        pct = accounting.get("net_reduction_pct_incl_declared_label_calls")
        if pct is None:
            rg03_reasons.append("label-acquisition calls not declared")
            pct = accounting["net_reduction_pct_live_phase"]
        if serve["hit_incorrect"] > 0:
            rg03_reasons.append(
                f"{serve['hit_incorrect']} incorrect served hit(s) (false accepts)")
        if total_failures > 0:
            rg03_reasons.append(f"{total_failures} failure(s) during measurement")
        if pct is None or pct < RG03_NET_REDUCTION_PCT:
            rg03_reasons.append(
                f"measured net reduction {pct}% < {RG03_NET_REDUCTION_PCT}% required")
        rg03_status = ("MEASURED_THRESHOLD_MET_PENDING_INDEPENDENT_REVIEW"
                       if not rg03_reasons else "NOT_ESTABLISHED")
        rg03_reasons.append(
            "dataset representativeness and provider budget are user-attested, "
            "not independently verified by this harness")

    return {
        "candidate": {
            "id": getattr(candidate, "id", None),
            "digest": getattr(candidate, "digest", None),
            "rules": getattr(candidate, "rules", None),
            "support": getattr(candidate, "support", None),
        },
        "phases": {
            "fit": {"train_records": len(train),
                    "label_source": train[0].label_source,
                    "callback_calls": 0, "duration_ms": fit_ms},
            "evaluate": evaluation,
            "shadow": shadow,
            "approval": approval,
            "serve": serve,
            "audit": audit,
        },
        "latency": {
            "hit": latency_summary(hit_times),
            "miss": latency_summary(miss_times),
            "callback_serve_misses": latency_summary(serve_callback_times),
            "callback_all_phases": latency_summary(counting.times_ns),
            "percentile_method": "nearest-rank",
            "note": "no warmup calls are made (they would incur real cost); "
                    "first-call effects are included",
        },
        "correctness": {
            "live_shadow_correct": shadow["correct"],
            "live_shadow_incorrect": shadow["incorrect"],
            "live_serve_correct": serve["hit_correct"] + serve["miss_correct"],
            "live_serve_incorrect": serve["hit_incorrect"] + serve["miss_incorrect"],
            "false_accepts": serve["hit_incorrect"],
            "failures": total_failures,
            "comparison": "strict schema-aware (bool!=int, float!=int, "
                          "missing!=null, extra/nested exact; see "
                          "strict_compare.py)",
            "mismatch_categories": dict(sorted(mismatch_categories.items())),
        },
        "accounting": accounting,
        "failures_by_category": [
            {"phase": phase, "category": category,
             "exception_type": exc_type, "count": count}
            for (phase, category, exc_type), count in sorted(
                failures.items(), key=lambda item: str(item[0]))
        ],
        "failure_input_hashes": failure_hashes,
        "callback_exception_types": dict(sorted(counting.exception_types.items())),
        "invariant_violations": sorted(set(violations)),
        "engine_stats": _safe_stats(task),
        "rg03": {
            "status": rg03_status,
            "pass": False,
            "required_net_reduction_pct": RG03_NET_REDUCTION_PCT,
            "reasons": rg03_reasons,
        },
        "release_decision": "NO-GO (preview; RG gates require founder review)",
    }


def real_task_factory(schema, config):
    """Build a real ZeroCall task. Imported lazily so --check-dataset and
    the harness unit tests work without the native module installed."""
    try:
        from zerocall import Engine, Policy, Schema
    except ImportError:
        raise HarnessError(
            "zerocall is not importable; install the wheel or run "
            "`maturin develop` in an active virtualenv first") from None
    engine = Engine(policy=Policy(mode="off",
                                  max_input_bytes=config.max_input_bytes))
    return engine.task(namespace=config.namespace, name=config.name,
                       version=config.version, schema=Schema(schema))


def zerocall_version():
    try:
        import zerocall
        return getattr(zerocall, "__version__", None)
    except Exception:
        return None


# --- self-test (synthetic stub; NOT evidence) --------------------------------

SELF_TEST_SCHEMA = {"invoice_id": "string", "amount_paise": "int"}


def _invoice(i, amount):
    return (f"Invoice: INV-{i}\nAmount paise: {amount}\n",
            {"invoice_id": f"INV-{i}", "amount_paise": amount})


def self_test_records():
    """Deterministic generated data: 3 train / 299 holdout / 100 live.

    Live order is fixed: 10 shadow hits, then 60 serve hits and 30 serve
    misses, with 5 audit re-checks -- so the expected accounting is
    baseline 100, actual 10+30+5=45, net saved 55 (55%, below RG-03).
    """
    records = []
    line = 0

    def add(text, expected, split):
        nonlocal line
        line += 1
        records.append(Record(text, expected, split, line,
                              _hash_bytes(text.encode("utf-8"))))

    for i in (1001, 1002, 1003):
        add(*_invoice(i, 1000 + i), "train")
    for i in range(299):
        add(*_invoice(9000 + i, 2000 + i), "holdout")
    for i in range(70):  # 10 shadow + 60 serve hits, unseen values
        add(*_invoice(50000 + i, 70000 + i), "live")
    for i in range(30):  # unrecognised format -> miss -> stub callback
        add(f"unrecognised format {i}\n",
            {"invoice_id": "UNKNOWN", "amount_paise": -1}, "live")
    return records


def self_test_stub_callback(text):
    """Stub callback: NOT a provider. Returns a fixed fallback dict."""
    return {"invoice_id": "UNKNOWN", "amount_paise": -1}


# --- CLI ---------------------------------------------------------------------

def _bounded_int(value, *, minimum, maximum, flag):
    if not minimum <= value <= maximum:
        raise HarnessError(f"{flag} must be in {minimum}..={maximum}")
    return value


def build_parser():
    parser = argparse.ArgumentParser(
        description="ZeroCall real-workload harness (see benchmarks/README.md). "
                    "Real mode calls YOUR callback, which may incur provider cost.")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--self-test", action="store_true",
                      help="synthetic stub run; NOT real evidence")
    mode.add_argument("--check-dataset", action="store_true",
                      help="validate a dataset only; no callback is loaded or called")
    parser.add_argument("--dataset", help="JSONL dataset (train/holdout/live splits)")
    parser.add_argument("--schema-json", help='e.g. \'{"invoice_id":"string"}\'')
    parser.add_argument("--schema-file", help="JSON file containing the schema object")
    parser.add_argument("--callback",
                        help="'module:callable' or 'path/to/file.py:callable'")
    parser.add_argument("--i-understand-real-data", action="store_true",
                        help="required for real mode: attests the dataset is a "
                             "real workload and the callback is your real function")
    parser.add_argument("--workload-description",
                        help="real mode: what workload this is (no secrets)")
    parser.add_argument("--provider-description",
                        help="real mode: what the callback calls (no secrets/keys)")
    parser.add_argument("--candidate-commit",
                        help="declared candidate commit SHA being measured")
    parser.add_argument("--namespace", default="zerocall-bench")
    parser.add_argument("--name", default="real-workload")
    parser.add_argument("--version", default="1")
    parser.add_argument("--shadow-count", type=int, default=0,
                        help="first N live records run in shadow mode")
    parser.add_argument("--audit-count", type=int, default=0,
                        help="re-call callback on first N served hits (overhead)")
    parser.add_argument("--declared-label-calls", type=int, default=None,
                        help="provider calls spent obtaining train+holdout labels")
    parser.add_argument("--max-callback-calls", type=int, default=None,
                        help="real mode: budget cap; must cover live+audit worst case")
    parser.add_argument("--callback-timeout-seconds", type=float, default=0.0,
                        help="per-call timeout via SIGALRM (Unix, main thread); "
                             "0 = none. A timed-out call may still have cost money")
    parser.add_argument("--max-file-bytes", type=int, default=DEFAULT_MAX_FILE_BYTES)
    parser.add_argument("--max-records", type=int, default=DEFAULT_MAX_RECORDS)
    parser.add_argument("--max-line-bytes", type=int, default=DEFAULT_MAX_LINE_BYTES)
    parser.add_argument("--max-input-bytes", type=int, default=DEFAULT_MAX_INPUT_BYTES)
    parser.add_argument("--fail-on-incorrect", action="store_true",
                        help="exit 1 if any live result is incorrect")
    parser.add_argument("--json-out", help="also write the JSON report here")
    parser.add_argument("--force-overwrite", action="store_true",
                        help="allow --json-out to replace an existing file")
    return parser


def _load_schema_arg(args):
    if args.schema_json and args.schema_file:
        raise HarnessError("pass only one of --schema-json / --schema-file")
    if args.schema_json:
        try:
            return validate_schema(json.loads(args.schema_json))
        except json.JSONDecodeError:
            raise HarnessError("--schema-json is not valid JSON") from None
    if args.schema_file:
        try:
            with open(args.schema_file, encoding="utf-8") as handle:
                return validate_schema(json.load(handle))
        except OSError as exc:
            raise HarnessError(
                f"cannot read schema file: {exc.strerror or exc}") from None
        except json.JSONDecodeError:
            raise HarnessError("schema file is not valid JSON") from None
    return None


def _emit(report, args):
    text = json.dumps(report, indent=2, sort_keys=True)
    if args.json_out:
        out = Path(args.json_out)
        if args.dataset and out.resolve() == Path(args.dataset).resolve():
            raise HarnessError("--json-out must not overwrite the dataset")
        flags = os.O_WRONLY | os.O_CREAT | (os.O_TRUNC if args.force_overwrite
                                            else os.O_EXCL)
        try:
            fd = os.open(out, flags, 0o600)
        except FileExistsError:
            raise HarnessError(
                f"--json-out {args.json_out} exists; pass --force-overwrite "
                "to replace it") from None
        with os.fdopen(fd, "w", encoding="utf-8") as handle:
            handle.write(text + "\n")
    print(text)


def _host_info():
    return {
        "platform": platform.platform(),
        "machine": platform.machine(),
        "python": sys.version.split()[0],
        "cpu_count": os.cpu_count(),
        "zerocall_version": zerocall_version(),
    }


def main(argv=None):
    args = build_parser().parse_args(argv)
    try:
        _bounded_int(args.max_file_bytes, minimum=1, maximum=2**31,
                     flag="--max-file-bytes")
        _bounded_int(args.max_records, minimum=1, maximum=10_000_000,
                     flag="--max-records")
        _bounded_int(args.max_line_bytes, minimum=1, maximum=64 * 1024 * 1024,
                     flag="--max-line-bytes")
        _bounded_int(args.max_input_bytes, minimum=1,
                     maximum=HARD_MAX_INPUT_BYTES, flag="--max-input-bytes")
        if args.shadow_count < 0 or args.audit_count < 0:
            raise HarnessError("--shadow-count/--audit-count must be >= 0")
        if args.declared_label_calls is not None and args.declared_label_calls < 0:
            raise HarnessError("--declared-label-calls must be >= 0")
        if args.max_callback_calls is not None and args.max_callback_calls < 0:
            raise HarnessError("--max-callback-calls must be >= 0")
        if not math.isfinite(args.callback_timeout_seconds) \
                or args.callback_timeout_seconds < 0:
            raise HarnessError("--callback-timeout-seconds must be finite and >= 0")
        if args.candidate_commit is not None:
            commit = args.candidate_commit.strip().lower()
            if not (7 <= len(commit) <= 64
                    and all(c in "0123456789abcdef" for c in commit)):
                raise HarnessError("--candidate-commit must be a hex SHA")
            args.candidate_commit = commit

        if args.self_test:
            if args.dataset or args.callback or args.i_understand_real_data:
                raise HarnessError(
                    "--self-test is synthetic and takes no dataset/callback; "
                    "it can never be combined with real-mode flags")
            records = self_test_records()
            config = Config(
                kind="self-test", shadow_count=10, audit_count=5,
                declared_label_calls=0, max_callback_calls=105,
                provenance={"workload": "generated invoice-format fixture",
                            "provider": "in-process stub callback (not a provider)"})
            result = run_measurement(records, SELF_TEST_SCHEMA,
                                     self_test_stub_callback, config,
                                     real_task_factory)
            report = {
                "kind": "self-test-synthetic-stub",
                "synthetic": True,
                "real_provider_evidence": False,
                "note": "Stub callback on generated data. NOT evidence of real "
                        "provider savings, latency or accuracy; RG-03 BLOCKED.",
                "dataset": {"counts": {"train": 3, "holdout": 299, "live": 100},
                            "schema": SELF_TEST_SCHEMA},
                "host": _host_info(),
                **result,
            }
            _emit(report, args)
            return _exit_code(report, args)

        if not args.dataset:
            raise HarnessError("--dataset is required (or use --self-test)")
        schema = _load_schema_arg(args)

        if args.check_dataset:
            if args.callback or args.i_understand_real_data:
                raise HarnessError(
                    "--check-dataset loads no callback and needs no real-data "
                    "attestation")
            records, meta = load_dataset(
                args.dataset, max_file_bytes=args.max_file_bytes,
                max_records=args.max_records, max_line_bytes=args.max_line_bytes,
                max_input_bytes=args.max_input_bytes, schema=schema)
            report = {
                "kind": "dataset-check",
                "synthetic": None,
                "real_provider_evidence": False,
                "note": "Format/bounds/independence check only. No callback was "
                        "loaded or called; this is not workload evidence.",
                "dataset": meta,
                "approvable_by_count_only": meta["counts"]["holdout"] >= GOLD_MIN_ACCEPTED,
                "approval_also_requires": (
                    f">={GOLD_MIN_ACCEPTED} gold accepted with zero false accepts "
                    "on an independent holdout, plus explicit approval"),
                "rg03": {"status": "BLOCKED", "pass": False,
                         "reasons": ["no measurement was run"]},
                "release_decision": "NO-GO (preview; RG gates require founder review)",
            }
            _emit(report, args)
            return EXIT_OK

        # --- real mode: every guard fires before any callback is loaded ---
        if not args.i_understand_real_data:
            raise HarnessError(
                "real mode requires --i-understand-real-data: the dataset must "
                "be a real workload and --callback your real function, which "
                "may incur provider cost. For synthetic data use --self-test "
                "or benchmarks/run_benchmark.py; synthetic results are never "
                "labelled real evidence")
        if not args.callback:
            raise HarnessError("real mode requires --callback module:callable")
        for flag, value in (("--workload-description", args.workload_description),
                            ("--provider-description", args.provider_description)):
            if not value or not value.strip():
                raise HarnessError(f"real mode requires {flag} (provenance, no secrets)")
            if len(value) > MAX_PROVENANCE_CHARS:
                raise HarnessError(f"{flag} exceeds {MAX_PROVENANCE_CHARS} characters")
        if args.max_callback_calls is None:
            raise HarnessError(
                "real mode requires --max-callback-calls: declare a provider "
                "budget cap covering the worst case (live records + audit "
                "re-checks) before any call is made")

        records, meta = load_dataset(
            args.dataset, max_file_bytes=args.max_file_bytes,
            max_records=args.max_records, max_line_bytes=args.max_line_bytes,
            max_input_bytes=args.max_input_bytes, schema=schema,
            forbid_synthetic=True)
        fixtures_dir = Path(__file__).resolve().parent / "fixtures"
        callback = load_callback(args.callback, forbidden_dir=fixtures_dir)
        config = Config(
            kind="real", namespace=args.namespace, name=args.name,
            version=args.version, shadow_count=args.shadow_count,
            audit_count=args.audit_count,
            declared_label_calls=args.declared_label_calls,
            max_callback_calls=args.max_callback_calls,
            max_input_bytes=args.max_input_bytes,
            callback_timeout_seconds=args.callback_timeout_seconds,
            provenance={
                "workload_description": args.workload_description.strip(),
                "provider_description": args.provider_description.strip(),
                "candidate_commit_declared": args.candidate_commit,
                "attestation": "user-supplied via --i-understand-real-data; "
                               "not independently verified",
            })
        result = run_measurement(records, meta["schema"], callback, config,
                                 real_task_factory)
        report = {
            "kind": "real-workload-measurement-user-attested",
            "synthetic": False,
            "real_provider_evidence": "user-attested-not-independently-verified",
            "note": "Measured on the user's dataset/callback as attested. This "
                    "harness cannot verify representativeness or provider "
                    "billing; RG-03 still requires independent review.",
            "dataset": meta,
            "config": {
                "namespace": config.namespace, "name": config.name,
                "version": config.version,
                "shadow_count": config.shadow_count,
                "audit_count": config.audit_count,
                "max_input_bytes": config.max_input_bytes,
                "callback_timeout_seconds": config.callback_timeout_seconds,
            },
            "provenance": config.provenance,
            "host": _host_info(),
            **result,
        }
        _emit(report, args)
        return _exit_code(report, args)
    except HarnessError as exc:
        print(f"error: {exc}", file=sys.stderr)
        return EXIT_USAGE


def _exit_code(report, args):
    if not report["phases"]["approval"]["approved"]:
        return EXIT_APPROVAL_BLOCKED
    if report["invariant_violations"] or report["correctness"]["false_accepts"] > 0 \
            or report["correctness"]["failures"] > 0:
        return EXIT_MEASUREMENT_FAILURE
    if getattr(args, "fail_on_incorrect", False) and (
            report["correctness"]["live_serve_incorrect"] > 0
            or report["correctness"]["live_shadow_incorrect"] > 0):
        return EXIT_MEASUREMENT_FAILURE
    return EXIT_OK


if __name__ == "__main__":
    sys.exit(main())
