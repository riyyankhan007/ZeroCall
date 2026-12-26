use crate::types::{FieldType, Result, Schema, Scope, invalid};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

pub const GRAMMAR_VERSION: u32 = 1;

/// Artifact format version. v2 added mandatory train-input hashes (below).
/// v1 artifacts carry no training provenance, so holdout/train leakage is
/// *unknown* for them; they are rejected at import (fail closed) rather
/// than imported into a state that can never be evaluated or approved.
pub const ARTIFACT_VERSION: u32 = 2;

/// A genuine candidate is synthesized from >= 3 distinct training inputs,
/// so a provenance set smaller than this cannot be genuine: stripping the
/// hashes from an exported artifact (even with a recomputed digest) fails.
pub const MIN_TRAIN_INPUT_HASHES: usize = 3;
/// Hard bound on provenance size, aligned with the policy ceiling for
/// retained training examples. Export never truncates the set to fit: a
/// truncated set would silently re-open the leakage hole, so an artifact
/// that does not fit the byte limit fails to export instead.
pub const MAX_TRAIN_INPUT_HASHES: usize = 100_000;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Segment {
    Literal {
        text: String,
    },
    Capture {
        field: String,
        #[serde(rename = "type")]
        ty: FieldType,
        max_bytes: usize,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub id: String,
    pub grammar_version: u32,
    pub segments: Vec<Segment>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CandidateState {
    Candidate,
    Validated,
    Approved,
    Rejected,
    Disabled,
}

/// Privacy-safe structured learning diagnostics: counts and stable reason
/// codes only, never training content. Derived at fit time; not part of
/// candidate identity/digest and not exported in artifacts (imported
/// candidates report `known: false` instead of invented numbers).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct LearningDiagnostics {
    pub known: bool,
    pub total_records: usize,
    pub distinct_records: usize,
    pub supported_records: usize,
    pub unsupported_records: usize,
    pub training_coverage_percent: f64,
    pub candidate_rules: usize,
    pub rejected_rules: usize,
    /// Stable machine-readable reason code -> distinct record count.
    pub unsupported_reasons: BTreeMap<String, usize>,
    pub per_rule_support: BTreeMap<String, usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Candidate {
    pub id: String,
    pub digest: String,
    pub scope: Scope,
    pub schema: Schema,
    pub rules: Vec<Rule>,
    pub state: CandidateState,
    /// SHA-256 hashes (hex, sorted, unique) of *every* distinct training
    /// input presented to `fit`, including inputs that did not support the
    /// surviving rules: the learner saw them, so a gold holdout containing
    /// any of them is leaked, not independent. Hashes only — raw training
    /// inputs are never retained on the candidate or exported. Note that a
    /// hash of a low-entropy input is dictionary-attackable; the domain
    /// separation and scope binding in `train_input_hash` prevent
    /// cross-scope/cross-protocol correlation but cannot add entropy.
    pub train_input_hashes: Vec<String>,
    pub support: usize,
    #[serde(default, skip_serializing)]
    pub diagnostics: LearningDiagnostics,
}

impl Candidate {
    /// Identity/provenance integrity: scope and schema are valid, the
    /// train-hash set is canonical, the digest recomputes over scope +
    /// schema + rules + train hashes, and the id is derived from the
    /// digest. Evaluation, approval and export all require this, so a
    /// candidate whose provenance was removed or altered (or fabricated
    /// inconsistently) can neither gather evidence nor serve.
    pub fn validate_identity(&self) -> Result<()> {
        self.scope.validate()?;
        self.schema.validate()?;
        validate_train_input_hashes(&self.train_input_hashes)?;
        if self.support > self.train_input_hashes.len() {
            return invalid("candidate support exceeds train-input provenance");
        }
        if candidate_digest(
            &self.scope,
            &self.schema,
            &self.rules,
            &self.train_input_hashes,
        ) != self.digest
        {
            return invalid("candidate digest does not match its contents");
        }
        if self.id != candidate_id(&self.digest) {
            return invalid("candidate id is not derived from its digest");
        }
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub struct RuleSet {
    pub generation: u64,
    pub candidate_id: String,
    pub digest: String,
    pub rules: Vec<Rule>,
}

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

pub fn sha256_hex(data: &[u8]) -> String {
    hex_encode(&Sha256::digest(data))
}

/// Streaming domain-separated digest builder. Every field is length-prefixed,
/// so field boundaries can never be shifted to alias a different encoding
/// (no separator ambiguity, no JSON-serialization failure mode).
pub(crate) struct DigestBuilder {
    hasher: Sha256,
}

impl DigestBuilder {
    pub(crate) fn new(domain: &str) -> Self {
        let mut b = DigestBuilder {
            hasher: Sha256::new(),
        };
        b.field(domain.as_bytes());
        b
    }
    pub(crate) fn field(&mut self, bytes: &[u8]) -> &mut Self {
        self.hasher.update((bytes.len() as u64).to_be_bytes());
        self.hasher.update(bytes);
        self
    }
    pub(crate) fn str_field(&mut self, s: &str) -> &mut Self {
        self.field(s.as_bytes())
    }
    pub(crate) fn u64_field(&mut self, v: u64) -> &mut Self {
        self.field(&v.to_be_bytes())
    }
    pub(crate) fn usize_field(&mut self, v: usize) -> &mut Self {
        self.u64_field(v as u64)
    }
    pub(crate) fn finish_hex(self) -> String {
        hex_encode(&self.hasher.finalize())
    }
}

fn encode_scope(b: &mut DigestBuilder, scope: &Scope) {
    b.str_field(&scope.namespace)
        .str_field(&scope.name)
        .str_field(&scope.version)
        .str_field(&scope.schema_version)
        .str_field(&scope.policy_revision);
}

fn encode_field_type(b: &mut DigestBuilder, ty: FieldType) {
    b.str_field(match ty {
        FieldType::String => "string",
        FieldType::Int => "int",
    });
}

fn encode_segments(b: &mut DigestBuilder, segments: &[Segment]) {
    b.usize_field(segments.len());
    for seg in segments {
        match seg {
            Segment::Literal { text } => {
                b.str_field("literal").str_field(text);
            }
            Segment::Capture {
                field,
                ty,
                max_bytes,
            } => {
                b.str_field("capture").str_field(field);
                encode_field_type(b, *ty);
                b.usize_field(*max_bytes);
            }
        }
    }
}

/// Hash of one training input, bound to the candidate's scope. The same
/// input trained under a different scope hashes differently, so exported
/// provenance cannot be correlated across tenants.
pub fn train_input_hash(scope: &Scope, input: &str) -> String {
    let mut b = DigestBuilder::new("zerocall/train-input/v1");
    encode_scope(&mut b, scope);
    b.str_field(input);
    b.finish_hex()
}

/// Canonical provenance set: 3..=100_000 hashes, each 64 lowercase hex
/// chars, strictly increasing (sorted and unique). Anything else —
/// missing, empty, truncated, duplicated, reordered, malformed — is
/// rejected; leakage must never be "unknown" for an evaluable candidate.
pub fn validate_train_input_hashes(hashes: &[String]) -> Result<()> {
    if hashes.len() < MIN_TRAIN_INPUT_HASHES || hashes.len() > MAX_TRAIN_INPUT_HASHES {
        return invalid("train-input hash count out of range");
    }
    let mut prev: Option<&str> = None;
    for h in hashes {
        if h.len() != 64
            || !h
                .bytes()
                .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
        {
            return invalid("train-input hash is not 64 lowercase hex chars");
        }
        if let Some(p) = prev
            && p >= h.as_str()
        {
            return invalid("train-input hashes are not sorted and unique");
        }
        prev = Some(h);
    }
    Ok(())
}

/// Candidate identity digest. Covers scope, schema, rules *and* the
/// train-input hash set: the same rules trained on different inputs are a
/// different candidate with different leakage obligations, and removing or
/// altering provenance changes the digest. (The digest is unkeyed — it
/// detects tampering, it does not authenticate the producer. A producer
/// who fabricates a provenance set wholesale is indistinguishable from a
/// genuine one; fresh independent gold evidence remains the gate.)
pub fn candidate_digest(
    scope: &Scope,
    schema: &Schema,
    rules: &[Rule],
    train_input_hashes: &[String],
) -> String {
    let mut b = DigestBuilder::new("zerocall/candidate/v2");
    encode_scope(&mut b, scope);
    b.usize_field(schema.fields.len());
    for f in &schema.fields {
        b.str_field(&f.name);
        encode_field_type(&mut b, f.ty);
    }
    b.usize_field(rules.len());
    for rule in rules {
        b.str_field(&rule.id).u64_field(rule.grammar_version as u64);
        encode_segments(&mut b, &rule.segments);
    }
    b.usize_field(train_input_hashes.len());
    for h in train_input_hashes {
        b.str_field(h);
    }
    b.finish_hex()
}

/// 128 bits of digest: a 48-bit prefix is grindable for id collisions
/// (birthday bound ~2^24); 128 bits is not, at any feasible scale.
pub fn candidate_id(digest: &str) -> String {
    format!("cand-{}", &digest[..digest.len().min(32)])
}

pub fn rule_id(segments: &[Segment]) -> String {
    let mut b = DigestBuilder::new("zerocall/rule/v2");
    encode_segments(&mut b, segments);
    format!("rule-{}", &b.finish_hex()[..32])
}
