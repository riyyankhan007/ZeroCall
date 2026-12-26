"""Strict, schema-aware comparison for benchmark correctness counting.

Python ``==`` is NOT a correctness check for structured extraction output:
``True == 1``, ``1.0 == 1``, ``{"a": 1} == {"a": True}`` and
``[1] == [True]`` are all True, so a harness counting with ``==`` can
report a wrong-typed local result as a correct hit (a hidden false
accept). Every correctness count in the benchmark harness must go
through this module instead.

Rules (recursive, exact):

* Types must match exactly. ``bool`` is not ``int``; ``int`` is not
  ``float`` (``1`` != ``1.0``); ``str`` is not ``int``; ``None`` (null)
  only equals ``None``; a missing field is not a null field; extra
  fields fail; nested dicts/lists are compared recursively; a ``tuple``
  is not a ``list``; dict keys must be strings.
* Floats: NaN never equals anything (including NaN); infinities only
  equal the same-signed infinity; ``-0.0`` != ``0.0`` (sign is part of
  the value a provider emitted).
* Schema-aware: when a schema is supplied, the *actual* value must also
  conform to it exactly -- e.g. schema ``{"n": "int"}`` rejects ``True``
  and ``1.0`` even if the expected value were itself wrong-typed.
  Supported schema kinds: ``"string"``, ``"int"``, ``"bool"``,
  ``"float"``, ``"null"``, ``"any"`` (still strict vs expected),
  ``{"type": "object", "fields": {...}}`` (or a plain nested dict as
  shorthand for an object schema), and
  ``{"type": "array", "items": <schema>}``. ZeroCall v0.1 schemas only
  use ``"string"``/``"int"``; the rest exist so harness counting stays
  correct if/when the schema language grows, and so generic
  callback-vs-expected comparison is type-exact today.

Mismatch reasons contain only a field path, a category, and type
*names* -- never raw values -- so they are safe to put in reports that
must not leak record data (see real_workload.py privacy rules).
"""
from __future__ import annotations

import math

__all__ = ["strict_equal", "compare_strict", "type_name"]

_SCALAR_KINDS = ("string", "int", "bool", "float", "null", "any")


def type_name(value) -> str:
    """JSON-flavoured type name; bool before int (bool subclasses int)."""
    if value is None:
        return "null"
    if isinstance(value, bool):
        return "bool"
    if isinstance(value, int):
        return "int"
    if isinstance(value, float):
        return "float"
    if isinstance(value, str):
        return "string"
    if isinstance(value, dict):
        return "object"
    if isinstance(value, list):
        return "array"
    return type(value).__name__


def _float_equal(actual: float, expected: float) -> bool:
    if math.isnan(actual) or math.isnan(expected):
        return False
    if actual != expected:
        return False
    # -0.0 == 0.0 in Python; the sign is observable provider output.
    return math.copysign(1.0, actual) == math.copysign(1.0, expected)


def _compare(actual, expected, path, reasons):
    a_type, e_type = type_name(actual), type_name(expected)
    if a_type != e_type:
        reasons.append(f"{path}: type_mismatch actual={a_type} expected={e_type}")
        return
    if a_type == "object":
        for key in actual:
            if not isinstance(key, str):
                reasons.append(f"{path}: non_string_key actual={type_name(key)}")
                return
        for key in sorted(set(expected) - set(actual)):
            reasons.append(f"{path}.{key}: missing_field expected={type_name(expected[key])}")
        for key in sorted(set(actual) - set(expected)):
            reasons.append(f"{path}.{key}: extra_field actual={type_name(actual[key])}")
        for key in sorted(set(actual) & set(expected)):
            _compare(actual[key], expected[key], f"{path}.{key}", reasons)
    elif a_type == "array":
        if len(actual) != len(expected):
            reasons.append(
                f"{path}: length_mismatch actual_len={len(actual)} "
                f"expected_len={len(expected)}")
        for i, (a_item, e_item) in enumerate(zip(actual, expected)):
            _compare(a_item, e_item, f"{path}[{i}]", reasons)
    elif a_type == "float":
        if not _float_equal(actual, expected):
            reasons.append(f"{path}: value_mismatch actual=float expected=float")
    elif a_type == "null":
        pass  # both null (type check above); missing is handled by parent
    else:  # string / int / bool / other exact-type scalars
        if actual != expected:
            reasons.append(
                f"{path}: value_mismatch actual={a_type} expected={e_type}")


def _check_schema(actual, schema, path, reasons):
    """Validate actual against schema exactly; append reasons, no values."""
    if isinstance(schema, str):
        if schema not in _SCALAR_KINDS:
            reasons.append(f"{path}: unknown_schema_kind kind={schema!r}")
            return
        if schema == "any":
            return
        if type_name(actual) != schema:
            reasons.append(
                f"{path}: schema_type_mismatch actual={type_name(actual)} "
                f"schema={schema}")
        elif schema == "float" and not math.isfinite(actual):
            reasons.append(f"{path}: schema_non_finite_float")
        return
    if isinstance(schema, dict) and "type" in schema:
        kind = schema.get("type")
        if kind == "object":
            _check_schema(actual, schema.get("fields") or {}, path, reasons)
        elif kind == "array":
            if type_name(actual) != "array":
                reasons.append(
                    f"{path}: schema_type_mismatch actual={type_name(actual)} "
                    "schema=array")
            else:
                for i, item in enumerate(actual):
                    _check_schema(item, schema.get("items", "any"),
                                  f"{path}[{i}]", reasons)
        elif isinstance(kind, str):
            _check_schema(actual, kind, path, reasons)
        else:
            reasons.append(f"{path}: unknown_schema_kind kind={kind!r}")
        return
    if isinstance(schema, dict):  # plain nested dict = object schema
        if type_name(actual) != "object":
            reasons.append(
                f"{path}: schema_type_mismatch actual={type_name(actual)} "
                "schema=object")
            return
        for key in sorted(set(schema) - set(actual)):
            reasons.append(f"{path}.{key}: missing_field schema={_schema_kind(schema[key])}")
        for key in sorted(set(actual) - set(schema)):
            reasons.append(f"{path}.{key}: extra_field actual={type_name(actual[key])}")
        for key in sorted(set(actual) & set(schema)):
            _check_schema(actual[key], schema[key], f"{path}.{key}", reasons)
        return
    reasons.append(f"{path}: unknown_schema_kind kind={type(schema).__name__}")


def _schema_kind(schema) -> str:
    if isinstance(schema, str):
        return schema
    if isinstance(schema, dict):
        return str(schema.get("type", "object"))
    return type(schema).__name__


def compare_strict(actual, expected, schema=None) -> list:
    """Return mismatch reasons ([] == strict match). No raw values.

    With ``schema`` (e.g. ``{"invoice_id": "string", "amount": "int"}``),
    ``actual`` must additionally conform to the schema exactly, so a
    bool/float/null/extra/missing field fails even against a
    wrong-typed expected value.
    """
    reasons = []
    if schema is not None:
        _check_schema(actual, schema, "$", reasons)
    _compare(actual, expected, "$", reasons)
    # Schema and value checks can both flag e.g. a missing field; keep
    # first occurrence order, drop exact duplicates.
    seen, unique = set(), []
    for reason in reasons:
        if reason not in seen:
            seen.add(reason)
            unique.append(reason)
    return unique


def strict_equal(actual, expected, schema=None) -> bool:
    """True only on exact type-and-value match (see module docstring)."""
    return not compare_strict(actual, expected, schema)
