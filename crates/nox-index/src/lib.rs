//! nox-index: what NOX knows about source code. So far that is the O3 `signature` check
//! (NOX spec Phase 5, requirement 6); the symbol index and repo map come with the rest of Phase 5.

mod sig;

pub use sig::{check_signature, Verdict};
