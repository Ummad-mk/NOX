//! nox-exec: git/worktrees, process runner, sandbox, adapter host, model client. (NOX spec 1.6.)

pub mod git;
pub mod proc;
pub mod provision;
pub use provision::{provision_integration, ProvisionError, Provisioned};

pub use nox_protocol;
