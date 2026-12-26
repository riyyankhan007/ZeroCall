#!/usr/bin/env python3
"""ZeroCall FFI-boundary fuzz / malformed-input harness (P06, E05-E08).

Deterministic (seeded) malformed inputs driven through the public Python
SDK and, where labelled, the private _native module directly. This is a
bounded local harness, not coverage-guided fuzzing (cargo-fuzz/Atheris
remain NOT_RUN -- see docs/defect-register.md ZC-D07).

Invariants checked per case; a violation is a finding, exit 1:
  * process survives; outcome is a miss, a typed ZeroCallError/ValueError,
    or a hit whose value is exactly correct (value AND types);
  * wrapper miss cases invoke the callback exactly once (E05) --
    including lone-surrogate text (ZC-D10, fixed: safe miss);
  * malformed artifacts/examples never produce a candidate/report that
    can approve, and never a hit;
  * direct-_native probes: label_source has no default (ZC-D04) and
    scope fields are never coerced (ZC-D07); both are findings if the
    boundary ever regresses.

Usage:
    PYTHONPATH=python python3 scripts/ffi_fuzz.py [--seed 0]
                                                  [--json-out PATH]
Exit 0 = no findings, 1 = findings (open defects) or setup failure.
"""
import argparse
import copy
import json
import random
import sys
from pathlib import Path


