//! Plan + task-card types (spec 2.3).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{CheckTier, CheckType, TaskKind};

/// Check object (spec 2.3.3).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Check {
    Command(CommandCheck),
    Signature(SignatureCheck),
    FileExists(FileExistsCheck),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CommandCheck {
    pub id: String,
    pub tier: CheckTier,
    pub argv: Vec<String>,
    #[serde(default = "default_cwd")]
    pub cwd: String,
    #[serde(default = "default_check_timeout_s")]
    pub timeout_s: u64,
    pub expect: Expect,
    #[serde(default)]
    pub env: Option<std::collections::BTreeMap<String, String>>,
}

fn default_cwd() -> String {
    ".".to_string()
}
fn default_check_timeout_s() -> u64 {
    300
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Expect {
    pub exit_code: i32,
    #[serde(default)]
    pub stdout_regex: Option<String>,
    #[serde(default)]
    pub stderr_regex_absent: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SignatureCheck {
    pub id: String,
    pub tier: CheckTier,
    pub contract: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FileExistsCheck {
    pub id: String,
    pub tier: CheckTier,
    pub path: String,
}

impl Check {
    pub fn id(&self) -> &str {
        match self {
            Check::Command(c) => &c.id,
            Check::Signature(c) => &c.id,
            Check::FileExists(c) => &c.id,
        }
    }
    pub fn tier(&self) -> CheckTier {
        match self {
            Check::Command(c) => c.tier,
            Check::Signature(c) => c.tier,
            Check::FileExists(c) => c.tier,
        }
    }
    pub fn check_type(&self) -> CheckType {
        match self {
            Check::Command(_) => CheckType::Command,
            Check::Signature(_) => CheckType::Signature,
            Check::FileExists(_) => CheckType::FileExists,
        }
    }
}

/// Task card (spec 2.3.2).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TaskCard {
    pub id: String,
    pub title: String,
    pub kind: TaskKind,
    pub component: String,
    pub goal: String,
    #[serde(default)]
    pub depends_on: Vec<String>,
    #[serde(default)]
    pub conflicts_with: Vec<String>,
    pub files_write: Vec<String>,
    #[serde(default)]
    pub files_read: Vec<String>,
    #[serde(default)]
    pub contracts: Vec<String>,
    #[serde(default)]
    pub locks: Vec<String>,
    #[serde(default)]
    pub steps: Vec<String>,
    #[serde(default)]
    pub boundaries: Vec<String>,
    #[serde(default)]
    pub hints: Vec<String>,
    #[serde(default)]
    pub examples: Vec<Example>,
    #[serde(default)]
    pub pitfalls: Vec<String>,
    pub checks: Vec<Check>,
    pub difficulty: u8,
    pub est_context_tokens: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Example {
    pub input: String,
    pub output: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Group {
    pub id: String,
    pub name: String,
    pub task_ids: Vec<String>,
    #[serde(default)]
    pub integration_checks: Vec<Check>,
}

/// Plan JSON (spec 2.3.1).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Plan {
    pub plan_version: u64,
    pub design_version: u64,
    pub tasks: Vec<TaskCard>,
    pub groups: Vec<Group>,
}
