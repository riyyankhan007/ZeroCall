# ZeroCall

Embedded adaptive inference-elimination engine: Rust core, thin Python SDK.
ZeroCall learns deterministic extraction rules from labeled examples, validates
them on an independent gold holdout, and — only after explicit approval —
computes new outputs locally for unseen inputs in the learned format.
Unsupported or ambiguous inputs fail closed to your original function, called
exactly once. No server, no telemetry, no network calls in the Rust core,
zero mandatory Python dependencies.

Status: v0.1 preview. Not published. See `docs/requirements-matrix.md` for
honest gate status (release is NO-GO until all RG gates pass).

## Example

```python
from zerocall import Engine, Schema, Policy

engine = Engine(policy=Policy(mode="off"))
task = engine.task(namespace="billing-demo", name="extract_invoice", version="1",
                   schema=Schema({"invoice_id": "string", "amount_paise": "int"}))

@task.optimize
def extract_invoice(text: str) -> dict:
    return my_existing_llm_function(text)   # your callback, unchanged

candidate = task.fit(train_examples)                    # >=3 distinct labeled examples
report = task.evaluate(candidate, gold_holdout)         # independent, no train overlap
task.approve(candidate, report)  # requires >=299 gold accepted, zero false accepts
task.set_mode("serve")
result = extract_invoice("Invoice: INV-9042\nAmount paise: 75600\n")
# -> {"invoice_id": "INV-9042", "amount_paise": 75600}, callback not invoked
print(task.stats())
```

## Modes

- `off` (default): callback only, nothing retained.
- `observe`: callback only; raw retention only with `Policy(retain_observed=True)`, bounded.
- `shadow`: candidate computed and compared, callback result always returned.
- `serve`: approved rule hits return locally (zero callback calls); misses call back exactly once.

## Scope and limits (v0.1)

Pure synchronous single-text-input to fixed schema of `string` (ASCII token)
and `int` (canonical i64) fields. Full-input literal-layout rules only;
formatting changes miss safely. No decimals/nesting/arrays/OCR/async/chat.
Approval threshold: 299 independent gold accepted holdout cases with zero
false accepts (1% error budget, one-sided 95% bound). Teacher labels can
propose/shadow but never approve serving. Imported artifacts start inactive.

## Build from source

```bash
cargo test --workspace
pip install maturin
maturin develop --release
python -m unittest discover -s tests/python -v
```

License: Apache-2.0. See `ZeroCall-CONSTITUTION.md` (ZC-CONST-001).
