"""Thin Python facade. All routing/synthesis/VM/validation lives in Rust core.

Label provenance (ADR-010): unlabeled data must never silently become gold.
``fit`` therefore defaults to ``label_source="teacher"`` (least privilege:
propose/shadow only, can never approve serving), and ``evaluate`` has no
default at all -- the caller must explicitly assert ``label_source="gold"``
(independently verified labels; the only source that can approve) or
``label_source="teacher"`` (diagnostic only; approval will be refused).
The native FFI layer likewise has no label_source default.

Handle lifecycle (ZC-D01): ``register_task`` returns an incarnation token
from Rust; every ``Task`` method presents it and the core validates it.
A cleared handle therefore fails closed even after the same scope is
re-registered -- it can never act on, or serve from, the new incarnation.
The wrapper makes exactly one native ``route`` call per invocation: mode,
active snapshot and shadow candidate are decided atomically in Rust
(ZC-D03), never by re-reading the mode in Python first.

Callback contract (ZC-D02/D10): on any miss -- including stale handles,
cross-task/stale shadow candidates, lone-surrogate or over-limit text,
str-subclass text, and calls with kwargs/extra arguments the router
cannot interpret -- the wrapped callback runs exactly once with its
original arguments and its result/exception is returned unchanged.
Only an exact-``str`` single-argument call can hit (callback zero times).
Post-callback shadow/observe bookkeeping failures are swallowed and can
never discard the result or force a retry.

Exact-type policy (ZC-D07): subclasses of str/int/dict/list/tuple/bool
(including bool-as-int and IntEnum) are rejected at the FFI boundary and
by low-level SDK methods (``decide``/``explain``/``fit``/...). The one
exception is the wrapper above: a str subclass is still text the callback
can handle, so it is passed through to the callback exactly once rather
than raising before it.
"""
from __future__ import annotations

import functools
import itertools
import json
from typing import Any, Callable, Iterable, Mapping, Optional, Tuple, Union

from . import _native
from ._types import LabelSource, Mode, Policy, Schema, ZeroCallError

#: One labeled example: (input_text, output_dict) or {"input":..., "output":...}.
Example = Union[Tuple[str, Mapping[str, Any]], Mapping[str, Any]]

_LABEL_SOURCES = ("gold", "teacher")
_MODES = ("off", "observe", "shadow", "serve")
# Mirrors core limits (policy.rs): fit is capped by max_retained_examples,
# holdout by MAX_HOLDOUT_EXAMPLES. Enforced while materializing so an
# unbounded iterable is rejected without first copying it whole.
_MAX_FIT_EXAMPLES = 512
_MAX_HOLDOUT_EXAMPLES = 100_000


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
    if type(label_source) is not str or label_source not in _LABEL_SOURCES:
        raise ZeroCallError(
            f"unknown label_source {label_source!r}; expected \"gold\" "
            '(independently verified labels) or "teacher" (model/provider '
            "labels, can never approve serving)"
        )
    return label_source  # type: ignore[return-value]


def _example_list(examples: Iterable[Example], *, method: str, cap: int) -> list:
    if isinstance(examples, (str, bytes, Mapping)):
        raise ZeroCallError(
            f"{method}() expects an iterable of (input_text, output_dict) "
            "examples, not a single string/dict"
        )
    try:
        batch = list(itertools.islice(iter(examples), cap + 1))
    except TypeError:
        raise ZeroCallError(
            f"{method}() expects an iterable of (input_text, output_dict) examples"
        ) from None
    if len(batch) > cap:
        raise ZeroCallError(f"{method}() accepts at most {cap} examples")
    return batch


# Capability token: only fit()/import_artifact()/evaluate() mint handles.
# A hand-constructed Candidate/Report, a lookalike object with a matching
# ``.id``, a subclass instance, or a handle minted for another task/engine
# is rejected by every Task method that takes a handle (ZC-D06). Handles
# are in-process capabilities, not a security boundary against code that
# already runs in this process; the Rust core re-checks scope regardless.
_HANDLE_TOKEN = object()


