//! `mock-adapter` binary (NOX spec 2.10). See `nox_testkit::mock_adapter` for the script format.

fn main() {
    let args: Vec<String> = std::env::args().collect();
    std::process::exit(nox_testkit::mock_adapter::main_with_args(&args));
}
