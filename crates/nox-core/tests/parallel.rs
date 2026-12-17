//! Pure simulation of the parallel scheduler + reducer (NOX spec 8.12): random plans, caps, endpoint
//! slots, locks and failures, driven only through `tick_with` and `step`. After every event:
//! I2 (no dispatch before deps merged), I3 (active set conflict-free), I4 (serial merges),
//! I5 (running ≤ cap, per-endpoint grants ≤ slots), I7 (attempts ≤ max), I11 (locks all-or-nothing).
//! At the end: I6 (every task terminal or needs_human/blocked) and I9 (replay → identical commands).

use nox_core::schedule::{self, SchedMemo};
use nox_core::state::{State, TaskState};
use nox_core::step::step;
use nox_protocol::*;
use proptest::prelude::*;
use std::collections::BTreeMap;

const FILES: &[&str] = &[
    "src/a.py",
    "src/b.py",
    "src/c.py",
    "src/d/*.py",
    "docs/x.md",
    "lib/**",
];
const LOCKS: &[&str] = &["file:package.json", "port:8000"];

#[derive(Clone, Debug)]
struct SimTask {
    deps: Vec<usize>,
    writes: Vec<usize>,
    lock: Option<usize>,
    difficulty: u8,
}

#[derive(Clone, Debug)]
struct SimCfg {
    cap: u32,
    endpoints: Vec<u32>, // slots per endpoint
    fail_pct: u64,
    infra_pct: u64,
    seed: u64,
}

fn card(i: usize, t: &SimTask) -> TaskCard {
    TaskCard {
        id: format!("T{}", i + 1),
        title: "t".into(),
        kind: TaskKind::Implement,
        component: "c".into(),
        goal: "g".into(),
        depends_on: t.deps.iter().map(|d| format!("T{}", d + 1)).collect(),
        conflicts_with: vec![],
        files_write: t.writes.iter().map(|w| FILES[*w].to_string()).collect(),
        files_read: vec![],
        contracts: vec![],
        locks: t
            .lock
            .map(|l| vec![LOCKS[l].to_string()])
            .unwrap_or_default(),
        steps: vec![],
        boundaries: vec![],
        hints: vec![],
        examples: vec![],
        pitfalls: vec![],
        checks: vec![],
        difficulty: t.difficulty,
        est_context_tokens: 100,
        subagent: None,
        skills: vec![],
    }
}

struct Sim {
    s: State,
    seq: u64,
    memo: SchedMemo,
    log: Vec<Event>,
    cmds_log: Vec<Vec<Command>>,
    rng: u64,
    cfg: SimCfg,
    head_n: u64,
    /// emit random free-RAM samples while working (percent chance per step)
    ram_sample_pct: u64,
}

impl Sim {
    fn rand(&mut self, n: u64) -> u64 {
        // xorshift64*
        self.rng ^= self.rng >> 12;
        self.rng ^= self.rng << 25;
        self.rng ^= self.rng >> 27;
        self.rng.wrapping_mul(0x2545_F491_4F6C_DD1D) % n.max(1)
    }

    fn apply(&mut self, task: Option<&str>, attempt: Option<u32>, p: EventPayload) -> Vec<Command> {
        self.seq += 1;
        let e = Event {
            seq: self.seq,
            v: 1,
            run_id: 1,
            ts: "2026-12-08T00:00:00.000Z".into(),
            task_id: task.map(|t| t.to_string()),
            attempt,
            candidate: Some(1),
            payload: p,
        };
        let (ns, cmds) = step(&self.s, &e);
        self.s = ns;
        self.log.push(e);
        self.cmds_log.push(cmds.clone());
        self.check_invariants(&cmds);
        cmds
    }

    fn check_invariants(&self, cmds: &[Command]) {
        let s = &self.s;
        // I2/I4/I11 violations surface as InvariantViolation notifications from `step`
        for c in cmds {
            if let Command::Notify { message, .. } = c {
                assert!(
                    !message.contains("InvariantViolation"),
                    "{message}\n{:#?}",
                    self.log.last()
                );
            }
        }
        // I3
        let active: Vec<&TaskState> = s.tasks.values().filter(|t| t.is_active()).collect();
        for (i, a) in active.iter().enumerate() {
            for b in &active[i + 1..] {
                assert!(
                    !schedule::conflicts(a, b, &s.config),
                    "I3: {} and {} active together",
                    a.id,
                    b.id
                );
            }
        }
        // I2: running tasks have all deps done
        for t in s.tasks.values().filter(|t| t.status == TaskStatus::Running) {
            for d in &t.depends_on {
                assert_eq!(
                    s.tasks[d].status,
                    TaskStatus::Done,
                    "I2: {} running before {d}",
                    t.id
                );
            }
        }
        // I5
        assert!(
            schedule::in_flight(s) as u32 <= self.cfg.cap,
            "I5: running {} > cap {}",
            schedule::in_flight(s),
            self.cfg.cap
        );
        for (i, slots) in self.cfg.endpoints.iter().enumerate() {
            let used = schedule::slots_in_use(s, &format!("m{i}"));
            assert!(used <= *slots, "I5: endpoint m{i} {used} > {slots}");
        }
        // I7
        for t in s.tasks.values() {
            assert!(
                t.attempts_counted <= s.config.max_attempts_per_task,
                "I7: {}",
                t.id
            );
        }
        // I11: a task holds all its locks or none, and only with a grant
        for t in s.tasks.values() {
            if !t.locks_held.is_empty() {
                assert_eq!(t.locks_held, t.locks, "I11 partial locks {}", t.id);
                assert!(t.granted, "I11 locks without grant {}", t.id);
            }
        }
        let mut holders: BTreeMap<&str, &str> = BTreeMap::new();
        for t in s.tasks.values() {
            for l in &t.locks_held {
                assert!(
                    holders.insert(l, &t.id).is_none(),
                    "I11 lock {l} held twice"
                );
            }
        }
    }

