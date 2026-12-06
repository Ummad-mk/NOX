//! Config loading with layering, unknown-key rejection and range validation
//! (spec 2.8).
//!
//! Layer order (lowest to highest): built-in defaults < user config
//! (`~/.config/nox/config.toml`) < project config (`nox.toml`) <
//! `NOX_<SECTION>_<KEY>` environment overrides (scalar keys only).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use nox_protocol::EditFormat;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Fully merged, validated configuration.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub planner: Planner,
    pub executor: Executor,
    pub models: Models,
    pub levels: Levels,
    pub limits: Limits,
    pub parallel: Parallel,
    pub verification: Verification,
    pub search: Search,
    pub security: Security,
    pub lessons: Lessons,
    pub ui: Ui,
    pub environment: Environment,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlannerMode {
    Manual,
    Api,
    Local,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Planner {
    pub mode: PlannerMode,
    pub base_url: String,
    pub model: String,
    pub api_key_env: String,
    pub approve_design: bool,
    pub approve_plan: bool,
    pub max_repair_rounds: u32,
    pub critique_pass: bool,
}

impl Default for Planner {
    fn default() -> Self {
        Self {
            mode: PlannerMode::Manual,
            base_url: String::new(),
            model: String::new(),
            api_key_env: "NOX_PLANNER_KEY".to_string(),
            approve_design: true,
            approve_plan: false,
            max_repair_rounds: 3,
            critique_pass: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Executor {
    pub adapter: String,
    pub adapter_cmd: Vec<String>,
    pub default_timeout_s: u64,
}

impl Default for Executor {
    fn default() -> Self {
        Self {
            adapter: "opencode".to_string(),
            adapter_cmd: Vec::new(),
            default_timeout_s: 900,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelKind {
    Local,
    Cloud,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ModelConfig {
    pub id: String,
    pub kind: ModelKind,
    pub endpoint: String,
    pub api_key_env: String,
    pub context_window_tokens: u64,
    pub parallel_slots: u32,
    pub default_level: u8,
    pub edit_format: EditFormat,
    pub rank: u32,
    pub ram_base_mb: u64,
    pub ram_per_1k_ctx_mb: u64,
    pub rpm_limit: u32,
    pub tpm_limit: u32,
    pub daily_request_cap: u32,
}

impl Default for ModelConfig {
    fn default() -> Self {
        Self {
            id: "local-8b".to_string(),
            kind: ModelKind::Local,
            endpoint: "http://localhost:8080/v1".to_string(),
            api_key_env: String::new(),
            context_window_tokens: 8192,
            parallel_slots: 1,
            default_level: 4,
            edit_format: EditFormat::WholeFile,
            rank: 1,
            ram_base_mb: 0,
            ram_per_1k_ctx_mb: 0,
            rpm_limit: 0,
            tpm_limit: 0,
            daily_request_cap: 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Models {
    pub list: Vec<ModelConfig>,
}

impl Default for Models {
    fn default() -> Self {
        Self {
            list: vec![ModelConfig::default()],
        }
    }
}

/// `levels.mode = "auto" | 1 | 2 | 3 | 4 | 5`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LevelsMode {
    Auto,
    Level(u8),
}

impl Serialize for LevelsMode {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            LevelsMode::Auto => serializer.serialize_str("auto"),
            LevelsMode::Level(n) => serializer.serialize_u8(*n),
        }
    }
}

impl<'de> Deserialize<'de> for LevelsMode {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Repr {
            Str(String),
            Int(i64),
        }
        match Repr::deserialize(deserializer)? {
            Repr::Str(s) if s == "auto" => Ok(LevelsMode::Auto),
            Repr::Str(s) => s
                .parse::<u8>()
                .ok()
                .filter(|n| (1..=5).contains(n))
                .map(LevelsMode::Level)
                .ok_or_else(|| {
                    serde::de::Error::custom(format!("levels.mode {s:?} (auto | 1..5 expected)"))
                }),
            Repr::Int(n) => u8::try_from(n)
                .ok()
                .filter(|n| (1..=5).contains(n))
                .map(LevelsMode::Level)
                .ok_or_else(|| {
                    serde::de::Error::custom(format!("levels.mode {n} (auto | 1..5 expected)"))
                }),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Levels {
    pub mode: LevelsMode,
}

impl Default for Levels {
    fn default() -> Self {
        Self {
            mode: LevelsMode::Auto,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Limits {
    pub max_attempts_per_task: u32,
    pub max_attempts_run: u32,
    pub max_tasks: u32,
    pub max_dependency_depth: u32,
    pub max_split_depth: u32,
    pub max_replans_per_run: u32,
    pub large_diff_lines: u32,
    pub cascade_abandon: bool,
    pub stall_timeout_s: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_attempts_per_task: 6,
            max_attempts_run: 150,
            max_tasks: 400,
            max_dependency_depth: 40,
            max_split_depth: 2,
            max_replans_per_run: 2,
            large_diff_lines: 400,
            cascade_abandon: false,
            stall_timeout_s: 900,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReadWriteOverlap {
    Serialize,
    AllowFrozen,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PostMergeChecks {
    Full,
    Impacted,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Parallel {
    pub max_parallel_agents: u32,
    pub max_parallel_checks: u32,
    pub min_free_ram_mb: u64,
    pub read_write_overlap: ReadWriteOverlap,
    pub starvation_ticks: u32,
    pub conflict_requeue_limit: u32,
    pub checkpoint_every_merges: u32,
    pub post_merge_checks: PostMergeChecks,
}

impl Default for Parallel {
    fn default() -> Self {
        Self {
            max_parallel_agents: 1,
            max_parallel_checks: 1,
            min_free_ram_mb: 2048,
            read_write_overlap: ReadWriteOverlap::Serialize,
            starvation_ticks: 20,
            conflict_requeue_limit: 3,
            checkpoint_every_merges: 5,
            post_merge_checks: PostMergeChecks::Full,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Verification {
    pub run_all_checks: bool,
    pub flaky_rerun: u32,
    pub allowed_programs: Vec<String>,
    pub default_check_timeout_s: u64,
}

impl Default for Verification {
    fn default() -> Self {
        Self {
            run_all_checks: false,
            flaky_rerun: 2,
            allowed_programs: [
                "cargo", "rustc", "pytest", "python", "python3", "pip", "node", "npm", "npx",
                "pnpm", "yarn", "tsc", "eslint", "go", "mvn", "gradle", "javac", "java", "gcc",
                "g++", "clang", "make", "cmake", "ruff", "mypy", "black", "pylint", "git",
            ]
            .iter()
            .map(|s| s.to_string())
            .collect(),
            default_check_timeout_s: 300,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Search {
    pub candidates_default: u32,
    pub candidates_max: u32,
    pub budget_attempt_ms: u64,
}

impl Default for Search {
    fn default() -> Self {
        Self {
            candidates_default: 1,
            candidates_max: 4,
            budget_attempt_ms: 600_000,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Security {
    pub network_for_checks: bool,
    pub local_only: bool,
    pub redact_secrets: bool,
}

impl Default for Security {
    fn default() -> Self {
        Self {
            network_for_checks: false,
            local_only: false,
            redact_secrets: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Lessons {
    pub enabled: bool,
    pub max_inject: u32,
    pub min_success_ratio: f64,
}

impl Default for Lessons {
    fn default() -> Self {
        Self {
            enabled: true,
            max_inject: 2,
            min_success_ratio: 0.5,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Ui {
    pub tui_refresh_ms: u64,
}

impl Default for Ui {
    fn default() -> Self {
        Self {
            tui_refresh_ms: 250,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Environment {
    pub setup_commands: Vec<Vec<String>>,
}

impl Config {
    fn validate(&self, origins: &Origins<'_>) -> Result<(), ConfigError> {
        let invalid = |key: &str, message: &str| ConfigError::Invalid {
            key: key.to_string(),
            origin: origins.of(key),
            message: message.to_string(),
        };

        if self.parallel.max_parallel_agents < 1 {
            return Err(invalid("parallel.max_parallel_agents", "must be >= 1"));
        }
        if self.parallel.max_parallel_checks < 1 {
            return Err(invalid("parallel.max_parallel_checks", "must be >= 1"));
        }
        if self.limits.max_attempts_per_task < 1 {
            return Err(invalid("limits.max_attempts_per_task", "must be >= 1"));
        }
        if self.limits.max_attempts_run < 1 {
            return Err(invalid("limits.max_attempts_run", "must be >= 1"));
        }
        if self.limits.max_tasks < 1 {
            return Err(invalid("limits.max_tasks", "must be >= 1"));
        }
        if self.search.candidates_default < 1 {
            return Err(invalid("search.candidates_default", "must be >= 1"));
        }
        if self.search.candidates_max < 1 {
            return Err(invalid("search.candidates_max", "must be >= 1"));
        }
        if self.search.candidates_default > self.search.candidates_max {
            return Err(invalid(
                "search.candidates_default",
                "must be <= search.candidates_max",
            ));
        }
        if self.verification.default_check_timeout_s < 1 {
            return Err(invalid(
                "verification.default_check_timeout_s",
                "must be >= 1",
            ));
        }
        if self.executor.default_timeout_s < 1 {
            return Err(invalid("executor.default_timeout_s", "must be >= 1"));
        }
        if self.ui.tui_refresh_ms < 1 {
            return Err(invalid("ui.tui_refresh_ms", "must be >= 1"));
        }
        if let LevelsMode::Level(_) = self.levels.mode {
            // 1..=5 is enforced by the deserializer.
        }
        if self.models.list.is_empty() {
            return Err(invalid("models.list", "at least one model is required"));
        }
        for model in &self.models.list {
            if model.id.trim().is_empty() {
                return Err(invalid("models.list", "model id must not be empty"));
            }
            if model.parallel_slots < 1 {
                return Err(invalid("models.list", "model parallel_slots must be >= 1"));
            }
            if !(1..=5).contains(&model.default_level) {
                return Err(invalid("models.list", "model default_level must be 1..=5"));
            }
            if model.context_window_tokens < 1 {
                return Err(invalid(
                    "models.list",
                    "model context_window_tokens must be >= 1",
                ));
            }
        }
        Ok(())
    }
}

/// Errors from loading or validating configuration.
#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("{file}: {source}")]
    Io {
        file: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("{file}: {message}")]
    Parse { file: PathBuf, message: String },
    #[error("{var}: {message}")]
    Env { var: String, message: String },
    #[error("config key `{key}` from {origin}: {message}")]
    Invalid {
        key: String,
        origin: String,
        message: String,
    },
    #[error(transparent)]
    Toml(#[from] toml::de::Error),
    #[error(transparent)]
    TomlSer(#[from] toml::ser::Error),
}

struct Layer {
    origin: String,
    value: toml::Value,
}

struct Origins<'a> {
    layers: &'a [Layer],
    env: &'a BTreeMap<String, String>,
}

impl Origins<'_> {
    fn of(&self, key: &str) -> String {
        if let Some(var) = self.env.get(key) {
            return format!("environment ({var})");
        }
        for layer in self.layers.iter().rev() {
            if path_present(&layer.value, key) {
                return layer.origin.clone();
            }
        }
        "built-in defaults".to_string()
    }
}

fn path_present(value: &toml::Value, path: &str) -> bool {
    path.split('.')
        .try_fold(value, |v, seg| v.get(seg))
        .is_some()
}

/// Load the merged config for a project (user config + env from the process).
pub fn load(project_dir: &Path) -> Result<Config, ConfigError> {
    load_with(project_dir, None, None)
}

/// Testable loader: explicit user config path and environment override pairs.
pub fn load_with(
    project_dir: &Path,
    user_config: Option<&Path>,
    env: Option<&[(String, String)]>,
) -> Result<Config, ConfigError> {
    let mut layers = Vec::new();

    let user_path = match user_config {
        Some(path) => Some(path.to_path_buf()),
        None => default_user_config_path(),
    };
    if let Some(path) = user_path {
        if path.exists() {
            layers.push(read_layer(&path)?);
        }
    }
    let project_path = project_dir.join("nox.toml");
    if project_path.exists() {
        layers.push(read_layer(&project_path)?);
    }

    let mut merged: toml::Value = toml::from_str(&toml::to_string(&Config::default())?)?;
    for layer in &layers {
        merge(&mut merged, layer.value.clone());
    }

    let env_pairs: Vec<(String, String)> = match env {
        Some(pairs) => pairs.to_vec(),
        None => std::env::vars().collect(),
    };
    let mut applied = BTreeMap::new();
    apply_env(&mut merged, &mut Vec::new(), &env_pairs, &mut applied)?;

    let config = Config::deserialize(merged)?;
    config.validate(&Origins {
        layers: &layers,
        env: &applied,
    })?;
    Ok(config)
}

fn read_layer(path: &Path) -> Result<Layer, ConfigError> {
    let text = std::fs::read_to_string(path).map_err(|source| ConfigError::Io {
        file: path.to_path_buf(),
        source,
    })?;
    let value: toml::Value = toml::from_str(&text)?;
    // Validate this layer alone so unknown keys are reported against its file.
    Config::deserialize(value.clone()).map_err(|e| ConfigError::Parse {
        file: path.to_path_buf(),
        message: e.to_string(),
    })?;
    Ok(Layer {
        origin: path.display().to_string(),
        value,
    })
}

fn merge(base: &mut toml::Value, other: toml::Value) {
    match (base, other) {
        (toml::Value::Table(base_table), toml::Value::Table(other_table)) => {
            for (key, value) in other_table {
                match base_table.get_mut(&key) {
                    Some(existing) => merge(existing, value),
                    None => {
                        base_table.insert(key, value);
                    }
                }
            }
        }
        (base, other) => *base = other,
    }
}

fn apply_env(
    value: &mut toml::Value,
    path: &mut Vec<String>,
    env: &[(String, String)],
    applied: &mut BTreeMap<String, String>,
) -> Result<(), ConfigError> {
    match value {
        toml::Value::Table(table) => {
            for (key, child) in table.iter_mut() {
                path.push(key.clone());
                apply_env(child, path, env, applied)?;
                path.pop();
            }
        }
        toml::Value::Array(_) => {}
        scalar => {
            let key = path.join(".");
            let name = format!("NOX_{}", path.join("_").to_uppercase());
            if let Some((_, raw)) = env.iter().find(|(n, _)| n == &name) {
                let parsed = match scalar {
                    toml::Value::Boolean(_) => raw
                        .parse::<bool>()
                        .map(toml::Value::Boolean)
                        .map_err(|e| e.to_string()),
                    toml::Value::Integer(_) => raw
                        .parse::<i64>()
                        .map(toml::Value::Integer)
                        .map_err(|e| e.to_string()),
                    toml::Value::Float(_) => raw
                        .parse::<f64>()
                        .map(toml::Value::Float)
                        .map_err(|e| e.to_string()),
                    _ => Ok(toml::Value::String(raw.clone())),
                }
                .map_err(|_| ConfigError::Env {
                    var: name.clone(),
                    message: format!("cannot parse {raw:?} for `{key}`"),
                })?;
                *scalar = parsed;
                applied.insert(key, name);
            }
        }
    }
    Ok(())
}

/// `~/.config/nox/config.toml` (spec 2.8), if a home directory exists.
pub fn default_user_config_path() -> Option<PathBuf> {
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)?;
    Some(home.join(".config").join("nox").join("config.toml"))
}

/// `nox.toml` template written by `nox init` (all defaults, commented).
pub const DEFAULT_TOML: &str = r#"# NOX project configuration. All keys are optional; defaults shown.
# Unknown keys are an error.

[planner]
mode = "manual"                 # manual | api | local
base_url = ""                   # OpenAI-compatible root, e.g. http://localhost:8080/v1
model = ""
api_key_env = "NOX_PLANNER_KEY" # name of env var; never store the key in this file
approve_design = true
approve_plan = false
max_repair_rounds = 3
critique_pass = false           # Phase 7

[executor]
adapter = "opencode"            # adapter id or path to binary
adapter_cmd = []                # explicit argv override
default_timeout_s = 900

[models]                        # at least one model is required before `nox run`
[[models.list]]
id = "local-8b"
kind = "local"                  # local | cloud
endpoint = "http://localhost:8080/v1"
api_key_env = ""
context_window_tokens = 8192    # server total context
parallel_slots = 1
default_level = 4
edit_format = "whole_file"      # whole_file | search_replace | unified_diff
rank = 1                        # higher = stronger; used for escalation order
ram_base_mb = 0                 # 0 = unknown until calibrated
ram_per_1k_ctx_mb = 0
rpm_limit = 0                   # cloud: requests/min (0 = unlimited)
tpm_limit = 0
daily_request_cap = 0

[levels]
mode = "auto"                   # auto | 1 | 2 | 3 | 4 | 5

[limits]
max_attempts_per_task = 6
max_attempts_run = 150
max_tasks = 400
max_dependency_depth = 40
max_split_depth = 2
max_replans_per_run = 2
large_diff_lines = 400
cascade_abandon = false
stall_timeout_s = 900

[parallel]
max_parallel_agents = 1         # raise only after calibration (Phase 8)
max_parallel_checks = 1
min_free_ram_mb = 2048
read_write_overlap = "serialize" # serialize | allow_frozen
starvation_ticks = 20
conflict_requeue_limit = 3
checkpoint_every_merges = 5
post_merge_checks = "full"      # full | impacted

[verification]
run_all_checks = false
flaky_rerun = 2
allowed_programs = ["cargo","rustc","pytest","python","python3","pip","node","npm","npx","pnpm","yarn","tsc","eslint","go","mvn","gradle","javac","java","gcc","g++","clang","make","cmake","ruff","mypy","black","pylint","git"]
default_check_timeout_s = 300

[search]
candidates_default = 1
candidates_max = 4
budget_attempt_ms = 600000

[security]
network_for_checks = false      # enforcement depends on per-OS support (Phase 4)
local_only = false              # NOX makes no outbound calls except to localhost
redact_secrets = true

[lessons]
enabled = true
max_inject = 2
min_success_ratio = 0.5

[ui]
tui_refresh_ms = 250

[environment]
setup_commands = []             # list of argv arrays run once on an ENV failure
"#;
