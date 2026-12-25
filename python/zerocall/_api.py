"""Thin Python facade. All routing/synthesis/VM/validation lives in Rust core."""
import functools
import json

from . import _native
from ._types import Policy, Schema, ZeroCallError

def _wrap(fn):
    try:
        return fn()
    except ValueError as e:
        raise ZeroCallError(str(e)) from None

class Candidate:
    def __init__(self, task, info):
        self._task = task
        self.id = info["id"]
        self.digest = info["digest"]
        self.rules = info["rules"]
        self.support = info.get("support", 0)
    def __repr__(self):
        return f"Candidate(id={self.id!r}, rules={self.rules}, support={self.support})"

class Report:
    def __init__(self, info):
        self.id = info["id"]
        self.candidate_id = info["candidate_id"]
        self.total = info["total"]
        self.accepted_correct = info["accepted_correct"]
        self.accepted_incorrect = info["accepted_incorrect"]
        self.abstained = info["abstained"]
        self.meets_default_policy = info["meets_default_policy"]
        self.error_upper_bound_95 = info["error_upper_bound_95"]
        self._json = info["json"]
    def __repr__(self):
        return (f"Report(total={self.total}, accepted_correct={self.accepted_correct}, "
                f"accepted_incorrect={self.accepted_incorrect}, abstained={self.abstained}, "
                f"meets_default_policy={self.meets_default_policy})")

class Task:
    def __init__(self, engine, scope, schema):
        self._engine = engine
        self._scope = scope
        self.schema = schema
        self._mode = engine._policy.mode
        self._shadow_candidate = None
        _wrap(lambda: engine._native.register_task(scope, dict(schema)))
        if self._mode != "off":
            self.set_mode(self._mode)

    # --- lifecycle ---
    def set_mode(self, mode):
        _wrap(lambda: self._engine._native.set_mode(self._scope, mode))
        self._mode = mode

    @property
    def mode(self):
        return self._mode

    def fit(self, examples, label_source="gold"):
        info = _wrap(lambda: self._engine._native.fit(self._scope, list(examples), label_source))
        return Candidate(self, info)

    # propose is an alias matching the constitution's low-level naming.
    propose = fit

    def evaluate(self, candidate, holdout, label_source="gold"):
        info = _wrap(lambda: self._engine._native.evaluate(
            self._scope, candidate.id, list(holdout), label_source))
        return Report(info)

    def approve(self, candidate, report):
        """Explicit promotion; requires >=299 independent gold accepted, zero false accepts."""
        return _wrap(lambda: self._engine._native.approve(self._scope, candidate.id, report.id))

    def disable(self):
        _wrap(lambda: self._engine._native.disable(self._scope))

    def rollback(self):
        return _wrap(lambda: self._engine._native.rollback(self._scope))

    def clear(self):
        _wrap(lambda: self._engine._native.clear(self._scope))

    def export(self, candidate):
        """Explicit export; artifact contains rule literals which may be sensitive."""
        return _wrap(lambda: self._engine._native.export_candidate(self._scope, candidate.id))

    def import_artifact(self, artifact):
        """Import is untrusted and inactive until fresh gold evaluation + approval."""
        info = _wrap(lambda: self._engine._native.import_artifact(self._scope, artifact))
        return Candidate(self, info)

    def set_shadow_candidate(self, candidate):
        self._shadow_candidate = candidate

    def decide(self, text):
        """Low-level decision: {'kind':'hit','value':{...}} or {'kind':'miss','reason':...}."""
        return _wrap(lambda: self._engine._native.decide(self._scope, text))

    def stats(self):
        info = _wrap(lambda: self._engine._native.stats(self._scope))
        return json.loads(info["json"])

    # --- decorator ---
    def optimize(self, fn):
        @functools.wraps(fn)
        def wrapper(text):
            if not isinstance(text, str):
                raise ZeroCallError("v0.1 supports a single text argument")
            mode = self._mode
            if mode == "serve":
                decision = self.decide(text)
                if decision["kind"] == "hit":
                    return decision["value"]  # callback invoked zero times
                return fn(text)  # miss: exactly once, exceptions propagate
            if mode == "shadow":
                local = None
                if self._shadow_candidate is not None:
                    d = _wrap(lambda: self._engine._native.shadow_decide(
                        self._scope, self._shadow_candidate.id, text))
                    if d["kind"] == "hit":
                        local = d["value"]
                result = fn(text)  # exactly once; never serve local output
                if isinstance(result, dict):
                    _wrap(lambda: self._engine._native.record_shadow(self._scope, local, result))
                return result
            if mode == "observe":
                result = fn(text)  # exactly once; never substitute
                retain = self._engine._policy.retain_observed
                _wrap(lambda: self._engine._native.observe(
                    self._scope, text, result if (retain and isinstance(result, dict)) else None, retain))
                return result
            return fn(text)  # off: exactly once, retain nothing
        return wrapper

class Engine:
    def __init__(self, policy=None):
        self._policy = policy or Policy()
        self._native = _native.NativeEngine(self._policy.max_input_bytes)

    def task(self, namespace, name, version="1", schema=None,
             schema_version="1", policy_revision="1"):
        if schema is None:
            raise ZeroCallError("schema is required")
        scope = {"namespace": namespace, "name": name, "version": str(version),
                 "schema_version": str(schema_version), "policy_revision": str(policy_revision)}
        return Task(self, scope, Schema(schema))
