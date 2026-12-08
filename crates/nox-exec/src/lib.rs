//! nox-exec: git/worktrees, process runner, sandbox, adapter host, model client. (NOX spec 1.6.)

pub mod adapter_host;
pub mod attempt;
pub mod git;
pub mod proc;
pub mod provision;
pub use provision::{
    commit_scaffold, ensure_integration_checkout, integration_branch_name,
    integration_worktree_path, provision_branch, provision_integration, scaffold_conflicts,
    IntegrationBranch, ProvisionError, Provisioned, ScaffoldCommit,
};

pub use nox_protocol;
