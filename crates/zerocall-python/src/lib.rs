//! PyO3 FFI adapter only: conversion between Python objects and zerocall-core.
//! All engine logic lives in zerocall-core.
//!
//! Boundary policy (ZC-D04/D07/D10):
//! * `label_source` is a required argument with no default at this layer:
//!   unlabeled data can never silently become gold (ADR-010).
//! * Exact builtin types only: subclasses of str/int/dict/list/tuple/bool
//!   (including bool-as-int and IntEnum) are rejected, never coerced.
//!   Scope fields are never defaulted or coerced to "1".
//! * Limits are checked before conversion allocates: container lengths,
//!   string codepoint lengths and aggregate example budgets are verified
//!   against core limits before any Rust String/Vec is built from them.
//!   (A string of N codepoints converts to at most 4N UTF-8 bytes, and
//!   core re-checks exact byte limits after conversion.)
//! * No unwrap/expect/panic: every failure is a typed PyValueError, and
//!   malformed wrapper text (surrogates, over-limit) is a finite-reason
//!   miss so the callback still runs exactly once.
//! * Every task method takes the incarnation token returned by
//!   `register_task`; stale handles fail closed in the Rust core.
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyDict, PyInt, PyList, PyString, PyTuple};
use std::collections::BTreeMap;
use zerocall_core::types::{Example, FieldType, LabelSource, Mode, Output, Schema, Scope, Value};
use zerocall_core::{Decision, Engine, ExplainReason, Policy, RouteInput};

/// Absolute ceiling for any single converted string (core input ceiling).
const MAX_STRING_CODEPOINTS: usize = 1_048_576;
const MAX_ID_CODEPOINTS: usize = 128;
const MAX_FIELD_NAME_CODEPOINTS: usize = 64;
// py.detach is only sound while Engine stays Send + Sync (D08).
const _: fn() = || {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<Engine>();
};
const MAX_FIELDS: usize = 16;

fn err(e: zerocall_core::Error) -> PyErr {
    PyValueError::new_err(e.to_string())
}
fn bad(msg: impl Into<String>) -> PyErr {
    PyValueError::new_err(msg.into())
}

/// Exact `str` (subclasses rejected), codepoint length checked before the
/// UTF-8 conversion allocates. Surrogates are a typed error here; wrapper
/// text uses `route_input` instead so it can miss safely.
fn exact_string(obj: &Bound<'_, PyAny>, what: &str, max_codepoints: usize) -> PyResult<String> {
    if !obj.is_exact_instance_of::<PyString>() {
        return Err(bad(format!("{what} must be an exact str")));
    }
    if obj.len()? > max_codepoints {
        return Err(bad(format!("{what} over limit")));
    }
    let s = obj.cast::<PyString>()?;
    match s.to_str() {
        Ok(text) => Ok(text.to_string()),
        Err(_) => Err(bad(format!("{what} is not valid UTF-8"))),
    }
}

fn exact_u64(obj: &Bound<'_, PyAny>, what: &str) -> PyResult<u64> {
    if !obj.is_exact_instance_of::<PyInt>() {
        return Err(bad(format!("{what} must be an exact int")));
    }
    obj.extract::<u64>()
        .map_err(|_| bad(format!("{what} out of range")))
}

fn exact_bool(obj: &Bound<'_, PyAny>, what: &str) -> PyResult<bool> {
    if !obj.is_exact_instance_of::<PyBool>() {
        return Err(bad(format!("{what} must be an exact bool")));
    }
    obj.extract::<bool>()
        .map_err(|_| bad(format!("{what} must be an exact bool")))
}

fn exact_dict<'py>(obj: &'py Bound<'py, PyAny>, what: &str) -> PyResult<&'py Bound<'py, PyDict>> {
    if !obj.is_exact_instance_of::<PyDict>() {
        return Err(bad(format!("{what} must be an exact dict")));
    }
    obj.cast::<PyDict>()
        .map_err(|_| bad(format!("{what} must be an exact dict")))
}

