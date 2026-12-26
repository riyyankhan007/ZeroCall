"""Unit tests for benchmarks/real_workload.py using a fake engine.

These tests validate harness logic (accounting, guards, privacy) only.
They are synthetic and are NOT real-workload evidence (RG-03 BLOCKED).

Run: python -m unittest discover -s benchmarks -p 'test_*.py' -v
"""
import importlib.util
import io
import json
import re
import tempfile
import unittest
from contextlib import redirect_stderr, redirect_stdout
from pathlib import Path
from types import SimpleNamespace

HERE = Path(__file__).resolve().parent
_spec = importlib.util.spec_from_file_location(
    "real_workload", HERE / "real_workload.py")
rw = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(rw)

INVOICE_RE = re.compile(r"Invoice: (INV-\d+)\nAmount paise: (-?\d+)\n")


def parse_invoice(text):
    match = INVOICE_RE.fullmatch(text)
    if not match:
        return None
    return {"invoice_id": match.group(1), "amount_paise": int(match.group(2))}


class FakeTask:
    """Minimal stand-in for zerocall.Task with the same surface the harness
    uses: fit/evaluate/approve/set_mode/set_shadow_candidate/optimize/stats.
    Hit = invoice format parses; miss = callback exactly once."""

    def __init__(self):
        self.mode = "off"
        self.approved = False
        self.shadow_candidate = None
        self._stats = {"hits": 0, "misses": 0, "shadow_compared": 0,
                       "shadow_agree": 0, "shadow_disagree": 0,
                       "shadow_abstain": 0, "active_candidate": None}

    def fit(self, examples, label_source="gold"):
        assert len(examples) >= 3
        return SimpleNamespace(id="cand-1", digest="ab" * 32, rules=1, support=3)

    def evaluate(self, candidate, holdout, label_source="gold"):
        correct = incorrect = abstained = 0
        for text, expected in holdout:
            local = parse_invoice(text)
            if local is None:
                abstained += 1
            elif local == expected:
                correct += 1
            else:
                incorrect += 1
        return SimpleNamespace(
            total=len(holdout), accepted_correct=correct,
            accepted_incorrect=incorrect, abstained=abstained,
            meets_default_policy=correct >= 299 and incorrect == 0,
            error_upper_bound_95=0.01)

    def approve(self, candidate, report):
        assert report.meets_default_policy
        self.approved = True
        self._stats["active_candidate"] = candidate.id

    def set_mode(self, mode):
        self.mode = mode
        self._stats["mode"] = mode

    def set_shadow_candidate(self, candidate):
        self.shadow_candidate = candidate

    def stats(self):
        return dict(self._stats)

    def optimize(self, fn):
        def wrapper(text):
            if self.mode == "serve" and self.approved:
                local = parse_invoice(text)
                if local is not None:
                    self._stats["hits"] += 1
                    return local
                self._stats["misses"] += 1
                return fn(text)
            if self.mode == "shadow":
                local = parse_invoice(text) if self.shadow_candidate else None
                result = fn(text)
                if local is None:
                    self._stats["shadow_abstain"] += 1
                else:
                    self._stats["shadow_compared"] += 1
                    key = "shadow_agree" if local == result else "shadow_disagree"
                    self._stats[key] += 1
                return result
            return fn(text)
        return wrapper


def fake_factory(schema, config):
    return FakeTask()


def stub_callback(text):
    return {"invoice_id": "UNKNOWN", "amount_paise": -1}


