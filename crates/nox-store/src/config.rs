//! `nox.toml` config: built-in defaults < user `~/.config/nox/config.toml` < project `nox.toml`
//! < `.nox/settings.toml` (written by commands such as `nox subagents use`)
//! < env `NOX_<SECTION>_<KEY>` (scalars only). Unknown keys are an error. Ranges validated.
//! (NOX spec 2.8 + Phase 1.)

use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(default)]
    pub planner: Planner,
    #[serde(default)]
    pub executor: Executor,
    #[serde(default)]
    pub models: Models,
    #[serde(default)]
    pub levels: Levels,
    #[serde(default)]
    pub limits: Limits,
    #[serde(default)]
    pub parallel: Parallel,
    #[serde(default)]
    pub verification: Verification,
    #[serde(default)]
    pub search: Search,
    #[serde(default)]
    pub security: Security,
    #[serde(default)]
    pub lessons: Lessons,
    #[serde(default)]
    pub ui: Ui,
    #[serde(default)]
    pub environment: Environment,
    #[serde(default)]
    pub agents: Agents,
    #[serde(default)]
    pub subagents: Subagents,
}

/// Coding-agent backends that run attempts in parallel (Phase 4a). Empty → one backend `default`
/// from `executor.adapter_cmd` / `executor.adapter` with `parallel.max_parallel_agents` slots.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Agents {
    #[serde(default)]
    pub backends: Vec<Backend>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Backend {
    /// unique id; also the scheduler's endpoint key for slot accounting
    pub id: String,
    /// opencode | antigravity | grok-build | custom
    #[serde(default = "d_custom")]
    pub profile: String,
    /// adapter argv; empty → `nox-cli-agent --profile <profile>` (opencode/antigravity/grok-build)
    #[serde(default)]
    pub command: Vec<String>,
    /// model passed to the agent CLI (`provider/model`); empty → the CLI's own default
    #[serde(default)]
    pub model: String,
    /// concurrent attempts on this backend (>= 1)
    #[serde(default = "d_1")]
    pub slots: u32,
    #[serde(default = "d_true")]
    pub enabled: bool,
    /// per-attempt timeout; 0 → `executor.default_timeout_s`
    #[serde(default)]
    pub timeout_s: u64,
    /// extra environment variable NAMES passed through to the adapter (API keys etc.)
    #[serde(default)]
    pub env: Vec<String>,
    /// task kinds this backend accepts (implement|test|docs|refactor|config); empty → all
    #[serde(default)]
    pub kinds: Vec<String>,
    /// worktree directory the agent CLI reads skills from (`.claude/skills` for Claude-style
    /// tools); unset → `.opencode/skills` for opencode, else skills go into the prompt; `""` → prompt
    #[serde(default)]
    pub skills_dir: Option<String>,
    /// `local` (a model server on this machine: grants reserve RAM) or `cloud` (no RAM cost)
    #[serde(default = "d_cloud")]
    pub kind: String,
    /// total context of a local model server, divided among its slots
    #[serde(default)]
    pub context_window_tokens: u64,
    /// KV-cache RAM per 1k tokens of a slot's context (local)
    #[serde(default)]
    pub ram_per_1k_ctx_mb: u64,
    /// RAM of the loaded weights, reserved by the first grant on the endpoint (local)
    #[serde(default)]
    pub ram_base_mb: u64,
    /// attempts started per minute (0 = unlimited)
    #[serde(default)]
    pub rpm_limit: u64,
    /// tokens per minute, as reported by the agent (0 = unlimited)
    #[serde(default)]
    pub tpm_limit: u64,
    /// attempts started per UTC date (0 = unlimited)
    #[serde(default)]
    pub daily_request_cap: u64,
    /// escalation order: ladder rung R5 moves a task to the next higher rank (higher = stronger)
    #[serde(default)]
    pub rank: u32,
    /// level (1..=5) a task restarts at after escalating to this backend; 0 → keep its level
    #[serde(default)]
    pub default_level: u8,
}
fn d_cloud() -> String {
    "cloud".into()
}

