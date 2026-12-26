"""Regression tests: ZC-D01 stale handles, ZC-D02 shadow callback,
ZC-D03 atomic routing, ZC-D04 FFI gold default, ZC-D07 FFI boundary,
ZC-D10 callback semantics (surrogates/kwargs/subclasses)."""
import enum
import unittest

from zerocall import Engine, Policy, Schema, ZeroCallError
from zerocall import _native

SCHEMA = {"invoice_id": "string", "amount_paise": "int"}
HIT_INPUT = "Invoice: INV-9042\nAmount paise: 75600\n"
HIT_VALUE = {"invoice_id": "INV-9042", "amount_paise": 75600}
SCOPE = {"namespace": "billing-demo", "name": "extract_invoice",
         "version": "1", "schema_version": "1", "policy_revision": "1"}


def ex(i, amt=None):
    amt = 1000 + i if amt is None else amt
    return (f"Invoice: INV-{i}\nAmount paise: {amt}\n",
            {"invoice_id": f"INV-{i}", "amount_paise": amt})


def train():
    return [ex(1001, 45000), ex(1002, 66000), ex(1003, 12000)]


def gold(n=299, start=9000):
    return [ex(start + i) for i in range(n)]


class Helpers:
    def make_task(self, engine=None, policy=None, **kw):
        engine = engine or Engine(policy=policy or Policy(mode="off"))
        task = engine.task(namespace=kw.pop("namespace", "billing-demo"),
                           name="extract_invoice", schema=Schema(SCHEMA), **kw)
        return engine, task

    def approve(self, task):
        candidate = task.fit(train())
        report = task.evaluate(candidate, gold(), label_source="gold")
        task.approve(candidate, report)
        return candidate, report


class StaleHandleTest(Helpers, unittest.TestCase):
    def test_every_method_fails_closed_after_clear_and_reregister(self):
        engine, old = self.make_task()
        candidate, report = self.approve(old)
        artifact = old.export(candidate)
        old.set_mode("serve")
        calls = []
        wrapped = old.optimize(lambda t: calls.append(t) or {"fb": 1})
        self.assertEqual(wrapped(HIT_INPUT), HIT_VALUE)
        self.assertEqual(calls, [])

        old.clear()
        _, new = self.make_task(engine=engine)
        new_candidate, _ = self.approve(new)
        new.set_mode("serve")

        # Stale handle: wrapper misses with exactly one callback, even
        # though the scope now serves again under a new incarnation.
        self.assertEqual(wrapped(HIT_INPUT), {"fb": 1})
        self.assertEqual(len(calls), 1)
        self.assertEqual(old.mode, "off")
        self.assertIn("mode='off'", repr(old))
        self.assertEqual(old.decide(HIT_INPUT),
                         {"kind": "miss", "reason": "stale_task_handle"})
        self.assertEqual(old.explain(HIT_INPUT)["reason_code"],
                         "stale_task_handle")
        for fn in (lambda: old.set_mode("off"),
                   lambda: old.fit(train()),
                   lambda: old.evaluate(candidate, gold(), label_source="gold"),
                   lambda: old.approve(candidate, report),
                   lambda: old.disable(),
                   lambda: old.rollback(),
                   lambda: old.stats(),
                   lambda: old.export(candidate),
                   lambda: old.import_artifact(artifact),
                   lambda: old.set_shadow_candidate(candidate)):
            with self.assertRaises(ZeroCallError):
                fn()
        # Stale clear (second handle to old incarnation) cannot clear new.
        old.clear()  # idempotent on the same handle
        self.assertEqual(new.decide(HIT_INPUT)["kind"], "hit")
        # Old candidate/report are not usable through the new handle.
        with self.assertRaises(ZeroCallError):
            new.evaluate(candidate, gold(), label_source="gold")
        with self.assertRaises(ZeroCallError):
            new.export(candidate)
        self.assertEqual(new.stats()["active_candidate"], new_candidate.id)

    def test_two_handles_agree_and_clear_stales_both(self):
        engine, t1 = self.make_task()
        _, t2 = self.make_task(engine=engine)
        self.approve(t1)
        t2.set_mode("serve")
        self.assertEqual(t1.mode, "serve")  # no divergent mode cache
        self.assertEqual(t1.decide(HIT_INPUT)["kind"], "hit")
        t1.clear()
        self.assertEqual(t2.mode, "off")
        self.assertEqual(t2.decide(HIT_INPUT)["reason"], "stale_task_handle")
        with self.assertRaises(ZeroCallError):
            t2.stats()
        with self.assertRaises(ZeroCallError):
            t2.clear()  # already cleared by the other handle


