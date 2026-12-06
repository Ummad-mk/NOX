use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use nox_runtime::config::{load_with, Config, LevelsMode, DEFAULT_TOML};

struct TempProject(PathBuf);

impl TempProject {
    fn new() -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("nox-cfg-test-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn write(&self, name: &str, text: &str) -> PathBuf {
        let path = self.0.join(name);
        std::fs::write(&path, text).unwrap();
        path
    }

    fn project_toml(&self, text: &str) {
        self.write("nox.toml", text);
    }
}

impl Drop for TempProject {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn load(
    project: &TempProject,
    user: Option<&PathBuf>,
    env: &[(&str, &str)],
) -> Result<Config, String> {
    let env: Vec<(String, String)> = env
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    let user = user.map(|p| p.as_path());
    load_with(&project.0, user, Some(&env)).map_err(|e| e.to_string())
}

#[test]
fn defaults_match_spec_values() {
    let c = Config::default();
    assert_eq!(c.planner.mode, nox_runtime::config::PlannerMode::Manual);
    assert_eq!(c.planner.api_key_env, "NOX_PLANNER_KEY");
    assert!(c.planner.approve_design);
    assert_eq!(c.executor.adapter, "opencode");
    assert_eq!(c.executor.default_timeout_s, 900);
    assert_eq!(c.models.list.len(), 1);
    assert_eq!(c.models.list[0].id, "local-8b");
    assert_eq!(c.models.list[0].context_window_tokens, 8192);
    assert_eq!(c.models.list[0].default_level, 4);
    assert_eq!(c.levels.mode, LevelsMode::Auto);
    assert_eq!(c.limits.max_attempts_per_task, 6);
    assert_eq!(c.limits.max_attempts_run, 150);
    assert_eq!(c.limits.max_tasks, 400);
    assert_eq!(c.parallel.max_parallel_agents, 1);
    assert_eq!(c.parallel.min_free_ram_mb, 2048);
    assert_eq!(c.verification.flaky_rerun, 2);
    assert_eq!(c.verification.default_check_timeout_s, 300);
    assert_eq!(c.verification.allowed_programs.len(), 28);
    assert_eq!(c.search.candidates_max, 4);
    assert!(c.security.redact_secrets);
    assert_eq!(c.lessons.max_inject, 2);
    assert_eq!(c.ui.tui_refresh_ms, 250);
    assert!(c.environment.setup_commands.is_empty());
}

#[test]
fn template_parses_to_defaults() {
    let parsed: Config = toml::from_str(DEFAULT_TOML).unwrap();
    assert_eq!(parsed, Config::default());
}

#[test]
fn unknown_key_is_rejected_with_file_and_key() {
    let project = TempProject::new();
    project.project_toml("[limits]\nmax_attempts_per_task = 6\nbogus_key = 1\n");
    let err = load(&project, None, &[]).unwrap_err();
    assert!(err.contains("bogus_key"), "message: {err}");
    assert!(err.contains("nox.toml"), "message: {err}");
}

#[test]
fn bad_range_names_key_and_file() {
    let project = TempProject::new();
    project.project_toml("[parallel]\nmax_parallel_agents = 0\n");
    let err = load(&project, None, &[]).unwrap_err();
    assert!(
        err.contains("parallel.max_parallel_agents"),
        "message: {err}"
    );
    assert!(err.contains("nox.toml"), "message: {err}");
}

#[test]
fn layering_defaults_user_project_env() {
    let project = TempProject::new();
    let user = project.write("user.toml", "[limits]\nmax_attempts_per_task = 9\n");

    // user layer applies over defaults
    let c = load(&project, Some(&user), &[]).unwrap();
    assert_eq!(c.limits.max_attempts_per_task, 9);

    // project overrides user
    project.project_toml("[limits]\nmax_attempts_per_task = 3\n");
    let c = load(&project, Some(&user), &[]).unwrap();
    assert_eq!(c.limits.max_attempts_per_task, 3);

    // env overrides project
    let c = load(
        &project,
        Some(&user),
        &[("NOX_LIMITS_MAX_ATTEMPTS_PER_TASK", "7")],
    )
    .unwrap();
    assert_eq!(c.limits.max_attempts_per_task, 7);
}

#[test]
fn env_applies_to_scalars_only() {
    let project = TempProject::new();
    let c = load(
        &project,
        None,
        &[
            ("NOX_PLANNER_APPROVE_DESIGN", "false"),
            ("NOX_LEVELS_MODE", "3"),
            ("NOX_VERIFICATION_ALLOWED_PROGRAMS", "only-this"),
        ],
    )
    .unwrap();
    assert!(!c.planner.approve_design);
    assert_eq!(c.levels.mode, LevelsMode::Level(3));
    // arrays are never overridden via env
    assert!(c
        .verification
        .allowed_programs
        .contains(&"cargo".to_string()));
    assert!(!c
        .verification
        .allowed_programs
        .contains(&"only-this".to_string()));
}

#[test]
fn env_parse_error_names_variable() {
    let project = TempProject::new();
    let err = load(
        &project,
        None,
        &[("NOX_PARALLEL_MAX_PARALLEL_AGENTS", "abc")],
    )
    .unwrap_err();
    assert!(
        err.contains("NOX_PARALLEL_MAX_PARALLEL_AGENTS"),
        "message: {err}"
    );
}

#[test]
fn levels_mode_accepts_integer_and_string() {
    let project = TempProject::new();
    project.project_toml("[levels]\nmode = 5\n");
    let c = load(&project, None, &[]).unwrap();
    assert_eq!(c.levels.mode, LevelsMode::Level(5));

    project.project_toml("[levels]\nmode = \"auto\"\n");
    let c = load(&project, None, &[]).unwrap();
    assert_eq!(c.levels.mode, LevelsMode::Auto);

    project.project_toml("[levels]\nmode = 9\n");
    let err = load(&project, None, &[]).unwrap_err();
    assert!(err.contains("levels.mode"), "message: {err}");
}

#[test]
fn multiple_models_and_empty_list_validation() {
    let project = TempProject::new();
    project.project_toml(
        "[[models.list]]\nid = \"a\"\nendpoint = \"http://localhost:1/v1\"\n\
         [[models.list]]\nid = \"b\"\nendpoint = \"http://localhost:2/v1\"\n",
    );
    let c = load(&project, None, &[]).unwrap();
    assert_eq!(c.models.list.len(), 2);
    assert_eq!(c.models.list[1].id, "b");

    project.project_toml("[models]\nlist = []\n");
    let err = load(&project, None, &[]).unwrap_err();
    assert!(err.contains("models.list"), "message: {err}");
}
