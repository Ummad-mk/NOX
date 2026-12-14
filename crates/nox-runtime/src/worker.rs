//! One attempt on its own thread (spec Phase 4 per-attempt procedure + 8.4): worktree → adapter
//! process → commit → diff + write-jail → pre-merge checks. The worker never touches the event store;
//! it sends event batches to the main loop, which appends them (single writer) and drops batches of
//! attempts that are no longer in flight.

use crate::backends::BackendSpec;
use nox_core::classify::{self, CheckResult, ClassifyInput};
use nox_exec::adapter_host::{AdapterError, AdapterHost, AdapterSpec, RunLimits, RunOutcome};
use nox_exec::attempt;
use nox_protocol::*;
use nox_store::ArtifactStore;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// Messages from worker / merge threads to the main loop.
#[derive(Debug)]
pub enum Msg {
    /// events of one attempt; appended only while that attempt is still in flight
    Events {
        task_id: String,
        attempt: u32,
        events: Vec<EventPayload>,
    },
    /// an attempt thread finished (its worktree may now be discarded)
    Exited { task_id: String, attempt: u32 },
    /// red checks mentioned a not-implemented marker; `paths` are the existing files named in
    /// the failing output (sent just before the `Events` batch carrying the failure)
    StubHit {
        task_id: String,
        attempt: u32,
        paths: Vec<String>,
    },
    /// a checkpoint / final acceptance finished on the merge consumer; when it names a culprit
    /// the consumer waits for `MergeMsg::Reset` (or `Continue`) before merging anything else
    Checkpoint {
        final_: bool,
        outcome: crate::checkpoint::CkptOutcome,
    },
    /// the merge consumer finished one item (`git_error`: failed for a reason other than content)
    MergeDone {
        task_id: String,
        git_error: Option<String>,
    },
}

/// Counting semaphore bounding concurrent check runs (`parallel.max_parallel_checks`).
pub struct Semaphore {
    free: Mutex<usize>,
    cv: Condvar,
}

pub struct Permit<'a>(&'a Semaphore);

impl Semaphore {
    pub fn new(n: usize) -> Semaphore {
        Semaphore {
            free: Mutex::new(n.max(1)),
            cv: Condvar::new(),
        }
    }
    pub fn acquire(&self) -> Permit<'_> {
        let mut f = self.free.lock().unwrap_or_else(|e| e.into_inner());
        while *f == 0 {
            f = self.cv.wait(f).unwrap_or_else(|e| e.into_inner());
        }
        *f -= 1;
        Permit(self)
    }
}

impl Drop for Permit<'_> {
    fn drop(&mut self) {
        let mut f = self.0.free.lock().unwrap_or_else(|e| e.into_inner());
        *f += 1;
        self.0.cv.notify_one();
    }
}

/// Everything a check run needs; shared by attempt workers and the merge consumer.
#[derive(Clone)]
pub struct CheckEnv {
    pub allowed_programs: Vec<String>,
    pub default_check_timeout_s: u64,
    pub flaky_rerun: u32,
    pub run_all_checks: bool,
    /// env for every command check, `{root}` already expanded (`[verification] shared_env`)
    pub shared_env: std::collections::BTreeMap<String, String>,
    /// where passed checks are remembered for this run; `None` turns the cache off
    pub cache_dir: Option<PathBuf>,
    /// judges `signature` checks against the design's contracts; `None` skips them
    pub sig: Option<Arc<dyn nox_verify::SigCheck>>,
    pub sem: Arc<Semaphore>,
    pub artifacts_dir: PathBuf,
    /// a check set starts only with this much free RAM (polled every second)
    pub min_free_ram_mb: u64,
    /// give up waiting for RAM after this long and run anyway
    pub ram_wait_max: std::time::Duration,
}

