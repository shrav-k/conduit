//! Shared by the test binaries that take a lock right after releasing it.
#[path = "../wait_support/mod.rs"]
mod wait_support;
use std::time::Duration;

/// Retries `attempt` until successful, bounded only against a hang.
///
/// A `flock` belongs to the open file description, not to the descriptor. A child shares that
/// description from `fork` until its `exec` closes the close-on-exec copy, and other tests in the
/// same binary start processes on other threads. So a lock that a test has just released can
/// stay held for an instant, and an attempt made in that instant fails, at times, on Linux. The
/// provider and its drainer wait for the lock in real time, so they are not affected. A test is,
/// where it takes the lock in one attempt, or under a paused clock, where every retry of a wait
/// happens at once. A lock still held at the hang bound is a real failure.
pub fn settled<T, E>(mut attempt: impl FnMut() -> Result<T, E>) -> Result<T, E> {
    let mut result = None;
    wait_support::until(
        "released file lock",
        wait_support::HANG,
        Duration::from_millis(10),
        || {
            result = Some(attempt());
            result.as_ref().unwrap().is_ok()
        },
    );
    result.unwrap()
}
