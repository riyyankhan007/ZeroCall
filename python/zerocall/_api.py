"""Thin Python facade. All routing/synthesis/VM/validation lives in Rust core.

Label provenance (ADR-010): unlabeled data must never silently become gold.
``fit`` therefore defaults to ``label_source="teacher"`` (least privilege:
propose/shadow only, can never approve serving), and ``evaluate`` has no
default at all -- the caller must explicitly assert ``label_source="gold"``
(independently verified labels; the only source that can approve) or
``label_source="teacher"`` (diagnostic only; approval will be refused).
"""
from __future__ import annotations

import functools
import json
from typing import Any, Callable, Iterable, Mapping, Optional, Tuple, Union

from . import _native
from ._types import LabelSource, Mode, Policy, Schema, ZeroCallError

#: One labeled example: (input_text, output_dict) or {"input":..., "output":...}.
Example = Union[Tuple[str, Mapping[str, Any]], Mapping[str, Any]]

_LABEL_SOURCES = ("gold", "teacher")


def _wrap(fn):
    try:
        return fn()
    except ZeroCallError:
        raise
    except (ValueError, TypeError, OverflowError) as e:
        raise ZeroCallError(str(e)) from None


def _check_label_source(label_source: Optional[str], *, method: str) -> LabelSource:
    if label_source is None:
        raise ZeroCallError(
            f"{method}() requires an explicit label_source: pass "
            'label_source="gold" only if these labels are independently '
            'verified (gold is the only source that can approve serving), or '
            'label_source="teacher" for model/provider labels (diagnostic '
            "only; a teacher report can never approve). Unlabeled data is "
            "never silently treated as gold."
        )
    if label_source not in _LABEL_SOURCES:
        raise ZeroCallError(
            f"unknown label_source {label_source!r}; expected \"gold\" "
            '(independently verified labels) or "teacher" (model/provider '
            "labels, can never approve serving)"
        )
    return label_source  # type: ignore[return-value]


def _example_list(examples: Iterable[Example], *, method: str) -> list:
    if isinstance(examples, (str, bytes, Mapping)):
        raise ZeroCallError(
            f"{method}() expects an iterable of (input_text, output_dict) "
            "examples, not a single string/dict"
        )
    try:
        return list(examples)
    except TypeError:
        raise ZeroCallError(
            f"{method}() expects an iterable of (input_text, output_dict) examples"
        ) from None


class Candidate:
    """A proposed rule set from ``Task.fit``/``import_artifact``. Inactive
    until gold evaluation + explicit ``Task.approve``."""

    def __init__(self, task: "Task", info: Mapping[str, Any],
                 label_source: Optional[LabelSource] = None):
        self._task = task
        self.id: str = info["id"]
        self.digest: str = info["digest"]
        self.rules: int = info["rules"]
        self.support: int = info.get("support", 0)
        #: Provenance asserted at fit time; None for imported artifacts
        #: (untrusted until fresh gold evaluation + approval).
        self.label_source = label_source
        #: Privacy-safe learning diagnostics (counts + reason codes).
        try:
            self.diagnostics: dict = json.loads(info.get("diagnostics_json") or "{}")
        except ValueError:
            self.diagnostics = {}

    def __repr__(self) -> str:
        return (f"Candidate(id={self.id!r}, rules={self.rules}, "
                f"support={self.support}, label_source={self.label_source!r}, "
                f"digest={self.digest[:12]!r}…)")


class Report:
    """Holdout evaluation result. Only a gold report with >=299 accepted,
    zero false accepts can approve serving (enforced in the Rust core)."""

    def __init__(self, info: Mapping[str, Any]):
        self.id: str = info["id"]
        self.candidate_id: str = info["candidate_id"]
        self.total: int = info["total"]
        self.accepted_correct: int = info["accepted_correct"]
        self.accepted_incorrect: int = info["accepted_incorrect"]
        self.abstained: int = info["abstained"]
        self.meets_default_policy: bool = info["meets_default_policy"]
        self.error_upper_bound_95: float = info["error_upper_bound_95"]
        self._json: str = info["json"]
        # Provenance as recorded by the core, not as claimed by the caller.
        try:
            parsed = json.loads(self._json)
            self.label_source: Optional[str] = parsed.get("label_source")
            self.per_rule_accepted_correct: dict = parsed.get(
                "per_rule_accepted_correct", {})
            self.per_rule_accepted_incorrect: dict = parsed.get(
                "per_rule_accepted_incorrect", {})
            self.per_rule_error_upper_bound_95: dict = parsed.get(
                "per_rule_error_upper_bound_95", {})
        except (ValueError, AttributeError):
            self.label_source = None
            self.per_rule_accepted_correct = {}
            self.per_rule_accepted_incorrect = {}
            self.per_rule_error_upper_bound_95 = {}

    def __repr__(self) -> str:
        return (f"Report(label_source={self.label_source!r}, total={self.total}, "
                f"accepted_correct={self.accepted_correct}, "
                f"accepted_incorrect={self.accepted_incorrect}, "
                f"abstained={self.abstained}, "
                f"meets_default_policy={self.meets_default_policy}, "
                f"error_upper_bound_95={self.error_upper_bound_95:.4f})")