/// Strict scope: exactly the five fields, exact strings, no defaults and
/// no coercion of wrong-typed values (ZC-D07).
fn scope_from(obj: &Bound<'_, PyAny>) -> PyResult<Scope> {
    let d = exact_dict(obj, "scope")?;
    if d.len() != 5 {
        return Err(bad("scope must have exactly 5 fields"));
    }
    let mut fields: BTreeMap<String, String> = BTreeMap::new();
    for (k, v) in d.iter() {
        let key = exact_string(&k, "scope field name", MAX_FIELD_NAME_CODEPOINTS)?;
        let value = exact_string(&v, "scope field", MAX_ID_CODEPOINTS)?;
        fields.insert(key, value);
    }
    let mut take = |name: &str| -> PyResult<String> {
        fields
            .remove(name)
            .ok_or_else(|| bad(format!("scope missing {name}")))
    };
    let scope = Scope {
        namespace: take("namespace")?,
        name: take("name")?,
        version: take("version")?,
        schema_version: take("schema_version")?,
        policy_revision: take("policy_revision")?,
    };
    if !fields.is_empty() {
        return Err(bad("scope has unknown fields"));
    }
    Ok(scope)
}

fn schema_from(obj: &Bound<'_, PyAny>) -> PyResult<Schema> {
    let d = exact_dict(obj, "schema")?;
    if d.is_empty() || d.len() > MAX_FIELDS {
        return Err(bad("schema must have 1..=16 fields"));
    }
    let mut fields = Vec::with_capacity(d.len());
    for (k, v) in d.iter() {
        let name = exact_string(&k, "schema field name", MAX_FIELD_NAME_CODEPOINTS)?;
        let ty = exact_string(&v, "schema field type", 16)?;
        let ty = match ty.as_str() {
            "string" => FieldType::String,
            "int" => FieldType::Int,
            _ => return Err(bad(format!("unknown field type {ty}"))),
        };
        fields.push((name, ty));
    }
    Schema::new(fields).map_err(err)
}

/// Exact output dict: <=16 fields, exact str keys, exact str/int values
/// (bool and int/str subclasses rejected). String length is checked
/// before conversion.
fn output_from(obj: &Bound<'_, PyAny>, max_string_codepoints: usize) -> PyResult<Output> {
    let d = exact_dict(obj, "output")?;
    if d.len() > MAX_FIELDS {
        return Err(bad("output has too many fields"));
    }
    let mut out = BTreeMap::new();
    for (k, v) in d.iter() {
        let name = exact_string(&k, "output field name", MAX_FIELD_NAME_CODEPOINTS)?;
        if v.is_exact_instance_of::<PyString>() {
            let s = exact_string(&v, "output string value", max_string_codepoints)?;
            out.insert(name, Value::String(s));
        } else if v.is_exact_instance_of::<PyInt>() {
            let i = v
                .extract::<i64>()
                .map_err(|_| bad(format!("field {name}: int out of i64 range")))?;
            out.insert(name, Value::Int(i));
        } else {
            return Err(bad(format!(
                "field {name}: only exact string/int supported (bool/subclasses rejected)"
            )));
        }
    }
    Ok(out)
}

fn output_to_py<'py>(py: Python<'py>, out: &Output) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    for (k, v) in out {
        match v {
            Value::String(s) => d.set_item(k, s)?,
            Value::Int(i) => d.set_item(k, i)?,
        }
    }
    Ok(d)
}