class Candidate:
    """A proposed rule set from ``Task.fit``/``import_artifact``. Inactive
    until gold evaluation + explicit ``Task.approve``.

    Read-only handle: do not construct it yourself (construction without
    the internal minting token raises ``ZeroCallError``); pass the exact
    object returned by ``fit()``/``import_artifact()`` for the same task
    (same engine + scope; a second handle to the same scope is fine).
    """

    __slots__ = ("_task", "_incarnation", "_id", "_digest", "_rules", "_support",
                 "_label_source", "_diagnostics")

    def __init__(self, task: "Task", info: Mapping[str, Any],
                 label_source: Optional[LabelSource] = None, _token: Any = None):
        if _token is not _HANDLE_TOKEN:
            raise ZeroCallError(
                "Candidate cannot be constructed directly; pass the object "
                "returned by Task.fit()/import_artifact()")
        self._task = task
        self._incarnation = task._incarnation
        self._id: str = info["id"]
        self._digest: str = info["digest"]
        self._rules: int = info["rules"]
        self._support: int = info.get("support", 0)
        #: Provenance asserted at fit time; None for imported artifacts
        #: (untrusted until fresh gold evaluation + approval).
        self._label_source = label_source
        #: Privacy-safe learning diagnostics (counts + reason codes).
        try:
            self._diagnostics: dict = json.loads(
                info.get("diagnostics_json") or "{}")
        except ValueError:
            self._diagnostics = {}

    @property
    def id(self) -> str:
        return self._id

    @property
    def digest(self) -> str:
        return self._digest

    @property
    def rules(self) -> int:
        return self._rules

    @property
    def support(self) -> int:
        return self._support

    @property
    def label_source(self) -> Optional[LabelSource]:
        return self._label_source

    @property
    def diagnostics(self) -> dict:
        return dict(self._diagnostics)

    def __repr__(self) -> str:
        return (f"Candidate(id={self.id!r}, rules={self.rules}, "
                f"support={self.support}, label_source={self.label_source!r}, "
                f"digest={self.digest[:12]!r}…)")


class Report:
    """Holdout evaluation result. Only a gold report with >=299 accepted,
    zero false accepts can approve serving (enforced in the Rust core)."""

    __slots__ = ("_task", "_incarnation", "_id", "_candidate_id", "_total",
                 "_accepted_correct", "_accepted_incorrect", "_abstained",
                 "_meets_default_policy", "_error_upper_bound_95", "_json",
                 "_label_source", "_per_rule_accepted_correct",
                 "_per_rule_accepted_incorrect",
                 "_per_rule_error_upper_bound_95")

    def __init__(self, info: Mapping[str, Any], task: Optional["Task"] = None,
                 _token: Any = None):
        if _token is not _HANDLE_TOKEN:
            raise ZeroCallError(
                "Report cannot be constructed directly; pass the object "
                "returned by Task.evaluate()")
        self._task = task
        self._incarnation = task._incarnation if task is not None else None
        self._id: str = info["id"]
        self._candidate_id: str = info["candidate_id"]
        self._total: int = info["total"]
        self._accepted_correct: int = info["accepted_correct"]
        self._accepted_incorrect: int = info["accepted_incorrect"]
        self._abstained: int = info["abstained"]
        self._meets_default_policy: bool = info["meets_default_policy"]
        self._error_upper_bound_95: float = info["error_upper_bound_95"]
        self._json: str = info["json"]
        # Provenance as recorded by the core, not as claimed by the caller.
        try:
            parsed = json.loads(self._json)
            self._label_source: Optional[str] = parsed.get("label_source")
            self._per_rule_accepted_correct: dict = parsed.get(
                "per_rule_accepted_correct", {})
            self._per_rule_accepted_incorrect: dict = parsed.get(
                "per_rule_accepted_incorrect", {})
            self._per_rule_error_upper_bound_95: dict = parsed.get(
                "per_rule_error_upper_bound_95", {})
        except (ValueError, AttributeError):
            self._label_source = None
            self._per_rule_accepted_correct = {}
            self._per_rule_accepted_incorrect = {}
            self._per_rule_error_upper_bound_95 = {}

    @property
    def id(self) -> str:
        return self._id

    @property
    def candidate_id(self) -> str:
        return self._candidate_id

    @property
    def total(self) -> int:
        return self._total

    @property
    def accepted_correct(self) -> int:
        return self._accepted_correct

    @property
    def accepted_incorrect(self) -> int:
        return self._accepted_incorrect

    @property
    def abstained(self) -> int:
        return self._abstained

    @property
    def meets_default_policy(self) -> bool:
        return self._meets_default_policy

    @property
    def error_upper_bound_95(self) -> float:
        return self._error_upper_bound_95

    @property
    def label_source(self) -> Optional[str]:
        return self._label_source

    @property
    def per_rule_accepted_correct(self) -> dict:
        return dict(self._per_rule_accepted_correct)

    @property
    def per_rule_accepted_incorrect(self) -> dict:
        return dict(self._per_rule_accepted_incorrect)

    @property
    def per_rule_error_upper_bound_95(self) -> dict:
        return dict(self._per_rule_error_upper_bound_95)

    def __repr__(self) -> str:
        return (f"Report(label_source={self.label_source!r}, total={self.total}, "
                f"accepted_correct={self.accepted_correct}, "
                f"accepted_incorrect={self.accepted_incorrect}, "
                f"abstained={self.abstained}, "
                f"meets_default_policy={self.meets_default_policy}, "
                f"error_upper_bound_95={self.error_upper_bound_95:.4f})")


