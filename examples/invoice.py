from zerocall import Engine, Policy, Schema
engine = Engine(policy=Policy(mode="off"))
task = engine.task(namespace="billing-demo", name="extract_invoice", version="1",
                   schema=Schema({"invoice_id": "string", "amount_paise": "int"}))
calls = []
@task.optimize
def extract_invoice(text):
    calls.append(text)
    return {"invoice_id": "FROM-LLM", "amount_paise": -1}
def ex(i, amt): return (f"Invoice: INV-{i}\nAmount paise: {amt}\n",
                        {"invoice_id": f"INV-{i}", "amount_paise": amt})
candidate = task.fit([ex(1001,45000), ex(1002,66000), ex(1003,12000)])
report = task.evaluate(candidate, [ex(9000+i, 1000+i) for i in range(299)])
print(report)
task.approve(candidate, report); task.set_mode("serve")
print(extract_invoice("Invoice: INV-9042\nAmount paise: 75600\n"), "callback calls:", len(calls))
print(task.stats())
