"""Python SDK tests for ZeroCall (ZC-CONST-001).

Constitution invariants exercised here: modes off/observe/shadow/serve,
hit = 0 callback calls, miss = exactly 1, callback exceptions propagate
unchanged, bool != int, >=299 independent gold accepted with zero false
accepts before serving, fail-closed on any deviation, no hidden
telemetry/audit/retention.

The test_defect_* tests are regression tests for SDK defects fixed in
084e0aa (post-callback bookkeeping discarding results, Policy mutation
enabling retention, untyped errors); they assert the fixed behaviour.
Label provenance (ADR-010): fit defaults to teacher, evaluate requires an
explicit label_source -- gold is never a silent default.
"""
import os
import tempfile
import threading
import unittest

from zerocall import Engine, Policy, Schema, ZeroCallError

SCHEMA = {"invoice_id": "string", "amount_paise": "int"}
HIT_INPUT = "Invoice: INV-9042\nAmount paise: 75600\n"
HIT_VALUE = {"invoice_id": "INV-9042", "amount_paise": 75600}


def ex(i, amt=None):
    amt = 1000 + i if amt is None else amt
    return (f"Invoice: INV-{i}\nAmount paise: {amt}\n",
            {"invoice_id": f"INV-{i}", "amount_paise": amt})


def train():
    return [ex(1001, 45000), ex(1002, 66000), ex(1003, 12000)]


def gold(n=299, start=9000):
    return [ex(start + i) for i in range(n)]


class Helpers:
    # shared fixtures; not a TestCase itself so subclasses do not re-run tests
    def make_task(self, policy=None, engine=None, namespace="billing-demo",
                  name="extract_invoice", version="1", schema=None, **scope_kw):
        engine = engine or Engine(policy=policy or Policy(mode="off"))
        task = engine.task(namespace=namespace, name=name, version=version,
                           schema=schema or Schema(SCHEMA), **scope_kw)
        return engine, task

    def approve(self, task):
        candidate = task.fit(train())
        report = task.evaluate(candidate, gold(299), label_source="gold")
        self.assertTrue(report.meets_default_policy, report)
        self.assertEqual(report.accepted_incorrect, 0)
        task.approve(candidate, report)
        return candidate, report

class ZeroCallTest(Helpers, unittest.TestCase):
    # --- original vertical-slice tests (kept) ---
    def test_off_calls_once_and_retains_nothing(self):
        _, task = self.make_task()
        calls = []
        @task.optimize
        def extract(text):
            calls.append(text)
            return {"invoice_id": "X", "amount_paise": 1}
        self.assertEqual(extract("anything")["amount_paise"], 1)
        self.assertEqual(len(calls), 1)
        self.assertEqual(task.stats()["retained_examples"], 0)

    def test_serve_unseen_hit_zero_callback_miss_once(self):
        _, task = self.make_task()
        self.approve(task)
        task.set_mode("serve")
        calls = []
        @task.optimize
        def extract(text):
            calls.append(text)
            return {"invoice_id": "FALLBACK", "amount_paise": -1}
        self.assertEqual(extract(HIT_INPUT), HIT_VALUE)
        self.assertEqual(len(calls), 0)
        self.assertEqual(extract("unknown format")["invoice_id"], "FALLBACK")
        self.assertEqual(len(calls), 1)

    def test_exception_propagates_once(self):
        _, task = self.make_task()
        self.approve(task)
        task.set_mode("serve")
        calls = []
        @task.optimize
        def extract(text):
            calls.append(text)
            raise RuntimeError("provider down")
        with self.assertRaises(RuntimeError):
            extract("unknown")
        self.assertEqual(len(calls), 1)

    def test_298_insufficient_teacher_rejected(self):
        _, task = self.make_task()
        candidate = task.fit(train())
        report = task.evaluate(candidate, gold(298), label_source="gold")
        with self.assertRaises(ZeroCallError):
            task.approve(candidate, report)
        teacher = task.evaluate(candidate, gold(299), label_source="teacher")
        with self.assertRaises(ZeroCallError):
            task.approve(candidate, teacher)

    def test_shadow_never_serves(self):
        _, task = self.make_task()
        candidate, _ = self.approve(task)
        task.set_shadow_candidate(candidate)
        task.set_mode("shadow")
        calls = []
        @task.optimize
        def extract(text):
            calls.append(text)
            return dict(HIT_VALUE)
        extract(HIT_INPUT)
        self.assertEqual(len(calls), 1)
        self.assertEqual(task.stats()["shadow_agree"], 1)

    def test_observe_retention_opt_in(self):
        _, task = self.make_task(Policy(mode="observe", retain_observed=False))
        @task.optimize
        def extract(text):
            return {"invoice_id": "INV-1", "amount_paise": 1}
        extract("Invoice: INV-1\nAmount paise: 1\n")
        self.assertEqual(task.stats()["retained_examples"], 0)
        self.assertEqual(task.stats()["observed"], 1)

    def test_bool_is_not_int_and_disable_rollback(self):
        _, task = self.make_task()
        with self.assertRaises(ZeroCallError):
            task.fit([(f"Invoice: INV-{i}\nAmount paise: 1\n",
                       {"invoice_id": f"INV-{i}", "amount_paise": True}) for i in range(3)])
        self.approve(task)
        task.set_mode("serve")
        task.disable()
        self.assertEqual(task.decide(HIT_INPUT)["kind"], "miss")
        task.rollback()
        self.assertEqual(task.decide(HIT_INPUT)["kind"], "hit")

    def test_export_import_inactive(self):
        _, task = self.make_task()
        candidate, _ = self.approve(task)
        artifact = task.export(candidate)
        _, task2 = self.make_task()
        imported = task2.import_artifact(artifact)
        task2.set_mode("serve")
        self.assertEqual(task2.decide(HIT_INPUT)["kind"], "miss")
        report = task2.evaluate(imported, gold(299), label_source="gold")
        task2.approve(imported, report)
        self.assertEqual(task2.decide(HIT_INPUT)["kind"], "hit")


