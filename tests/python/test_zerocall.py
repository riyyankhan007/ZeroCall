import unittest

from zerocall import Engine, Policy, Schema, ZeroCallError


def ex(i, amt=None):
    amt = 1000 + i if amt is None else amt
    return (f"Invoice: INV-{i}\nAmount paise: {amt}\n",
            {"invoice_id": f"INV-{i}", "amount_paise": amt})


class ZeroCallTest(unittest.TestCase):
    def make_task(self, policy=None):
        engine = Engine(policy=policy or Policy(mode="off"))
        task = engine.task(namespace="billing-demo", name="extract_invoice", version="1",
                           schema=Schema({"invoice_id": "string", "amount_paise": "int"}))
        return engine, task

    def approve(self, task):
        candidate = task.fit([ex(1001, 45000), ex(1002, 66000), ex(1003, 12000)])
        report = task.evaluate(candidate, [ex(9000 + i) for i in range(299)])
        self.assertTrue(report.meets_default_policy, report)
        self.assertEqual(report.accepted_incorrect, 0)
        task.approve(candidate, report)
        return candidate, report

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
        self.assertEqual(extract("Invoice: INV-9042\nAmount paise: 75600\n"),
                         {"invoice_id": "INV-9042", "amount_paise": 75600})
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
        candidate = task.fit([ex(1001, 45000), ex(1002, 66000), ex(1003, 12000)])
        report = task.evaluate(candidate, [ex(9000 + i) for i in range(298)])
        with self.assertRaises(ZeroCallError):
            task.approve(candidate, report)
        teacher = task.evaluate(candidate, [ex(9000 + i) for i in range(299)],
                                label_source="teacher")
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
            return {"invoice_id": "INV-9042", "amount_paise": 75600}
        extract("Invoice: INV-9042\nAmount paise: 75600\n")
        self.assertEqual(len(calls), 1)
        stats = task.stats()
        self.assertEqual(stats["shadow_agree"], 1)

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
        self.assertEqual(task.decide("Invoice: INV-9042\nAmount paise: 75600\n")["kind"], "miss")
        task.rollback()
        self.assertEqual(task.decide("Invoice: INV-9042\nAmount paise: 75600\n")["kind"], "hit")

    def test_export_import_inactive(self):
        _, task = self.make_task()
        candidate, _ = self.approve(task)
        artifact = task.export(candidate)
        _, task2 = self.make_task()
        imported = task2.import_artifact(artifact)
        task2.set_mode("serve")
        self.assertEqual(task2.decide("Invoice: INV-9042\nAmount paise: 75600\n")["kind"], "miss")
        report = task2.evaluate(imported, [ex(9000 + i) for i in range(299)])
        task2.approve(imported, report)
        self.assertEqual(task2.decide("Invoice: INV-9042\nAmount paise: 75600\n")["kind"], "hit")


if __name__ == "__main__":
    unittest.main()
