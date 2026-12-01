mod wait_support;

use std::{
    any::Any,
    panic::{AssertUnwindSafe, catch_unwind},
    process::Command,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use wait_support::{HANG, child, future, until};

fn message(panic: Box<dyn Any + Send>) -> String {
    if let Some(text) = panic.downcast_ref::<String>() {
        text.clone()
    } else {
        panic.downcast_ref::<&str>().unwrap().to_string()
    }
}

#[test]
fn wait_names_what_it_waited_for() {
    let panic = catch_unwind(|| until("fixture ready", Duration::ZERO, Duration::ZERO, || false))
        .unwrap_err();
    assert!(message(panic).contains("waited 0 s for fixture ready"));
}

#[test]
fn wait_kills_a_child_at_its_bound() {
    let mut sleeper = Command::new("sleep").arg("60").spawn().unwrap();
    let panic = catch_unwind(AssertUnwindSafe(|| {
        child("sleeping fixture", Duration::ZERO, &mut sleeper)
    }))
    .unwrap_err();
    let text = message(panic);
    assert!(text.contains("waited 0 s for sleeping fixture"));
    assert!(text.contains("child exit state:"));
    assert!(sleeper.try_wait().unwrap().is_some());
}

#[tokio::test]
async fn wait_passes_progress_slower_than_a_fixed_bound() {
    for bound in [Duration::from_secs(1), HANG] {
        let ready = Arc::new(AtomicBool::new(false));
        let signal = ready.clone();
        let started = Instant::now();
        let worker = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(2));
            signal.store(true, Ordering::SeqCst);
        });
        let result = catch_unwind(|| {
            until("delayed thread", bound, Duration::from_millis(5), || {
                ready.load(Ordering::SeqCst)
            })
        });
        let elapsed = started.elapsed();
        worker.join().unwrap();
        if bound == HANG {
            result.unwrap();
            assert!((Duration::from_secs(2)..Duration::from_secs(10)).contains(&elapsed));
        } else {
            assert!(message(result.unwrap_err()).contains("waited 1 s for delayed thread"));
        }

        let started = Instant::now();
        let result = tokio::spawn(future(
            "delayed future",
            bound,
            tokio::time::sleep(Duration::from_secs(2)),
        ))
        .await;
        if bound == HANG {
            result.unwrap();
            assert!((Duration::from_secs(2)..Duration::from_secs(10)).contains(&started.elapsed()));
        } else {
            assert!(
                message(result.unwrap_err().into_panic()).contains("waited 1 s for delayed future")
            );
        }
    }
}