class ModeSemanticsTest(Helpers, unittest.TestCase):
    """Modes off/observe/shadow/serve: callback counts and result identity."""

    def test_defaults_are_off_and_no_retention(self):
        self.assertEqual(Policy().mode, "off")
        self.assertFalse(Policy().retain_observed)
        engine = Engine()
        task = engine.task(namespace="n", name="t", schema=Schema(SCHEMA))
        self.assertEqual(task.mode, "off")
        self.assertEqual(task.stats()["mode"], "off")
        self.assertIsNone(task.stats()["active_candidate"])

    def test_invalid_mode_and_schema_type_rejected(self):
        for bad in ("bogus", "SERVE", "", None):
            with self.assertRaises(ZeroCallError, msg=repr(bad)):
                Policy(mode=bad)
        with self.assertRaises(ZeroCallError):
            Schema({"x": "float"})
        _, task = self.make_task()
        with self.assertRaises(ZeroCallError):
            task.set_mode("bogus")
        self.assertEqual(task.mode, "off")  # failed transition leaves mode unchanged
        self.assertEqual(task.stats()["mode"], "off")

    def test_decide_never_hits_outside_serve(self):
        _, task = self.make_task()
        self.approve(task)
        for mode in ("off", "observe", "shadow"):
            task.set_mode(mode)
            decision = task.decide(HIT_INPUT)
            self.assertEqual(decision["kind"], "miss", mode)
            self.assertEqual(decision["reason"], "mode_not_serve", mode)
        task.set_mode("serve")
        self.assertEqual(task.decide(HIT_INPUT)["kind"], "hit")

    def test_serve_before_approval_misses_and_calls_once(self):
        _, task = self.make_task(Policy(mode="serve"))
        self.assertEqual(task.decide(HIT_INPUT)["reason"], "no_active_rule")
        calls = []
        @task.optimize
        def extract(text):
            calls.append(text)
            return {"invoice_id": "FALLBACK", "amount_paise": -1}
        self.assertEqual(extract(HIT_INPUT)["invoice_id"], "FALLBACK")
        self.assertEqual(len(calls), 1)

    def test_approve_while_already_serving(self):
        _, task = self.make_task(Policy(mode="serve"))
        self.approve(task)
        self.assertEqual(task.decide(HIT_INPUT)["kind"], "hit")

    def test_callback_result_identity_passthrough(self):
        # off/observe/shadow must return the callback's own object, unmodified.
        for mode in ("off", "observe", "shadow"):
            _, task = self.make_task(Policy(mode=mode))
            sentinel = {"invoice_id": "X", "amount_paise": 1}
            @task.optimize
            def extract(text, sentinel=sentinel):
                return sentinel
            self.assertIs(extract("anything"), sentinel, mode)

    def test_non_dict_callback_result_passthrough_all_modes(self):
        for mode in ("off", "observe", "shadow", "serve"):
            _, task = self.make_task(Policy(mode=mode))
            calls = []
            @task.optimize
            def extract(text, calls=calls):
                calls.append(text)
                return "not-a-dict"
            self.assertEqual(extract("unknown"), "not-a-dict", mode)
            self.assertEqual(len(calls), 1, mode)

    def test_exception_identity_and_single_call_all_modes(self):
        class Boom(Exception):
            pass
        for mode in ("off", "observe", "shadow", "serve"):
            _, task = self.make_task()
            if mode in ("shadow", "serve"):
                candidate, _ = self.approve(task)
                if mode == "shadow":
                    task.set_shadow_candidate(candidate)
            task.set_mode(mode)
            calls, err = [], Boom(mode)
            @task.optimize
            def extract(text, calls=calls, err=err):
                calls.append(text)
                raise err
            with self.assertRaises(Boom, msg=mode) as ctx:
                extract("unknown format")  # miss/abstain path in every mode
            self.assertIs(ctx.exception, err, mode)  # unchanged, not wrapped
            self.assertEqual(len(calls), 1, mode)

    def test_base_exceptions_propagate(self):
        for exc_type in (KeyboardInterrupt, SystemExit):
            _, task = self.make_task()
            calls = []
            @task.optimize
            def extract(text, calls=calls, exc_type=exc_type):
                calls.append(text)
                raise exc_type()
            with self.assertRaises(exc_type):
                extract("x")
            self.assertEqual(len(calls), 1)

    def test_hit_value_types_and_mutation_isolation(self):
        _, task = self.make_task()
        self.approve(task)
        task.set_mode("serve")
        @task.optimize
        def extract(text):
            raise AssertionError("callback must not run on hit")
        out = extract(HIT_INPUT)
        self.assertEqual(out, HIT_VALUE)
        self.assertIs(type(out["amount_paise"]), int)  # exact int, never bool
        self.assertIs(type(out["invoice_id"]), str)
        out["amount_paise"] = -999  # mutating a hit must not poison later hits
        self.assertEqual(extract(HIT_INPUT), HIT_VALUE)

    def test_wrapper_preserves_name_doc_and_kwargs(self):
        _, task = self.make_task()
        @task.optimize
        def my_extract(text):
            """docstring"""
            return {"invoice_id": "X", "amount_paise": 1}
        self.assertEqual(my_extract.__name__, "my_extract")
        self.assertEqual(my_extract.__doc__, "docstring")
        self.assertEqual(my_extract(text="hi")["amount_paise"], 1)
        with self.assertRaises(TypeError):
            my_extract("hi", "extra")
        with self.assertRaises(TypeError):
            my_extract()

    def test_non_text_input_rejected_without_callback(self):
        _, task = self.make_task()
        calls = []
        @task.optimize
        def extract(text):
            calls.append(text)
            return {}
        for bad in (123, None, b"bytes", True, ["x"]):
            with self.assertRaises(ZeroCallError, msg=repr(bad)):
                extract(bad)
        self.assertEqual(calls, [])


