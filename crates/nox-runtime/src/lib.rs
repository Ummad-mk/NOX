//! nox-runtime: wires everything. Phase 1 minimal: re-export store/protocol + config;
//! full command executor loop + event pump + resource sampler land in Phase 4/8. (NOX spec 1.6.)

pub use nox_core;
pub use nox_protocol;
pub use nox_store::{self, atomic_write, ArtifactStore, Config, ConfigError, Store, StoreError};

/// Free system RAM in MiB (F8; sysinfo).
pub fn free_ram_mb() -> u64 {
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