def _require_owned(obj: Any, kind: str, task: "Task") -> str:
    """Exact-type + ownership check: forged objects and candidates/reports
    from another task (or a stale incarnation of this scope) are rejected
    before any native call (ZC-D02/D10)."""
    expected = Candidate if kind == "candidate" else Report
    origin = "fit()/import_artifact()" if kind == "candidate" else "evaluate()"
    if type(obj) is not expected:
        raise ZeroCallError(f"invalid {kind}: pass the object returned by {origin}")
    if obj._task is not task or obj._incarnation != task._incarnation:
        raise ZeroCallError(
            f"{kind} belongs to a different task or a stale task incarnation; "
            f"pass the object returned by this task's {origin}")
    if type(obj.id) is not str or not obj.id:
        raise ZeroCallError(f"invalid {kind}: pass the object returned by {origin}")
    return obj.id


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
        # Incarnation token from Rust; validated by the core on every call.
        self._incarnation: int = _wrap(
            lambda: engine._native.register_task(self._scope, dict(schema)))
        if self._mode != "off":
            self.set_mode(self._mode)

    def __repr__(self) -> str:
        s = self._scope
        return (f"Task(namespace={s['namespace']!r}, name={s['name']!r}, "
                f"version={s['version']!r}, mode={self.mode!r})")

    def __enter__(self) -> "Task":
        return self

    def __exit__(self, *exc: Any) -> bool:
        self.clear()
        return False  # never suppress callback/user exceptions

    # --- lifecycle ---
    def set_mode(self, mode: Mode) -> None:
        if type(mode) is not str or mode not in _MODES:
            raise ZeroCallError(
                f"unknown mode {mode!r}; expected one of: off, observe, shadow, serve")
        _wrap(lambda: self._engine._native.set_mode(
            self._scope, self._incarnation, mode))
        self._mode = mode

    @property
    def mode(self) -> Mode:
        # Mode is owned by the Rust core; never trust a cached copy. A
        # stale/cleared handle reports "off" (fail closed).
        try:
            self._mode = _wrap(lambda: self._engine._native.mode(
                self._scope, self._incarnation))
        except ZeroCallError:
            return "off"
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
        batch = _example_list(examples, method="fit", cap=_MAX_FIT_EXAMPLES)
        info = _wrap(lambda: self._engine._native.fit(
            self._scope, self._incarnation, batch, source))
        return Candidate(self, info, label_source=source, _token=_HANDLE_TOKEN)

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
        candidate_id = _require_owned(candidate, "candidate", self)
        batch = _example_list(holdout, method="evaluate", cap=_MAX_HOLDOUT_EXAMPLES)
        info = _wrap(lambda: self._engine._native.evaluate(
            self._scope, self._incarnation, candidate_id, batch, source))
        return Report(info, task=self, _token=_HANDLE_TOKEN)

    def approve(self, candidate: Candidate, report: Report) -> Any:
        """Explicit promotion; requires >=299 independent gold accepted,
        zero false accepts (enforced in the Rust core)."""
        candidate_id = _require_owned(candidate, "candidate", self)
        report_id = _require_owned(report, "report", self)
        if report.label_source == "teacher":
            raise ZeroCallError(
                "teacher-only labels cannot approve serving; re-evaluate on "
                'an independent holdout with label_source="gold" '
                "(>=299 gold accepted, zero false accepts)"
            )
        return _wrap(lambda: self._engine._native.approve(
            self._scope, self._incarnation, candidate_id, report_id))

    def disable(self) -> None:
        _wrap(lambda: self._engine._native.disable(self._scope, self._incarnation))

    def rollback(self) -> Any:
        return _wrap(lambda: self._engine._native.rollback(
            self._scope, self._incarnation))

    def clear(self) -> None:
        """Remove this incarnation; the handle is stale afterwards and
        always misses (callback exactly once), even if the scope is
        re-registered. A stale handle can never clear the new task."""
        if self._cleared:
            return
        self._cleared = True
        self._mode = "off"
        _wrap(lambda: self._engine._native.clear(self._scope, self._incarnation))

    def export(self, candidate: Candidate) -> str:
        """Explicit export; artifact contains rule literals which may be sensitive."""
        candidate_id = _require_owned(candidate, "candidate", self)
        return _wrap(lambda: self._engine._native.export_candidate(
            self._scope, self._incarnation, candidate_id))

    def import_artifact(self, artifact: str) -> Candidate:
        """Import is untrusted and inactive until fresh gold evaluation + approval."""
        if type(artifact) is not str:
            raise ZeroCallError("artifact must be an exact str (JSON)")
        info = _wrap(lambda: self._engine._native.import_artifact(
            self._scope, self._incarnation, artifact))
        return Candidate(self, info, _token=_HANDLE_TOKEN)

    def set_shadow_candidate(self, candidate: Optional[Candidate]) -> None:
        """Set (or clear, with None) the shadow candidate. Cross-task or
        stale-incarnation candidates are rejected here; the wrapper also
        fails closed to the callback if one is ever present."""
        if candidate is None:
            self._shadow_candidate = None
            return
        _require_owned(candidate, "candidate", self)
        # Validate the incarnation in the core: a stale handle must fail
        # closed here too, not just at wrapper time.
        _wrap(lambda: self._engine._native.mode(self._scope, self._incarnation))
        self._shadow_candidate = candidate

    def decide(self, text: str) -> dict:
        """Low-level decision: {'kind':'hit','value':{...}} or
        {'kind':'miss','reason':...} with a finite core reason code.
        Surrogate/over-limit text misses (invalid_utf8/input_over_limit);
        a stale handle misses with stale_task_handle."""
        if type(text) is not str:
            raise ZeroCallError("decide expects an exact str")
        return _wrap(lambda: self._engine._native.decide(
            self._scope, self._incarnation, text))

    def explain(self, text: str) -> dict:
        """Privacy-safe decision explanation: finite reason code, rule
        id/version, candidate digest, generation. No raw text."""
        if type(text) is not str:
            raise ZeroCallError("explain expects an exact str")
        return _wrap(lambda: self._engine._native.explain(
            self._scope, self._incarnation, text))

    def stats(self) -> dict:
        info = _wrap(lambda: self._engine._native.stats(
            self._scope, self._incarnation))
        return json.loads(info["json"])

    # --- decorator ---
    def optimize(self, fn: Callable[[str], Any]) -> Callable[[str], Any]:
        """Wrap the existing callback. Hit: 0 callback calls. Every other
        call shape/outcome: exactly 1, result/exceptions unchanged.

        Only a single exact-``str`` positional argument is routable.
        Kwargs, extra/missing arguments and str-subclass text are passed
        through to the callback exactly once with their original
        arguments (the callback's own signature errors, if any, are its
        own). A single non-text argument is a typed ZeroCallError with
        zero callback calls, as before.
        """
        if not callable(fn):
            raise ZeroCallError("optimize expects a callable taking one text argument")

        @functools.wraps(fn)
        def wrapper(*args: Any, **kwargs: Any) -> Any:
            if kwargs or len(args) != 1:
                return fn(*args, **kwargs)  # unroutable shape: exactly once
            text = args[0]
            if type(text) is not str:
                if isinstance(text, str):
                    return fn(text)  # str subclass: callback exactly once
                raise ZeroCallError("v0.1 supports a single text argument")
            shadow_id = None
            if self._shadow_candidate is not None:
                # Read the id defensively: a tampered/forged shadow
                # candidate must never prevent the callback. Rust
                # re-validates it against this incarnation in route().
                cid = getattr(self._shadow_candidate, "id", None)
                shadow_id = cid if type(cid) is str and cid else "invalid-candidate"
            try:
                route = self._engine._native.route(
                    self._scope, self._incarnation, shadow_id, text)
            except Exception:
                return fn(text)  # routing failure: safe miss, exactly once
            if route["action"] == "hit":
                return route["value"]  # callback invoked zero times
            result = fn(text)  # exactly once; exceptions propagate unchanged
            # Post-callback bookkeeping only; failures never discard the
            # result or force a retry.
            try:
                if route["mode"] == "shadow" and route["shadow_record"]:
                    if type(result) is dict:
                        try:
                            self._engine._native.record_shadow(
                                self._scope, self._incarnation,
                                route["shadow_value"], result)
                        except Exception:
                            self._engine._native.record_shadow_invalid(self._scope, self._incarnation)
                    else:
                        self._engine._native.record_shadow_invalid(self._scope, self._incarnation)
                elif route["mode"] == "observe":
                    retain = self._engine._policy.retain_observed
                    self._engine._native.observe(
                        self._scope, self._incarnation, text,
                        result if (retain and isinstance(result, dict)) else None,
                        retain)
            except Exception:
                pass
            return result

        return wrapper