/// Convert examples with count, per-input and aggregate budgets all
/// checked before/during conversion, so a huge list or string is
/// rejected without first copying it into Rust (ZC-D07).
fn examples_from(
    obj: &Bound<'_, PyAny>,
    label_source: &Bound<'_, PyAny>,
    max_examples: usize,
    max_aggregate_codepoints: usize,
    max_input_bytes: usize,
) -> PyResult<Vec<Example>> {
    let ls_text = exact_string(label_source, "label_source", 16)?;
    let ls = LabelSource::parse(&ls_text).map_err(err)?;
    if !obj.is_exact_instance_of::<PyList>() {
        return Err(bad("examples must be an exact list"));
    }
    let list = obj
        .cast::<PyList>()
        .map_err(|_| bad("examples must be an exact list"))?;
    if list.len() > max_examples {
        return Err(bad("too many examples"));
    }
    let mut examples = Vec::with_capacity(list.len());
    let mut aggregate: usize = 0;
    let mut charge = |n: usize| -> PyResult<()> {
        aggregate = aggregate.saturating_add(n);
        if aggregate > max_aggregate_codepoints {
            return Err(bad("examples over aggregate size limit"));
        }
        Ok(())
    };
    for item in list.iter() {
        let (input_obj, output_obj, record_id_obj) = if item.is_exact_instance_of::<PyDict>() {
            let dict = exact_dict(&item, "example")?;
            if dict.len() > 3 {
                return Err(bad("example dict has unknown fields"));
            }
            let mut input = None;
            let mut output = None;
            let mut record_id = None;
            for (k, v) in dict.iter() {
                match exact_string(&k, "example field name", MAX_FIELD_NAME_CODEPOINTS)?.as_str() {
                    "input" => input = Some(v),
                    "output" => output = Some(v),
                    "record_id" => record_id = Some(v),
                    _ => return Err(bad("example dict has unknown fields")),
                }
            }
            (
                input.ok_or_else(|| bad("example missing input"))?,
                output.ok_or_else(|| bad("example missing output"))?,
                record_id,
            )
        } else if item.is_exact_instance_of::<PyTuple>() {
            let tuple = item
                .cast::<PyTuple>()
                .map_err(|_| bad("example must be (input, output) or dict"))?;
            if tuple.len() != 2 {
                return Err(bad("example tuple must have exactly 2 items"));
            }
            (tuple.get_item(0)?, tuple.get_item(1)?, None)
        } else {
            return Err(bad("example must be (input, output) or dict"));
        };
        // Input length (codepoints) bounds conversion; core re-checks bytes.
        if !input_obj.is_exact_instance_of::<PyString>() {
            return Err(bad("example input must be an exact str"));
        }
        charge(input_obj.len()?)?;
        let input = exact_string(&input_obj, "example input", max_input_bytes)?;
        let output = output_from(&output_obj, MAX_STRING_CODEPOINTS)?;
        for v in output.values() {
            charge(v.repr_len())?;
        }
        let record_id = match record_id_obj {
            None => None,
            Some(v) if v.is_none() => None,
            Some(v) => Some(exact_string(&v, "record_id", MAX_ID_CODEPOINTS)?),
        };
        examples.push(Example {
            input,
            output,
            label_source: ls,
            record_id,
        });
    }
    Ok(examples)
}

/// Wrapper text: exact str required, but surrogates / over-limit text are
/// a finite-reason miss (never an error before the callback, ZC-D10).
/// Codepoint length is checked before UTF-8 conversion: more codepoints
/// than the byte limit guarantees the byte limit is exceeded.
fn route_input<'a>(obj: &'a Bound<'_, PyAny>, max_input_bytes: usize) -> PyResult<RouteInput<'a>> {
    if !obj.is_exact_instance_of::<PyString>() {
        return Err(bad("text must be an exact str"));
    }
    if obj.len()? > max_input_bytes {
        return Ok(RouteInput::Invalid(ExplainReason::InputOverLimit));
    }
    let s = obj.cast::<PyString>()?;
    match s.to_str() {
        Ok(text) => Ok(RouteInput::Text(text)),
        Err(_) => Ok(RouteInput::Invalid(ExplainReason::InvalidUtf8)),
    }
}