/// Subagent charters (e.g. <https://github.com/Ummad-mk/X-agents>) injected per task kind.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Subagents {
    #[serde(default = "d_true")]
    pub enabled: bool,
    /// local directory or git URL; empty → no subagents
    #[serde(default)]
    pub source: String,
    /// branch, tag or commit of a git `source` (empty → the remote's default branch)
    #[serde(default, rename = "ref")]
    pub git_ref: String,
    #[serde(default = "d_modular_coder")]
    pub implement: String,
    #[serde(default = "d_modular_coder")]
    pub refactor: String,
    #[serde(default = "d_test_writer")]
    pub test: String,
    #[serde(default = "d_doc_writer")]
    pub docs: String,
    #[serde(default = "d_devops")]
    pub config: String,
    /// give agents the skills their charter declares
    #[serde(default = "d_true")]
    pub skills: bool,
    /// cap on skill text placed in a prompt (backends without a skills directory)
    #[serde(default = "d_max_skills_tokens")]
    pub max_skills_tokens: usize,
    /// where agents come from: x-agents | ide | auto (IDE agents when found, else X-agents) | off
    #[serde(default = "d_provider")]
    pub provider: String,
    /// IDE agent and skill directories; empty → the built-in table (opencode, claude-code, cursor,
    /// antigravity, grok-build)
    #[serde(default)]
    pub ide: Vec<IdeSource>,
}

/// One IDE's agent and skill directories (`~/` = home, relative = project, `*` = any directory).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IdeSource {
    pub name: String,
    #[serde(default)]
    pub agents: Vec<String>,
    #[serde(default)]
    pub skills: Vec<String>,
    /// backend profile that loads these agents itself (selected by name, nothing copied)
    #[serde(default)]
    pub profile: String,
}

pub const SUBAGENT_PROVIDERS: [&str; 4] = ["x-agents", "ide", "auto", "off"];

