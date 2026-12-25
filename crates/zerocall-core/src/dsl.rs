use crate::types::{FieldType, Schema, Scope};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const GRAMMAR_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Candidate {
    pub id: String,
    pub digest: String,
    pub scope: Scope,
    pub schema: Schema,
    pub rules: Vec<Rule>,
    pub state: CandidateState,
    /// Training inputs (internal; used only for holdout-overlap rejection, never exported).
    #[serde(skip)]
    pub train_inputs: Vec<String>,
    pub support: usize,
}

#[derive(Debug, Clone)]
pub struct RuleSet {
    pub generation: u64,
    pub candidate_id: String,
    pub digest: String,
    pub rules: Vec<Rule>,
}

pub fn sha256_hex(data: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(data);
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

pub fn candidate_digest(scope: &Scope, schema: &Schema, rules: &[Rule]) -> String {
    let payload = serde_json::json!({"scope": scope, "schema": schema, "rules": rules, "grammar": GRAMMAR_VERSION});
    sha256_hex(payload.to_string().as_bytes())
}
pub fn rule_id(segments: &[Segment]) -> String {
    let payload = serde_json::to_string(segments).unwrap_or_default();
    format!("rule-{}", &sha256_hex(payload.as_bytes())[..12])
}