fn decision_to_py<'py>(py: Python<'py>, d: &Decision) -> PyResult<Bound<'py, PyDict>> {
    let dict = PyDict::new(py);
    match d {
        Decision::Hit {
            value,
            rule_id,
            generation,
        } => {
            dict.set_item("kind", "hit")?;
            dict.set_item("value", output_to_py(py, value)?)?;
            dict.set_item("rule_id", rule_id)?;
            dict.set_item("generation", generation)?;
        }
        Decision::Miss { reason } => {
            dict.set_item("kind", "miss")?;
            dict.set_item("reason", reason)?;
        }
    }
    Ok(dict)
}

fn candidate_to_py<'py>(
    py: Python<'py>,
    candidate: &zerocall_core::Candidate,
) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    d.set_item("id", &candidate.id)?;
    d.set_item("digest", &candidate.digest)?;
    d.set_item("rules", candidate.rules.len())?;
    d.set_item("support", candidate.support)?;
    let diagnostics = serde_json::to_string(&candidate.diagnostics)
        .map_err(|e| bad(format!("diagnostics serialization failed: {e}")))?;
    d.set_item("diagnostics_json", diagnostics)?;
    Ok(d)
}

#[pyclass]
struct NativeEngine {
    inner: Engine,
}

#[pymethods]
impl NativeEngine {
    #[new]
    fn new(max_input_bytes: &Bound<'_, PyAny>) -> PyResult<Self> {
        if !max_input_bytes.is_exact_instance_of::<PyInt>() {
            return Err(bad("max_input_bytes must be an exact int"));
        }
        let max_input_bytes = max_input_bytes
            .extract::<usize>()
            .map_err(|_| bad("max_input_bytes out of range"))?;
        let mut policy = Policy::default();
        policy.limits.max_input_bytes = max_input_bytes;
        Ok(NativeEngine {
            inner: Engine::new(policy).map_err(err)?,
        })
    }