/// Block until `free_ram_mb ≥ min` (spec 8.3 verification scheduling), at most `max`.
pub fn wait_for_ram(min: u64, max: std::time::Duration) {
    if min == 0 {
        return;
    }
    let start = std::time::Instant::now();
    while crate::free_ram_mb() < min && start.elapsed() < max {
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
}

pub struct Verified {
    pub events: Vec<EventPayload>,
    pub passed: bool,
    pub classified: Option<classify::Classified>,
    /// combined output of the failed checks (tail)
    pub output: String,
}

/// Files in `wt` named by `output` when it carries a not-implemented marker (a call into another
/// task's stub). Tokens are split on whitespace, quotes, brackets, `,` and `:` (so `a.py:12` works).
pub fn stub_paths(output: &str, wt: &Path) -> Vec<String> {
    let markers = classify::not_implemented_markers();
    if !markers.iter().any(|m| output.contains(m.as_str())) {
        return vec![];
    }
    let root = wt.display().to_string();
    let mut out: Vec<String> = output
        .split(|c: char| c.is_whitespace() || "\"'`()[]{}<>,:;=".contains(c))
        .map(|t| t.trim_end_matches('.'))
        .map(|t| t.strip_prefix(&root).unwrap_or(t).trim_start_matches('/'))
        .map(|t| t.strip_prefix("./").unwrap_or(t))
        .filter(|t| !t.is_empty() && t.contains('.') && !t.starts_with(".."))
        .filter(|t| wt.join(t).is_file())
        .map(str::to_string)
        .collect();
    out.sort();
    out.dedup();
    out
}

const EXCERPT_CAP: usize = 8 * 1024;

/// Run `checks` in `wt` (holding a check permit) and describe the result as events.
pub fn verify(checks: &[Check], wt: &Path, phase: CheckPhase, env: &CheckEnv) -> Verified {
    let outs = {
        let _permit = env.sem.acquire();
        wait_for_ram(env.min_free_ram_mb, env.ram_wait_max);
        let has_command = checks.iter().any(|c| matches!(c, Check::Command { .. }));
        let cache = env
            .cache_dir
            .as_deref()
            .filter(|_| has_command)
            .and_then(|d| crate::check_cache::TreeCache::open(d, wt));
        nox_verify::run_checks(
            checks,
            &nox_verify::VerifyCfg {
                worktree: wt,
                allowed_programs: &env.allowed_programs,
                default_check_timeout_s: env.default_check_timeout_s,
                flaky_rerun: env.flaky_rerun,
                run_all_checks: env.run_all_checks,
                shared_env: &env.shared_env,
                cache: cache.as_ref().map(|c| c as &dyn nox_verify::PassCache),
                sig: env.sig.as_deref(),
            },
        )
    };
    let artifacts = ArtifactStore::new(&env.artifacts_dir).ok();
    let mut events = Vec::new();
    let mut failed = Vec::new();
    let mut skipped = Vec::new();
    let mut results = Vec::new();
    let mut output = String::new();
    for o in &outs {
        let output_artifact = if o.output.is_empty() {
            None
        } else {
            artifacts
                .as_ref()
                .and_then(|a| a.put(o.output.as_bytes(), "check_output").ok())
        };
        events.push(EventPayload::CheckFinished {
            check_id: o.check_id.clone(),
            phase,
            status: o.status,
            duration_ms: o.duration_ms,
            output_artifact,
            normalized_error_sig: None,
        });
        match o.status {
            CheckStatus::Fail | CheckStatus::Error | CheckStatus::Timeout => {
                failed.push(o.check_id.clone());
                output.push_str(&o.output);
                output.push('\n');
            }
            CheckStatus::Skipped => skipped.push(o.check_id.clone()),
            CheckStatus::Pass | CheckStatus::Flaky => {}
        }
        if let Some(c) = checks.iter().find(|c| c.id() == o.check_id) {
            results.push(CheckResult {
                id: o.check_id.clone(),
                tier: c.tier(),
                kind: classify::check_kind(c.kind()),
                status: o.status,
                output_excerpt: tail(&o.output, EXCERPT_CAP),
            });
        }
    }
    // fail-fast leaves later checks unrun
    for c in checks {
        if !outs.iter().any(|o| o.check_id == c.id()) {
            skipped.push(c.id().to_string());
        }
    }
    let passed = failed.is_empty();
    events.push(EventPayload::ChecksFinished {
        phase,
        all_passed: passed,
        failed_check_ids: failed,
        skipped_check_ids: skipped,
    });
    // project files let the classifier tell a module the agent could not see (CONTEXT_MISSING,
    // ladder R3) from a library nobody allowed (IMPORT_MISSING)
    let classified = (!passed).then(|| {
        classify::classify(&ClassifyInput {
            phase: Some(phase),
            checks: results,
            included_files: tracked_files(wt),
            output: tail(&output, EXCERPT_CAP),
            ..Default::default()
        })
    });
    Verified {
        events,
        passed,
        classified,
        output: tail(&output, EXCERPT_CAP),
    }
}

/// Files git tracks in `wt`.
fn tracked_files(wt: &Path) -> Vec<String> {
    nox_exec::git::run(wt, &["ls-files"])
        .ok()
        .filter(|o| o.ok())
        .map(|o| o.stdout.lines().map(str::to_string).collect())
        .unwrap_or_default()
}

/// `rel` stays inside the directory it is joined to: no root, drive, `..` or `.` parts.
fn plain_relative(rel: &str) -> bool {
    !rel.is_empty()
        && Path::new(rel)
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)))
}

