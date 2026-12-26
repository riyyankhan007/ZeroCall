"""Tests for benchmarks/strict_compare.py (strict harness counting).

Run: python -m unittest discover -s benchmarks -p 'test_*.py' -v
Synthetic unit tests only; NOT real-workload evidence (RG-03 BLOCKED).
"""
import importlib.util
import math
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
_spec = importlib.util.spec_from_file_location(
    "strict_compare", HERE / "strict_compare.py")
sc = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(sc)


class TestStrictEqual(unittest.TestCase):
    def test_exact_matches(self):
        for value in [1, 0, -5, True, False, 1.5, "x", "", None,
                      {"a": 1, "b": "s"}, [1, "s", None], {"n": {"m": [True]}}]:
            self.assertTrue(sc.strict_equal(value, value), repr(value))

    def test_bool_is_not_int(self):  # True == 1 and False == 0 in Python
        self.assertFalse(sc.strict_equal(True, 1))
        self.assertFalse(sc.strict_equal(1, True))
        self.assertFalse(sc.strict_equal(False, 0))
        self.assertFalse(sc.strict_equal({"n": True}, {"n": 1}))
        self.assertFalse(sc.strict_equal([True], [1]))

    def test_float_is_not_int(self):  # 1.0 == 1 in Python
        self.assertFalse(sc.strict_equal(1.0, 1))
        self.assertFalse(sc.strict_equal(1, 1.0))
        self.assertFalse(sc.strict_equal({"n": 2.0}, {"n": 2}))
        self.assertTrue(sc.strict_equal(2.0, 2.0))

    def test_float_edges(self):
        self.assertFalse(sc.strict_equal(float("nan"), float("nan")))
        self.assertFalse(sc.strict_equal(-0.0, 0.0))
        self.assertTrue(sc.strict_equal(float("inf"), float("inf")))
        self.assertFalse(sc.strict_equal(float("inf"), float("-inf")))

    def test_null_missing_extra(self):
        self.assertFalse(sc.strict_equal(None, 0))
        self.assertFalse(sc.strict_equal(None, ""))
        self.assertFalse(sc.strict_equal({}, {"a": None}))       # missing != null
        self.assertFalse(sc.strict_equal({"a": None}, {}))       # extra null field
        self.assertFalse(sc.strict_equal({"a": 1, "b": 2}, {"a": 1}))
        self.assertFalse(sc.strict_equal({"a": 1}, {"a": 1, "b": 2}))
        self.assertTrue(sc.strict_equal({"a": None}, {"a": None}))

    def test_nested_and_containers(self):
        self.assertFalse(sc.strict_equal({"a": {"b": True}}, {"a": {"b": 1}}))
        self.assertFalse(sc.strict_equal({"a": [1, 2]}, {"a": [1, 2, 3]}))
        self.assertFalse(sc.strict_equal({"a": [1]}, {"a": {"0": 1}}))
        self.assertFalse(sc.strict_equal((1, 2), [1, 2]))        # tuple != list
        self.assertFalse(sc.strict_equal("1", 1))
        self.assertFalse(sc.strict_equal({1: "a"}, {"1": "a"}))  # non-string key

    def test_reasons_carry_no_raw_values(self):
        reasons = sc.compare_strict(
            {"secret_field": "hunter2-value", "n": True},
            {"secret_field": "other-value", "n": 1})
        joined = " ".join(reasons)
        self.assertNotIn("hunter2-value", joined)
        self.assertNotIn("other-value", joined)
        self.assertTrue(any("type_mismatch" in r for r in reasons))


class TestSchemaAware(unittest.TestCase):
    SCHEMA = {"invoice_id": "string", "amount_paise": "int"}

    def test_conforming_match(self):
        value = {"invoice_id": "INV-1", "amount_paise": 500}
        self.assertTrue(sc.strict_equal(value, dict(value), self.SCHEMA))

    def test_schema_rejects_wrong_types_even_if_expected_agrees(self):
        # Expected itself wrong-typed: schema check must still fail it.
        for bad in [{"invoice_id": "INV-1", "amount_paise": True},
                    {"invoice_id": "INV-1", "amount_paise": 500.0},
                    {"invoice_id": "INV-1", "amount_paise": None},
                    {"invoice_id": 7, "amount_paise": 500},
                    {"invoice_id": "INV-1"},                      # missing
                    {"invoice_id": "INV-1", "amount_paise": 500,
                     "extra": 1}]:                                # extra
            self.assertFalse(sc.strict_equal(bad, bad, self.SCHEMA), repr(bad))

    def test_bool_float_null_kinds(self):
        schema = {"flag": "bool", "ratio": "float", "note": "null"}
        good = {"flag": True, "ratio": 0.5, "note": None}
        self.assertTrue(sc.strict_equal(good, dict(good), schema))
        self.assertFalse(sc.strict_equal({**good, "flag": 1}, good, schema))
        self.assertFalse(sc.strict_equal({**good, "ratio": 1}, good, schema))
        self.assertFalse(sc.strict_equal(
            {**good, "ratio": float("inf")}, {**good, "ratio": float("inf")},
            schema))  # non-finite float fails schema even if equal
        self.assertFalse(sc.strict_equal({**good, "note": ""}, good, schema))

    def test_nested_object_and_array_schema(self):
        schema = {"type": "object", "fields": {
            "id": "string",
            "lines": {"type": "array", "items": {
                "type": "object",
                "fields": {"qty": "int", "gift": "bool"}}}}}
        good = {"id": "A", "lines": [{"qty": 2, "gift": False}]}
        self.assertTrue(sc.strict_equal(good, {"id": "A", "lines": [
            {"qty": 2, "gift": False}]}, schema))
        bad = {"id": "A", "lines": [{"qty": True, "gift": False}]}
        self.assertFalse(sc.strict_equal(bad, bad, schema))
        # Plain nested dict is object-schema shorthand.
        self.assertTrue(sc.strict_equal(
            {"a": {"b": 1}}, {"a": {"b": 1}}, {"a": {"b": "int"}}))
        self.assertFalse(sc.strict_equal(
            {"a": {"b": 1.0}}, {"a": {"b": 1.0}}, {"a": {"b": "int"}}))

    def test_unknown_schema_kind_fails_closed(self):
        self.assertFalse(sc.strict_equal({"a": 1}, {"a": 1}, {"a": "date"}))
        self.assertTrue(math.isfinite(1.0))  # keep math import honest


if __name__ == "__main__":
    unittest.main()
