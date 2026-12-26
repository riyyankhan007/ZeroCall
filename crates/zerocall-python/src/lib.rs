//! PyO3 FFI adapter only: conversion between Python objects and zerocall-core.
//! All engine logic lives in zerocall-core.
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList};
use std::collections::BTreeMap;
use zerocall_core::types::{Example, FieldType, LabelSource, Mode, Output, Schema, Scope, Value};
use zerocall_core::{Decision, Engine, Policy};

fn err(e: zerocall_core::Error) -> PyErr {
    PyValueError::new_err(e.to_string())
}

fn scope_from(d: &Bound<'_, PyDict>) -> PyResult<Scope> {
    let get = |k: &str| -> PyResult<String> {
        d.get_item(k)?
            .and_then(|v| v.extract::<String>().ok())
            .ok_or_else(|| PyValueError::new_err(format!("scope missing {k}")))
    };
    let opt = |k: &str| -> PyResult<String> {
        match d.get_item(k)? {
            None => Ok("1".to_string()),
            Some(v) => v
                .extract::<String>()
                .map_err(|_| PyValueError::new_err(format!("scope {k} must be a string"))),
        }
    };
    Ok(Scope {
        namespace: get("namespace")?,
        name: get("name")?,
        version: get("version")?,
        schema_version: opt("schema_version")?,
        policy_revision: opt("policy_revision")?,
    })
}

fn schema_from(d: &Bound<'_, PyDict>) -> PyResult<Schema> {
    let mut fields = Vec::new();
    for (k, v) in d.iter() {
        let name: String = k.extract()?;
        let ty: String = v.extract()?;
        let ty = match ty.as_str() {
            "string" => FieldType::String,
            "int" => FieldType::Int,
            _ => return Err(PyValueError::new_err(format!("unknown field type {ty}"))),
        };
        fields.push((name, ty));
    }
    Schema::new(fields).map_err(err)
}