fn tail(s: &str, cap: usize) -> String {
    if s.len() <= cap {
        return s.to_string();
    }
    let mut start = s.len() - cap;
    while !s.is_char_boundary(start) {
        start += 1;
    }
    s[start..].to_string()
}

pub fn failure(class: FailureClass, signature: &str, evidence: &str) -> EventPayload {
    EventPayload::FailureClassified {
        class,
        signature: signature.to_string(),
        evidence_excerpt: tail(evidence, 1200),
    }
}

fn finished(status: AdapterRunStatus, summary: impl Into<String>) -> EventPayload {
    let s: String = summary.into();
    EventPayload::AttemptFinished {
        status,
        summary: (!s.is_empty()).then(|| tail(&s, 500)),
        output_artifact: None,
        tokens: None,
    }
}

/// `retry_after_s` from a rate-limit error's `data` (spec 2.13 error codes).
fn retry_after_s(o: &RunOutcome) -> Option<u64> {
    match o {
        RunOutcome::RpcError(e) => e.data.as_ref()?.get("retry_after_s")?.as_u64(),
        _ => None,
    }
}

pub struct AttemptJob {
    pub root: PathBuf,
    pub run_id: i64,
    pub card: TaskCard,
    pub attempt: u32,
    pub base_commit: String,
    pub backend: BackendSpec,
    pub level: u8,
    pub prompt: String,
    pub prompt_hash: String,
    pub stall_timeout_s: u64,
    pub checks: CheckEnv,
    /// files written into the worktree before the agent starts (e.g. a subagent charter) and
    /// removed again before the commit step; paths the worktree already has are skipped
    pub setup_files: Vec<(String, String)>,
    pub env: Vec<(String, String)>,
    pub cancel: Arc<AtomicBool>,
    pub tx: Sender<Msg>,
}

/// Thread body: run the attempt, then always report `Exited`.
pub fn run_attempt(job: AttemptJob) {
    let send = |events: Vec<EventPayload>| {
        let _ = job.tx.send(Msg::Events {
            task_id: job.card.id.clone(),
            attempt: job.attempt,
            events,
        });
    };
    pipeline(&job, &send);
    let _ = job.tx.send(Msg::Exited {
        task_id: job.card.id.clone(),
        attempt: job.attempt,
    });
}