fn d_provider() -> String {
    "x-agents".into()
}
fn d_max_skills_tokens() -> usize {
    3000
}
impl Default for Subagents {
    fn default() -> Self {
        Self {
            enabled: true,
            source: String::new(),
            git_ref: String::new(),
            implement: d_modular_coder(),
            refactor: d_modular_coder(),
            test: d_test_writer(),
            docs: d_doc_writer(),
            config: d_devops(),
            skills: true,
            max_skills_tokens: d_max_skills_tokens(),
            provider: d_provider(),
            ide: vec![],
        }
    }
}
fn d_custom() -> String {
    "custom".into()
}
fn d_modular_coder() -> String {
    "modular-coder".into()
}
fn d_test_writer() -> String {
    "test-writer".into()
}
fn d_doc_writer() -> String {
    "doc-writer".into()
}
fn d_devops() -> String {
    "devops".into()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Planner {
    #[serde(default = "d_manual")]
    pub mode: PlannerMode, // manual | api | local
    #[serde(default)]
    pub base_url: String,
    #[serde(default)]
    pub model: String,
    #[serde(default = "d_nox_planner_key")]
    pub api_key_env: String, // name of env var; never store the key
    #[serde(default = "d_true")]
    pub approve_design: bool,
    #[serde(default)]
    pub approve_plan: bool,
    #[serde(default = "d_3")]
    pub max_repair_rounds: u32,
    #[serde(default)]
    pub critique_pass: bool, // Phase 7
}

impl Default for Planner {
    fn default() -> Self {
        Self {
            mode: PlannerMode::Manual,
            base_url: String::new(),
            model: String::new(),
            api_key_env: d_nox_planner_key(),
            approve_design: true,
            approve_plan: false,
            max_repair_rounds: 3,
            critique_pass: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PlannerMode {
    Manual,
    Api,
    Local,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Executor {
    #[serde(default = "d_opencode")]
    pub adapter: String, // adapter id under adapters/ or path to binary; ANY tool (no lock-in)
    #[serde(default)]
    pub adapter_cmd: Vec<String>, // explicit argv override
    #[serde(default = "d_900")]
    pub default_timeout_s: u64,
}
impl Default for Executor {
    fn default() -> Self {
        Self {
            adapter: d_opencode(),
            adapter_cmd: vec![],
            default_timeout_s: 900,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Models {
    /// one entry per model; at least one required before `nox run`. kind local|cloud. ANY model (no lock-in).
    #[serde(default)]
    pub list: Vec<ModelEntry>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelEntry {
    pub id: String,
    pub kind: ModelKind,
    #[serde(default)]
    pub endpoint: String, // OpenAI-compatible root
    #[serde(default)]
    pub api_key_env: String, // env var NAME; never store key
    #[serde(default = "d_8192")]
    pub context_window_tokens: u32,
    #[serde(default = "d_1")]
    pub parallel_slots: u32, // >= 1
    #[serde(default = "d_level4")]
    pub default_level: u8,
    #[serde(default = "d_whole_file")]
    pub edit_format: nox_protocol::EditFormat,
    #[serde(default = "d_1")]
    pub rank: u32, // higher = stronger; escalation order
    #[serde(default)]
    pub ram_base_mb: u64, // 0 = unknown until calibrated
    #[serde(default)]
    pub ram_per_1k_ctx_mb: u64,
    #[serde(default)]
    pub rpm_limit: u64, // cloud; 0 = unlimited
    #[serde(default)]
    pub tpm_limit: u64,
    #[serde(default)]
    pub daily_request_cap: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ModelKind {
    Local,
    Cloud,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Levels {
    #[serde(default = "d_auto")]
    pub mode: LevelMode, // auto | 1|2|3|4|5
}
impl Default for Levels {
    fn default() -> Self {
        Self {
            mode: LevelMode::Auto,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LevelMode {
    Auto,
    L1,
    L2,
    L3,
    L4,
    L5,
}
impl Serialize for LevelMode {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.as_str())
    }
}
impl<'de> Deserialize<'de> for LevelMode {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Ok(match s.as_str() {
            "1" => LevelMode::L1,
            "2" => LevelMode::L2,
            "3" => LevelMode::L3,
            "4" => LevelMode::L4,
            "5" => LevelMode::L5,
            _ => LevelMode::Auto,
        })
    }
}
impl LevelMode {
    fn as_str(&self) -> &'static str {
        match self {
            LevelMode::Auto => "auto",
            LevelMode::L1 => "1",
            LevelMode::L2 => "2",
            LevelMode::L3 => "3",
            LevelMode::L4 => "4",
            LevelMode::L5 => "5",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Limits {
    #[serde(default = "d_6")]
    pub max_attempts_per_task: u32,
    #[serde(default = "d_150")]
    pub max_attempts_run: u32,
    #[serde(default = "d_400")]
    pub max_tasks: u32,
    #[serde(default = "d_40")]
    pub max_dependency_depth: u32,
    #[serde(default = "d_2")]
    pub max_split_depth: u32,
    #[serde(default = "d_2")]
    pub max_replans_per_run: u32,
    #[serde(default = "d_400")]
    pub large_diff_lines: u32,
    #[serde(default)]
    pub cascade_abandon: bool,
    #[serde(default = "d_900")]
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

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Parallel {
    #[serde(default = "d_1")]
    pub max_parallel_agents: u32, // raise only after calibration (Phase 8)
    #[serde(default = "d_1")]
    pub max_parallel_checks: u32,
    #[serde(default = "d_2048")]
    pub min_free_ram_mb: u64,
    #[serde(default = "d_serialize")]
    pub read_write_overlap: ReadWriteOverlap, // serialize | allow_frozen
    #[serde(default = "d_20")]
    pub starvation_ticks: u32,
    #[serde(default = "d_3")]
    pub conflict_requeue_limit: u32,
    #[serde(default = "d_5")]
    pub checkpoint_every_merges: u32,
    #[serde(default = "d_full")]
    pub post_merge_checks: PostMergeChecks, // full | impacted (impacted Phase 5)
    #[serde(default = "d_10")]
    pub reroute_after_ticks: u32, // Phase 8
    #[serde(default = "d_true")]
    pub red_validation: bool, // Phase 8/7
    /// delay after the n-th consecutive endpoint failure (seconds; the last one repeats; +0–20 %)
    #[serde(default = "d_backoff")]
    pub backoff_s: Vec<u64>,
    /// consecutive endpoint failures that open its circuit (0 = never)
    #[serde(default = "d_5")]
    pub circuit_failures: u32,
    #[serde(default = "d_600")]
    pub circuit_open_s: u64,
}
fn d_backoff() -> Vec<u64> {
    vec![5, 15, 45, 120, 300]
}
fn d_600() -> u64 {
    600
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
            reroute_after_ticks: 10,
            red_validation: true,
            backoff_s: d_backoff(),
            circuit_failures: 5,
            circuit_open_s: 600,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReadWriteOverlap {
    Serialize,
    AllowFrozen,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PostMergeChecks {
    Full,
    Impacted,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Verification {
    #[serde(default)]
    pub run_all_checks: bool,
    #[serde(default = "d_2")]
    pub flaky_rerun: u32,
    #[serde(default = "d_allowed_programs")]
    pub allowed_programs: Vec<String>,
    #[serde(default = "d_300")]
    pub default_check_timeout_s: u64,
    #[serde(default = "d_true")]
    pub red_validation: bool, // Phase 7
    /// set for every command check, e.g. `CARGO_TARGET_DIR = "{root}/.nox/cache/cargo-target"`
    /// (`{root}` is the project root); a check's own `env` wins
    #[serde(default)]
    pub shared_env: std::collections::BTreeMap<String, String>,
}
impl Default for Verification {
    fn default() -> Self {
        Self {
            run_all_checks: false,
            flaky_rerun: 2,
            allowed_programs: d_allowed_programs(),
            default_check_timeout_s: 300,
            red_validation: true,
            shared_env: Default::default(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Search {
    #[serde(default = "d_1")]
    pub candidates_default: u32,
    #[serde(default = "d_4")]
    pub candidates_max: u32,
    #[serde(default = "d_600000")]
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

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Security {
    #[serde(default)]
    pub network_for_checks: bool,
    #[serde(default)]
    pub local_only: bool, // NOX itself only connects to loopback
    #[serde(default = "d_true")]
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

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Lessons {
    #[serde(default = "d_true")]
    pub enabled: bool,
    #[serde(default = "d_2")]
    pub max_inject: u32,
    #[serde(default = "d_05")]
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

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ui {
    #[serde(default = "d_250")]
    pub tui_refresh_ms: u64,
}
impl Default for Ui {
    fn default() -> Self {
        Self {
            tui_refresh_ms: 250,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Environment {
    #[serde(default)]
    pub setup_commands: Vec<Vec<String>>, // argv arrays; argv[0] allowed
}

// default fns
fn d_manual() -> PlannerMode {
    PlannerMode::Manual
}
fn d_nox_planner_key() -> String {
    "NOX_PLANNER_KEY".into()
}
fn d_true() -> bool {
    true
}
fn d_3() -> u32 {
    3
}
fn d_opencode() -> String {
    "opencode".into()
}
fn d_900() -> u64 {
    900
}
fn d_8192() -> u32 {
    8192
}
fn d_1() -> u32 {
    1
}
fn d_4() -> u32 {
    4
}
fn d_level4() -> u8 {
    4
}
fn d_whole_file() -> nox_protocol::EditFormat {
    nox_protocol::EditFormat::WholeFile
}
fn d_auto() -> LevelMode {
    LevelMode::Auto
}
fn d_6() -> u32 {
    6
}
fn d_150() -> u32 {
    150
}
fn d_400() -> u32 {
    400
}
fn d_40() -> u32 {
    40
}
fn d_2() -> u32 {
    2
}
fn d_2048() -> u64 {
    2048
}
fn d_serialize() -> ReadWriteOverlap {
    ReadWriteOverlap::Serialize
}
fn d_20() -> u32 {
    20
}
fn d_5() -> u32 {
    5
}
fn d_full() -> PostMergeChecks {
    PostMergeChecks::Full
}
fn d_10() -> u32 {
    10
}
fn d_300() -> u64 {
    300
}
fn d_250() -> u64 {
    250
}
fn d_600000() -> u64 {
    600_000
}
fn d_05() -> f64 {
    0.5
}
fn d_allowed_programs() -> Vec<String> {
    [
        "cargo", "rustc", "pytest", "python", "python3", "pip", "node", "npm", "npx", "pnpm",
        "yarn", "tsc", "eslint", "go", "mvn", "gradle", "javac", "java", "gcc", "g++", "clang",
        "make", "cmake", "ruff", "mypy", "black", "pylint", "git",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect()
}

// nox-protocol has EditFormat; reuse to avoid duplicating (no-lock-in).

/// Tables whose keys the user chooses (here: environment variable names), so they are not checked
/// against the defaults.
const FREE_FORM: &[&str] = &["verification.shared_env"];

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("unknown key `{key}` in {file}")]
    UnknownKey { key: String, file: String },
    #[error("key `{key}` in {file}: {message}")]
    Invalid {
        key: String,
        file: String,
        message: String,
    },
    #[error("key `{key}` in {file}: bad range {message}")]
    Range {
        key: String,
        file: String,
        message: String,
    },
    #[error("io {file}: {message}")]
    Io { file: String, message: String },
    #[error("toml {file}: {message}")]
    Toml { file: String, message: String },
}

impl Config {
    /// `nox.toml` project filename.
    pub const PROJECT_FILE: &'static str = "nox.toml";
    /// Per-project settings written by NOX commands, layered over `nox.toml`.
    pub const SETTINGS_FILE: &'static str = ".nox/settings.toml";

    /// Built-in defaults serialized to a `toml::Table` (the known-key tree).
    fn known_keys() -> toml::Table {
        toml::Value::try_from(Config::default())
            .ok()
            .and_then(|v| v.as_table().cloned())
            .unwrap_or_default()
    }

    fn check_unknown(
        value: &toml::Value,
        known: &toml::Value,
        prefix: &str,
        file: &str,
    ) -> Result<(), ConfigError> {
        if let (Some(tab), Some(ktab)) = (value.as_table(), known.as_table()) {
            for (k, v) in tab {
                let key = if prefix.is_empty() {
                    k.clone()
                } else {
                    format!("{prefix}.{k}")
                };
                match ktab.get(k) {
                    None => {
                        return Err(ConfigError::UnknownKey {
                            key,
                            file: file.to_string(),
                        })
                    }
                    Some(_) if FREE_FORM.contains(&key.as_str()) => {}
                    Some(kv) => Self::check_unknown(v, kv, &key, file)?,
                }
            }
        }
        Ok(())
    }

    fn merge(base: &mut toml::Value, overlay: &toml::Value) {
        if let (Some(b), Some(o)) = (base.as_table_mut(), overlay.as_table()) {
            for (k, v) in o {
                match b.get_mut(k) {
                    Some(existing) if existing.is_table() && v.is_table() => {
                        Self::merge(existing, v)
                    }
                    _ => {
                        b.insert(k.clone(), v.clone());
                    }
                }
            }
        }
    }

    /// Layered load. `user`/`project` are file paths (may not exist). `env` iterator `(name,value)`.
    /// Order: built-in defaults < user < project < `NOX_<SECTION>_<KEY>` env (scalars only).
    pub fn load<'a, I>(
        user: Option<&Path>,
        project: Option<&Path>,
        env: I,
    ) -> Result<Config, ConfigError>
    where
        I: IntoIterator<Item = (&'a str, &'a str)>,
    {
        Self::load_layers(&[user, project], env)
    }

    /// Defaults, then each existing file in order, then env.
    pub fn load_layers<'a, I>(files: &[Option<&Path>], env: I) -> Result<Config, ConfigError>
    where
        I: IntoIterator<Item = (&'a str, &'a str)>,
    {
        let known = toml::Value::Table(Self::known_keys());
        let mut merged =
            toml::Value::try_from(Config::default()).map_err(|e| ConfigError::Toml {
                file: "<defaults>".into(),
                message: e.to_string(),
            })?;

        for path in files.iter().flatten() {
            let p = path.to_path_buf();
            if !p.exists() {
                continue;
            }
            let text = std::fs::read_to_string(&p).map_err(|e| ConfigError::Io {
                file: p.display().to_string(),
                message: e.to_string(),
            })?;
            let layer: toml::Value = toml::from_str(&text).map_err(|e| ConfigError::Toml {
                file: p.display().to_string(),
                message: e.to_string(),
            })?;
            Self::check_unknown(&layer, &known, "", &p.display().to_string())?;
            Self::merge(&mut merged, &layer);
        }

        // env overrides (scalars only), NOX_<SECTION>_<KEY>
        for (name, value) in env {
            let name = name.to_string();
            let value = value.to_string();
            let Some(rest) = name.strip_prefix("NOX_") else {
                continue;
            };
            let mut parts = rest.splitn(2, '_');
            let (Some(section), Some(key)) = (parts.next(), parts.next()) else {
                continue;
            };
            let section = section.to_lowercase();
            let key = key.to_lowercase();
            // only apply if section+key exist in known scalars
            let known_key = format!("{section}.{key}");
            let is_known_scalar = lookup(&known, &known_key)
                .map(|v| !v.is_table())
                .unwrap_or(false);
            if !is_known_scalar {
                continue;
            } // ignore unknown env
            let coerced = coerce_scalar(value, lookup(&known, &known_key)).map_err(|message| {
                ConfigError::Invalid {
                    key: name.clone(),
                    file: "env".into(),
                    message,
                }
            })?;
            // insert into merged at section.key
            let mtab = merged.as_table_mut().unwrap();
            let sec = mtab
                .entry(section.clone())
                .or_insert_with(|| toml::Value::Table(toml::Table::new()));
            if let Some(t) = sec.as_table_mut() {
                t.insert(key.clone(), coerced);
            }
        }

        let cfg: Config = toml::Value::try_into(merged).map_err(|e| {
            // best-effort key name
            ConfigError::Invalid {
                key: e.to_string(),
                file: "<merged>".into(),
                message: e.to_string(),
            }
        })?;
        cfg.validate()?;
        let _ = cfg; // silence
        Ok(cfg)
    }

    /// Convenience: defaults + project `nox.toml` + user `~/.config/nox/config.toml`.
    pub fn load_project(project_root: &Path) -> Result<Config, ConfigError> {
        let project = project_root.join(Self::PROJECT_FILE);
        let user = std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(|h| {
                Path::new(&h)
                    .join(".config")
                    .join("nox")
                    .join("config.toml")
            });
        let settings = project_root.join(Self::SETTINGS_FILE);
        let env_pairs: Vec<(String, String)> = std::env::vars().collect();
        Self::load_layers(
            &[user.as_deref(), Some(&project), Some(&settings)],
            env_pairs.iter().map(|(k, v)| (k.as_str(), v.as_str())),
        )
    }

    /// Set `section.key = value` in `.nox/settings.toml`, keeping its other entries. The result
    /// must still load.
    pub fn save_setting(
        project_root: &Path,
        section: &str,
        key: &str,
        value: &str,
    ) -> Result<Config, ConfigError> {
        let path = project_root.join(Self::SETTINGS_FILE);
        let io = |e: std::io::Error| ConfigError::Io {
            file: path.display().to_string(),
            message: e.to_string(),
        };
        let old = std::fs::read_to_string(&path).ok();
        let mut table: toml::Table = match &old {
            Some(t) => toml::from_str(t).map_err(|e| ConfigError::Toml {
                file: path.display().to_string(),
                message: e.to_string(),
            })?,
            None => toml::Table::new(),
        };
        if let Some(t) = table
            .entry(section.to_string())
            .or_insert_with(|| toml::Value::Table(toml::Table::new()))
            .as_table_mut()
        {
            t.insert(key.to_string(), toml::Value::String(value.to_string()));
        }
        let text = toml::to_string(&table).map_err(|e| ConfigError::Toml {
            file: path.display().to_string(),
            message: e.to_string(),
        })?;
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d).map_err(io)?;
        }
        crate::atomic_write(&path, text.as_bytes()).map_err(io)?;
        match Self::load_project(project_root) {
            Ok(c) => Ok(c),
            Err(e) => {
                match old {
                    Some(t) => crate::atomic_write(&path, t.as_bytes()).map_err(io)?,
                    None => std::fs::remove_file(&path).map_err(io)?,
                }
                Err(e)
            }
        }
    }

    fn validate(&self) -> Result<(), ConfigError> {
        let r = |key: &str, file: &str, cond: bool, msg: &str| {
            if cond {
                Ok(())
            } else {
                Err(ConfigError::Range {
                    key: key.into(),
                    file: file.into(),
                    message: msg.into(),
                })
            }
        };
        r(
            "parallel.max_parallel_agents",
            "<config>",
            self.parallel.max_parallel_agents >= 1,
            "must be >= 1",
        )?;
        r(
            "parallel.max_parallel_checks",
            "<config>",
            self.parallel.max_parallel_checks >= 1,
            "must be >= 1",
        )?;
        r(
            "parallel.checkpoint_every_merges",
            "<config>",
            self.parallel.checkpoint_every_merges >= 1,
            "must be >= 1",
        )?;
        for m in &self.models.list {
            r(
                "models.list.parallel_slots",
                "<config>",
                m.parallel_slots >= 1,
                "must be >= 1",
            )?;
            r(
                "models.list.default_level",
                "<config>",
                (1..=5).contains(&m.default_level),
                "must be 1..=5",
            )?;
            r(
                "models.list.context_window_tokens",
                "<config>",
                m.context_window_tokens >= 1,
                "must be >= 1",
            )?;
        }
        r(
            "limits.max_attempts_per_task",
            "<config>",
            self.limits.max_attempts_per_task >= 1,
            "must be >= 1",
        )?;
        let mut ids = std::collections::BTreeSet::new();
        for b in &self.agents.backends {
            r(
                "agents.backends.id",
                "<config>",
                !b.id.trim().is_empty() && ids.insert(b.id.clone()),
                "must be non-empty and unique",
            )?;
            r(
                "agents.backends.slots",
                "<config>",
                b.slots >= 1,
                "must be >= 1",
            )?;
            r(
                "agents.backends.profile",
                "<config>",
                matches!(
                    b.profile.as_str(),
                    "opencode" | "antigravity" | "grok-build" | "custom"
                ),
                "must be opencode | antigravity | grok-build | custom",
            )?;
            r(
                "agents.backends.kind",
                "<config>",
                matches!(b.kind.as_str(), "local" | "cloud"),
                "must be local | cloud",
            )?;
            r(
                "agents.backends.command",
                "<config>",
                b.profile != "custom" || !b.command.is_empty(),
                "profile `custom` needs a command",
            )?;
            r(
                "agents.backends.default_level",
                "<config>",
                b.default_level <= 5,
                "must be 0 (keep the task's level) or 1..=5",
            )?;
        }
        r(
            "subagents.provider",
            "<config>",
            SUBAGENT_PROVIDERS.contains(&self.subagents.provider.as_str()),
            "must be x-agents | ide | auto | off",
        )?;
        r(
            "lessons.min_success_ratio",
            "<config>",
            (0.0..=1.0).contains(&self.lessons.min_success_ratio),
            "must be 0..=1",
        )?;
        Ok(())
    }
}

fn lookup<'a>(v: &'a toml::Value, dotted: &str) -> Option<&'a toml::Value> {
    let mut cur = v;
    for part in dotted.split('.') {
        cur = cur.get(part)?;
    }
    Some(cur)
}

/// An env override as the type of its key. A value that does not parse is an error, never a
/// silent `false` / `0` (e.g. `TRUE` used to turn the design-approval gate off).
fn coerce_scalar(value: String, known: Option<&toml::Value>) -> Result<toml::Value, String> {
    let v = value.trim();
    Ok(match known {
        Some(toml::Value::Boolean(_)) => match v.to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" | "on" => toml::Value::Boolean(true),
            "false" | "0" | "no" | "off" => toml::Value::Boolean(false),
            _ => return Err(format!("`{v}` is not a boolean")),
        },
        Some(toml::Value::Integer(_)) => {
            toml::Value::Integer(v.parse().map_err(|_| format!("`{v}` is not an integer"))?)
        }
        Some(toml::Value::Float(_)) => {
            toml::Value::Float(v.parse().map_err(|_| format!("`{v}` is not a number"))?)
        }
        _ => toml::Value::String(value),
    })
}