fn output_from(d: &Bound<'_, PyDict>) -> PyResult<Output> {
    let mut out = BTreeMap::new();
    for (k, v) in d.iter() {
        let name: String = k.extract()?;
        // bool is not int: reject before int extraction.
        if v.is_instance_of::<pyo3::types::PyBool>() {
            return Err(PyValueError::new_err(format!(
                "field {name}: bool is not int"
            )));
        }
        if let Ok(s) = v.extract::<String>() {
            out.insert(name, Value::String(s));
        } else if let Ok(i) = v.extract::<i64>() {
            out.insert(name, Value::Int(i));
        } else {
            return Err(PyValueError::new_err(format!(
                "field {name}: only string/int supported"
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

fn examples_from(list: &Bound<'_, PyList>, label_source: &str) -> PyResult<Vec<Example>> {
    let ls = LabelSource::parse(label_source).map_err(err)?;
    let mut examples = Vec::new();
    for item in list.iter() {
        // (input, output) tuple or {"input":..., "output":..., "record_id":...}
        if let Ok(dict) = item.cast::<PyDict>() {
            let input: String = dict
                .get_item("input")?
                .ok_or_else(|| PyValueError::new_err("example missing input"))?
                .extract()?;
            let output_dict = dict
                .get_item("output")?
                .ok_or_else(|| PyValueError::new_err("example missing output"))?;
            let output = output_from(
                output_dict
                    .cast::<PyDict>()
                    .map_err(|_| PyValueError::new_err("example output must be dict"))?,
            )?;
            let record_id = dict
                .get_item("record_id")?
                .and_then(|v| v.extract::<String>().ok());
            examples.push(Example {
                input,
                output,
                label_source: ls,
                record_id,
            });
        } else {
            let tuple: (String, Bound<'_, PyDict>) = item
                .extract()
                .map_err(|_| PyValueError::new_err("example must be (input, output) or dict"))?;
            examples.push(Example {
                input: tuple.0,
                output: output_from(&tuple.1)?,
                label_source: ls,
                record_id: None,
            });
        }
    }
    Ok(examples)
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

#[pyclass]
struct NativeEngine {
    inner: Engine,
}

#[pymethods]
impl NativeEngine {
    #[new]
    #[pyo3(signature = (max_input_bytes=65536))]
    fn new(max_input_bytes: usize) -> PyResult<Self> {
        let mut policy = Policy::default();
        policy.limits.max_input_bytes = max_input_bytes;
        Ok(NativeEngine {
            inner: Engine::new(policy).map_err(err)?,
        })
    }
    fn register_task(&self, scope: &Bound<'_, PyDict>, schema: &Bound<'_, PyDict>) -> PyResult<()> {
        self.inner
            .register_task(scope_from(scope)?, schema_from(schema)?)
            .map_err(err)
    }
    fn set_mode(&self, scope: &Bound<'_, PyDict>, mode: &str) -> PyResult<()> {
        self.inner
            .set_mode(&scope_from(scope)?, Mode::parse(mode).map_err(err)?)
            .map_err(err)
    }
    #[pyo3(signature = (scope, examples, label_source="teacher"))]
    fn fit<'py>(
        &self,
        py: Python<'py>,
        scope: &Bound<'_, PyDict>,
        examples: &Bound<'_, PyList>,
        label_source: &str,
    ) -> PyResult<Bound<'py, PyDict>> {
        let candidate = self
            .inner
            .fit(&scope_from(scope)?, &examples_from(examples, label_source)?)
            .map_err(err)?;
        let d = PyDict::new(py);
        d.set_item("id", &candidate.id)?;
        d.set_item("digest", &candidate.digest)?;
        d.set_item("rules", candidate.rules.len())?;
        d.set_item("support", candidate.support)?;
        d.set_item(
            "diagnostics_json",
            serde_json::to_string(&candidate.diagnostics).unwrap_or_else(|_| "{}".into()),
        )?;
        Ok(d)
    }
    #[pyo3(signature = (scope, candidate_id, holdout, label_source="teacher"))]
    fn evaluate<'py>(
        &self,
        py: Python<'py>,
        scope: &Bound<'_, PyDict>,
        candidate_id: &str,
        holdout: &Bound<'_, PyList>,
        label_source: &str,
    ) -> PyResult<Bound<'py, PyDict>> {
        let report = self
            .inner
            .evaluate(
                &scope_from(scope)?,
                candidate_id,
                &examples_from(holdout, label_source)?,
            )
            .map_err(err)?;
        let json =
            serde_json::to_string(&report).map_err(|e| PyValueError::new_err(e.to_string()))?;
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
        scope: &Bound<'_, PyDict>,
        candidate_id: &str,
        report_id: &str,
    ) -> PyResult<u64> {
        self.inner
            .approve(&scope_from(scope)?, candidate_id, report_id)
            .map_err(err)
    }
    fn decide<'py>(
        &self,
        py: Python<'py>,
        scope: &Bound<'_, PyDict>,
        input: &str,
    ) -> PyResult<Bound<'py, PyDict>> {
        decision_to_py(py, &self.inner.decide(&scope_from(scope)?, input))
    }
    fn shadow_decide<'py>(
        &self,
        py: Python<'py>,
        scope: &Bound<'_, PyDict>,
        candidate_id: &str,
        input: &str,
    ) -> PyResult<Bound<'py, PyDict>> {
        let d = self
            .inner
            .shadow_decide(&scope_from(scope)?, candidate_id, input)
            .map_err(err)?;
        decision_to_py(py, &d)
    }
    fn record_shadow(
        &self,
        scope: &Bound<'_, PyDict>,
        local: Option<&Bound<'_, PyDict>>,
        actual: &Bound<'_, PyDict>,
    ) -> PyResult<()> {
        let local_out = match local {
            Some(d) => Some(output_from(d)?),
            None => None,
        };
        self.inner
            .record_shadow(
                &scope_from(scope)?,
                local_out.as_ref(),
                &output_from(actual)?,
            )
            .map_err(err)
    }
    #[pyo3(signature = (scope, input, output=None, retain=false))]
    fn observe(
        &self,
        scope: &Bound<'_, PyDict>,
        input: &str,
        output: Option<&Bound<'_, PyDict>>,
        retain: bool,
    ) -> PyResult<usize> {
        let out = match output {
            Some(d) => Some(output_from(d)?),
            None => None,
        };
        self.inner
            .observe(&scope_from(scope)?, input, out, retain)
            .map_err(err)
    }
    fn disable(&self, scope: &Bound<'_, PyDict>) -> PyResult<()> {
        self.inner.disable(&scope_from(scope)?).map_err(err)
    }
    fn rollback(&self, scope: &Bound<'_, PyDict>) -> PyResult<u64> {
        self.inner.rollback(&scope_from(scope)?).map_err(err)
    }
    fn clear(&self, scope: &Bound<'_, PyDict>) -> PyResult<()> {
        self.inner.clear(&scope_from(scope)?).map_err(err)
    }
    fn stats<'py>(
        &self,
        py: Python<'py>,
        scope: &Bound<'_, PyDict>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let stats = self.inner.stats(&scope_from(scope)?).map_err(err)?;
        let json =
            serde_json::to_string(&stats).map_err(|e| PyValueError::new_err(e.to_string()))?;
        let d = PyDict::new(py);
        d.set_item("json", json)?;
        Ok(d)
    }
    fn export_candidate(&self, scope: &Bound<'_, PyDict>, candidate_id: &str) -> PyResult<String> {
        self.inner
            .export_candidate(&scope_from(scope)?, candidate_id)
            .map_err(err)
    }
    fn import_artifact<'py>(
        &self,
        py: Python<'py>,
        scope: &Bound<'_, PyDict>,
        artifact: &str,
    ) -> PyResult<Bound<'py, PyDict>> {
        let candidate = self
            .inner
            .import_artifact(&scope_from(scope)?, artifact)
            .map_err(err)?;
        let d = PyDict::new(py);
        d.set_item("id", &candidate.id)?;
        d.set_item("digest", &candidate.digest)?;
        d.set_item("rules", candidate.rules.len())?;
        d.set_item("support", candidate.support)?;
        d.set_item(
            "diagnostics_json",
            serde_json::to_string(&candidate.diagnostics).unwrap_or_else(|_| "{}".into()),
        )?;
        Ok(d)
    }
    fn mode(&self, scope: &Bound<'_, PyDict>) -> PyResult<String> {
        Ok(self
            .inner
            .mode(&scope_from(scope)?)
            .map_err(err)?
            .as_str()
            .to_string())
    }
    fn explain<'py>(
        &self,
        py: Python<'py>,
        scope: &Bound<'_, PyDict>,
        input: &str,
    ) -> PyResult<Bound<'py, PyDict>> {
        let e = self.inner.explain(&scope_from(scope)?, input);
        let d = decision_to_py(py, &e.decision)?;
        d.set_item("reason_code", e.reason.as_str())?;
        d.set_item("rule_id", e.rule_id)?;
        d.set_item("rule_version", e.rule_version)?;
        d.set_item("candidate_digest", e.candidate_digest)?;
        d.set_item("generation", e.generation)?;
        Ok(d)
    }
}

#[pymodule]
fn _native(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<NativeEngine>()?;
    Ok(())
}
