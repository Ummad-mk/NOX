fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    std::process::exit(nox_cli_agent::main_with_args(&args));
}