class ShadowCallbackTest(Helpers, unittest.TestCase):
    def test_shadow_after_clear_calls_back_once(self):
        _, task = self.make_task()
        candidate, _ = self.approve(task)
        task.set_shadow_candidate(candidate)
        task.set_mode("shadow")
        calls = []
        result = dict(HIT_VALUE)
        wrapped = task.optimize(lambda t: calls.append(t) or result)
        self.assertIs(wrapped(HIT_INPUT), result)
        task.clear()
        self.assertIs(wrapped(HIT_INPUT), result)
        self.assertEqual(len(calls), 2)

    def test_cross_task_shadow_candidate_never_blocks_callback(self):
        _, task = self.make_task()
        candidate, _ = self.approve(task)
        _, foreign = self.make_task(namespace="other-tenant")
        foreign_candidate = foreign.fit(
            [(f"Other: INV-{i} total {1000 + i}\n",
              {"invoice_id": f"INV-{i}", "amount_paise": 1000 + i})
             for i in (1001, 1002, 1003)])
        with self.assertRaises(ZeroCallError):
            task.set_shadow_candidate(foreign_candidate)
        # Even if a foreign candidate is forced in, routing fails closed
        # to the callback exactly once and records no shadow bookkeeping.
        task.set_shadow_candidate(candidate)
        task.set_mode("shadow")
        task._shadow_candidate = foreign_candidate
        calls = []
        result = dict(HIT_VALUE)
        wrapped = task.optimize(lambda t: calls.append(t) or result)
        self.assertIs(wrapped(HIT_INPUT), result)
        self.assertEqual(len(calls), 1)
        stats = task.stats()
        self.assertEqual(stats["shadow_compared"], 0)
        # Forged shadow candidate object likewise.
        task._shadow_candidate = object()
        self.assertIs(wrapped(HIT_INPUT), result)
        self.assertEqual(len(calls), 2)

    def test_shadow_mode_flip_and_candidate_swap(self):
        _, task = self.make_task()
        candidate, _ = self.approve(task)
        task.set_shadow_candidate(candidate)
        task.set_mode("shadow")
        calls = []
        wrapped = task.optimize(lambda t: calls.append(t) or dict(HIT_VALUE))
        wrapped(HIT_INPUT)
        task.set_mode("serve")  # flip: now hits serve with zero callbacks
        self.assertEqual(wrapped(HIT_INPUT), HIT_VALUE)
        self.assertEqual(len(calls), 1)
        task.set_mode("shadow")
        task.set_shadow_candidate(None)
        wrapped(HIT_INPUT)
        self.assertEqual(len(calls), 2)
        self.assertEqual(task.stats()["shadow_abstain"], 1)