    /// Returns the incarnation token for this task registration.
    fn register_task(&self, scope: &Bound<'_, PyAny>, schema: &Bound<'_, PyAny>) -> PyResult<u64> {
        self.inner
            .register_task(scope_from(scope)?, schema_from(schema)?)
            .map_err(err)
    }
    fn set_mode(
        &self,
        scope: &Bound<'_, PyAny>,
        incarnation: &Bound<'_, PyAny>,
        mode: &Bound<'_, PyAny>,
    ) -> PyResult<()> {
        let mode = Mode::parse(&exact_string(mode, "mode", 16)?).map_err(err)?;
        self.inner
            .set_mode(
                &scope_from(scope)?,
                exact_u64(incarnation, "incarnation")?,
                mode,
            )
            .map_err(err)
    }
    fn mode(&self, scope: &Bound<'_, PyAny>, incarnation: &Bound<'_, PyAny>) -> PyResult<String> {
        Ok(self
            .inner
            .mode(&scope_from(scope)?, exact_u64(incarnation, "incarnation")?)
            .map_err(err)?
            .as_str()
            .to_string())
    }
    /// `label_source` is required: no gold (or any) default at the FFI
    /// layer (ZC-D04). Omitting it is a TypeError from the signature.
    fn fit<'py>(
        &self,
        py: Python<'py>,
        scope: &Bound<'_, PyAny>,
        incarnation: &Bound<'_, PyAny>,
        examples: &Bound<'_, PyAny>,
        label_source: &Bound<'_, PyAny>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let limits = &self.inner.policy().limits;
        let batch = examples_from(
            examples,
            label_source,
            limits.max_retained_examples,
            limits.max_retained_bytes,
            limits.max_input_bytes,
        )?;
        let scope = scope_from(scope)?;
        let incarnation = exact_u64(incarnation, "incarnation")?;
        let inner = &self.inner;
        // GIL detach: pure-Rust synthesis, no Python objects cross (D08).
        let candidate = py
            .detach(|| inner.fit(&scope, incarnation, &batch))
            .map_err(err)?;
        candidate_to_py(py, &candidate)
    }
    fn evaluate<'py>(
        &self,
        py: Python<'py>,
        scope: &Bound<'_, PyAny>,
        incarnation: &Bound<'_, PyAny>,
        candidate_id: &Bound<'_, PyAny>,
        holdout: &Bound<'_, PyAny>,
        label_source: &Bound<'_, PyAny>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let limits = &self.inner.policy().limits;
        let batch = examples_from(
            holdout,
            label_source,
            zerocall_core::MAX_HOLDOUT_EXAMPLES,
            zerocall_core::MAX_HOLDOUT_BYTES,
            limits.max_input_bytes,
        )?;
        let scope = scope_from(scope)?;
        let incarnation = exact_u64(incarnation, "incarnation")?;
        let candidate_id = exact_string(candidate_id, "candidate_id", MAX_ID_CODEPOINTS)?;
        let inner = &self.inner;
        let report = py
            .detach(|| inner.evaluate(&scope, incarnation, &candidate_id, &batch))
            .map_err(err)?;
        let json = serde_json::to_string(&report)
            .map_err(|e| bad(format!("report serialization: {e}")))?;
        let d = PyDict::new(py);
        d.set_item("id", &report.id)?;
        d.set_item("candidate_id", &report.candidate_id)?;
        d.set_item("total", report.total)?;
        d.set_item("accepted_correct", report.accepted_correct)?;
        d.set_item("accepted_incorrect", report.accepted_incorrect)?;
        d.set_item("abstained", report.abstained)?;
        d.set_item("meets_default_policy", report.meets_default_policy)?;
        d.set_item("error_upper_bound_95", report.error_upper_bound_95)?;
        d.set_item("json", json)?;
        Ok(d)
    }
    fn approve(
        &self,
        scope: &Bound<'_, PyAny>,
        incarnation: &Bound<'_, PyAny>,
        candidate_id: &Bound<'_, PyAny>,
        report_id: &Bound<'_, PyAny>,
    ) -> PyResult<u64> {
        self.inner
            .approve(
                &scope_from(scope)?,
                exact_u64(incarnation, "incarnation")?,
                &exact_string(candidate_id, "candidate_id", MAX_ID_CODEPOINTS)?,
                &exact_string(report_id, "report_id", MAX_ID_CODEPOINTS)?,
            )
            .map_err(err)
    }
    /// One atomic routing call for the wrapper (ZC-D03). Returns
    /// {action: "hit"|"callback", mode, reason, value?, shadow_value?,
    /// shadow_record, rule_id, generation}. Never raises for stale
    /// handles, cross-task shadow candidates, surrogates or over-limit
    /// text: those are callback decisions with a finite reason.
    fn route<'py>(
        &self,
        py: Python<'py>,
        scope: &Bound<'_, PyAny>,
        incarnation: &Bound<'_, PyAny>,
        shadow_candidate_id: &Bound<'_, PyAny>,
        input: &Bound<'_, PyAny>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let shadow_id = if shadow_candidate_id.is_none() {
            None
        } else {
            Some(exact_string(
                shadow_candidate_id,
                "shadow_candidate_id",
                MAX_ID_CODEPOINTS,
            )?)
        };
        let text = route_input(input, self.inner.policy().limits.max_input_bytes)?;
        let decision = self.inner.route(
            &scope_from(scope)?,
            exact_u64(incarnation, "incarnation")?,
            shadow_id.as_deref(),
            text,
        );
        let d = PyDict::new(py);
        d.set_item("action", if decision.is_hit() { "hit" } else { "callback" })?;
        d.set_item("mode", decision.mode.as_str())?;
        d.set_item("reason", decision.reason.as_str())?;
        d.set_item(
            "value",
            match &decision.value {
                Some(v) => output_to_py(py, v)?.into_any(),
                None => py.None().into_bound(py),
            },
        )?;
        d.set_item(
            "shadow_value",
            match &decision.shadow_value {
                Some(v) => output_to_py(py, v)?.into_any(),
                None => py.None().into_bound(py),
            },
        )?;
        d.set_item("shadow_record", decision.shadow_record)?;
        d.set_item("rule_id", decision.rule_id)?;
        d.set_item("generation", decision.generation)?;
        Ok(d)
    }
    fn decide<'py>(
        &self,
        py: Python<'py>,
        scope: &Bound<'_, PyAny>,
        incarnation: &Bound<'_, PyAny>,
        input: &Bound<'_, PyAny>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let scope = scope_from(scope)?;
        let incarnation = exact_u64(incarnation, "incarnation")?;
        match route_input(input, self.inner.policy().limits.max_input_bytes)? {
            RouteInput::Text(text) => {
                decision_to_py(py, &self.inner.decide(&scope, incarnation, text))
            }
            RouteInput::Invalid(reason) => decision_to_py(py, &Decision::miss(reason.as_str())),
        }
    }
    fn explain<'py>(
        &self,
        py: Python<'py>,
        scope: &Bound<'_, PyAny>,
        incarnation: &Bound<'_, PyAny>,
        input: &Bound<'_, PyAny>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let scope = scope_from(scope)?;
        let incarnation = exact_u64(incarnation, "incarnation")?;
        match route_input(input, self.inner.policy().limits.max_input_bytes)? {
            RouteInput::Text(text) => {
                let e = self.inner.explain(&scope, incarnation, text);
                let d = decision_to_py(py, &e.decision)?;
                d.set_item("reason_code", e.reason.as_str())?;
                d.set_item("rule_id", e.rule_id)?;
                d.set_item("rule_version", e.rule_version)?;
                d.set_item("candidate_digest", e.candidate_digest)?;
                d.set_item("generation", e.generation)?;
                Ok(d)
            }
            RouteInput::Invalid(reason) => {
                let d = decision_to_py(py, &Decision::miss(reason.as_str()))?;
                d.set_item("reason_code", reason.as_str())?;
                d.set_item("rule_id", py.None())?;
                d.set_item("rule_version", py.None())?;
                d.set_item("candidate_digest", py.None())?;
                d.set_item("generation", py.None())?;
                Ok(d)
            }
        }
    }
    fn shadow_decide<'py>(
        &self,
        py: Python<'py>,
        scope: &Bound<'_, PyAny>,
        incarnation: &Bound<'_, PyAny>,
        candidate_id: &Bound<'_, PyAny>,
        input: &Bound<'_, PyAny>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let scope = scope_from(scope)?;
        let incarnation = exact_u64(incarnation, "incarnation")?;
        let candidate_id = exact_string(candidate_id, "candidate_id", MAX_ID_CODEPOINTS)?;
        match route_input(input, self.inner.policy().limits.max_input_bytes)? {
            RouteInput::Text(text) => {
                let d = self
                    .inner
                    .shadow_decide(&scope, incarnation, &candidate_id, text)
                    .map_err(err)?;
                decision_to_py(py, &d)
            }
            RouteInput::Invalid(reason) => decision_to_py(py, &Decision::miss(reason.as_str())),
        }
    }
    fn record_shadow(
        &self,
        scope: &Bound<'_, PyAny>,
        incarnation: &Bound<'_, PyAny>,
        local: &Bound<'_, PyAny>,
        actual: &Bound<'_, PyAny>,
    ) -> PyResult<()> {
        let max = MAX_STRING_CODEPOINTS;
        let local_out = if local.is_none() {
            None
        } else {
            Some(output_from(local, max)?)
        };
        self.inner
            .record_shadow(
                &scope_from(scope)?,
                exact_u64(incarnation, "incarnation")?,
                local_out.as_ref(),
                &output_from(actual, max)?,
            )
            .map_err(err)
    }
    fn record_shadow_invalid(
        &self,
        scope: &Bound<'_, PyAny>,
        incarnation: &Bound<'_, PyAny>,
    ) -> PyResult<()> {
        self.inner
            .record_shadow_invalid(&scope_from(scope)?, exact_u64(incarnation, "incarnation")?)
            .map_err(err)
    }
    fn engage_kill_switch(&self) -> PyResult<()> {
        self.inner.engage_kill_switch().map_err(err)
    }
    fn release_kill_switch(&self) {
        self.inner.release_kill_switch()
    }
    fn kill_switch_engaged(&self) -> bool {
        self.inner.kill_switch_engaged()
    }
    fn observe(
        &self,
        scope: &Bound<'_, PyAny>,
        incarnation: &Bound<'_, PyAny>,
        input: &Bound<'_, PyAny>,
        output: &Bound<'_, PyAny>,
        retain: &Bound<'_, PyAny>,
    ) -> PyResult<usize> {
        let limits = &self.inner.policy().limits;
        // Length checked before conversion; surrogates are a typed
        // bookkeeping error (the wrapper swallows it after the callback).
        let text = exact_string(input, "input", limits.max_input_bytes)?;
        let out = if output.is_none() {
            None
        } else {
            Some(output_from(output, MAX_STRING_CODEPOINTS)?)
        };
        self.inner
            .observe(
                &scope_from(scope)?,
                exact_u64(incarnation, "incarnation")?,
                &text,
                out,
                exact_bool(retain, "retain")?,
            )
            .map_err(err)
    }
    fn disable(&self, scope: &Bound<'_, PyAny>, incarnation: &Bound<'_, PyAny>) -> PyResult<()> {
        self.inner
            .disable(&scope_from(scope)?, exact_u64(incarnation, "incarnation")?)
            .map_err(err)
    }
    fn rollback(&self, scope: &Bound<'_, PyAny>, incarnation: &Bound<'_, PyAny>) -> PyResult<u64> {
        self.inner
            .rollback(&scope_from(scope)?, exact_u64(incarnation, "incarnation")?)
            .map_err(err)
    }
    fn clear(&self, scope: &Bound<'_, PyAny>, incarnation: &Bound<'_, PyAny>) -> PyResult<()> {
        self.inner
            .clear(&scope_from(scope)?, exact_u64(incarnation, "incarnation")?)
            .map_err(err)
    }
    fn stats<'py>(
        &self,
        py: Python<'py>,
        scope: &Bound<'_, PyAny>,
        incarnation: &Bound<'_, PyAny>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let stats = self
            .inner
            .stats(&scope_from(scope)?, exact_u64(incarnation, "incarnation")?)
            .map_err(err)?;
        let json =
            serde_json::to_string(&stats).map_err(|e| bad(format!("stats serialization: {e}")))?;
        let d = PyDict::new(py);
        d.set_item("json", json)?;
        Ok(d)
    }
    fn export_candidate(
        &self,
        scope: &Bound<'_, PyAny>,
        incarnation: &Bound<'_, PyAny>,
        candidate_id: &Bound<'_, PyAny>,
    ) -> PyResult<String> {
        self.inner
            .export_candidate(
                &scope_from(scope)?,
                exact_u64(incarnation, "incarnation")?,
                &exact_string(candidate_id, "candidate_id", MAX_ID_CODEPOINTS)?,
            )
            .map_err(err)
    }
    fn import_artifact<'py>(
        &self,
        py: Python<'py>,
        scope: &Bound<'_, PyAny>,
        incarnation: &Bound<'_, PyAny>,
        artifact: &Bound<'_, PyAny>,
    ) -> PyResult<Bound<'py, PyDict>> {
        // Codepoint length checked against the artifact byte limit
        // before conversion allocates (bytes >= codepoints).
        let artifact = exact_string(
            artifact,
            "artifact",
            self.inner.policy().limits.max_artifact_bytes,
        )?;
        let scope = scope_from(scope)?;
        let incarnation = exact_u64(incarnation, "incarnation")?;
        let inner = &self.inner;
        let candidate = py
            .detach(|| inner.import_artifact(&scope, incarnation, &artifact))
            .map_err(err)?;
        candidate_to_py(py, &candidate)
    }
}

#[pymodule]
fn _native(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<NativeEngine>()?;
    Ok(())
}
