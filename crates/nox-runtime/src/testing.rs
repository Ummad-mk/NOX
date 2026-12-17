//! Test support (scenario suites, benchmarks): create a run whose plan is already accepted, without
//! the manual design/decompose round trips. The integration branch is provisioned for real; the
//! design steps are recorded as events so the log replays to the same `running` state.

use crate::open_project_store;
use nox_exec::provision_branch;
use nox_protocol::*;
use std::path::Path;

/// Seed run `R<n>` with `plan` accepted on an integration branch from the project's `HEAD`.
/// Returns the run id. The project must be a git repo with `.nox/` initialised.
pub fn seed_run(root: &Path, goal: &str, plan: &Plan) -> Result<i64, String> {
    seed_run_with(root, goal, plan, &[])
}

/// [`seed_run`] with design acceptance checks (run by the final acceptance).
pub fn seed_run_with(
    root: &Path,
    goal: &str,
    plan: &Plan,
    acceptance: &[Acceptance],
) -> Result<i64, String> {
    seed_run_designed(root, goal, plan, acceptance, &[], &[])
}

/// [`seed_run_with`] with the design's contracts and the paths of its (frozen) stubs.
pub fn seed_run_designed(
    root: &Path,
    goal: &str,
    plan: &Plan,
    acceptance: &[Acceptance],
    contracts: &[Contract],
    stubs: &[&str],
) -> Result<i64, String> {
    let mut store = open_project_store(root).map_err(|e| e.to_string())?;
    let artifacts =
        nox_store::ArtifactStore::new(root.join(".nox/artifacts")).map_err(|e| e.to_string())?;
    let put = |v: serde_json::Value| artifacts.put(v.to_string().as_bytes(), "json").ok();
    // a whole design, so the planner paths (split, replan) can load it like a real one
    let design = Design {
        design_version: 1,
        summary: "seeded".into(),
        constraints: vec![],
        tech: Tech {
            language: TechLanguage::Other,
            framework: None,
            database: None,
            libraries: vec![],
            package_manager: PackageManager::None,
            test_runner: vec![],
            lint_commands: vec![],
            typecheck_commands: vec![],
            build_commands: vec![],
            impacted_test_argv: None,
        },
        components: vec![],
        layout: vec![],
        stubs: stubs
            .iter()
            .map(|p| Stub {
                path: p.to_string(),
                content: String::new(),
            })
            .collect(),
        test_files: vec![],
        contracts: contracts.to_vec(),
        conventions: Conventions {
            naming: "snake_case".into(),
            errors: "raise".into(),
            dates: "ISO 8601".into(),
            logging: "none".into(),
            imports: "absolute".into(),
            other: vec![],
        },
        acceptance: acceptance.to_vec(),
        risks: vec![],
    };
    let design = put(serde_json::to_value(&design).map_err(|e| e.to_string())?);
    let plan_json = put(serde_json::to_value(plan).map_err(|e| e.to_string())?);
    let run_id = store.max_run_id().map_err(|e| e.to_string())? + 1;
    let b = provision_branch(root, run_id, "HEAD").map_err(|e| e.to_string())?;
    let ts = nox_store::now_rfc3339_ms();
    let mut batch: Vec<(Option<String>, EventPayload)> = vec![
        (
            None,
            EventPayload::RunCreated {
                goal: goal.into(),
                config_hash: String::new(),
            },
        ),
        (
            None,
            EventPayload::DesignRequested {
                request_id: format!("R{run_id}-design-1"),
                prompt_artifact: None,
                planner_kind: PlannerKind::Design,
                prompt_version: None,
            },
        ),
        (
            None,
            EventPayload::DesignReceived {
                request_id: format!("R{run_id}-design-1"),
                raw_artifact: None,
                parsed_artifact: design,
                lint_errors: vec![],
            },
        ),
        (
            None,
            EventPayload::DesignApproved {
                design_version: 1,
                note: Some("seeded".into()),
            },
        ),
        (
            None,
            EventPayload::IntegrationProvisioned {
                branch: b.branch.clone(),
                worktree: b.worktree.display().to_string(),
                base_commit: b.base_commit.clone(),
            },
        ),
        (
            None,
            EventPayload::StubsCommitted {
                commit: b.base_commit.clone(),
                files: vec![],
            },
        ),
        (
            None,
            EventPayload::PlanRequested {
                request_id: format!("R{run_id}-decompose-1"),
                prompt_artifact: None,
                planner_kind: PlannerKind::Decompose,
                prompt_version: None,
            },
        ),
        (
            None,
            EventPayload::PlanReceived {
                request_id: format!("R{run_id}-decompose-1"),
                raw_artifact: None,
                parsed_artifact: plan_json.clone(),
                lint_errors: vec![],
            },
        ),
    ];
    for t in &plan.tasks {
        let group_id = plan
            .groups
            .iter()
            .find(|g| g.task_ids.contains(&t.id))
            .map(|g| g.id.clone());
        batch.push((
            Some(t.id.clone()),
            EventPayload::TaskCreated {
                card_artifact: None,
                parent: None,
                card: Some(Box::new(t.clone())),
                group_id,
            },
        ));
    }
    batch.push((
        None,
        EventPayload::PlanAccepted {
            plan_artifact: plan_json,
            task_count: plan.tasks.len() as u32,
            group_count: plan.groups.len() as u32,
        },
    ));
    let new = batch
        .into_iter()
        .map(|(task_id, payload)| NewEvent {
            run_id,
            ts: ts.clone(),
            task_id,
            attempt: None,
            candidate: None,
            payload,
        })
        .collect();
    store.append(new).map_err(|e| e.to_string())?;
    store.flush().map_err(|e| e.to_string())?;
    Ok(run_id)
}