    fn tick(&mut self) -> bool {
        let cmds = schedule::tick_with(&self.s, &"2026-12-08T00:00:00.000Z".into(), &mut self.memo);
        let mut acted = false;
        for c in cmds {
            match c {
                Command::SelectModel { task_id, .. } => {
                    let n = self.cfg.endpoints.len() as u64;
                    let m = format!("m{}", self.rand(n));
                    self.apply(
                        Some(&task_id),
                        None,
                        EventPayload::ModelSelected {
                            model_id: m,
                            level: 4,
                            edit_format: EditFormat::WholeFile,
                            candidates_k: 1,
                            reasons: vec![],
                            rng_seed: 0,
                        },
                    );
                    acted = true;
                }
                Command::DispatchTask {
                    task_id,
                    base_commit,
                    grants,
                } => {
                    let locks = self.s.tasks[&task_id].locks.clone();
                    self.apply(
                        Some(&task_id),
                        None,
                        EventPayload::GrantIssued {
                            task_id: task_id.clone(),
                            resources: grants.clone(),
                        },
                    );
                    if !locks.is_empty() {
                        self.apply(
                            Some(&task_id),
                            None,
                            EventPayload::LockAcquired {
                                task_id: task_id.clone(),
                                locks,
                            },
                        );
                    }
                    self.apply(
                        Some(&task_id),
                        None,
                        EventPayload::TaskDispatched {
                            executor_id: "sim".into(),
                            resources_granted: grants,
                            base_commit,
                        },
                    );
                    acted = true;
                }
                other => panic!("unexpected tick command {other:?}"),
            }
        }
        acted
    }

    fn sample(&mut self, free_ram_mb: u64) {
        self.apply(
            None,
            None,
            EventPayload::ResourceSample {
                free_ram_mb,
                cpu_load_pct: None,
                endpoints: serde_json::json!({}),
            },
        );
    }

    /// Advance one random in-flight piece of work. Returns false when nothing is in flight.
    fn work(&mut self) -> bool {
        if self.ram_sample_pct > 0 && self.rand(100) < self.ram_sample_pct {
            let free = self.rand(20_000);
            self.sample(free);
        }
        let running: Vec<String> = self
            .s
            .tasks
            .values()
            .filter(|t| t.status == TaskStatus::Running)
            .map(|t| t.id.clone())
            .collect();
        let queue_head = self.s.merge_queue.first().map(|m| m.task_id.clone());
        let options = running.len() + usize::from(queue_head.is_some());
        if options == 0 {
            return false;
        }
        let pick = self.rand(options as u64) as usize;
        if pick < running.len() {
            let id = running[pick].clone();
            let attempt = self.s.tasks[&id].in_flight.as_ref().unwrap().attempt;
            let roll = self.rand(100);
            if roll < self.cfg.infra_pct {
                self.apply(
                    Some(&id),
                    Some(attempt),
                    EventPayload::AttemptFinished {
                        status: AdapterRunStatus::Crashed,
                        summary: None,
                        output_artifact: None,
                        tokens: None,
                    },
                );
                self.apply(
                    Some(&id),
                    Some(attempt),
                    EventPayload::FailureClassified {
                        class: FailureClass::Infra,
                        signature: "infra".into(),
                        evidence_excerpt: String::new(),
                    },
                );
                return true;
            }
            self.apply(
                Some(&id),
                Some(attempt),
                EventPayload::AttemptFinished {
                    status: AdapterRunStatus::Produced,
                    summary: None,
                    output_artifact: None,
                    tokens: None,
                },
            );
            let pass = self.rand(100) >= self.cfg.fail_pct;
            let cmds = self.apply(
                Some(&id),
                Some(attempt),
                EventPayload::ChecksFinished {
                    phase: CheckPhase::PreMerge,
                    all_passed: pass,
                    failed_check_ids: if pass {
                        vec![]
                    } else {
                        vec![format!("{id}-c1")]
                    },
                    skipped_check_ids: vec![],
                },
            );
            if pass {
                assert!(cmds
                    .iter()
                    .any(|c| matches!(c, Command::EnqueueMerge { task_id, .. } if *task_id == id)));
                self.apply(
                    Some(&id),
                    Some(attempt),
                    EventPayload::MergeQueued { queue_position: 0 },
                );
            } else {
                let signature = format!("sig-{}", self.rand(3));
                self.apply(
                    Some(&id),
                    Some(attempt),
                    EventPayload::FailureClassified {
                        class: FailureClass::TestAssert,
                        signature,
                        evidence_excerpt: String::new(),
                    },
                );
            }
        } else {
            let id = queue_head.unwrap();
            let old = self.s.integration_head.clone();
            self.head_n += 1;
            let new = format!("H{}", self.head_n);
            self.apply(
                Some(&id),
                None,
                EventPayload::MergeStarted {
                    integration_head: old.clone(),
                },
            );
            self.apply(
                Some(&id),
                None,
                EventPayload::MergeSucceeded {
                    new_head: new,
                    old_head: old,
                },
            );
        }
        true
    }
}

fn simulate(tasks: &[SimTask], cfg: SimCfg) -> Sim {
    let mut sim = setup(tasks, cfg);
    for _ in 0..20_000 {
        let acted = sim.tick();
        let worked = sim.work();
        if !acted && !worked {
            break;
        }
    }
    sim
}

