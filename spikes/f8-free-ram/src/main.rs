fn main() {
    let mut sys = sysinfo::System::new().expect("sysinfo");
    sys.refresh_memory();
    println!(
        "sysinfo available_memory_mb={}",
        sys.available_memory() / 1024 / 1024
    );
    println!("sysinfo free_memory_mb={}", sys.free_memory() / 1024 / 1024);
    println!(
        "sysinfo total_memory_mb={}",
        sys.total_memory() / 1024 / 1024
    );
}