class CallbackSemanticsTest(Helpers, unittest.TestCase):
    def test_surrogate_text_calls_back_once_all_modes(self):
        for mode in ("off", "observe", "shadow", "serve"):
            _, task = self.make_task()
            candidate, _ = self.approve(task)
            if mode == "shadow":
                task.set_shadow_candidate(candidate)
            task.set_mode(mode)
            calls = []
            result = {"invoice_id": "CB", "amount_paise": -1}
            wrapped = task.optimize(lambda t: calls.append(t) or result)
            for text in ("\ud800", "Invoice: INV-\ud800\nAmount paise: 5\n"):
                self.assertIs(wrapped(text), result, (mode, repr(text)))
            self.assertEqual(len(calls), 2, mode)
            self.assertEqual(task.decide("\ud800"),
                             {"kind": "miss", "reason": "invalid_utf8"})
            self.assertEqual(task.explain("\ud800")["reason_code"],
                             "invalid_utf8")

    def test_kwargs_and_extra_args_pass_through_once(self):
        _, task = self.make_task()
        self.approve(task)
        task.set_mode("serve")
        calls = []

        @task.optimize
        def extract(text, flag=False, scale=1):
            calls.append((text, flag, scale))
            return {"invoice_id": "CB", "amount_paise": scale}

        # Routable shape still hits with zero callbacks.
        self.assertEqual(extract(HIT_INPUT), HIT_VALUE)
        self.assertEqual(calls, [])
        # Any kwargs/extra shape: callback exactly once, original args.
        self.assertEqual(extract(HIT_INPUT, flag=True)["invoice_id"], "CB")
        self.assertEqual(extract(text=HIT_INPUT, scale=7)["amount_paise"], 7)
        self.assertEqual(extract(HIT_INPUT, True, 3)["amount_paise"], 3)
        self.assertEqual(len(calls), 3)
        # Callback's own signature errors propagate (it was invoked once).
        with self.assertRaises(TypeError):
            extract(HIT_INPUT, bogus=1)
        with self.assertRaises(TypeError):
            extract()

    def test_str_subclass_text_passes_to_callback_once(self):
        class MyStr(str):
            pass

        _, task = self.make_task()
        self.approve(task)
        task.set_mode("serve")
        calls = []
        wrapped = task.optimize(lambda t: calls.append(t) or {"fb": 1})
        self.assertEqual(wrapped(MyStr(HIT_INPUT)), {"fb": 1})
        self.assertEqual(len(calls), 1)
        with self.assertRaises(ZeroCallError):
            task.decide(MyStr(HIT_INPUT))  # low-level API: exact str only


class AtomicRoutingTest(Helpers, unittest.TestCase):
    def test_wrapper_makes_one_route_call_and_no_mode_or_decide(self):
        engine, task = self.make_task()
        candidate, _ = self.approve(task)
        real = engine._native
        counts = {}

        class Counting:
            def __getattr__(self, name):
                fn = getattr(real, name)
                def counted(*a, **kw):
                    counts[name] = counts.get(name, 0) + 1
                    return fn(*a, **kw)
                return counted

        engine._native = Counting()
        try:
            for mode in ("off", "observe", "shadow", "serve"):
                if mode == "shadow":
                    task.set_shadow_candidate(candidate)
                task.set_mode(mode)
                counts.clear()
                wrapped = task.optimize(lambda t: dict(HIT_VALUE))
                wrapped(HIT_INPUT)
                self.assertEqual(counts.get("route"), 1, (mode, counts))
                self.assertNotIn("mode", counts, (mode, counts))
                self.assertNotIn("decide", counts, (mode, counts))
                self.assertNotIn("shadow_decide", counts, (mode, counts))
        finally:
            engine._native = real