class AccountingTest(unittest.TestCase):
    def test_self_test_accounting_shadow_audit_net(self):
        records = rw.self_test_records()
        config = rw.Config(kind="self-test", shadow_count=10, audit_count=5,
                           declared_label_calls=0, max_callback_calls=105)
        report = rw.run_measurement(records, rw.SELF_TEST_SCHEMA,
                                    stub_callback, config, fake_factory)
        serve = report["phases"]["serve"]
        self.assertEqual((serve["hits"], serve["misses"]), (60, 30))
        self.assertEqual(serve["callback_calls"], 30)  # hit=0, miss=1
        self.assertEqual(report["phases"]["shadow"]["callback_calls"], 10)
        self.assertEqual(report["phases"]["audit"]["callback_calls"], 5)
        accounting = report["accounting"]
        self.assertEqual(accounting["baseline_callback_calls"], 100)
        self.assertEqual(accounting["total_callback_calls"], 45)
        self.assertEqual(accounting["net_calls_saved_live_phase"], 55)
        self.assertEqual(accounting["net_reduction_pct_live_phase"], 55.0)
        self.assertEqual(report["correctness"]["false_accepts"], 0)
        self.assertEqual(report["invariant_violations"], [])
        # Synthetic can never pass RG-03, even though mechanics work.
        self.assertEqual(report["rg03"]["status"], "BLOCKED")
        self.assertFalse(report["rg03"]["pass"])

    def test_bool_amount_counted_incorrect_not_equal_to_int(self):
        # True == 1 in Python: a ==-based harness would count these
        # shadow results correct. Strict schema-aware counting must not.
        def rec(i, split):
            text = f"Invoice: INV-{i}\nAmount paise: 1\n"
            return rw.Record(text=text, split=split, line_no=i,
                             input_hash=f"{i:064x}",
                             expected={"invoice_id": f"INV-{i}",
                                       "amount_paise": 1})
        records = ([rec(i, "train") for i in range(3)]
                   + [rec(1000 + i, "holdout") for i in range(299)]
                   + [rec(5000 + i, "live") for i in range(11)])

        def bool_callback(text):
            return {"invoice_id": text.split()[1], "amount_paise": True}

        config = rw.Config(kind="self-test", shadow_count=10, audit_count=0,
                           declared_label_calls=0, max_callback_calls=11)
        report = rw.run_measurement(records, rw.SELF_TEST_SCHEMA,
                                    bool_callback, config, fake_factory)
        shadow = report["phases"]["shadow"]
        self.assertEqual((shadow["correct"], shadow["incorrect"]), (0, 10))
        cats = report["correctness"]["mismatch_categories"]
        self.assertTrue(any("amount_paise" in k and "type_mismatch" in k
                            for k in cats), cats)

    def test_approval_blocked_with_tiny_holdout(self):
        records, meta = rw.load_dataset(
            HERE / "fixtures" / "real_workload_tiny.jsonl",
            max_file_bytes=1 << 20, max_records=1000, max_line_bytes=1 << 20,
            max_input_bytes=65536, schema={"invoice_id": "string",
                                           "amount_paise": "int"})
        config = rw.Config(kind="real", max_callback_calls=4)
        report = rw.run_measurement(records, meta["schema"], stub_callback,
                                    config, fake_factory)
        self.assertFalse(report["phases"]["approval"]["approved"])
        self.assertEqual(report["phases"]["serve"]["n"], 0)
        self.assertIsNone(report["accounting"]["net_calls_saved_live_phase"])
        self.assertEqual(report["rg03"]["status"], "BLOCKED")

    def test_budget_below_worst_case_refused_before_any_call(self):
        calls = []
        records = rw.self_test_records()
        config = rw.Config(kind="real", shadow_count=10, audit_count=5,
                           max_callback_calls=104)  # worst case is 105
        with self.assertRaises(rw.HarnessError):
            rw.run_measurement(records, rw.SELF_TEST_SCHEMA,
                               lambda text: calls.append(text) or stub_callback(text),
                               config, fake_factory)
        self.assertEqual(calls, [])

    def test_miss_callback_failure_counted_not_retried(self):
        records = rw.self_test_records()
        attempts = {"n": 0}

        def flaky(text):
            attempts["n"] += 1
            raise RuntimeError("provider payload with secret-ish detail")

        config = rw.Config(kind="self-test", shadow_count=0, audit_count=0,
                           declared_label_calls=0, max_callback_calls=100)
        report = rw.run_measurement(records, rw.SELF_TEST_SCHEMA, flaky,
                                    config, fake_factory)
        serve = report["phases"]["serve"]
        self.assertEqual(serve["failures"], 30)
        self.assertEqual(attempts["n"], 30)  # exactly once per miss, no retry
        self.assertEqual(report["callback_exception_types"], {"RuntimeError": 30})
        # Exception message (raw provider detail) must not leak into report.
        self.assertNotIn("secret-ish", json.dumps(report))

    def test_report_contains_no_raw_inputs_or_expected(self):
        records = rw.self_test_records()
        config = rw.Config(kind="self-test", shadow_count=10, audit_count=5,
                           declared_label_calls=0, max_callback_calls=105)
        report = rw.run_measurement(records, rw.SELF_TEST_SCHEMA,
                                    stub_callback, config, fake_factory)
        text = json.dumps(report)
        self.assertNotIn("INV-50000", text)
        self.assertNotIn("unrecognised format", text)
        self.assertNotIn("UNKNOWN", text)