def _require_id(obj: Any, kind: str) -> str:
    oid = getattr(obj, "id", None)
    if not isinstance(oid, str) or not oid:
        origin = "fit()/import_artifact()" if kind == "candidate" else "evaluate()"
        raise ZeroCallError(f"invalid {kind}: pass the object returned by {origin}")
    return oid


class Task:
    """One scoped extraction task. Create via ``Engine.task(...)``.

    Usable as a context manager: exiting the ``with`` block clears the task
    (the handle then always misses, calling the callback exactly once).
    """

    def __init__(self, engine: "Engine", scope: Mapping[str, str], schema: Schema):
        self._engine = engine
        self._scope = dict(scope)
        self.schema = schema
        self._mode: Mode = engine._policy.mode
        self._shadow_candidate: Optional[Candidate] = None
        self._cleared = False
        _wrap(lambda: engine._native.register_task(self._scope, dict(schema)))
        if self._mode != "off":
            self.set_mode(self._mode)

    def __repr__(self) -> str:
        s = self._scope
        return (f"Task(namespace={s['namespace']!r}, name={s['name']!r}, "
                f"version={s['version']!r}, mode={self._mode!r})")

    def __enter__(self) -> "Task":
        return self

    def __exit__(self, *exc: Any) -> bool:
        self.clear()
        return False  # never suppress callback/user exceptions

    # --- lifecycle ---
    def set_mode(self, mode: Mode) -> None:
        if mode not in ("off", "observe", "shadow", "serve"):
            raise ZeroCallError(
                f"unknown mode {mode!r}; expected one of: off, observe, shadow, serve")
        _wrap(lambda: self._engine._native.set_mode(self._scope, mode))
        self._mode = mode

    @property
    def mode(self) -> Mode:
        # Mode is owned by the Rust core; never trust a cached copy.
        if self._cleared:
            return "off"
        try:
            self._mode = _wrap(lambda: self._engine._native.mode(self._scope))
        except ZeroCallError:
            return "off"  # cleared/re-registered elsewhere: fail closed
        return self._mode

    def fit(self, examples: Iterable[Example], *,
            label_source: LabelSource = "teacher") -> Candidate:
        """Propose a candidate from >=3 distinct labeled examples.

        Defaults to teacher labels (least privilege): a fitted candidate
        can never serve on fit provenance alone, whatever the source.
        Pass ``label_source="gold"`` only to record that the training
        labels themselves are independently verified.
        """
        source = _check_label_source(label_source, method="fit")
        batch = _example_list(examples, method="fit")
        info = _wrap(lambda: self._engine._native.fit(self._scope, batch, source))
        return Candidate(self, info, label_source=source)

    def propose(self, examples: Iterable[Example], *,
                label_source: LabelSource = "teacher") -> Candidate:
        """Alias for ``fit`` (the constitution's low-level naming)."""
        return self.fit(examples, label_source=label_source)

    def evaluate(self, candidate: Candidate, holdout: Iterable[Example], *,
                 label_source: Optional[LabelSource] = None) -> Report:
        """Evaluate on an independent holdout (no train overlap/duplicates).

        ``label_source`` is required and keyword-only: there is no safe
        default. ``"gold"`` asserts independently verified labels and is
        the only source whose report can approve serving (>=299 accepted,
        zero false accepts); ``"teacher"`` is diagnostic only and its
        report can never approve.
        """
        source = _check_label_source(label_source, method="evaluate")
        batch = _example_list(holdout, method="evaluate")
        info = _wrap(lambda: self._engine._native.evaluate(
            self._scope, _require_id(candidate, "candidate"), batch, source))
        return Report(info)

    def approve(self, candidate: Candidate, report: Report) -> Any:
        """Explicit promotion; requires >=299 independent gold accepted,
        zero false accepts (enforced in the Rust core)."""
        if getattr(report, "label_source", None) == "teacher":
            raise ZeroCallError(
                "teacher-only labels cannot approve serving; re-evaluate on "
                'an independent holdout with label_source="gold" '
                "(>=299 gold accepted, zero false accepts)"
            )
        return _wrap(lambda: self._engine._native.approve(
            self._scope, _require_id(candidate, "candidate"),
            _require_id(report, "report")))

    def disable(self) -> None:
        _wrap(lambda: self._engine._native.disable(self._scope))

    def rollback(self) -> Any:
        return _wrap(lambda: self._engine._native.rollback(self._scope))

    def clear(self) -> None:
        """Remove the task; this handle is stale afterwards and always
        misses (callback exactly once), even if the scope is re-registered."""
        if self._cleared:
            return
        self._cleared = True
        self._mode = "off"
        _wrap(lambda: self._engine._native.clear(self._scope))

    def export(self, candidate: Candidate) -> str:
        """Explicit export; artifact contains rule literals which may be sensitive."""
        return _wrap(lambda: self._engine._native.export_candidate(
            self._scope, _require_id(candidate, "candidate")))

    def import_artifact(self, artifact: str) -> Candidate:
        """Import is untrusted and inactive until fresh gold evaluation + approval."""
        if not isinstance(artifact, str):
            raise ZeroCallError("artifact must be a JSON string")
        info = _wrap(lambda: self._engine._native.import_artifact(self._scope, artifact))
        return Candidate(self, info)

    def set_shadow_candidate(self, candidate: Candidate) -> None:
        _require_id(candidate, "candidate")
        self._shadow_candidate = candidate

    def decide(self, text: str) -> dict:
        """Low-level decision: {'kind':'hit','value':{...}} or {'kind':'miss','reason':...}."""
        if not isinstance(text, str):
            raise ZeroCallError("decide expects text")
        try:
            text.encode("utf-8")
        except UnicodeEncodeError:
            return {"kind": "miss", "reason": "invalid_utf8"}
        if self._cleared:
            return {"kind": "miss", "reason": "stale_task_handle"}
        return _wrap(lambda: self._engine._native.decide(self._scope, text))

    def explain(self, text: str) -> dict:
        """Privacy-safe decision explanation: finite reason code, rule
        id/version, candidate digest, generation. No raw text."""
        if not isinstance(text, str):
            raise ZeroCallError("explain expects text")
        if self._cleared:
            return {"kind": "miss", "reason": "stale_task_handle",
                    "reason_code": "stale_task_handle"}
        return _wrap(lambda: self._engine._native.explain(self._scope, text))

    def stats(self) -> dict:
        info = _wrap(lambda: self._engine._native.stats(self._scope))
        return json.loads(info["json"])

    # --- decorator ---
    def optimize(self, fn: Callable[[str], Any]) -> Callable[[str], Any]:
        """Wrap the existing callback. Hit: 0 callback calls. Miss (and
        off/observe/shadow): exactly 1, result/exceptions unchanged."""
        if not callable(fn):
            raise ZeroCallError("optimize expects a callable taking one text argument")

        @functools.wraps(fn)
        def wrapper(text: str) -> Any:
            if not isinstance(text, str):
                raise ZeroCallError("v0.1 supports a single text argument")
            try:
                text.encode("utf-8")
            except UnicodeEncodeError:
                return fn(text)  # safe miss: callback exactly once
            mode = "off" if self._cleared else self.mode
            if mode == "serve":
                decision = self.decide(text)
                if decision["kind"] == "hit":
                    return decision["value"]  # callback invoked zero times
                return fn(text)  # miss: exactly once, exceptions propagate
            if mode == "shadow":
                local = None
                if self._shadow_candidate is not None:
                    d = _wrap(lambda: self._engine._native.shadow_decide(
                        self._scope, _require_id(self._shadow_candidate, "candidate"), text))
                    if d["kind"] == "hit":
                        local = d["value"]
                result = fn(text)  # exactly once; never serve local output
                if isinstance(result, dict):
                    try:
                        _wrap(lambda: self._engine._native.record_shadow(
                            self._scope, local, result))
                    except ZeroCallError:
                        pass  # bookkeeping must never discard callback result / force retry
                return result
            if mode == "observe":
                result = fn(text)  # exactly once; never substitute
                retain = self._engine._policy.retain_observed
                try:
                    _wrap(lambda: self._engine._native.observe(
                        self._scope, text,
                        result if (retain and isinstance(result, dict)) else None, retain))
                except ZeroCallError:
                    pass  # retention failure must never discard callback result
                return result
            return fn(text)  # off: exactly once, retain nothing

        return wrapper