class Engine:
    """Embedded engine; no server, telemetry, or network. Default mode off,
    no retention by default."""

    def __init__(self, policy: Optional[Policy] = None):
        if policy is not None and type(policy) is not Policy:
            raise ZeroCallError("policy must be a zerocall.Policy (or None for defaults)")
        # Snapshot: later mutation of caller's Policy must not change retention/mode.
        self._policy = (policy or Policy()).copy()
        self._native = _native.NativeEngine(self._policy.max_input_bytes)

    def __repr__(self) -> str:
        return f"Engine(policy={self._policy!r})"

    def engage_kill_switch(self) -> None:
        """Engine-wide emergency stop: immediately stops all serving in
        every task/scope, clears every active snapshot, and blocks
        approve()/rollback() while engaged. New decide() calls miss with
        reason "kill_switch" (counted in stats); wrapped callbacks are
        still invoked exactly once. In-flight decisions may complete.
        Releasing does NOT resume serving -- each task needs an explicit
        rollback()/approve() afterwards."""
        _wrap(lambda: self._native.engage_kill_switch())

    def release_kill_switch(self) -> None:
        """Release the kill switch. Serving does not resume by itself:
        call task.rollback() (or re-approve) per task to serve again."""
        self._native.release_kill_switch()

    @property
    def kill_switch_engaged(self) -> bool:
        return bool(self._native.kill_switch_engaged())

    def task(self, namespace: str, name: str, version: Union[str, int] = "1",
             schema: Optional[Union[Schema, Mapping[str, str]]] = None,
             schema_version: Union[str, int] = "1",
             policy_revision: Union[str, int] = "1") -> Task:
        if schema is None:
            raise ZeroCallError(
                'schema is required, e.g. schema=Schema({"invoice_id": "string"})')
        for field, value in (("namespace", namespace), ("name", name)):
            if type(value) is not str or not value:
                raise ZeroCallError(f"{field} must be a non-empty exact str")
        scope = {"namespace": namespace, "name": name,
                 "version": _scope_part("version", version),
                 "schema_version": _scope_part("schema_version", schema_version),
                 "policy_revision": _scope_part("policy_revision", policy_revision)}
        return Task(self, scope, Schema(schema))


def _scope_part(field: str, value: Union[str, int]) -> str:
    """Scope version parts: exact str, or exact int rendered decimal.
    Bool/float/None/subclasses are never silently coerced (ZC-D07)."""
    if type(value) is str and value:
        return value
    if type(value) is int:
        return str(value)
    raise ZeroCallError(f"{field} must be a non-empty exact str or exact int")