class ShadowObserveTest(Helpers, unittest.TestCase):
    def test_shadow_disagree_abstain_and_no_candidate(self):
        _, task = self.make_task()
        candidate, _ = self.approve(task)
        task.set_shadow_candidate(candidate)
        task.set_mode("shadow")
        @task.optimize
        def disagree(text):
            return {"invoice_id": "OTHER", "amount_paise": 9}
        self.assertEqual(disagree(HIT_INPUT)["invoice_id"], "OTHER")
        @task.optimize
        def abstain(text):
            return {"invoice_id": "X", "amount_paise": 1}
        abstain("junk")
        stats = task.stats()
        self.assertEqual((stats["shadow_compared"], stats["shadow_agree"],
                          stats["shadow_disagree"], stats["shadow_abstain"]), (2, 0, 1, 1))
        self.assertEqual((stats["hits"], stats["misses"]), (0, 0))

        _, bare = self.make_task(Policy(mode="shadow"))
        @bare.optimize
        def extract(text):
            return {"invoice_id": "X", "amount_paise": 1}
        self.assertEqual(extract(HIT_INPUT)["invoice_id"], "X")
        self.assertEqual(bare.stats()["shadow_abstain"], 1)

    def test_observe_retain_true_is_explicit_and_counted(self):
        _, task = self.make_task(Policy(mode="observe", retain_observed=True))
        @task.optimize
        def extract(text):
            return {"invoice_id": "INV-1", "amount_paise": 1}
        extract("Invoice: INV-1\nAmount paise: 1\n")
        extract("Invoice: INV-2\nAmount paise: 2\n")
        stats = task.stats()
        self.assertEqual((stats["observed"], stats["retained_examples"]), (2, 2))

    def test_observe_no_retain_accepts_any_callback_result(self):
        _, task = self.make_task(Policy(mode="observe", retain_observed=False))
        @task.optimize
        def extract(text):
            return {"wrong": True}
        self.assertEqual(extract("hello"), {"wrong": True})
        self.assertEqual(task.stats()["retained_examples"], 0)

    # --- known defects: post-callback bookkeeping must never lose the result ---
    def test_defect_shadow_invalid_typed_output_still_returns_result(self):
        # Regression: bool/float/huge-int/None field values must not make
        # shadow bookkeeping discard the callback result after it ran.
        for bad_value in (True, 75600.0, 2 ** 70, None):
            _, task = self.make_task()
            candidate, _ = self.approve(task)
            task.set_shadow_candidate(candidate)
            task.set_mode("shadow")
            result = {"invoice_id": "INV-9042", "amount_paise": bad_value}
            @task.optimize
            def extract(text, result=result):
                return result
            self.assertIs(extract(HIT_INPUT), result)

    def test_defect_observe_retain_invalid_output_still_returns_result(self):
        _, task = self.make_task(Policy(mode="observe", retain_observed=True))
        result = {"invoice_id": "X", "amount_paise": True}  # bool is not int
        @task.optimize
        def extract(text):
            return result
        self.assertIs(extract("hello"), result)

    def test_defect_observe_retain_oversized_still_returns_result(self):
        _, task = self.make_task(Policy(mode="observe", retain_observed=True,
                                        max_input_bytes=10))
        result = {"invoice_id": "X", "amount_paise": 1}
        @task.optimize
        def extract(text):
            return result
        self.assertIs(extract("x" * 100), result)

    def test_defect_policy_mutation_must_not_enable_retention(self):
        # Regression: mutating the caller's Policy after Engine creation
        # must not silently enable raw retention (Engine snapshots it).
        policy = Policy(mode="observe", retain_observed=False)
        _, task = self.make_task(policy)
        @task.optimize
        def extract(text):
            return {"invoice_id": "INV-1", "amount_paise": 1}
        extract("Invoice: INV-1\nAmount paise: 1\n")
        policy.retain_observed = True
        extract("Invoice: INV-2\nAmount paise: 2\n")
        self.assertEqual(task.stats()["retained_examples"], 0)


