//! Config tests: unknown key, bad range, layering, env overrides. (NOX spec 2.8 + Phase 1.)

use nox_store::Config;

fn tmp(name: &str, content: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("nox-cfg-{}-{}", name, std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join("nox.toml");
    std::fs::write(&p, content).unwrap();
    p
}

#[test]
fn defaults_load() {
    let c = Config::load(None, None, std::iter::empty::<(&str, &str)>()).unwrap();
    assert_eq!(c.limits.max_attempts_per_task, 6);
    assert_eq!(c.parallel.max_parallel_agents, 1);
    assert_eq!(c.planner.mode, nox_store::config::PlannerMode::Manual);
    assert!(c
        .verification
        .allowed_programs
        .contains(&"cargo".to_string()));
    assert_eq!(c.executor.adapter, "opencode");
}

#[test]
fn unknown_key_is_error_naming_key_and_file() {
    let p = tmp("unknown", "[planner]\nmodde = \"manual\"\n");
    let err = Config::load(None, Some(&p), std::iter::empty::<(&str, &str)>()).unwrap_err();
    let s = err.to_string();
    assert!(s.contains("planner.modde") || s.contains("modde"), "{s}");
    assert!(
        s.contains(p.file_name().unwrap().to_str().unwrap()) || s.contains(p.to_str().unwrap()),
        "{s}"
    );
    std::fs::remove_dir_all(p.parent().unwrap()).ok();
}

#[test]
fn shared_env_takes_any_variable_name_but_nothing_else_is_loosened() {
    let p = tmp(
        "shared-env",
        "[verification]\nshared_env = { CARGO_TARGET_DIR = \"{root}/t\", ANY_NAME = \"x\" }\n",
    );
    let c = Config::load(None, Some(&p), std::iter::empty::<(&str, &str)>()).unwrap();
    assert_eq!(c.verification.shared_env["CARGO_TARGET_DIR"], "{root}/t");
    assert_eq!(c.verification.shared_env["ANY_NAME"], "x");
    let defaults = Config::load(None, None, std::iter::empty::<(&str, &str)>()).unwrap();
    assert!(defaults.verification.shared_env.is_empty());
    // a typo next to it is still caught
    let p = tmp(
        "shared-env-typo",
        "[verification]\nshared_envv = { A = \"x\" }\n",
    );
    let err = Config::load(None, Some(&p), std::iter::empty::<(&str, &str)>()).unwrap_err();
    assert!(err.to_string().contains("shared_envv"), "{err}");
    std::fs::remove_dir_all(p.parent().unwrap()).ok();
}

#[test]
fn bad_range_is_error() {
    let p = tmp("range", "[parallel]\nmax_parallel_agents = 0\n");
    let err = Config::load(None, Some(&p), std::iter::empty::<(&str, &str)>()).unwrap_err();
    assert!(err.to_string().contains("max_parallel_agents"), "{err}");
    std::fs::remove_dir_all(p.parent().unwrap()).ok();
}

#[test]
fn layering_user_project_env() {
    let user = tmp(
        "user",
        "[limits]\nmax_attempts_per_task = 3\nmax_tasks = 10\n",
    );
    let project = tmp("project", "[limits]\nmax_tasks = 99\n");
    let env = [("NOX_LIMITS_MAX_TASKS", "5")];
    let c = Config::load(Some(&user), Some(&project), env).unwrap();
    assert_eq!(c.limits.max_attempts_per_task, 3); // from user
    assert_eq!(c.limits.max_tasks, 5); // env wins over project(99) + user(10)
    std::fs::remove_dir_all(user.parent().unwrap()).ok();
    std::fs::remove_dir_all(project.parent().unwrap()).ok();
}

#[test]
fn env_scalar_only_known_keys() {
    let env = [
        ("NOX_PARALLEL_MAX_PARALLEL_AGENTS", "2"),
        ("NOX_BOGUS_KEY", "x"),
        ("NOX_LIMITS_MAX_ATTEMPTS_PER_TASK", "9"),
    ];
    let c = Config::load(None, None, env).unwrap();
    assert_eq!(c.parallel.max_parallel_agents, 2);
    assert_eq!(c.limits.max_attempts_per_task, 9);
}

#[test]
fn env_values_that_do_not_parse_are_errors() {
    for v in ["TRUE", "On", " yes "] {
        let c = Config::load(None, None, [("NOX_PLANNER_APPROVE_DESIGN", v)]).unwrap();
        assert!(c.planner.approve_design, "{v}");
    }
    let c = Config::load(None, None, [("NOX_PLANNER_APPROVE_DESIGN", "OFF")]).unwrap();
    assert!(!c.planner.approve_design);
    for (k, v) in [
        ("NOX_PLANNER_APPROVE_DESIGN", "maybe"),
        ("NOX_LIMITS_MAX_TASKS", "15m"),
    ] {
        let e = Config::load(None, None, [(k, v)]).unwrap_err();
        assert!(e.to_string().contains(k), "{e}");
    }
}