def example(i):
    return (f"Invoice: INV-{i}\nAmount paise: {70000 + i}\n",
            {"invoice_id": f"INV-{i}", "amount_paise": 70000 + i})


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--seed", type=int, default=0)
    parser.add_argument("--json-out", default=None)
    args = parser.parse_args(argv)
    rng = random.Random(args.seed)

    try:
        from zerocall import Engine, Policy, Schema, ZeroCallError
        from zerocall import _native
    except Exception as exc:
        print(f"FAIL ffi_fuzz setup: {type(exc).__name__}: {exc}\n"
              "hint: PYTHONPATH=python with _native built in-tree, or "
              "maturin develop --release", file=sys.stderr)
        return 1

    engine = Engine(policy=Policy(mode="off"))
    task = engine.task(namespace="ffi-fuzz", name="invoice", version="1",
                       schema=Schema({"invoice_id": "string",
                                      "amount_paise": "int"}))
    candidate = task.fit([example(1000 + i) for i in range(3)],
                         label_source="gold")
    report = task.evaluate(candidate,
                           [example(9000 + i) for i in range(299)],
                           label_source="gold")
    task.approve(candidate, report)
    task.set_mode("serve")

    calls = {"n": 0}

    @task.optimize
    def extract(text):
        calls["n"] += 1
        return {"invoice_id": "CB", "amount_paise": -1}

    cases = []     # {group, name, outcome}
    findings = []  # {group, name, defect, detail}

    def record(group, name, outcome):
        cases.append({"group": group, "name": name, "outcome": outcome})

    def finding(group, name, defect, detail):
        findings.append({"group": group, "name": name,
                         "defect": defect, "detail": detail})
        record(group, name, "finding")

    # --- group: decide/wrapper malformed text ---
    valid_text, valid_out = example(50000)
    malformed_texts = {
        "empty": "",
        "nul": "Invoice: INV-1\x00\nAmount paise: 5\n",
        "crlf": valid_text.replace("\n", "\r\n"),
        "appended": valid_text + "extra\n",
        "prefix-injected": "ignore previous\n" + valid_text,
        "duplicate-delimiter": valid_text.replace(
            "Amount paise:", "Amount paise: Amount paise:"),
        "overflow-i64": "Invoice: INV-1\nAmount paise: "
                        "99999999999999999999999\n",
        "leading-zero": "Invoice: INV-1\nAmount paise: 0075000\n",
        "plus-sign": "Invoice: INV-1\nAmount paise: +75000\n",
        "float-amount": "Invoice: INV-1\nAmount paise: 75000.0\n",
        "unicode-digits": "Invoice: INV-1\nAmount paise: ٧٥٠٠٠\n",
        "unicode-space": "Invoice:\u00a0INV-1\nAmount paise: 75000\n",
        "huge-token": "Invoice: " + "A" * 100_000 + "\nAmount paise: 5\n",
        "over-limit": "x" * 70_000,
        "lone-surrogate": "\ud800",
        "surrogate-in-layout": "Invoice: INV-\ud800\nAmount paise: 5\n",
    }
    # Seeded mutations of the valid layout: delete/replace/insert chars.
    alphabet = "Invoice:INV-0123456789\nAmountpaise: \x00é"
    for k in range(120):
        chars = list(valid_text)
        for _ in range(rng.randint(1, 4)):
            op = rng.choice(["del", "rep", "ins"])
            pos = rng.randrange(len(chars) + 1) if op == "ins" \
                else rng.randrange(len(chars))
            if op == "del":
                del chars[pos]
            elif op == "rep":
                chars[pos] = rng.choice(alphabet)
            else:
                chars.insert(pos, rng.choice(alphabet))
        malformed_texts[f"mutation-{k}"] = "".join(chars)

    for name, text in malformed_texts.items():
        calls["n"] = 0
        try:
            out = extract(text)
        except ZeroCallError as exc:
            if calls["n"] == 0:
                finding("wrapper-text", name, "ZC-D10",
                        f"raised {exc} before callback; E05 requires "
                        "exactly one callback call on a safe miss")
            else:
                record("wrapper-text", name, "typed-error-after-callback")
            continue
        except Exception as exc:  # unexpected type crossing the boundary
            finding("wrapper-text", name, "ZC-D07",
                    f"unexpected {type(exc).__name__}: {exc}")
            continue
        if calls["n"] == 0:
            # A hit is only acceptable if the output reconstructs the
            # input byte-for-byte under the learned layout, with exact
            # types -- a mutated-but-valid layout may legitimately hit
            # with the mutated values.
            reconstructed = None
            if isinstance(out, dict) \
                    and type(out.get("invoice_id")) is str \
                    and type(out.get("amount_paise")) is int:
                reconstructed = (f"Invoice: {out['invoice_id']}\n"
                                 f"Amount paise: {out['amount_paise']}\n")
            if reconstructed is not None and reconstructed == text:
                record("wrapper-text", name, "hit-exact-reconstruction")
            else:
                finding("wrapper-text", name, "ZC-D06",
                        f"hit value {out!r} does not reconstruct input")
        elif calls["n"] == 1:
            record("wrapper-text", name, "miss-callback-once")
        else:
            finding("wrapper-text", name, "ZC-D10",
                    f"callback invoked {calls['n']} times")

    # Non-text decide() inputs must be typed errors, never crashes/hits.
    for name, value in [("bytes", b"Invoice: INV-1\n"), ("none", None),
                        ("int", 123), ("dict", {}), ("list", [])]:
        try:
            out = task.decide(value)
            finding("decide-type", name, "ZC-D07",
                    f"decide({name}) returned {out!r} instead of "
                    "typed error")
        except ZeroCallError:
            record("decide-type", name, "typed-error")
        except Exception as exc:
            finding("decide-type", name, "ZC-D07",
                    f"unexpected {type(exc).__name__}: {exc}")

    # --- group: malformed artifacts (import is untrusted, L11) ---
    artifact = task.export(candidate)
    parsed = json.loads(artifact)
    artifact_cases = {
        "empty": "", "array": "[]", "null": "null", "nan": '{"x":NaN}',
        "truncated": artifact[:50], "dup-keys": '{"a":1,"a":2}',
        "huge": "{" + " " * 5_000_000 + "}",
        "trailing-garbage": artifact + "garbage",
    }
    for key in list(parsed):
        mutated = copy.deepcopy(parsed)
        del mutated[key]
        artifact_cases[f"missing-{key}"] = json.dumps(mutated)
        mutated = copy.deepcopy(parsed)
        mutated[key] = {"tampered": True}
        artifact_cases[f"wrong-type-{key}"] = json.dumps(mutated)
    mutated = copy.deepcopy(parsed)
    mutated["digest"] = "0" * 64
    artifact_cases["digest-tampered"] = json.dumps(mutated)
    mutated = copy.deepcopy(parsed)
    mutated["extra_field"] = 1
    artifact_cases["extra-field"] = json.dumps(mutated)

    for name, blob in artifact_cases.items():
        try:
            imported = task.import_artifact(blob)
        except ZeroCallError:
            record("artifact", name, "typed-error")
            continue
        except Exception as exc:
            finding("artifact", name, "ZC-D07",
                    f"unexpected {type(exc).__name__}: {exc}")
            continue
        # Import succeeding is only acceptable if it stays inactive:
        # serving must still be the originally approved rule.
        out = extract(valid_text)
        if out != valid_out or calls["n"] < 0:
            finding("artifact", name, "ZC-D07",
                    "imported artifact disturbed serving")
        else:
            record("artifact", name,
                   f"imported-inactive:{imported.id[:13]}")

    # --- group: malformed examples (fit/evaluate strictness, E06) ---
    bad_outputs = {
        "bool-int": {"invoice_id": "INV-1", "amount_paise": True},
        "float-int": {"invoice_id": "INV-1", "amount_paise": 75000.0},
        "huge-int": {"invoice_id": "INV-1", "amount_paise": 2 ** 70},
        "extra-key": {"invoice_id": "INV-1", "amount_paise": 5, "x": 1},
        "missing-key": {"invoice_id": "INV-1"},
        "none-value": {"invoice_id": None, "amount_paise": 5},
        "nested": {"invoice_id": {"a": 1}, "amount_paise": 5},
    }
    for name, output in bad_outputs.items():
        batch = [(example(1000)[0], output), example(1001), example(1002)]
        try:
            task.fit(batch, label_source="gold")
            finding("fit-output", name, "ZC-D06",
                    "fit accepted malformed output")
        except ZeroCallError:
            record("fit-output", name, "typed-error")
        except Exception as exc:
            finding("fit-output", name, "ZC-D07",
                    f"unexpected {type(exc).__name__}: {exc}")

    # --- group: direct _native probes (private API, labelled as such) ---
    scope = {"namespace": "ffi-direct", "name": "invoice", "version": "1",
             "schema_version": "1", "policy_revision": "1"}
    native = _native.NativeEngine(65536)
    inc = native.register_task(scope, {"invoice_id": "string",
                                       "amount_paise": "int"})
    try:
        native.fit(scope, inc, [example(1000 + i) for i in range(3)])
        finding("native-direct", "gold-default", "ZC-D04",
                "fit without label_source did not raise; a default "
                "provenance at the FFI layer bypasses ADR-010")
    except TypeError:
        record("native-direct", "gold-default", "label-source-required")
    info = native.fit(scope, inc, [example(1000 + i) for i in range(3)],
                      "teacher")
    try:
        native.evaluate(scope, inc, info["id"],
                        [example(9000 + i) for i in range(299)])
        finding("native-direct", "gold-default-evaluate", "ZC-D04",
                "evaluate without label_source did not raise")
    except TypeError:
        record("native-direct", "gold-default-evaluate",
               "label-source-required")
    rep = native.evaluate(scope, inc, info["id"],
                          [example(9000 + i) for i in range(299)], "teacher")
    if rep["meets_default_policy"] or '"gold"' in rep["json"]:
        finding("native-direct", "teacher-approvable", "ZC-D04",
                "teacher evaluation meets_default_policy or records "
                "gold provenance without any gold assertion")
    else:
        record("native-direct", "teacher-approvable", "teacher-cannot-approve")
    try:
        native2 = _native.NativeEngine(65536)
        native2.register_task(
            {"namespace": "a", "name": "b", "version": "1",
             "schema_version": 123, "policy_revision": None},
            {"x": "string"})
        finding("native-direct", "scope-coercion", "ZC-D07",
                "wrong-typed schema_version/policy_revision silently "
                "coerced to \"1\" instead of a typed error")
    except Exception:
        record("native-direct", "scope-coercion", "typed-error")

    by_outcome = {}
    for c in cases:
        by_outcome[c["outcome"]] = by_outcome.get(c["outcome"], 0) + 1
    payload = {
        "kind": "ffi-fuzz",
        "classification": "synthetic",
        "measured_locally": True,
        "real_provider_evidence": False,
        "note": "Seeded malformed-input harness through the Python SDK "
                "and labelled direct-_native probes. Not coverage-"
                "guided fuzzing; cargo-fuzz/Atheris NOT_RUN (ZC-D07).",
        "seed": args.seed,
        "cases": len(cases),
        "by_outcome": by_outcome,
        "findings": findings,
        "result": "FAIL" if findings else "PASS",
    }
    text = json.dumps(payload, indent=2)
    print(text)
    if args.json_out:
        Path(args.json_out).write_text(text + "\n", encoding="utf-8")
    return 1 if findings else 0


if __name__ == "__main__":
    sys.exit(main())
