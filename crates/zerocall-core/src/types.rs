use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    Invalid(String),
    Insufficient(String),
    NotFound(String),
    Policy(String),
    Limit(String),
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Invalid(m) => write!(f, "invalid: {m}"),
            Error::Insufficient(m) => write!(f, "insufficient evidence: {m}"),
            Error::NotFound(m) => write!(f, "not found: {m}"),
            Error::Policy(m) => write!(f, "policy: {m}"),
            Error::Limit(m) => write!(f, "limit exceeded: {m}"),
        }
    }
}
impl std::error::Error for Error {}
pub type Result<T> = std::result::Result<T, Error>;
pub fn invalid<T>(m: impl Into<String>) -> Result<T> {
    Err(Error::Invalid(m.into()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FieldType {
    String,
    Int,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Field {
    pub name: String,
    #[serde(rename = "type")]
    pub ty: FieldType,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Schema {
    pub fields: Vec<Field>,
}
impl Schema {
    pub fn new(fields: Vec<(String, FieldType)>) -> Result<Self> {
        let s = Schema {
            fields: fields
                .into_iter()
                .map(|(name, ty)| Field { name, ty })
                .collect(),
        };
        s.validate()?;
        Ok(s)
    }
    pub fn validate(&self) -> Result<()> {
        if self.fields.is_empty() || self.fields.len() > 16 {
            return invalid("schema must have 1..=16 fields");
        }
        let mut seen = std::collections::HashSet::new();
        for f in &self.fields {
            let first_ok =
                matches!(f.name.chars().next(), Some(c) if c.is_ascii_lowercase() || c == '_');
            if !first_ok
                || f.name.len() > 64
                || !f
                    .name
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
            {
                return invalid("bad field name");
            }
            if !seen.insert(&f.name) {
                return invalid("duplicate field");
            }
        }
        Ok(())
    }
    pub fn field_type(&self, name: &str) -> Option<FieldType> {
        self.fields.iter().find(|f| f.name == name).map(|f| f.ty)
    }
    pub fn validate_output(&self, out: &Output) -> Result<()> {
        if out.len() != self.fields.len() {
            return invalid("output must have exactly schema fields");
        }
        for f in &self.fields {
            match (f.ty, out.get(&f.name)) {
                (FieldType::String, Some(Value::String(_))) => {}
                (FieldType::Int, Some(Value::Int(_))) => {}
                _ => return invalid("output field missing or wrong type"),
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Value {
    String(String),
    Int(i64),
}
impl Value {
    /// Length of `repr()` without allocating it (byte accounting over
    /// caller-supplied outputs must not clone every string).
    pub fn repr_len(&self) -> usize {
        match self {
            Value::String(s) => s.len(),
            Value::Int(i) => {
                let mut n = i.unsigned_abs();
                let mut digits = 1;
                while n >= 10 {
                    n /= 10;
                    digits += 1;
                }
                digits + usize::from(*i < 0)
            }
        }
    }
    pub fn repr(&self) -> String {
        match self {
            Value::String(s) => s.clone(),
            Value::Int(i) => i.to_string(),
        }
    }
}
pub type Output = BTreeMap<String, Value>;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scope {
    pub namespace: String,
    pub name: String,
    pub version: String,
    #[serde(default = "default_one")]
    pub schema_version: String,
    #[serde(default = "default_one")]
    pub policy_revision: String,
}
fn default_one() -> String {
    "1".to_string()
}
impl Scope {
    pub fn validate(&self) -> Result<()> {
        for (k, v) in [
            ("namespace", &self.namespace),
            ("name", &self.name),
            ("version", &self.version),
            ("schema_version", &self.schema_version),
            ("policy_revision", &self.policy_revision),
        ] {
            // Control chars (incl. NUL, the key separator) would let a crafted
            // scope alias another tenant's key; reject them outright.
            if v.is_empty() || v.len() > 128 || v.chars().any(|c| c.is_control()) {
                return invalid(format!("bad scope {k}"));
            }
        }
        Ok(())
    }
    pub fn key(&self) -> String {
        format!(
            "{}\0{}\0{}\0{}\0{}",
            self.namespace, self.name, self.version, self.schema_version, self.policy_revision
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Off,
    Observe,
    Shadow,
    Serve,
}
impl Mode {
    pub fn parse(s: &str) -> Result<Self> {
        match s {
            "off" => Ok(Mode::Off),
            "observe" => Ok(Mode::Observe),
            "shadow" => Ok(Mode::Shadow),
            "serve" => Ok(Mode::Serve),
            _ => invalid("unknown mode"),
        }
    }
    pub fn as_str(&self) -> &'static str {
        match self {
            Mode::Off => "off",
            Mode::Observe => "observe",
            Mode::Shadow => "shadow",
            Mode::Serve => "serve",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LabelSource {
    Gold,
    Teacher,
}
impl LabelSource {
    pub fn parse(s: &str) -> Result<Self> {
        match s {
            "gold" => Ok(LabelSource::Gold),
            "teacher" => Ok(LabelSource::Teacher),
            _ => invalid("unknown label_source"),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Example {
    pub input: String,
    pub output: Output,
    /// Fail closed: an unlabeled example is teacher-grade, never gold.
    /// Gold must be asserted explicitly; it is the only source that can approve.
    #[serde(default = "default_teacher")]
    pub label_source: LabelSource,
    #[serde(default)]
    pub record_id: Option<String>,
}
fn default_teacher() -> LabelSource {
    LabelSource::Teacher
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Decision {
    Hit {
        value: Output,
        rule_id: String,
        generation: u64,
    },
    Miss {
        reason: String,
    },
}
impl Decision {
    pub fn miss(reason: &str) -> Self {
        Decision::Miss {
            reason: reason.to_string(),
        }
    }
    pub fn is_hit(&self) -> bool {
        matches!(self, Decision::Hit { .. })
    }
}

/// Finite explanation reasons. Every miss carries exactly one of these
/// (as `Decision::Miss.reason` strings); there are no free-form reasons.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExplainReason {
    Hit,
    InvalidScope,
    InputOverLimit,
    KillSwitch,
    LockPoisoned,
    UnknownTask,
    ModeNotServe,
    NoActiveRule,
    NoRuleMatch,
    ConflictingRules,
    RuleAttemptBudget,
    /// Handle's incarnation token does not match the registered task
    /// (cleared, or cleared and re-registered): fail closed, never serve
    /// the new incarnation through a stale handle (ZC-D01).
    StaleTaskHandle,
    /// Input text is not valid UTF-8 (e.g. lone surrogates at the FFI
    /// boundary): a safe miss, never an error before the callback (ZC-D10).
    InvalidUtf8,
    /// Shadow candidate id is unknown to this task incarnation (stale or
    /// cross-task candidate): shadow bookkeeping is skipped and the
    /// callback still runs exactly once (ZC-D02).
    CandidateUnavailable,
    /// Shadow candidate would have hit; its output is never served.
    ShadowHit,
}
impl ExplainReason {
    pub fn as_str(&self) -> &'static str {
        match self {
            ExplainReason::Hit => "hit",
            ExplainReason::InvalidScope => "invalid_scope",
            ExplainReason::InputOverLimit => "input_over_limit",
            ExplainReason::KillSwitch => "kill_switch",
            ExplainReason::LockPoisoned => "lock_poisoned",
            ExplainReason::UnknownTask => "unknown_task",
            ExplainReason::ModeNotServe => "mode_not_serve",
            ExplainReason::NoActiveRule => "no_active_rule",
            ExplainReason::NoRuleMatch => "no_rule_match",
            ExplainReason::ConflictingRules => "conflicting_rules",
            ExplainReason::RuleAttemptBudget => "rule_attempt_budget",
            ExplainReason::StaleTaskHandle => "stale_task_handle",
            ExplainReason::InvalidUtf8 => "invalid_utf8",
            ExplainReason::CandidateUnavailable => "candidate_unavailable",
            ExplainReason::ShadowHit => "shadow_hit",
        }
    }
}

/// Why a decision happened: finite reason, plus the serving rule's id and
/// grammar (rule) version, candidate digest and generation on a hit.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Explanation {
    pub decision: Decision,
    pub reason: ExplainReason,
    pub rule_id: Option<String>,
    pub rule_version: Option<u32>,
    pub candidate_digest: Option<String>,
    pub generation: Option<u64>,
}
