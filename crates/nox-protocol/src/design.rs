//! Design JSON types (spec 2.2).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// `tech.language`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Language {
    Python,
    Rust,
    Typescript,
    Javascript,
    Java,
    Cpp,
    Go,
    Other,
}

/// `tech.package_manager`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PackageManager {
    Pip,
    Poetry,
    Cargo,
    Npm,
    Pnpm,
    Yarn,
    Maven,
    Gradle,
    None,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Tech {
    pub language: Language,
    #[serde(default)]
    pub framework: Option<String>,
    #[serde(default)]
    pub database: Option<String>,
    #[serde(default)]
    pub libraries: Vec<String>,
    pub package_manager: PackageManager,
    pub test_runner: Vec<String>,
    #[serde(default)]
    pub lint_commands: Vec<Vec<String>>,
    #[serde(default)]
    pub typecheck_commands: Vec<Vec<String>>,
    #[serde(default)]
    pub build_commands: Vec<Vec<String>>,
    #[serde(default)]
    pub impacted_test_argv: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Component {
    pub id: String,
    pub responsibility: String,
    #[serde(default)]
    pub paths: Vec<String>,
    #[serde(default)]
    pub depends_on: Vec<String>,
}

/// Contract kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ContractKind {
    Function,
    Class,
    Api,
    DataModel,
    Cli,
    Config,
    Event,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Contract {
    pub id: String,
    pub kind: ContractKind,
    pub owner: String,
    pub name: String,
    pub file: String,
    pub signature: String,
    pub behavior: String,
    #[serde(default)]
    pub errors: Vec<String>,
    #[serde(default)]
    pub request: Option<serde_json::Value>,
    #[serde(default)]
    pub response: Option<serde_json::Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Conventions {
    pub naming: String,
    #[serde(default)]
    pub errors: String,
    #[serde(default)]
    pub dates: String,
    #[serde(default)]
    pub logging: String,
    #[serde(default)]
    pub imports: String,
    #[serde(default)]
    pub other: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Stub {
    pub path: String,
    pub content: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TestFile {
    pub path: String,
    pub content: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Acceptance {
    pub id: String,
    pub description: String,
    pub argv: Vec<String>,
    #[serde(default = "default_timeout_s")]
    pub timeout_s: u64,
}

fn default_timeout_s() -> u64 {
    600
}

/// Design JSON (spec 2.2).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Design {
    pub design_version: u64,
    pub summary: String,
    #[serde(default)]
    pub constraints: Vec<String>,
    pub tech: Tech,
    #[serde(default)]
    pub components: Vec<Component>,
    #[serde(default)]
    pub layout: Vec<String>,
    #[serde(default)]
    pub stubs: Vec<Stub>,
    #[serde(default)]
    pub test_files: Vec<TestFile>,
    #[serde(default)]
    pub contracts: Vec<Contract>,
    pub conventions: Conventions,
    pub acceptance: Vec<Acceptance>,
    #[serde(default)]
    pub risks: Vec<String>,
}