class GoldGateTest(Helpers, unittest.TestCase):
    """ZC-007: >=299 independent gold accepted, zero false accepts."""

    def test_report_fields_and_error_bound(self):
        _, task = self.make_task()
        candidate = task.fit(train())
        self.assertEqual(candidate.rules, 1)
        self.assertEqual(candidate.support, 3)
        self.assertEqual(len(candidate.digest), 64)
        report = task.evaluate(candidate, gold(299), label_source="gold")
        self.assertEqual((report.total, report.accepted_correct,
                          report.accepted_incorrect, report.abstained), (299, 299, 0, 0))
        self.assertEqual(report.candidate_id, candidate.id)
        self.assertTrue(report.meets_default_policy)
        self.assertLess(report.error_upper_bound_95, 0.01)  # 1% budget at 299/0
        report298 = task.evaluate(candidate, gold(298), label_source="gold")
        self.assertFalse(report298.meets_default_policy)
        self.assertGreater(report298.error_upper_bound_95, 0.01)

    def test_299_accepted_plus_abstains_still_approves(self):
        _, task = self.make_task()
        candidate = task.fit(train())
        holdout = gold(299) + [(f"junk-{i}", {"invoice_id": "X", "amount_paise": 1})
                               for i in range(50)]
        report = task.evaluate(candidate, holdout, label_source="gold")
        self.assertEqual((report.accepted_correct, report.abstained), (299, 50))
        task.approve(candidate, report)  # abstention is not a false accept

    def test_298_accepted_plus_abstain_rejected(self):
        _, task = self.make_task()
        candidate = task.fit(train())
        report = task.evaluate(candidate, gold(298) + [("junk", {"invoice_id": "X",
                                                                  "amount_paise": 1})],
                               label_source="gold")
        self.assertEqual(report.accepted_correct, 298)
        with self.assertRaises(ZeroCallError):
            task.approve(candidate, report)

    def test_single_false_accept_rejected(self):
        _, task = self.make_task()
        candidate = task.fit(train())
        holdout = gold(299)
        text, _ = holdout[0]
        holdout[0] = (text, {"invoice_id": "WRONG", "amount_paise": 10000})
        report = task.evaluate(candidate, holdout, label_source="gold")
        self.assertEqual(report.accepted_incorrect, 1)
        self.assertFalse(report.meets_default_policy)
        with self.assertRaises(ZeroCallError):
            task.approve(candidate, report)
        task.set_mode("serve")
        self.assertEqual(task.decide(HIT_INPUT)["kind"], "miss")  # nothing promoted

    def test_holdout_independence_enforced(self):
        _, task = self.make_task()
        candidate = task.fit(train())
        with self.assertRaises(ZeroCallError):  # training input leaked into holdout
            task.evaluate(candidate, [train()[0]] + gold(298), label_source="gold")
        with self.assertRaises(ZeroCallError):  # duplicates are not independent
            task.evaluate(candidate, [ex(9000)] * 299, label_source="gold")
        with self.assertRaises(ZeroCallError):  # empty holdout
            task.evaluate(candidate, [], label_source="gold")

    def test_teacher_can_propose_but_gold_must_approve(self):
        _, task = self.make_task()
        candidate = task.fit(train(), label_source="teacher")
        report = task.evaluate(candidate, gold(299), label_source="gold")
        task.approve(candidate, report)
        task.set_mode("serve")
        self.assertEqual(task.decide(HIT_INPUT)["kind"], "hit")
        with self.assertRaises(ZeroCallError):
            task.fit(train(), label_source="bogus")

    def test_report_bound_to_candidate_and_task(self):
        _, task = self.make_task()
        candidate = task.fit(train())
        report = task.evaluate(candidate, gold(299), label_source="gold")

        def alt(i, amt):
            return (f"Invoice INV-{i} total {amt} paise\n",
                    {"invoice_id": f"INV-{i}", "amount_paise": amt})
        other = task.fit([alt(1001, 45000), alt(1002, 66000), alt(1003, 12000)])
        self.assertNotEqual(other.id, candidate.id)
        with self.assertRaises(ZeroCallError):  # report does not bind this candidate
            task.approve(other, report)

        _, foreign = self.make_task(namespace="other-tenant")
        with self.assertRaises(ZeroCallError):  # candidate unknown to this task
            foreign.evaluate(candidate, gold(299), label_source="gold")
        with self.assertRaises(ZeroCallError):
            foreign.approve(candidate, report)
        with self.assertRaises(ZeroCallError):
            foreign.export(candidate)

    def test_defect_garbage_candidate_report_typed_error(self):
        # Regression: garbage candidate/report must raise ZeroCallError,
        # not leak AttributeError.
        _, task = self.make_task()
        candidate, report = self.approve(task)
        with self.assertRaises(ZeroCallError):
            task.evaluate(object(), gold(3), label_source="gold")
        with self.assertRaises(ZeroCallError):
            task.approve(candidate, object())


