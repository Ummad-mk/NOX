//! deliberately bad fixture for check_deps.sh
pub fn bad() -> bool {
    std::fs::exists("/").unwrap_or(false)
}
