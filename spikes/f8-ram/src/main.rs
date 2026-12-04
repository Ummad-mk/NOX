use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

fn main() {
    let mut status: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    status.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
    let ok = unsafe { GlobalMemoryStatusEx(&mut status) };
    assert_ne!(ok, 0, "GlobalMemoryStatusEx failed");
    let total_mb = status.ullTotalPhys / 1_048_576;
    let avail_mb = status.ullAvailPhys / 1_048_576;
    println!("total_mb={total_mb} available_mb={avail_mb} memory_load_pct={}", status.dwMemoryLoad);
    println!("F8 OK: GlobalMemoryStatusEx reads free RAM");
}