fn pipeline(job: &AttemptJob, send: &dyn Fn(Vec<EventPayload>)) {
    let cancelled = || job.cancel.load(Ordering::SeqCst);
    let card = &job.card;
    let wt = match attempt::create_worktree(
        &job.root,
        job.run_id,
        &card.id,
        job.attempt,
        &job.base_commit,
    ) {
        Ok(w) => w,
        Err(e) => {
            let msg = format!("worktree: {e}");
            send(vec![
                finished(AdapterRunStatus::Crashed, &msg),
                failure(FailureClass::Infra, "INFRA:worktree", &msg),
            ]);
            return;
        }
    };
    send(vec![EventPayload::WorktreeCreated {
        path: wt.path.display().to_string(),
        branch: wt.branch.clone(),
        base_commit: wt.base_commit.clone(),
    }]);
    if cancelled() {
        return;
    }
    // the shallowest directories created only for setup files (and whatever the agent puts there)
    let mut scratch_dirs: Vec<String> = vec![];
    for (rel, _) in &job.setup_files {
        let parts: Vec<&str> = rel.split('/').collect();
        if let Some(d) = (1..parts.len())
            .map(|n| parts[..n].join("/"))
            .find(|d| !wt.path.join(d).exists())
        {
            if !scratch_dirs.contains(&d) {
                scratch_dirs.push(d);
            }
        }
    }
    // only files the worktree does not have yet: a tracked file with the same path (a project
    // skill) must be neither overwritten nor deleted by the cleanup before the commit
    let setup_files: Vec<&String> = job
        .setup_files
        .iter()
        .filter(|(rel, _)| plain_relative(rel) && !wt.path.join(rel).exists())
        .map(|(rel, content)| {
            let p = wt.path.join(rel);
            if let Some(d) = p.parent() {
                let _ = std::fs::create_dir_all(d);
            }
            let _ = std::fs::write(p, content);
            rel
        })
        .collect();

    let spec = AdapterSpec {
        argv: job.backend.argv.clone(),
        cwd: wt.path.clone(),
        env_allow: job.backend.env_allow.clone(),
        env: job.env.clone(),
        init_timeout: Duration::from_secs(30),
    };
    let mut host = match AdapterHost::spawn(&spec) {
        Ok(h) => h,
        Err(e) => {
            // a wrong protocol / refused initialize will not fix itself → needs a human (ENV)
            let class = match e {
                AdapterError::ProtocolMismatch { .. }
                | AdapterError::InitFailed(_)
                | AdapterError::NotFound(_) => FailureClass::Env,
                _ => FailureClass::Infra,
            };
            send(vec![
                finished(AdapterRunStatus::Crashed, e.to_string()),
                failure(class, e.code(), &e.to_string()),
            ]);
            return;
        }
    };
    send(vec![EventPayload::AttemptStarted {
        model_id: job.backend.id.clone(),
        level: job.level,
        prompt_hash: job.prompt_hash.clone(),
    }]);

    let params = RunTaskParams {
        task_id: card.id.clone(),
        attempt: job.attempt,
        candidate: 1,
        workdir: wt.path.display().to_string(),
        prompt: job.prompt.clone(),
        model: RunTaskModel {
            id: if job.backend.model.is_empty() {
                job.backend.id.clone()
            } else {
                job.backend.model.clone()
            },
            endpoint: String::new(),
            api_key_env: String::new(),
        },
        edit_format: EditFormat::WholeFile,
        allowed_write_globs: card.files_write.clone(),
        timeout_s: job.backend.timeout_s,
    };
    let limits = RunLimits {
        timeout: Duration::from_secs(job.backend.timeout_s.max(1)),
        stall: (job.stall_timeout_s > 0).then(|| Duration::from_secs(job.stall_timeout_s)),
        grace: Duration::from_secs(3),
    };
    let mut last = Instant::now() - Duration::from_secs(1);
    let outcome = host.run_task(&params, limits, &job.cancel, |m| {
        if last.elapsed() >= Duration::from_millis(500) {
            last = Instant::now();
            send(vec![EventPayload::AdapterProgress {
                message: tail(m, 300),
            }]);
        }
    });
    let stderr = host.stderr_tail();
    host.shutdown(Duration::from_secs(2));

    let tokens: Option<u64>;
    let summary = match outcome {
        // whoever cancelled decides what happens to the task
        RunOutcome::Cancelled => return,
        RunOutcome::Timeout => {
            send(vec![
                finished(AdapterRunStatus::Timeout, "adapter timed out"),
                failure(
                    FailureClass::Timeout,
                    "TIMEOUT:adapter",
                    "adapter timed out",
                ),
            ]);
            return;
        }
        RunOutcome::Stalled => {
            send(vec![
                finished(AdapterRunStatus::Timeout, "adapter stalled (no progress)"),
                failure(FailureClass::Timeout, "TIMEOUT:stall", "no progress"),
            ]);
            return;
        }
        o if o.is_infra() => {
            let detail = match &o {
                RunOutcome::RpcError(e) => format!("{} {}", e.code, e.message),
                RunOutcome::Crashed { stderr_tail } => stderr_tail.clone(),
                _ => String::new(),
            };
            // the agent ran out of memory: a counted failure that lowers the cap, not a free restart
            if matches!(o, RunOutcome::Crashed { .. }) && classify::is_oom(&detail) {
                send(vec![
                    finished(AdapterRunStatus::Crashed, &detail),
                    failure(FailureClass::Oom, "OOM:adapter", &detail),
                ]);
                return;
            }
            let sig = match &o {
                RunOutcome::RpcError(e) => format!("INFRA:rpc{}", e.code),
                _ => "INFRA:adapter_crashed".into(),
            };
            let mut events = vec![
                finished(AdapterRunStatus::Crashed, &detail),
                failure(FailureClass::Infra, &sig, &detail),
            ];
            // the provider said when to come back (HTTP Retry-After): that replaces the schedule
            if let Some(s) = retry_after_s(&o) {
                events.push(EventPayload::BackoffScheduled {
                    target: job.backend.id.clone(),
                    delay_ms: s * 1000,
                    reason: "retry_after".into(),
                });
            }
            send(events);
            return;
        }
        RunOutcome::RpcError(e) if e.code == rpc_error::AGENT_ENV => {
            send(vec![
                finished(AdapterRunStatus::Failed, &e.message),
                failure(FailureClass::Env, "ENV:agent", &e.message),
            ]);
            return;
        }
        RunOutcome::RpcError(e) => {
            let detail = format!("{} {}", e.code, e.message);
            send(vec![
                finished(AdapterRunStatus::Failed, &detail),
                failure(
                    FailureClass::Unknown,
                    &format!("ADAPTER_ERROR:{}", e.code),
                    &detail,
                ),
            ]);
            return;
        }
        RunOutcome::Crashed { .. } => unreachable!("crash is infra"),
        RunOutcome::Completed(r) => {
            tokens = Some(r.tokens_in + r.tokens_out).filter(|n| *n > 0);
            r.summary
        }
    };
    let finished = |status, summary: &str| match finished(status, summary) {
        EventPayload::AttemptFinished {
            status,
            summary,
            output_artifact,
            ..
        } => EventPayload::AttemptFinished {
            status,
            summary,
            output_artifact,
            tokens,
        },
        e => e,
    };
    if cancelled() {
        return;
    }

    // NOX decides from the diff and the checks, never from the adapter's own status
    for rel in &setup_files {
        let _ = std::fs::remove_file(wt.path.join(rel));
    }
    for d in &scratch_dirs {
        let _ = std::fs::remove_dir_all(wt.path.join(d));
    }
    match attempt::commit_attempt(&wt.path, &card.id, job.attempt) {
        Err(e) => {
            let msg = format!("commit: {e}");
            send(vec![
                finished(AdapterRunStatus::Crashed, &msg),
                failure(FailureClass::Infra, "INFRA:commit", &msg),
            ]);
            return;
        }
        Ok(None) => {
            let evidence = if summary.is_empty() {
                stderr
            } else {
                summary.clone()
            };
            send(vec![
                finished(AdapterRunStatus::Failed, &summary),
                failure(
                    FailureClass::EditApplyFailed,
                    "EDIT_APPLY_FAILED:no_changes",
                    &format!("the agent produced no changes. {evidence}"),
                ),
            ]);
            return;
        }
        Ok(Some(_)) => {}
    }
    let diff = match attempt::compute_diff(&wt.path, &wt.base_commit) {
        Ok(d) => d,
        Err(e) => {
            let msg = format!("diff: {e}");
            send(vec![
                finished(AdapterRunStatus::Crashed, &msg),
                failure(FailureClass::Infra, "INFRA:diff", &msg),
            ]);
            return;
        }
    };
    send(vec![
        finished(AdapterRunStatus::Produced, &summary),
        EventPayload::DiffComputed {
            diff_artifact: None,
            files_changed: diff.files_changed.clone(),
            lines_added: diff.lines_added,
            lines_removed: diff.lines_removed,
        },
    ]);
    let violations = attempt::write_jail(&diff, &card.files_write);
    if !violations.is_empty() {
        let detail = format!("changed outside files_write: {}", violations.join(", "));
        send(vec![
            EventPayload::BoundaryViolation {
                paths: violations.clone(),
            },
            failure(
                FailureClass::BoundaryViolation,
                &format!("BOUNDARY_VIOLATION:{}", violations.join(",")),
                &detail,
            ),
        ]);
        return;
    }
    if cancelled() {
        return;
    }
    let v = verify(&card.checks, &wt.path, CheckPhase::PreMerge, &job.checks);
    let mut events = v.events;
    if v.classified.is_some() {
        let paths = stub_paths(&v.output, &wt.path);
        if !paths.is_empty() {
            let _ = job.tx.send(Msg::StubHit {
                task_id: card.id.clone(),
                attempt: job.attempt,
                paths,
            });
        }
    }
    if let Some(c) = v.classified {
        events.push(EventPayload::FailureClassified {
            class: c.class,
            signature: c.signature_strict,
            evidence_excerpt: c.evidence_excerpt,
        });
    }
    send(events);
}

#[cfg(test)]
mod tests {
    use super::plain_relative;

    #[test]
    fn setup_paths_must_stay_inside_the_worktree() {
        assert!(plain_relative(".opencode/skills/x/SKILL.md"));
        assert!(!plain_relative(""));
        assert!(!plain_relative("../escape.md"));
        assert!(!plain_relative("a/../../escape.md"));
        assert!(!plain_relative("/etc/passwd"));
        #[cfg(windows)]
        assert!(!plain_relative(r"C:\Users\x"));
    }
}