class DatasetValidationTest(unittest.TestCase):
    def _write(self, lines):
        handle = tempfile.NamedTemporaryFile(
            "w", suffix=".jsonl", delete=False, encoding="utf-8")
        handle.write("\n".join(json.dumps(line) for line in lines) + "\n")
        handle.close()
        self.addCleanup(Path(handle.name).unlink, missing_ok=True)
        return handle.name

    def _load(self, path, **kwargs):
        defaults = dict(max_file_bytes=1 << 20, max_records=1000,
                        max_line_bytes=1 << 20, max_input_bytes=65536)
        defaults.update(kwargs)
        return rw.load_dataset(path, **defaults)

    def _base(self):
        return [
            {"input": f"Invoice: INV-{i}\nAmount paise: {i}\n",
             "expected": {"invoice_id": f"INV-{i}", "amount_paise": i},
             "split": split}
            for i, split in [(1, "train"), (2, "train"), (3, "train"),
                             (4, "holdout"), (5, "live")]
        ]

    def test_duplicate_input_across_splits_rejected(self):
        lines = self._base()
        lines[4]["input"] = lines[0]["input"]  # live duplicates train
        with self.assertRaises(rw.HarnessError):
            self._load(self._write(lines))

    def test_bool_expected_rejected(self):
        lines = self._base()
        lines[0]["expected"]["amount_paise"] = True
        with self.assertRaises(rw.HarnessError):
            self._load(self._write(lines),
                       schema={"invoice_id": "string", "amount_paise": "int"})

    def test_teacher_holdout_rejected(self):
        lines = self._base()
        lines[3]["label_source"] = "teacher"
        with self.assertRaises(rw.HarnessError):
            self._load(self._write(lines))

    def test_synthetic_record_rejected_in_real_mode(self):
        lines = self._base()
        lines[4]["synthetic"] = True
        with self.assertRaises(rw.HarnessError):
            self._load(self._write(lines), forbid_synthetic=True)

    def test_unknown_key_and_bad_split_rejected(self):
        lines = self._base()
        lines[0]["customer_name"] = "should not be here"
        with self.assertRaises(rw.HarnessError):
            self._load(self._write(lines))
        lines = self._base()
        lines[0]["split"] = "test"
        with self.assertRaises(rw.HarnessError):
            self._load(self._write(lines))

    def test_fixture_loads_and_is_not_approvable_by_count(self):
        records, meta = self._load(
            HERE / "fixtures" / "real_workload_tiny.jsonl",
            schema={"invoice_id": "string", "amount_paise": "int"})
        self.assertEqual(meta["counts"], {"train": 3, "holdout": 3, "live": 4})
        self.assertLess(meta["counts"]["holdout"], rw.GOLD_MIN_ACCEPTED)


class CliGuardTest(unittest.TestCase):
    def _run(self, argv):
        out, err = io.StringIO(), io.StringIO()
        with redirect_stdout(out), redirect_stderr(err):
            code = rw.main(argv)
        return code, out.getvalue(), err.getvalue()

    def test_real_mode_without_attestation_refused(self):
        code, _, err = self._run([
            "--dataset", str(HERE / "fixtures" / "real_workload_tiny.jsonl"),
            "--callback", "os:getcwd"])
        self.assertEqual(code, rw.EXIT_USAGE)
        self.assertIn("--i-understand-real-data", err)

    def test_check_dataset_fixture(self):
        code, out, _ = self._run([
            "--check-dataset",
            "--dataset", str(HERE / "fixtures" / "real_workload_tiny.jsonl"),
            "--schema-file", str(HERE / "fixtures" / "invoice_schema.json")])
        self.assertEqual(code, rw.EXIT_OK)
        report = json.loads(out)
        self.assertEqual(report["kind"], "dataset-check")
        self.assertFalse(report["approvable_by_count_only"])
        self.assertFalse(report["real_provider_evidence"])
        self.assertNotIn("INV-1001", out)  # hashes/counts only

    def test_fixture_stub_callback_refused_as_real(self):
        with self.assertRaises(rw.HarnessError):
            rw.load_callback(
                f"{HERE / 'fixtures' / 'stub_callback.py'}:extract_invoice",
                forbidden_dir=HERE / "fixtures")

    def test_percentile_nearest_rank(self):
        times = [i * 1_000_000 for i in range(1, 101)]  # 1..100 ms
        summary = rw.latency_summary(times)
        self.assertEqual(summary["p50_ms"], 50.0)
        self.assertEqual(summary["p95_ms"], 95.0)
        self.assertEqual(summary["p99_ms"], 99.0)
        self.assertIsNone(rw.latency_summary([])["p50_ms"])


if __name__ == "__main__":
    unittest.main()
