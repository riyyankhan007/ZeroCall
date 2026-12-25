//! Opt-in versioned artifact export/import: registry::Engine::export_candidate / import_artifact.
//! Imported artifacts are untrusted and always inactive pending fresh gold evaluation + approval.
//!
//! Artifact format v2 (JSON, strict):
//! `{artifact_version: 2, grammar_version, scope, schema, rules,
//!   train_input_hashes, digest}` — exactly these keys, no duplicates
//! anywhere, no unknown fields at any level. `train_input_hashes` is the
//! candidate's sorted train-input provenance (hashes only, never raw
//! inputs) and is covered by `digest`, so removing or altering it is
//! tamper-evident. v1 artifacts (no provenance, leakage unknown) are
//! rejected: re-export from the fitting engine instead.

use crate::types::{Error, Result};
use serde::de::{self, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer};
use std::collections::HashSet;
use std::fmt;

/// Genuine artifacts nest ~6 deep (object > rules > rule > segments >
/// segment). Cap far above that, far below any stack risk.
const MAX_JSON_DEPTH: usize = 64;

/// Reject pathological nesting before the recursive parser sees it.
/// String contents (including escaped quotes/brackets) are skipped.
fn check_json_depth(s: &str) -> Result<()> {
    let bytes = s.as_bytes();
    let mut depth = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    for &b in bytes {
        if in_string {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_string = false;
            }
            continue;
        }
        match b {
            b'"' => in_string = true,
            b'{' | b'[' => {
                depth += 1;
                if depth > MAX_JSON_DEPTH {
                    return Err(Error::Invalid("artifact JSON nested too deep".into()));
                }
            }
            b'}' | b']' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    Ok(())
}

/// `serde_json::Value` that rejects duplicate object keys at every level.
/// Plain `Value` parsing is last-key-wins, which would let an artifact
/// carry two different values for e.g. `digest`/`rules` and mean different
/// things to different parsers (parser differential). Keys are compared
/// after JSON string decoding, so `"digest"` vs `"dig\u0065st"` collide.
struct StrictValue(serde_json::Value);

impl<'de> Deserialize<'de> for StrictValue {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = StrictValue;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("any JSON value without duplicate object keys")
            }
            fn visit_bool<E: de::Error>(self, v: bool) -> std::result::Result<StrictValue, E> {
                Ok(StrictValue(serde_json::Value::Bool(v)))
            }
            fn visit_i64<E: de::Error>(self, v: i64) -> std::result::Result<StrictValue, E> {
                Ok(StrictValue(serde_json::Value::Number(v.into())))
            }
            fn visit_u64<E: de::Error>(self, v: u64) -> std::result::Result<StrictValue, E> {
                Ok(StrictValue(serde_json::Value::Number(v.into())))
            }
            fn visit_f64<E: de::Error>(self, v: f64) -> std::result::Result<StrictValue, E> {
                serde_json::Number::from_f64(v)
                    .map(|n| StrictValue(serde_json::Value::Number(n)))
                    .ok_or_else(|| de::Error::custom("non-finite number"))
            }
            fn visit_str<E: de::Error>(self, v: &str) -> std::result::Result<StrictValue, E> {
                Ok(StrictValue(serde_json::Value::String(v.to_string())))
            }
            fn visit_string<E: de::Error>(self, v: String) -> std::result::Result<StrictValue, E> {
                Ok(StrictValue(serde_json::Value::String(v)))
            }
            fn visit_unit<E: de::Error>(self) -> std::result::Result<StrictValue, E> {
                Ok(StrictValue(serde_json::Value::Null))
            }
            fn visit_seq<A: SeqAccess<'de>>(
                self,
                mut seq: A,
            ) -> std::result::Result<StrictValue, A::Error> {
                let mut items = Vec::new();
                while let Some(StrictValue(item)) = seq.next_element()? {
                    items.push(item);
                }
                Ok(StrictValue(serde_json::Value::Array(items)))
            }
            fn visit_map<A: MapAccess<'de>>(
                self,
                mut map: A,
            ) -> std::result::Result<StrictValue, A::Error> {
                let mut obj = serde_json::Map::new();
                let mut seen: HashSet<String> = HashSet::new();
                while let Some(key) = map.next_key::<String>()? {
                    if !seen.insert(key.clone()) {
                        return Err(de::Error::custom("duplicate object key in artifact"));
                    }
                    let StrictValue(value) = map.next_value()?;
                    obj.insert(key, value);
                }
                Ok(StrictValue(serde_json::Value::Object(obj)))
            }
        }
        deserializer.deserialize_any(V)
    }
}

/// Parse an artifact with strict duplicate-key and nesting rules. Size
/// capping is the caller's job (done before this is called).
pub(crate) fn parse_artifact_json(artifact: &str) -> Result<serde_json::Value> {
    check_json_depth(artifact)?;
    let StrictValue(v) = serde_json::from_str(artifact)
        .map_err(|e| Error::Invalid(format!("malformed artifact: {e}")))?;
    Ok(v)
}

/// Exact key-set check for one JSON object level of the artifact. The
/// digest covers only the parsed structs, so any extra/missing field at
/// any level would otherwise be unauthenticated data riding along (or a
/// silently defaulted field, e.g. a missing `schema_version`).
pub(crate) fn require_exact_keys(
    value: &serde_json::Value,
    keys: &[&str],
    what: &str,
) -> Result<()> {
    let obj = value
        .as_object()
        .ok_or_else(|| Error::Invalid(format!("artifact {what} must be a JSON object")))?;
    if obj.len() != keys.len() || !obj.keys().all(|k| keys.contains(&k.as_str())) {
        return Err(Error::Invalid(format!(
            "artifact {what} has missing or unknown fields"
        )));
    }
    Ok(())
}