class FfiBoundaryTest(Helpers, unittest.TestCase):
    def native_task(self):
        native = _native.NativeEngine(65536)
        inc = native.register_task(dict(SCOPE), dict(SCHEMA))
        self.assertIs(type(inc), int)
        return native, inc

    def test_ffi_label_source_has_no_default(self):
        native, inc = self.native_task()
        with self.assertRaises(TypeError):
            native.fit(dict(SCOPE), inc, train())  # no silent gold/teacher
        info = native.fit(dict(SCOPE), inc, train(), "teacher")
        with self.assertRaises(TypeError):
            native.evaluate(dict(SCOPE), inc, info["id"], gold())
        rep = native.evaluate(dict(SCOPE), inc, info["id"], gold(), "teacher")
        self.assertFalse(rep["meets_default_policy"])
        self.assertIn('"label_source":"teacher"', rep["json"])
        with self.assertRaises(ValueError):
            native.approve(dict(SCOPE), inc, info["id"], rep["id"])

    def test_ffi_scope_strict_no_coercion(self):
        native = _native.NativeEngine(65536)
        for bad in (dict(SCOPE, schema_version=123),
                    dict(SCOPE, policy_revision=None),
                    {k: v for k, v in SCOPE.items() if k != "version"},
                    dict(SCOPE, extra="x"),
                    dict(SCOPE, namespace="x" * 129)):
            with self.assertRaises(ValueError, msg=repr(bad)):
                native.register_task(bad, dict(SCHEMA))

        class MyStr(str):
            pass

        with self.assertRaises(ValueError):
            native.register_task(dict(SCOPE, namespace=MyStr("a")), dict(SCHEMA))
        # SDK scope parts: bool/float/None/subclass never coerced.
        engine = Engine()
        for kw in ({"version": True}, {"version": 1.5}, {"version": None},
                   {"schema_version": b"1"}, {"namespace": MyStr("a")}):
            args = {"namespace": "a", "name": "b", "schema": Schema(SCHEMA)}
            args.update(kw)
            with self.assertRaises(ZeroCallError, msg=repr(kw)):
                engine.task(**args)

    def test_ffi_limits_before_allocation(self):
        native, inc = self.native_task()
        # Example count cap rejected without converting the batch.
        with self.assertRaises(ValueError):
            native.fit(dict(SCOPE), inc, [train()[0]] * 513, "teacher")
        with self.assertRaises(ValueError):
            native.evaluate(dict(SCOPE), inc, "cand-x", [train()[0]] * 100_001,
                            "gold")
        # Oversized input/artifact/example strings rejected or safe miss.
        self.assertEqual(
            native.decide(dict(SCOPE), inc, "x" * 70_000),
            {"kind": "miss", "reason": "input_over_limit"})
        self.assertEqual(
            native.route(dict(SCOPE), inc, None, "\ud800")["reason"],
            "invalid_utf8")
        with self.assertRaises(ValueError):
            native.import_artifact(dict(SCOPE), inc, "{" + " " * 5_000_000)
        huge = [("x" * 70_000, {"invoice_id": "X", "amount_paise": 1})] * 3
        with self.assertRaises(ValueError):
            native.fit(dict(SCOPE), inc, huge, "teacher")
        # SDK materialization cap: unbounded generator rejected at cap.
        _, task = self.make_task()
        with self.assertRaises(ZeroCallError):
            task.fit(ex(1000 + i) for i in range(10_000))

    def test_subclass_policy_exact_types(self):
        class Amount(enum.IntEnum):
            A = 45000

        class MyStr(str):
            pass

        class MyDict(dict):
            pass

        class MyList(list):
            pass

        class MyTuple(tuple):
            pass

        _, task = self.make_task()
        bad_batches = [
            [(t, {"invoice_id": o["invoice_id"], "amount_paise": Amount.A})
             for t, o in train()],
            [(t, {"invoice_id": MyStr(o["invoice_id"]),
                  "amount_paise": o["amount_paise"]}) for t, o in train()],
            [(t, MyDict(o)) for t, o in train()],
            [MyTuple(e) for e in train()],
            [(MyStr(t), o) for t, o in train()],
        ]
        for batch in bad_batches:
            with self.assertRaises(ZeroCallError, msg=repr(batch[0])):
                task.fit(batch)
        native, inc = self.native_task()
        with self.assertRaises(ValueError):
            native.fit(dict(SCOPE), inc, MyList(train()), "teacher")
        with self.assertRaises(ValueError):
            native.fit(MyDict(SCOPE), inc, train(), "teacher")
        with self.assertRaises(ValueError):
            _native.NativeEngine(True)
        with self.assertRaises(ZeroCallError):
            Policy(max_input_bytes=Amount.A)
        with self.assertRaises(ZeroCallError):
            Schema({"invoice_id": MyStr("string")})
        with self.assertRaises(ZeroCallError):
            task.fit(train(), label_source=MyStr("gold"))
        with self.assertRaises(ZeroCallError):
            task.set_mode(MyStr("serve"))

    def test_forged_candidate_report_rejected(self):
        _, task = self.make_task()
        candidate, report = self.approve(task)

        class Forged:
            pass

        forged = Forged()
        forged.id = candidate.id
        for fn in (lambda: task.evaluate(forged, gold(), label_source="gold"),
                   lambda: task.approve(forged, report),
                   lambda: task.approve(candidate, forged),
                   lambda: task.export(forged),
                   lambda: task.set_shadow_candidate(forged)):
            with self.assertRaises(ZeroCallError):
                fn()


if __name__ == "__main__":
    unittest.main()
