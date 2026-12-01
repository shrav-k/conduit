//! Progress waits for package tests. Bounds diagnose hangs.
#![allow(dead_code)]

use std::{
    future::Future,
    process::{Child, ExitStatus},
    time::{Duration, Instant},
};

pub const HANG: Duration = Duration::from_secs(600);

#[track_caller]
pub fn until(what: &str, bound: Duration, pause: Duration, mut ready: impl FnMut() -> bool) {
    let started = Instant::now();
    while !ready() {
        assert!(
            started.elapsed() < bound,
            "waited {} s for {what}",
            bound.as_secs()
        );
        std::thread::sleep(pause);
    }
}

pub async fn future<T>(what: &str, bound: Duration, work: impl Future<Output = T>) -> T {
    tokio::time::timeout(bound, work)
        .await
        .unwrap_or_else(|_| panic!("waited {} s for {what}", bound.as_secs()))
}

#[track_caller]
pub fn child(what: &str, bound: Duration, child: &mut Child) -> ExitStatus {
    let started = Instant::now();
    loop {
        if let Some(status) = child.try_wait().expect("cannot inspect test child") {
            return status;
        }
        if started.elapsed() >= bound {
            let _ = child.kill();
            let state = child.wait();
            panic!(
                "waited {} s for {what}; child exit state: {state:?}",
                bound.as_secs()
            );
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}