class FitValidationTest(Helpers, unittest.TestCase):
    def test_insufficient_and_duplicate_support(self):
        for examples in ([], train()[:2], [train()[0]] * 3):
            _, task = self.make_task()
            with self.assertRaises(ZeroCallError, msg=f"n={len(examples)}"):
                task.fit(examples)

    def test_output_type_validation_bool_is_not_int(self):
        bad_outputs = [
            {"invoice_id": "INV-1", "amount_paise": True},    # bool != int
            {"invoice_id": True, "amount_paise": 1},          # bool != string
            {"invoice_id": 1, "amount_paise": 1},             # int != string
            {"invoice_id": "INV-1", "amount_paise": 1.0},     # float != int
            {"invoice_id": "INV-1"},                          # missing field
            {"invoice_id": "INV-1", "amount_paise": 1, "x": 2},  # extra field
            {"invoice_id": "INV-1", "amount_paise": None},
            {"invoice_id": "INV-1", "amount_paise": 2 ** 70},  # beyond i64
        ]
        for output in bad_outputs:
            _, task = self.make_task()
            examples = [(f"Invoice: INV-{i}\nAmount paise: 1\n", output) for i in range(3)]
            with self.assertRaises(ZeroCallError, msg=repr(output)):
                task.fit(examples)

    def test_malformed_examples_rejected(self):
        for examples in (["x"] * 3,
                         [ex(i) + (1,) for i in range(3)],
                         [(ex(i)[0].encode(), ex(i)[1]) for i in range(3)]):
            _, task = self.make_task()
            with self.assertRaises(ZeroCallError):
                task.fit(examples)

    def test_unlearnable_examples_fail_closed(self):
        # Output values that do not occur in the input cannot become a rule.
        _, task = self.make_task()
        examples = [(f"Invoice: INV-{i}\nAmount paise: 5\n",
                     {"invoice_id": f"INV-{i}", "amount_paise": 999}) for i in range(1001, 1004)]
        with self.assertRaises(ZeroCallError):
            task.fit(examples)

    def test_fit_accepts_generator_dict_examples_and_propose_alias(self):
        _, task = self.make_task()
        self.assertEqual(task.fit(iter(train())).support, 3)
        _, task2 = self.make_task()
        dict_examples = [{"input": text, "output": out} for text, out in train()]
        self.assertEqual(task2.fit(dict_examples).support, 3)
        _, task3 = self.make_task()
        self.assertEqual(task3.propose(train()).support, 3)

    def test_defect_empty_schema_rejected_at_construction(self):
        # Empty schema must fail fast at construction.
        with self.assertRaises(ZeroCallError):
            self.make_task(schema=Schema({}))


class FailClosedTest(Helpers, unittest.TestCase):
    """ZC-006: any deviation from the learned layout is a miss, never a guess."""

    def setUp(self):
        _, self.task = self.make_task()
        self.approve(self.task)
        self.task.set_mode("serve")

    def test_layout_deviations_miss(self):
        deviations = [
            "",                                            # empty
            "Invoice: INV-9042\nAmount paise: 75600",      # missing trailing newline
            "Invoice: INV-9042\nAmount paise: 075600\n",   # leading zero
            "Invoice: INV-9042\nAmount paise: +75600\n",   # explicit plus
            "Invoice: INV-9042\nAmount paise: 75600.0\n",  # decimal
            "invoice: INV-9042\nAmount paise: 75600\n",    # literal case change
            "Invoice: INV-9042 Amount paise: 75600\n",     # layout change
            "Invoice: INV-9042\nAmount paise: 75600\nextra",  # trailing junk
            " Invoice: INV-9042\nAmount paise: 75600\n",   # leading space
            "Invoice: INV-9042\nAmount paise: \n",         # empty int capture
            "Invoice: INV-9042\nAmount paise: -0\n",       # non-canonical zero
            "Invoice: INV 9042\nAmount paise: 75600\n",    # space in string token
            "Invoice: INV/9042\nAmount paise: 75600\n",    # slash in string token
            "Invoice: INVé9042\nAmount paise: 75600\n",    # non-ASCII token
        ]
        for text in deviations:
            decision = self.task.decide(text)
            self.assertEqual(decision["kind"], "miss", repr(text))

    def test_int_canonical_i64_bounds(self):
        for text, expected in [("0", 0), ("-1", -1),
                               ("9223372036854775807", 2 ** 63 - 1),
                               ("-9223372036854775808", -(2 ** 63))]:
            decision = self.task.decide(f"Invoice: INV-9\nAmount paise: {text}\n")
            self.assertEqual(decision["kind"], "hit", text)
            self.assertEqual(decision["value"]["amount_paise"], expected)
        for text in ("9223372036854775808", "-9223372036854775809"):
            decision = self.task.decide(f"Invoice: INV-9\nAmount paise: {text}\n")
            self.assertEqual(decision["kind"], "miss", text)

    def test_miss_calls_callback_exactly_once_per_input(self):
        calls = []
        @self.task.optimize
        def extract(text):
            calls.append(text)
            return {"invoice_id": "FALLBACK", "amount_paise": -1}
        for text in ("junk", "", "Invoice: INV-1\nAmount paise: 007\n"):
            self.assertEqual(extract(text)["invoice_id"], "FALLBACK")
        self.assertEqual(len(calls), 3)
        stats = self.task.stats()
        self.assertEqual((stats["hits"], stats["misses"]), (0, 3))

    def test_oversized_input_misses_and_calls_once(self):
        _, task = self.make_task(Policy(mode="off", max_input_bytes=64))
        self.approve(task)
        task.set_mode("serve")
        big = HIT_INPUT + "x" * 100
        self.assertEqual(task.decide(big), {"kind": "miss", "reason": "input_over_limit"})
        calls = []
        @task.optimize
        def extract(text):
            calls.append(text)
            return {"invoice_id": "FALLBACK", "amount_paise": -1}
        self.assertEqual(extract(big)["invoice_id"], "FALLBACK")
        self.assertEqual(len(calls), 1)
        with self.assertRaises(ZeroCallError):  # oversized training input
            self.make_task(Policy(mode="off", max_input_bytes=10))[1].fit(train())

    def test_exact_byte_limit_boundary_hits(self):
        def short(i, amt):
            return (f"A INV-{i} {amt}\n", {"invoice_id": f"INV-{i}", "amount_paise": amt})
        hit = short(9042, 75600)[0]
        engine = Engine(policy=Policy(mode="off", max_input_bytes=len(hit.encode())))
        task = engine.task(namespace="s", name="t", schema=Schema(SCHEMA))
        candidate = task.fit([short(1001, 45000), short(1002, 66000), short(1003, 12000)])
        report = task.evaluate(candidate, [short(9000 + i, 10000 + i) for i in range(299)],
                              label_source="gold")
        task.approve(candidate, report)
        task.set_mode("serve")
        self.assertEqual(task.decide(hit)["kind"], "hit")  # at limit: allowed
        self.assertEqual(task.decide(hit + "x")["reason"], "input_over_limit")