class Engine:
    """Embedded engine; no server, telemetry, or network. Default mode off,
    no retention by default."""

    def __init__(self, policy: Optional[Policy] = None):
        if policy is not None and not isinstance(policy, Policy):
            raise ZeroCallError("policy must be a zerocall.Policy (or None for defaults)")
        # Snapshot: later mutation of caller's Policy must not change retention/mode.
        self._policy = (policy or Policy()).copy()
        self._native = _native.NativeEngine(self._policy.max_input_bytes)

    def __repr__(self) -> str:
        return f"Engine(policy={self._policy!r})"

    def task(self, namespace: str, name: str, version: Union[str, int] = "1",
             schema: Optional[Union[Schema, Mapping[str, str]]] = None,
             schema_version: Union[str, int] = "1",
             policy_revision: Union[str, int] = "1") -> Task:
        if schema is None:
            raise ZeroCallError(
                'schema is required, e.g. schema=Schema({"invoice_id": "string"})')
        for field, value in (("namespace", namespace), ("name", name)):
            if not isinstance(value, str) or not value:
                raise ZeroCallError(f"{field} must be a non-empty string")
        scope = {"namespace": namespace, "name": name, "version": str(version),
                 "schema_version": str(schema_version),
                 "policy_revision": str(policy_revision)}
        return Task(self, scope, Schema(schema))
