//! nox-runtime: wires everything (NOX spec 1.6). Planning flow (`planning`), parallel execution
//! loop (`exec`) with attempt workers (`worker`), the serial merge consumer (`merge`) and agent
//! backends (`backends`).

pub mod backends;
pub mod check_cache;
pub mod checkpoint;
pub mod context;
pub mod exec;
pub mod merge;
pub mod planning;
pub mod prompt;
pub mod sigcheck;
pub mod subagents;
#[doc(hidden)]
pub mod testing;
pub mod worker;

pub use nox_core;
pub use nox_protocol;
pub use nox_store::{self, atomic_write, ArtifactStore, Config, ConfigError, Store, StoreError};

/// NOX exit codes (spec 2.9).
pub mod exit {
    pub const EX_OK: i32 = 0;
    pub const EX_UNEXPECTED: i32 = 1;
    pub const EX_USAGE: i32 = 2;
    pub const EX_VALIDATION: i32 = 3;
    pub const EX_UNRESOLVED: i32 = 4;
    pub const EX_WAITING: i32 = 5;
    pub const EX_TOOL_MISSING: i32 = 6;
    pub const EX_RESOURCE_GUARD: i32 = 7;
    pub const EX_INTERRUPTED: i32 = 130;
}

/// Free system RAM in MiB (F8; sysinfo).
/// Available RAM in MB. `NOX_FAKE_FREE_RAM_FILE` (tests) names a file holding the number to report.
pub fn free_ram_mb() -> u64 {
    if let Some(p) = std::env::var_os("NOX_FAKE_FREE_RAM_FILE") {
        if let Some(n) = std::fs::read_to_string(p)
            .ok()
            .and_then(|s| s.trim().parse().ok())
        {
            return n;
        }
    }
    let mut sys = sysinfo::System::new().expect("sysinfo");
    sys.refresh_memory();
    sys.available_memory() / 1024 / 1024
}

/// Re-export config loading.
pub fn load_config(project_root: &std::path::Path) -> Result<Config, ConfigError> {
    Config::load_project(project_root)
}

/// Open `.nox/nox.db` for `project_root`, creating `.nox/`.
pub fn open_project_store(project_root: &std::path::Path) -> Result<Store, StoreError> {
    let nox_dir = project_root.join(".nox");
    std::fs::create_dir_all(nox_dir.join("artifacts"))?;
    std::fs::create_dir_all(nox_dir.join("worktrees"))?;
    std::fs::create_dir_all(nox_dir.join("prompts"))?;
    std::fs::create_dir_all(nox_dir.join("replies"))?;
    std::fs::create_dir_all(nox_dir.join("reports"))?;
    std::fs::create_dir_all(nox_dir.join("cache"))?;
    Store::open_writer(nox_dir.join("nox.db"))
}
