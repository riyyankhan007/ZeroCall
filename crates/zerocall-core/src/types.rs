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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FieldType {
    String,
    Int,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Field {
    pub name: String,
    #[serde(rename = "type")]
    pub ty: FieldType,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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
                return invalid(format!("bad field name {}", f.name));
            }
            if !seen.insert(&f.name) {
                return invalid(format!("duplicate field {}", f.name));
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
                _ => return invalid(format!("output field {} missing or wrong type", f.name)),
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
    pub fn repr(&self) -> String {
        match self {
            Value::String(s) => s.clone(),
            Value::Int(i) => i.to_string(),
        }
    }
}
pub type Output = BTreeMap<String, Value>;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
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
            _ => invalid(format!("unknown mode {s}")),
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
            _ => invalid(format!("unknown label_source {s}")),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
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
