//! P14 (spec 8.13): 200 tasks on 4 slots with seeded random dependencies, shared locks, failing
//! and crashing attempts. Every invariant holds (checked by `Proj::run`), nothing leaks, no git
//! lock errors. Nightly only: `scripts/nightly.sh` (`NOX_STRESS_SEEDS`, `NOX_STRESS_TASKS`).

mod common;
use common::*;
use serde_json::{json, Value};

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        // xorshift64*
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }
    fn chance(&mut self, pct: u64) -> bool {
        self.below(100) < pct
    }
}

fn env_u64(k: &str, d: u64) -> u64 {
    std::env::var(k)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(d)
}

fn one_seed(seed: u64, n: usize) {
    let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let p = project(&format!("p14-{seed}"), &[]);
    // crash bursts are what this test is for; an open circuit would idle the only backend 10 min
    p.config_with(
        4,
        "circuit_failures = 0",
        "[limits]\nmax_attempts_per_task = 3\n",
    );
    let mut tasks = Vec::with_capacity(n);
    let mut steps = serde_json::Map::new();
    for i in 0..n {
        let id = format!("T{i}");
        let file = format!("f/{i}.txt");
        let mut deps = vec![];
        if i > 0 && rng.chance(30) {
            deps.push(format!("T{}", rng.below(i as u64)));
        }
        if i > 1 && rng.chance(10) {
            let d = format!("T{}", rng.below(i as u64));
            if !deps.contains(&d) {
                deps.push(d);
            }
        }
        let deps_ref: Vec<&str> = deps.iter().map(String::as_str).collect();
        let mut t = task(&id, &[file.as_str()], &deps_ref);
        if rng.chance(5) {
            t.locks = vec!["file:package.json".into()];
        }
        tasks.push(t);
        let ok = writes(rng.below(30), &[(file.as_str(), "x\n")]);
        let s: Vec<Value> = match rng.below(100) {
            0..=7 => vec![json!({"delay_ms": 5, "summary": "no change"}), ok],
            8..=11 => vec![json!({"delay_ms": 5, "crash": true}), ok],
            _ => vec![ok],
        };
        steps.insert(id, Value::Array(s));
    }
    p.script(Value::Object(steps));
    p.seed(tasks);
    let t0 = std::time::Instant::now();
    let (code, lines) = p.run(None);
    let wall = t0.elapsed();
    let bad: Vec<&Value> = lines
        .iter()
        .filter(|l| l.to_string().contains("index.lock") || l["type"] == "error")
        .collect();
    assert!(bad.is_empty(), "seed {seed}: {bad:#?}");
    assert_eq!(code, 0, "seed {seed}: {:#?}", lines.last());
    assert!(
        p.tasks().values().all(|(s, _, _)| s == "done"),
        "seed {seed}: not all done"
    );
    assert!(
        p.leftover_worktrees().is_empty(),
        "seed {seed}: {:?}",
        p.leftover_worktrees()
    );
    println!("P14 seed {seed}: {n} tasks in {:.1}s", wall.as_secs_f64());
}

#[test]
#[ignore = "nightly: scripts/nightly.sh"]
fn p14_stress() {
    let seeds = env_u64("NOX_STRESS_SEEDS", 1);
    let n = env_u64("NOX_STRESS_TASKS", 200) as usize;
    let first = env_u64("NOX_STRESS_FIRST_SEED", 1);
    for seed in first..first + seeds {
        one_seed(seed, n);
    }
}
