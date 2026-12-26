"""Tests for benchmarks/workloads/families.py generators and baselines.

Synthetic unit tests only; NOT real-workload evidence (RG-03 BLOCKED).
Run: python -m unittest discover -s benchmarks/workloads -p 'test_*.py' -v
"""
import random
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from families import FAMILIES, corrupt  # noqa: E402


class TestFamilies(unittest.TestCase):
    def test_three_families(self):
        self.assertEqual([f.name for f in FAMILIES],
                         ["log_extraction", "ecommerce_normalization",
                          "web_operational"])

    def test_provider_all_formats_regex_known_only(self):
        for fam in FAMILIES:
            rng, seen = random.Random(7), set()
            for fmt in list(fam.known_formats) + ["new"]:
                for text, expected in fam.generate(fmt, 30, rng, seen):
                    self.assertEqual(fam.provider_parse(text), expected,
                                     (fam.name, fmt, text))
                    parsed = fam.regex_parse(text)
                    if fmt == "new":
                        self.assertIsNone(parsed, (fam.name, text))
                    else:
                        self.assertEqual(parsed, expected, (fam.name, text))
                    corrupted = corrupt(text, rng)
                    self.assertNotEqual(corrupted, text)
                    self.assertEqual(fam.provider_parse(corrupted), expected,
                                     (fam.name, corrupted))
                    self.assertIsNone(fam.regex_parse(corrupted),
                                      (fam.name, corrupted))

    def test_splits_disjoint_and_values_unambiguous(self):
        for fam in FAMILIES:
            rng, seen = random.Random(8), set()
            a = fam.generate("a", 50, rng, seen)
            b = fam.generate("b", 50, rng, seen)
            self.assertFalse({t for t, _ in a} & {t for t, _ in b})
            for text, record in a + b:
                for value in record.values():
                    self.assertEqual(text.count(str(value)), 1,
                                     (fam.name, text, value))
                self.assertEqual(set(record), set(fam.schema))


if __name__ == "__main__":
    unittest.main()
