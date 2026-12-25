"""ZeroCall invoice example (synthetic labels).

Label provenance is explicit: the training/holdout labels below are
constructed ground truth, so they are asserted label_source="gold".
fit() would default to "teacher" (propose-only); evaluate() has no
default -- gold must be asserted, never assumed. See docs/adr/ADR-010.md.
"""
from zerocall import Engine, Policy, Schema

engine = Engine(policy=Policy(mode="off"))
task = engine.task(namespace="billing-demo", name="extract_invoice", version="1",
                   schema=Schema({"invoice_id": "string", "amount_paise": "int"}))
calls = []

@task.optimize
def extract_invoice(text):
    calls.append(text)
    return {"invoice_id": "FROM-LLM", "amount_paise": -1}

def ex(i, amt):
    return (f"Invoice: INV-{i}\nAmount paise: {amt}\n",
            {"invoice_id": f"INV-{i}", "amount_paise": amt})

candidate = task.fit([ex(1001, 45000), ex(1002, 66000), ex(1003, 12000)],
                     label_source="gold")
report = task.evaluate(candidate, [ex(9000 + i, 1000 + i) for i in range(299)],
                       label_source="gold")  # independent holdout, no train overlap
print(report)
task.approve(candidate, report)  # requires >=299 gold accepted, zero false accepts
task.set_mode("serve")
print(extract_invoice("Invoice: INV-9042\nAmount paise: 75600\n"),
      "callback calls:", len(calls))
print(task.stats())