fn setup(tasks: &[SimTask], cfg: SimCfg) -> Sim {
    let mut s = State::new(1);
    s.run.status = RunStatus::Decomposing;
    s.integration_head = "H0".into();
    s.resource_snapshot.free_ram_mb = 100_000;
    s.config.max_parallel_agents = cfg.cap;
    s.run.dynamic_cap = cfg.cap;
    s.config.max_attempts_per_task = 4;
    s.config.max_attempts_run = 10_000;
    for (i, slots) in cfg.endpoints.iter().enumerate() {
        s.config.endpoint_slots.insert(format!("m{i}"), *slots);
    }
    let mut sim = Sim {
        s,
        seq: 0,
        memo: SchedMemo::default(),
        log: vec![],
        cmds_log: vec![],
        rng: cfg.seed | 1,
        cfg,
        head_n: 0,
        ram_sample_pct: 0,
    };
    for (i, t) in tasks.iter().enumerate() {
        let c = card(i, t);
        sim.apply(
            Some(&c.id.clone()),
            None,
            EventPayload::TaskCreated {
                card_artifact: None,
                parent: None,
                card: Some(Box::new(c)),
                group_id: Some("G1".into()),
            },
        );
    }
    sim.apply(
        None,
        None,
        EventPayload::PlanAccepted {
            plan_artifact: None,
            task_count: tasks.len() as u32,
            group_count: 1,
        },
    );
    sim
}

fn assert_terminated(sim: &Sim) {
    // I6: every task reached done / needs_human / blocked; nothing in flight
    for t in sim.s.tasks.values() {
        assert!(
            matches!(
                t.status,
                TaskStatus::Done | TaskStatus::NeedsHuman | TaskStatus::Blocked
            ),
            "I6: {} ended {:?}",
            t.id,
            t.status
        );
    }
    let all_done = sim.s.tasks.values().all(|t| t.status == TaskStatus::Done);
    if all_done {
        assert_eq!(sim.s.run.status, RunStatus::Finalizing);
    } else {
        assert!(schedule::stuck(&sim.s));
    }
    // I9: replaying the log yields identical commands
    let mut s = State::new(1);
    s.run.status = RunStatus::Decomposing;
    s.integration_head = "H0".into();
    s.resource_snapshot.free_ram_mb = 100_000;
    s.config = sim.s.config.clone();
    s.run.dynamic_cap = sim.cfg.cap;
    for (e, want) in sim.log.iter().zip(&sim.cmds_log) {
        let (ns, cmds) = step(&s, e);
        assert_eq!(&cmds, want, "I9 replay diverged at seq {}", e.seq);
        s = ns;
    }
    assert_eq!(s, sim.s);
}

fn task_strategy(max: usize) -> impl Strategy<Value = Vec<SimTask>> {
    proptest::collection::vec(
        (
            proptest::collection::vec(any::<u8>(), 0..3),
            proptest::collection::vec(0..FILES.len(), 1..3),
            proptest::option::weighted(0.2, 0..LOCKS.len()),
            1u8..=5,
        ),
        1..max,
    )
    .prop_map(|raw| {
        raw.into_iter()
            .enumerate()
            .map(|(i, (deps, writes, lock, difficulty))| {
                let mut d: Vec<usize> = if i == 0 {
                    vec![]
                } else {
                    deps.into_iter().map(|x| x as usize % i).collect()
                };
                d.sort();
                d.dedup();
                SimTask {
                    deps: d,
                    writes,
                    lock,
                    difficulty,
                }
            })
            .collect()
    })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(200))]
    #[test]
    fn random_plans_keep_invariants(
        tasks in task_strategy(25),
        cap in 1u32..5,
        endpoints in proptest::collection::vec(1u32..3, 1..3),
        fail_pct in 0u64..40,
        infra_pct in 0u64..10,
        seed in any::<u64>(),
    ) {
        let sim = simulate(&tasks, SimCfg { cap, endpoints, fail_pct, infra_pct, seed });
        assert_terminated(&sim);
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(120))]
    /// I5 with RAM (spec 8.3): local endpoints reserve KV cache per grant plus the weights for the
    /// first grant; free RAM moves at random. The scheduler never grants past the floor.
    #[test]
    fn local_endpoints_never_overcommit_ram(
        tasks in task_strategy(20),
        cap in 1u32..5,
        endpoints in proptest::collection::vec(1u32..4, 1..3),
        per_1k in proptest::collection::vec(20u64..300, 3),
        base in proptest::collection::vec(500u64..6000, 3),
        seed in any::<u64>(),
    ) {
        let mut sim = setup(&tasks, SimCfg { cap, endpoints: endpoints.clone(), fail_pct: 10, infra_pct: 0, seed });
        sim.s.config.min_free_ram_mb = 1000;
        for i in 0..endpoints.len() {
            sim.s.config.endpoints.insert(
                format!("m{i}"),
                nox_core::state::EndpointCfg {
                    kind: nox_core::state::EndpointKind::Local,
                    context_window_tokens: 16_000,
                    ram_per_1k_ctx_mb: per_1k[i],
                    ram_base_mb: base[i],
                    ..Default::default()
                },
            );
        }
        let initial = {
            let mut s = State::new(1);
            s.run.status = RunStatus::Decomposing;
            s.integration_head = "H0".into();
            s.resource_snapshot.free_ram_mb = 100_000;
            s.config = sim.s.config.clone();
            s.run.dynamic_cap = cap;
            s
        };
        // replay the setup events on top of the RAM config
        let setup_log = std::mem::take(&mut sim.log);
        sim.cmds_log.clear();
        sim.s = initial.clone();
        sim.seq = 0;
        for e in setup_log {
            sim.apply(e.task_id.as_deref(), e.attempt, e.payload);
        }
        sim.ram_sample_pct = 25;
        for _ in 0..20_000 {
            let acted = sim.tick();
            let worked = sim.work();
            if !acted && !worked {
                // blocked on RAM with nothing running: the machine frees memory
                sim.sample(100_000);
                if !sim.tick() && !sim.work() {
                    break;
                }
            }
        }
        for t in sim.s.tasks.values() {
            prop_assert!(matches!(t.status, TaskStatus::Done | TaskStatus::NeedsHuman | TaskStatus::Blocked), "{} ended {:?}", t.id, t.status);
        }
        // the simulator's merges carry no attempt, so only I5 is meaningful here
        let v: Vec<_> = nox_core::invariants::check(&initial, &sim.log)
            .into_iter()
            .filter(|v| v.invariant == "I5")
            .collect();
        prop_assert!(v.is_empty(), "{:?}", v);
        // every finished task was granted RAM at least once; a task blocked behind one that needs a
        // human never is, so the number of grants can be below the number of tasks
        let granted: std::collections::BTreeSet<&str> = sim.log.iter()
            .filter(|e| matches!(e.payload, EventPayload::GrantIssued { .. }))
            .filter_map(|e| e.task_id.as_deref())
            .collect();
        for t in sim.s.tasks.values().filter(|t| t.status == TaskStatus::Done) {
            prop_assert!(granted.contains(t.id.as_str()), "{} done without a grant", t.id);
        }
    }
}

