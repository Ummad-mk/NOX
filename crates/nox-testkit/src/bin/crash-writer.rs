//! Test support: appends events until killed (crash-recovery test).

use nox_protocol::{EventPayload, NewEvent};
use nox_store::Store;
use std::io::Write;

fn main() {
    let root = std::env::args()
        .nth(1)
        .expect("usage: crash-writer <nox-dir>");
    let mut store = Store::open_write(&root).expect("open store");

    let mut counter = 0u64;
    loop {
        let event = NewEvent::new(
            1,
            "2026-01-01T00:00:00.000Z",
            EventPayload::RunResumed {
                reason: format!("crash-writer {counter}"),
            },
        );
        store.append(vec![event]).expect("append");
        if counter == 0 {
            println!("ready");
            std::io::stdout().flush().ok();
        }
        counter += 1;
    }
}