class IsolationLifecycleTest(Helpers, unittest.TestCase):
    def test_scope_isolation_all_dimensions(self):
        engine = Engine(policy=Policy(mode="off"))
        _, approved = self.make_task(engine=engine, namespace="a")
        self.approve(approved)
        variants = [
            self.make_task(engine=engine, namespace="b")[1],
            self.make_task(engine=engine, namespace="a", name="other")[1],
            self.make_task(engine=engine, namespace="a", version="2")[1],
            self.make_task(engine=engine, namespace="a", schema_version="2")[1],
            self.make_task(engine=engine, namespace="a", policy_revision="2")[1],
        ]
        approved.set_mode("serve")
        self.assertEqual(approved.decide(HIT_INPUT)["kind"], "hit")
        for task in variants:
            task.set_mode("serve")
            self.assertEqual(task.decide(HIT_INPUT)["kind"], "miss")
            self.assertIsNone(task.stats()["active_candidate"])

    def test_duplicate_registration_schema_guard(self):
        engine, _ = self.make_task()
        _, again = self.make_task(engine=engine)  # same scope+schema: ok
        self.assertEqual(again.stats()["mode"], "off")
        with self.assertRaises(ZeroCallError):  # same scope, different schema
            engine.task(namespace="billing-demo", name="extract_invoice", version="1",
                        schema=Schema({"invoice_id": "string"}))
        with self.assertRaises(ZeroCallError):  # empty scope parts
            self.make_task(namespace="")
        with self.assertRaises(ZeroCallError):
            self.make_task(name="")

    def test_disable_rollback_cycle(self):
        _, task = self.make_task()
        with self.assertRaises(ZeroCallError):
            task.rollback()  # nothing approved yet
        task.disable()  # disabling an inactive task is a no-op, not an error
        self.approve(task)
        task.set_mode("serve")
        task.disable()
        task.disable()  # idempotent in effect: still missing
        self.assertEqual(task.decide(HIT_INPUT)["kind"], "miss")
        task.rollback()
        self.assertEqual(task.decide(HIT_INPUT)["kind"], "hit")
        with self.assertRaises(ZeroCallError):
            task.rollback()  # no earlier generation left
        self.assertEqual(task.decide(HIT_INPUT)["kind"], "hit")  # state unchanged

    def test_clear_fails_closed_and_reregistration_works(self):
        engine, task = self.make_task()
        self.approve(task)
        task.set_mode("serve")
        task.clear()
        # After clear the old handle must never serve; callback runs exactly once.
        self.assertEqual(task.decide(HIT_INPUT)["kind"], "miss")
        calls = []
        @task.optimize
        def extract(text):
            calls.append(text)
            return {"invoice_id": "FALLBACK", "amount_paise": -1}
        self.assertEqual(extract(HIT_INPUT)["invoice_id"], "FALLBACK")
        self.assertEqual(len(calls), 1)
        _, fresh = self.make_task(engine=engine)  # same scope re-registers clean
        self.assertEqual(fresh.stats()["candidates"], 0)
        self.assertIsNone(fresh.stats()["active_candidate"])

    def test_export_import_tamper_fails_closed(self):
        _, task = self.make_task()
        candidate, _ = self.approve(task)
        artifact = task.export(candidate)
        self.assertIsInstance(artifact, str)
        tampered = [
            "not json", "", "null", "[]", artifact[:len(artifact) // 2],
            artifact.replace("Invoice: ", "Invoice; "),  # literal tamper
        ]
        for bad in tampered:
            _, importer = self.make_task()
            with self.assertRaises(ZeroCallError, msg=repr(bad[:40])):
                importer.import_artifact(bad)
        # Artifact is scope-bound: a different namespace cannot import it.
        _, foreign = self.make_task(namespace="other-tenant")
        with self.assertRaises(ZeroCallError):
            foreign.import_artifact(artifact)


class PrivacyTelemetryTest(Helpers, unittest.TestCase):
    """ZC-002/010: no hidden telemetry, audit files, or raw data in stats."""

    def test_stats_contain_no_raw_input_or_output(self):
        _, task = self.make_task(Policy(mode="observe", retain_observed=False))
        @task.optimize
        def extract(text):
            return {"invoice_id": "SECRET-1", "amount_paise": 1}
        extract("Invoice: SECRET-1\nAmount paise: 1\n")
        self.assertNotIn("SECRET", str(task.stats()))

    def test_no_files_written_during_operation(self):
        with tempfile.TemporaryDirectory() as tmp:
            cwd = os.getcwd()
            os.chdir(tmp)
            try:
                _, task = self.make_task()
                self.approve(task)
                task.set_mode("serve")
                @task.optimize
                def extract(text):
                    return {"invoice_id": "FALLBACK", "amount_paise": -1}
                extract(HIT_INPUT)
                extract("junk")
                task.stats()
            finally:
                os.chdir(cwd)
            self.assertEqual(os.listdir(tmp), [])


class ConcurrencyTest(Helpers, unittest.TestCase):
    def test_concurrent_hits_from_many_threads(self):
        _, task = self.make_task()
        self.approve(task)
        task.set_mode("serve")
        results, errors = [], []

        def work(n):
            try:
                for i in range(200):
                    results.append(task.decide(ex(5000 + n * 1000 + i, 70000 + i)[0])["kind"])
            except BaseException as err:  # noqa: BLE001 - collected and asserted below
                errors.append(err)

        threads = [threading.Thread(target=work, args=(n,)) for n in range(8)]
        for thread in threads:
            thread.start()
        for thread in threads:
            thread.join()
        self.assertEqual(errors, [])
        self.assertEqual(results, ["hit"] * 1600)
        self.assertEqual(task.stats()["hits"], 1600)


class SdkDefectTest(Helpers, unittest.TestCase):
    """Regression tests for SDK defects fixed in 084e0aa."""

    def test_defect_bool_max_input_bytes_rejected(self):
        # Policy(max_input_bytes=True) must be rejected (bool is not int).
        with self.assertRaises(ZeroCallError):
            Engine(policy=Policy(max_input_bytes=True))

    def test_defect_engine_policy_errors_are_typed(self):
        # Engine construction errors must be typed ZeroCallError.
        for bad in (0, -1):
            with self.assertRaises(ZeroCallError, msg=repr(bad)):
                Engine(policy=Policy(max_input_bytes=bad))

    def test_defect_decide_and_import_non_text_typed_error(self):
        # Non-text decide/import must raise ZeroCallError, not PyO3 TypeError.
        _, task = self.make_task()
        with self.assertRaises(ZeroCallError):
            task.decide(123)
        with self.assertRaises(ZeroCallError):
            task.import_artifact(b"bytes-artifact")


class LabelProvenanceDxTest(Helpers, unittest.TestCase):
    """ADR-010: unlabeled data must never silently become gold."""

    def test_fit_defaults_to_teacher_least_privilege(self):
        _, task = self.make_task()
        candidate = task.fit(train())
        self.assertEqual(candidate.label_source, "teacher")
        self.assertIn("label_source='teacher'", repr(candidate))
        # Teacher-fit candidate still approves on explicit gold evaluation:
        # fit provenance alone never grants or blocks serving.
        report = task.evaluate(candidate, gold(299), label_source="gold")
        self.assertEqual(report.label_source, "gold")
        task.approve(candidate, report)
        task.set_mode("serve")
        self.assertEqual(task.decide(HIT_INPUT)["kind"], "hit")

    def test_fit_gold_must_be_asserted_explicitly(self):
        _, task = self.make_task()
        self.assertEqual(task.fit(train(), label_source="gold").label_source, "gold")
        _, task2 = self.make_task()
        self.assertEqual(task2.propose(train()).label_source, "teacher")

    def test_evaluate_requires_explicit_label_source(self):
        _, task = self.make_task()
        candidate = task.fit(train())
        with self.assertRaises(ZeroCallError) as ctx:
            task.evaluate(candidate, gold(299))  # no silent gold default
        message = str(ctx.exception)
        self.assertIn('label_source="gold"', message)
        self.assertIn('label_source="teacher"', message)
        self.assertIn("never silently treated as gold", message)
        with self.assertRaises(TypeError):  # keyword-only: positional assertion refused
            task.evaluate(candidate, gold(299), "gold")

    def test_evaluate_teacher_report_cannot_approve(self):
        _, task = self.make_task()
        candidate = task.fit(train(), label_source="gold")
        report = task.evaluate(candidate, gold(299), label_source="teacher")
        self.assertEqual(report.label_source, "teacher")
        self.assertFalse(report.meets_default_policy)
        self.assertIn("label_source='teacher'", repr(report))
        with self.assertRaises(ZeroCallError) as ctx:
            task.approve(candidate, report)
        self.assertIn("teacher", str(ctx.exception))
        task.set_mode("serve")
        self.assertEqual(task.decide(HIT_INPUT)["kind"], "miss")  # nothing promoted

    def test_invalid_label_source_guiding_error(self):
        _, task = self.make_task()
        candidate = task.fit(train())
        for bad in ("GOLD", "human", "", None, True, 1):
            with self.assertRaises(ZeroCallError, msg=repr(bad)):
                task.fit(train(), label_source=bad)
            with self.assertRaises(ZeroCallError, msg=repr(bad)):
                task.evaluate(candidate, gold(3), label_source=bad)

    def test_imported_candidate_provenance_unknown_until_gold(self):
        _, task = self.make_task()
        candidate, _ = self.approve(task)
        _, task2 = self.make_task()
        imported = task2.import_artifact(task.export(candidate))
        self.assertIsNone(imported.label_source)

    def test_dx_repr_and_helpful_errors(self):
        engine, task = self.make_task()
        self.assertIn("mode='off'", repr(task))
        self.assertIn("retain_observed=False", repr(engine))
        self.assertIn("Policy(mode='off'", repr(Policy()))
        with self.assertRaises(ZeroCallError):
            Engine(policy=object())
        with self.assertRaises(ZeroCallError):
            Schema("invoice_id")
        with self.assertRaises(ZeroCallError):
            task.fit("not-examples")
        with self.assertRaises(ZeroCallError):
            task.evaluate(task.fit(train()), {"input": "x"}, label_source="gold")
        with self.assertRaises(ZeroCallError):
            task.optimize(123)
        with self.assertRaises(ZeroCallError) as ctx:
            task.set_mode("bogus")
        self.assertIn("off, observe, shadow, serve", str(ctx.exception))

    def test_task_context_manager_clears_on_exit(self):
        engine = Engine(policy=Policy(mode="off"))
        with engine.task(namespace="n", name="t", schema=Schema(SCHEMA)) as task:
            self.approve(task)
            task.set_mode("serve")
            self.assertEqual(task.decide(HIT_INPUT)["kind"], "hit")
        # After exit the handle fails closed: miss, callback exactly once.
        self.assertEqual(task.decide(HIT_INPUT)["kind"], "miss")
        calls = []
        @task.optimize
        def extract(text):
            calls.append(text)
            return {"invoice_id": "FALLBACK", "amount_paise": -1}
        self.assertEqual(extract(HIT_INPUT)["invoice_id"], "FALLBACK")
        self.assertEqual(len(calls), 1)

    def test_task_context_manager_propagates_exceptions(self):
        engine = Engine(policy=Policy(mode="off"))
        with self.assertRaises(RuntimeError):
            with engine.task(namespace="n", name="t", schema=Schema(SCHEMA)):
                raise RuntimeError("boom")



if __name__ == "__main__":
    unittest.main()


class DelimiterDiagnosticsTest(Helpers, unittest.TestCase):
    SCHEMA2 = {"city": "string", "pincode": "int", "weight_grams": "int",
               "cod_paise": "int", "status": "string"}

    def sms(self, city, pin, wt, cod, status):
        return (f"to {city}-{pin} wt {wt}g cod {cod}p status {status}",
                {"city": city, "pincode": pin, "weight_grams": wt,
                 "cod_paise": cod, "status": status})

    def test_sms_delimiter_layout_and_diagnostics(self):
        _, task = self.make_task(schema=Schema(self.SCHEMA2), name="shipment")
        cand = task.fit([
            self.sms("BENGALURU", 560102, 1250, 49900, "DELIVERED"),
            self.sms("MUMBAI", 400001, 800, 12345, "IN-TRANSIT"),
            self.sms("PUNE", 411001, 30000, 299900, "PICKED-UP"),
        ])
        d = cand.diagnostics
        self.assertTrue(d["known"])
        self.assertEqual(d["supported_records"], 3)
        self.assertEqual(d["unsupported_records"], 0)
        self.assertEqual(d["training_coverage_percent"], 100.0)
        holdout = [self.sms("CHENNAI", 600000 + i, 100 + i, 1000 + i,
                            "DELIVERED") for i in range(299)]
        report = task.evaluate(cand, holdout, label_source="gold")
        self.assertTrue(report.meets_default_policy, report)
        self.assertEqual(sum(report.per_rule_accepted_incorrect.values()), 0)
        task.approve(cand, report)
        task.set_mode("serve")
        calls = []
        wrapped = task.optimize(lambda t: calls.append(t) or {"fallback": True})
        out = wrapped("to HYDERABAD-500001 wt 1250g cod 49900p status DELIVERED")
        self.assertEqual(out["city"], "HYDERABAD")
        self.assertEqual(out["pincode"], 500001)
        self.assertEqual(calls, [])
        exp = task.explain("to HYDERABAD-500001 wt 1250g cod 49900p status DELIVERED")
        self.assertEqual(exp["kind"], "hit")
        self.assertIn("rule_id", exp)

    def test_stale_handle_after_clear_and_reregister(self):
        engine, task = self.make_task()
        self.approve(task)
        task.set_mode("serve")
        wrapped = task.optimize(lambda t: {"fallback": True})
        self.assertEqual(wrapped(HIT_INPUT), HIT_VALUE)
        task.clear()
        self.assertEqual(wrapped(HIT_INPUT), {"fallback": True})
        # Re-registering the same scope must not revive the stale handle.
        task2 = engine.task(namespace="billing-demo", name="extract_invoice",
                            schema=Schema(SCHEMA))
        self.approve(task2)
        task2.set_mode("serve")
        self.assertEqual(wrapped(HIT_INPUT), {"fallback": True})
        self.assertEqual(task.decide(HIT_INPUT)["reason"], "stale_task_handle")