#[test]
fn ram_ledger_counts_grants_since_the_sample() {
    use nox_core::ledger;
    use nox_core::state::{EndpointCfg, EndpointKind};
    let tasks: Vec<SimTask> = (0..3)
        .map(|i| SimTask {
            deps: vec![],
            writes: vec![i],
            lock: None,
            difficulty: 2,
        })
        .collect();
    let mut sim = setup(
        &tasks,
        SimCfg {
            cap: 3,
            endpoints: vec![3],
            fail_pct: 0,
            infra_pct: 0,
            seed: 7,
        },
    );
    sim.s.config.min_free_ram_mb = 1000;
    // 16k context over 3 slots → 5333 tokens per slot → 5 × 200 MB = 1066 MB of KV per grant
    sim.s.config.endpoints.insert(
        "m0".into(),
        EndpointCfg {
            kind: EndpointKind::Local,
            context_window_tokens: 16_000,
            ram_per_1k_ctx_mb: 200,
            ram_base_mb: 5000,
            ..Default::default()
        },
    );
    sim.sample(8_000);
    assert_eq!(ledger::grant_ram(&sim.s, "m0", 0), 1066 + 5000);
    assert_eq!(ledger::grant_ram(&sim.s, "m0", 1), 1066);
    while sim.tick() {}
    // 8000 − 6066 = 1934 ≥ 1000; a second grant (1066) would leave 868 < 1000
    let granted: Vec<&TaskState> = sim.s.tasks.values().filter(|t| t.granted).collect();
    assert_eq!(granted.len(), 1);
    assert_eq!(granted[0].granted_ram_mb, 6066);
    assert_eq!(ledger::available_ram(&sim.s), 1934);
    // a new sample already includes the running grant: the next one fits
    sim.sample(4_000);
    assert_eq!(ledger::available_ram(&sim.s), 4000);
    while sim.tick() {}
    assert_eq!(sim.s.tasks.values().filter(|t| t.granted).count(), 3);
    // cloud endpoints cost nothing
    sim.s.config.endpoints.get_mut("m0").unwrap().kind = EndpointKind::Cloud;
    assert_eq!(ledger::grant_ram(&sim.s, "m0", 0), 0);
}

#[test]
fn independent_tasks_fill_the_cap() {
    // P1 shape: 4 independent tasks, cap 2, two endpoints with 1 slot each → exactly 2 in flight
    let tasks: Vec<SimTask> = (0..4)
        .map(|i| SimTask {
            deps: vec![],
            writes: vec![i],
            lock: None,
            difficulty: 1,
        })
        .collect();
    let mut s = State::new(1);
    s.run.status = RunStatus::Running;
    s.resource_snapshot.free_ram_mb = 100_000;
    s.config.max_parallel_agents = 2;
    s.run.dynamic_cap = 2;
    s.config.endpoint_slots.insert("m0".into(), 2);
    for (i, t) in tasks.iter().enumerate() {
        let mut ts = TaskState::from_card(&card(i, t), "G1", i as u64);
        ts.status = TaskStatus::Ready;
        ts.model_id = Some("m0".into());
        s.router_decisions.insert(ts.id.clone(), "m0".into());
        s.tasks.insert(ts.id.clone(), ts);
    }
    let cmds = schedule::tick(&s, &"now".into());
    let dispatched: Vec<&str> = cmds
        .iter()
        .filter_map(|c| match c {
            Command::DispatchTask { task_id, .. } => Some(task_id.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(dispatched, vec!["T1", "T2"]);
}

#[test]
fn endpoint_slots_limit_concurrency_and_ram_guard_blocks() {
    // P6 shape: cap 4 but a single 1-slot endpoint → 1 dispatch; low RAM → none
    let mut s = State::new(1);
    s.run.status = RunStatus::Running;
    s.resource_snapshot.free_ram_mb = 100_000;
    s.config.max_parallel_agents = 4;
    s.run.dynamic_cap = 4;
    s.config.endpoint_slots.insert("m0".into(), 1);
    for i in 0..4 {
        let t = SimTask {
            deps: vec![],
            writes: vec![i],
            lock: None,
            difficulty: 1,
        };
        let mut ts = TaskState::from_card(&card(i, &t), "G1", i as u64);
        ts.status = TaskStatus::Ready;
        ts.model_id = Some("m0".into());
        s.router_decisions.insert(ts.id.clone(), "m0".into());
        s.tasks.insert(ts.id.clone(), ts);
    }
    let n = |s: &State| {
        schedule::tick(s, &"now".into())
            .iter()
            .filter(|c| matches!(c, Command::DispatchTask { .. }))
            .count()
    };
    assert_eq!(n(&s), 1);
    s.resource_snapshot.free_ram_mb = 100;
    assert_eq!(n(&s), 0, "RAM guard");
}

#[test]
fn critical_path_orders_dispatch() {
    // spec 8.11 weights: T1=10, T2=7, T5=1 → with cap 2 dispatch T1, T2; T5 waits
    let mk = |id: &str, deps: &[&str], d: u8, w: &str| {
        let mut t = TaskState::new(
            id,
            TaskKind::Implement,
            "c",
            d,
            deps.iter().map(|x| x.to_string()).collect(),
        );
        t.files_write = vec![w.into()];
        t
    };
    let mut s = State::new(1);
    s.run.status = RunStatus::Running;
    s.resource_snapshot.free_ram_mb = 100_000;
    s.config.max_parallel_agents = 2;
    s.run.dynamic_cap = 2;
    s.config.endpoint_slots.insert("m".into(), 2);
    for t in [
        mk("T1", &[], 2, "db/schema.py"),
        mk("T2", &[], 2, "auth/hash.py"),
        mk("T3", &["T1"], 3, "models/user.py"),
        mk("T4", &["T2", "T3"], 4, "auth/routes.py"),
        mk("T5", &[], 1, "api/health.py"),
        mk("T6", &["T4"], 1, "docs/README.md"),
    ] {
        let mut t = t;
        if t.depends_on.is_empty() {
            t.status = TaskStatus::Ready;
        }
        t.model_id = Some("m".into());
        s.router_decisions.insert(t.id.clone(), "m".into());
        s.tasks.insert(t.id.clone(), t);
    }
    let w = schedule::weights(&s);
    assert_eq!((w["T1"], w["T2"], w["T5"]), (10, 7, 1));
    let cmds = schedule::tick(&s, &"now".into());
    let ids: Vec<&str> = cmds
        .iter()
        .filter_map(|c| match c {
            Command::DispatchTask { task_id, .. } => Some(task_id.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(ids, vec!["T1", "T2"]);
}

#[test]
fn starvation_guard_reserves_for_the_big_task() {
    // P7 shape: T1 needs lock L held by a running task; after `starvation_ticks` skips it becomes the
    // head reservation and a competing small task on the same endpoint is not granted.
    let mut s = State::new(1);
    s.run.status = RunStatus::Running;
    s.resource_snapshot.free_ram_mb = 100_000;
    s.config.max_parallel_agents = 4;
    s.run.dynamic_cap = 4;
    s.config.starvation_ticks = 3;
    s.config.endpoint_slots.insert("m".into(), 4);
    let mut holder = TaskState::new("T0", TaskKind::Implement, "c", 1, vec![]);
    holder.status = TaskStatus::Running;
    holder.locks = vec!["L".into()];
    holder.locks_held = vec!["L".into()];
    holder.granted = true;
    holder.model_id = Some("m".into());
    holder.files_write = vec!["z.py".into()];
    let mut big = TaskState::new("T1", TaskKind::Implement, "c", 5, vec![]);
    big.status = TaskStatus::Ready;
    big.locks = vec!["L".into()];
    big.files_write = vec!["big.py".into()];
    big.model_id = Some("m".into());
    let mut small = TaskState::new("T2", TaskKind::Implement, "c", 1, vec![]);
    small.status = TaskStatus::Ready;
    small.files_write = vec!["small.py".into()];
    small.model_id = Some("m".into());
    for t in [holder, big, small] {
        s.router_decisions.insert(t.id.clone(), "m".into());
        s.tasks.insert(t.id.clone(), t);
    }
    // T0 and T1 share lock L → conflicts(); give T1 a distinct lock-free conflict path instead:
    // the lock check (not the conflict check) must be what skips it.
    s.tasks.get_mut("T0").unwrap().locks = vec![];
    let mut memo = SchedMemo::default();
    for _ in 0..3 {
        let cmds = schedule::tick_with(&s, &"now".into(), &mut memo);
        assert!(!cmds
            .iter()
            .any(|c| matches!(c, Command::DispatchTask { task_id, .. } if task_id == "T1")));
    }
    assert_eq!(memo.head_reservation.as_deref(), Some("T1"));
    let cmds = schedule::tick_with(&s, &"now".into(), &mut memo);
    assert!(
        !cmds
            .iter()
            .any(|c| matches!(c, Command::DispatchTask { task_id, .. } if task_id == "T2")),
        "small task competing for the reserved endpoint must wait: {cmds:?}"
    );
    // lock released → the reserved task dispatches and the reservation clears
    s.tasks.get_mut("T0").unwrap().locks_held.clear();
    let cmds = schedule::tick_with(&s, &"now".into(), &mut memo);
    assert!(cmds
        .iter()
        .any(|c| matches!(c, Command::DispatchTask { task_id, .. } if task_id == "T1")));
    assert_eq!(memo.head_reservation, None);
}

/// P7 with RAM (spec 8.3): a big local task waits for RAM that small tasks on another local
/// endpoint keep taking. Once it is the head reservation they wait as well (a cloud task, which
/// needs no RAM, does not), and it starts as soon as enough RAM is free.
#[test]
fn starvation_guard_saves_ram_for_a_big_task_on_another_endpoint() {
    use nox_core::state::{EndpointCfg, EndpointKind};
    let mut s = State::new(1);
    s.run.status = RunStatus::Running;
    s.config.max_parallel_agents = 8;
    s.run.dynamic_cap = 8;
    s.config.starvation_ticks = 3;
    s.resource_snapshot.free_ram_mb = 4_000;
    s.config.min_free_ram_mb = 0;
    // big: 3000 MB to load its model; small: 4k context over 4 slots → 1000 MB of KV per grant
    let endpoints = [
        (
            "big",
            1,
            EndpointCfg {
                kind: EndpointKind::Local,
                ram_base_mb: 3_000,
                ..Default::default()
            },
        ),
        (
            "small",
            4,
            EndpointCfg {
                kind: EndpointKind::Local,
                context_window_tokens: 4_000,
                ram_per_1k_ctx_mb: 1_000,
                ..Default::default()
            },
        ),
        (
            "cloud",
            4,
            EndpointCfg {
                kind: EndpointKind::Cloud,
                ..Default::default()
            },
        ),
    ];
    for (id, slots, cfg) in endpoints {
        s.config.endpoint_slots.insert(id.into(), slots);
        s.config.endpoints.insert(id.into(), cfg);
    }
    let task = |id: &str, model: &str, difficulty| {
        let mut t = TaskState::new(id, TaskKind::Implement, "c", difficulty, vec![]);
        t.status = TaskStatus::Ready;
        t.files_write = vec![format!("{id}.py")];
        t.model_id = Some(model.into());
        t
    };
    // two small tasks run and hold 2000 MB: the big task does not fit, one more small one does
    for (seq, id) in [(1, "R1"), (2, "R2")] {
        let mut t = task(id, "small", 1);
        t.status = TaskStatus::Running;
        t.granted = true;
        t.granted_ram_mb = 1_000;
        t.grant_seq = seq;
        s.tasks.insert(id.into(), t);
    }
    for t in [
        task("BIG", "big", 5),
        task("S1", "small", 1),
        task("C1", "cloud", 1),
    ] {
        s.tasks.insert(t.id.clone(), t);
    }
    for t in s.tasks.values() {
        s.router_decisions
            .insert(t.id.clone(), t.model_id.clone().unwrap());
    }
    let tick = |s: &State, memo: &mut SchedMemo| {
        let mut ids: Vec<String> = schedule::tick_with(s, &"now".into(), memo)
            .into_iter()
            .filter_map(|c| match c {
                Command::DispatchTask { task_id, .. } => Some(task_id),
                _ => None,
            })
            .collect();
        ids.sort();
        ids
    };
    let end = |s: &mut State, id: &str| {
        let t = s.tasks.get_mut(id).unwrap();
        t.granted = false;
        t.status = TaskStatus::Done;
    };
    let mut memo = SchedMemo::default();
    assert_eq!(tick(&s, &mut memo), ["C1", "S1"]);
    assert_eq!(tick(&s, &mut memo), ["C1", "S1"]);
    // third skip: BIG is the head reservation and S1 no longer takes the RAM it is missing
    assert_eq!(tick(&s, &mut memo), ["C1"]);
    assert_eq!(memo.head_reservation.as_deref(), Some("BIG"));
    assert_eq!(tick(&s, &mut memo), ["C1"]);
    // R1 ends: 3000 MB free, enough for BIG (and then not for S1)
    let before = s.clone();
    end(&mut s, "R1");
    assert_eq!(tick(&s, &mut memo), ["BIG", "C1"]);
    assert_eq!(memo.head_reservation, None);
    // no grant holds RAM and BIG still does not fit: waiting would free nothing, so S1 runs
    let mut s = before;
    end(&mut s, "R1");
    end(&mut s, "R2");
    s.resource_snapshot.free_ram_mb = 2_500;
    let mut memo = SchedMemo {
        head_reservation: Some("BIG".into()),
        ..Default::default()
    };
    assert_eq!(tick(&s, &mut memo), ["C1", "S1"]);
}

/// P8 (spec 2.11.3, 8.9): every OOM lowers the agent cap by one, never below 1, for the rest of
/// the run, and says so.
#[test]
fn oom_lowers_the_dynamic_cap_to_one() {
    let tasks: Vec<SimTask> = (0..3)
        .map(|i| SimTask {
            deps: vec![],
            writes: vec![i],
            lock: None,
            difficulty: 2,
        })
        .collect();
    let mut sim = setup(
        &tasks,
        SimCfg {
            cap: 3,
            endpoints: vec![3],
            fail_pct: 0,
            infra_pct: 0,
            seed: 7,
        },
    );
    while sim.tick() {}
    let running: Vec<String> = sim
        .s
        .tasks
        .values()
        .filter(|t| t.status == TaskStatus::Running)
        .map(|t| t.id.clone())
        .collect();
    assert_eq!(running.len(), 3);
    for (i, (id, cap)) in running.iter().zip([2, 1, 1]).enumerate() {
        let cmds = sim.apply(
            Some(id),
            Some(1),
            EventPayload::FailureClassified {
                class: FailureClass::Oom,
                signature: "OOM:adapter".into(),
                evidence_excerpt: "MemoryError".into(),
            },
        );
        assert_eq!(sim.s.run.dynamic_cap, cap);
        let told = cmds
            .iter()
            .any(|c| matches!(c, Command::Notify { message, .. } if message.starts_with("out of memory")));
        // the third OOM changes nothing: the cap is already 1
        assert_eq!(told, i < 2, "{id}: {cmds:?}");
    }
    // the three retries now run one at a time
    while sim.tick() {}
    assert_eq!(schedule::in_flight(&sim.s), 1);
}

#[test]
fn failure_free_run_completes_everything_in_parallel() {
    let tasks: Vec<SimTask> = (0..6)
        .map(|i| SimTask {
            deps: if i >= 4 { vec![i - 4] } else { vec![] },
            writes: vec![i],
            lock: None,
            difficulty: 2,
        })
        .collect();
    let sim = simulate(
        &tasks,
        SimCfg {
            cap: 3,
            endpoints: vec![2, 2],
            fail_pct: 0,
            infra_pct: 0,
            seed: 7,
        },
    );
    assert_terminated(&sim);
    assert!(sim.s.tasks.values().all(|t| t.status == TaskStatus::Done));
    assert_eq!(sim.s.merged.len(), 6);
    // concurrency actually happened: replay and track max simultaneous Running
    let mut s = State::new(1);
    s.run.status = RunStatus::Decomposing;
    s.integration_head = "H0".into();
    s.resource_snapshot.free_ram_mb = 100_000;
    s.config = sim.s.config.clone();
    s.run.dynamic_cap = 3;
    let mut peak = 0;
    for e in &sim.log {
        s = step(&s, e).0;
        peak = peak.max(schedule::in_flight(&s));
    }
    assert!(peak >= 2, "peak concurrency {peak}");
}

#[test]
fn shared_lock_never_overlaps() {
    // P12 shape: two tasks with `file:package.json` are never active together
    let tasks = vec![
        SimTask {
            deps: vec![],
            writes: vec![0],
            lock: Some(0),
            difficulty: 1,
        },
        SimTask {
            deps: vec![],
            writes: vec![1],
            lock: Some(0),
            difficulty: 1,
        },
    ];
    for seed in 1..50 {
        let sim = simulate(
            &tasks,
            SimCfg {
                cap: 4,
                endpoints: vec![4],
                fail_pct: 20,
                infra_pct: 5,
                seed,
            },
        );
        assert_terminated(&sim);
    }
}

/// Drive `id` from ready to queued with green checks; returns the attempt.
fn to_queue(sim: &mut Sim, id: &str) -> u32 {
    for _ in 0..50 {
        if sim.s.tasks[id].status == TaskStatus::Running {
            break;
        }
        sim.tick();
    }
    let attempt = sim.s.tasks[id].in_flight.as_ref().unwrap().attempt;
    let a = Some(attempt);
    sim.apply(
        Some(id),
        a,
        EventPayload::AttemptFinished {
            status: AdapterRunStatus::Produced,
            summary: None,
            output_artifact: None,
            tokens: None,
        },
    );
    sim.apply(
        Some(id),
        a,
        EventPayload::ChecksFinished {
            phase: CheckPhase::PreMerge,
            all_passed: true,
            failed_check_ids: vec![],
            skipped_check_ids: vec![],
        },
    );
    sim.apply(Some(id), a, EventPayload::MergeQueued { queue_position: 0 });
    attempt
}

fn conflict(sim: &mut Sim, id: &str) {
    let head = sim.s.integration_head.clone();
    sim.apply(
        Some(id),
        None,
        EventPayload::MergeStarted {
            integration_head: head,
        },
    );
    sim.apply(
        Some(id),
        None,
        EventPayload::MergeFailed {
            reason: MergeFailureReason::Conflict,
            details_artifact: None,
        },
    );
}

#[test]
fn conflict_policy_requeues_then_hard_edge_then_needs_human() {
    let t = |w| SimTask {
        deps: vec![],
        writes: vec![w],
        lock: None,
        difficulty: 2,
    };
    let cfg = SimCfg {
        cap: 2,
        endpoints: vec![2],
        fail_pct: 0,
        infra_pct: 0,
        seed: 7,
    };
    let mut sim = setup(&[t(0), t(1)], cfg);
    sim.s.config.conflict_requeue_limit = 1;
    let a1 = to_queue(&mut sim, "T1");
    let head = sim.s.integration_head.clone();
    sim.apply(
        Some("T1"),
        Some(a1),
        EventPayload::MergeStarted {
            integration_head: head.clone(),
        },
    );
    sim.apply(
        Some("T1"),
        Some(a1),
        EventPayload::MergeSucceeded {
            new_head: "H1".into(),
            old_head: head,
        },
    );
    // first conflict: re-run from the new head, uncounted
    to_queue(&mut sim, "T2");
    conflict(&mut sim, "T2");
    let t2 = &sim.s.tasks["T2"];
    assert_eq!(
        (t2.status, t2.conflict_requeues, t2.attempts_counted),
        (TaskStatus::Ready, 1, 0)
    );
    // the runtime's policy at the limit: a hard `conflicts_with` edge to the merged partner
    sim.apply(
        Some("T2"),
        None,
        EventPayload::EdgeAdded {
            task_id: "T2".into(),
            other_id: "T1".into(),
            edge_kind: "conflicts_with".into(),
            reason: "merge_conflict_limit".into(),
        },
    );
    let t2 = &sim.s.tasks["T2"];
    assert_eq!((t2.hard_edges, t2.conflict_requeues), (1, 0));
    assert!(t2.conflicts_with.contains(&"T1".to_string()));
    // with the edge it may still conflict up to the limit once more
    to_queue(&mut sim, "T2");
    conflict(&mut sim, "T2");
    assert_eq!(sim.s.tasks["T2"].status, TaskStatus::Ready);
    to_queue(&mut sim, "T2");
    conflict(&mut sim, "T2");
    assert_eq!(sim.s.tasks["T2"].status, TaskStatus::NeedsHuman);
}

#[test]
fn ladder_for_task_walks_r1_r2_r3_r4_and_ends_in_a_replan_or_a_human() {
    use nox_core::ladder::for_task;
    let mut cfg = State::new(1);
    cfg.config.max_attempts_per_task = 4;
    let mut t = TaskState::new("T1", TaskKind::Implement, "c", 2, vec![]);
    t.level = 3;
    // non-counted classes never climb
    assert!(for_task(&t, FailureClass::Infra, "x", &cfg).is_none());
    // first test failure: R1 with the failure shown to the next attempt
    let (from, to, change) = for_task(&t, FailureClass::TestAssert, "a", &cfg).unwrap();
    assert_eq!((from, to), (0, 1));
    assert_eq!(change["add_previous_failure"], true);
    // a different signature after that stays at R1
    t.attempts_counted = 1;
    t.rung = 1;
    t.signature_history = vec!["a".into()];
    let (_, to, change) = for_task(&t, FailureClass::TestAssert, "b", &cfg).unwrap();
    assert_eq!(to, 1);
    assert!(change.get("set_level").is_none());
    // the same signature twice skips the rest of R1: R2 raises the level
    let (_, to, change) = for_task(&t, FailureClass::TestAssert, "a", &cfg).unwrap();
    assert_eq!(to, 2);
    assert_eq!(change["set_level"], 4);
    // a second integration failure asks for a replan (R6)
    t.class_counts.insert("INTEGRATION_FAILURE".into(), 1);
    let (_, to, change) = for_task(&t, FailureClass::IntegrationFailure, "i", &cfg).unwrap();
    assert_eq!(to, 6);
    assert_eq!(change["replan"], true);
    // missing context is R3: the next attempt gets the wide context
    let (_, to, change) = for_task(&t, FailureClass::ContextMissing, "m", &cfg).unwrap();
    assert_eq!(to, 3);
    assert_eq!(change["context"], "wide");
    // too large is R4 (split); a task split twice already (`T1.1.1`) cannot be split again and
    // nothing is stronger, so the run is replanned
    let (_, to, change) = for_task(&t, FailureClass::TaskTooLarge, "l", &cfg).unwrap();
    assert_eq!(to, 4);
    assert_eq!(change["split"], true);
    t.id = "T1.1.1".into();
    let (_, to, _) = for_task(&t, FailureClass::TaskTooLarge, "l", &cfg).unwrap();
    assert_eq!(to, 6);
    // ... unless a replan is already open: then a human
    cfg.run.replan_open = Some("R1-replan-1".into());
    let (_, to, _) = for_task(&t, FailureClass::TaskTooLarge, "l", &cfg).unwrap();
    assert_eq!(to, 7);
    cfg.run.replan_open = None;
    t.id = "T1".into();
    // the attempt cap is R7
    t.attempts_counted = 3;
    let (_, to, _) = for_task(&t, FailureClass::TestAssert, "z", &cfg).unwrap();
    assert_eq!(to, 7);
}

fn endpoint(rank: u32, default_level: u8, kinds: &[&str]) -> nox_core::state::EndpointCfg {
    nox_core::state::EndpointCfg {
        rank,
        default_level,
        kinds: kinds.iter().map(|k| k.to_string()).collect(),
        ..Default::default()
    }
}

#[test]
fn r5_moves_a_task_to_the_next_stronger_endpoint_that_accepts_its_kind() {
    use nox_core::ladder::{for_task, stronger_endpoint};
    // splitting is off, so TIMEOUT's R4 is skipped and R5 comes next
    let mut cfg = State::new(1);
    cfg.config.max_split_depth = 0;
    cfg.config
        .endpoints
        .insert("weak".into(), endpoint(1, 0, &[]));
    cfg.config
        .endpoints
        .insert("mid".into(), endpoint(2, 5, &[]));
    cfg.config
        .endpoints
        .insert("docs-only".into(), endpoint(3, 0, &["docs"]));
    cfg.config
        .endpoints
        .insert("strong".into(), endpoint(4, 0, &[]));
    let mut t = TaskState::new("T1", TaskKind::Implement, "c", 2, vec![]);
    t.model_id = Some("weak".into());
    t.level = 3;
    // the lowest rank above the current one, skipping an endpoint that refuses implement tasks
    assert_eq!(
        stronger_endpoint(&t, &cfg.config).map(|(id, _)| id),
        Some("mid")
    );
    // TIMEOUT twice: R1 once, then R4 (off) → R5
    t.class_counts.insert("TIMEOUT".into(), 1);
    t.attempts_counted = 1;
    let (_, to, change) = for_task(&t, FailureClass::Timeout, "t", &cfg).unwrap();
    assert_eq!(to, 5);
    assert_eq!(change["model"], "mid");
    assert_eq!(change["min_rank"], 2);
    assert_eq!(change["set_level"], 5, "the model's default level");
    // from the top there is nothing above: R5 is skipped, and R6 (replan) is next
    t.model_id = Some("strong".into());
    let (_, to, _) = for_task(&t, FailureClass::Timeout, "t", &cfg).unwrap();
    assert_eq!(to, 6);
    // a task that was already moved up never falls back, whatever model_id says
    t.model_id = Some("weak".into());
    t.min_rank = 4;
    assert!(stronger_endpoint(&t, &cfg.config).is_none());
}

#[test]
fn saturated_endpoint_asks_for_another_model() {
    let mut sim = setup(
        &[SimTask {
            deps: vec![],
            writes: vec![0],
            lock: None,
            difficulty: 1,
        }],
        SimCfg {
            cap: 1,
            endpoints: vec![1, 1],
            fail_pct: 0,
            infra_pct: 0,
            seed: 1,
        },
    );
    sim.s.config.reroute_after_ticks = 2;
    // route to m0, then open its circuit
    sim.apply(
        Some("T1"),
        None,
        EventPayload::ModelSelected {
            model_id: "m0".into(),
            level: 4,
            edit_format: EditFormat::WholeFile,
            candidates_k: 1,
            reasons: vec![],
            rng_seed: 0,
        },
    );
    sim.apply(
        None,
        None,
        EventPayload::ModelCircuitOpened {
            model_id: "m0".into(),
        },
    );
    let cmds = schedule::tick_with(&sim.s, &"2026-12-08T00:00:00.000Z".into(), &mut sim.memo);
    assert!(
        cmds.iter().any(|c| matches!(
            c,
            Command::SelectModel { task_id, exclude, .. }
                if task_id == "T1" && exclude.iter().any(|e| e == "m0")
        )),
        "{cmds:#?}"
    );
}
