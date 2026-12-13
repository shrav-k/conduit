//! Progress waits shared by the shell's tests. These bounds diagnose hangs.
#![allow(dead_code)] // Each test target uses only the forms it needs.

use std::{
    future::Future,
    io::{Read, Seek},
    process::{Child, Command, ExitStatus, Output, Stdio},
    sync::mpsc::{Receiver, TryRecvError},
    time::{Duration, Instant},
};

pub const HANG: Duration = Duration::from_secs(600);
pub const BUILD_HANG: Duration = Duration::from_secs(1_800);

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
pub fn receive<T>(what: &str, bound: Duration, receiver: &Receiver<T>) -> T {
    let mut value = None;
    until(what, bound, Duration::from_millis(10), || {
        match receiver.try_recv() {
            Ok(item) => value = Some(item),
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => panic!("channel closed while waiting for {what}"),
        }
        true
    });
    value.unwrap()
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

pub async fn async_child(
    what: &str,
    bound: Duration,
    child: &mut tokio::process::Child,
) -> ExitStatus {
    match tokio::time::timeout(bound, child.wait()).await {
        Ok(status) => status.expect("cannot wait for test child"),
        Err(_) => {
            let _ = child.kill().await;
            let state = child.wait().await;
            panic!(
                "waited {} s for {what}; child exit state: {state:?}",
                bound.as_secs()
            );
        }
    }
}

fn captured(status: ExitStatus, mut stdout: std::fs::File, mut stderr: std::fs::File) -> Output {
    let mut output = Output {
        status,
        stdout: Vec::new(),
        stderr: Vec::new(),
    };
    stdout.rewind().unwrap();
    stderr.rewind().unwrap();
    stdout.read_to_end(&mut output.stdout).unwrap();
    stderr.read_to_end(&mut output.stderr).unwrap();
    output
}

// Files keep full pipes from preventing a child from reaching its exit.
pub fn output(what: &str, bound: Duration, command: &mut Command) -> Output {
    let stdout = tempfile::tempfile().unwrap();
    let stderr = tempfile::tempfile().unwrap();
    let mut process = command
        .stdin(Stdio::null())
        .stdout(stdout.try_clone().unwrap())
        .stderr(stderr.try_clone().unwrap())
        .spawn()
        .unwrap();
    let status = child(what, bound, &mut process);
    captured(status, stdout, stderr)
}

pub async fn async_output(
    what: &str,
    bound: Duration,
    command: &mut tokio::process::Command,
) -> Output {
    let stdout = tempfile::tempfile().unwrap();
    let stderr = tempfile::tempfile().unwrap();
    let mut process = command
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .stdout(stdout.try_clone().unwrap())
        .stderr(stderr.try_clone().unwrap())
        .spawn()
        .unwrap();
    let status = async_child(what, bound, &mut process).await;
    captured(status, stdout, stderr)
}

pub async fn child_output(what: &str, bound: Duration, mut child: tokio::process::Child) -> Output {
    use tokio::io::AsyncReadExt;
    let mut stdout = child.stdout.take();
    let mut stderr = child.stderr.take();
    let read = async {
        let mut out = Vec::new();
        let mut err = Vec::new();
        tokio::join!(
            async {
                if let Some(stream) = &mut stdout {
                    stream.read_to_end(&mut out).await.unwrap();
                }
            },
            async {
                if let Some(stream) = &mut stderr {
                    stream.read_to_end(&mut err).await.unwrap();
                }
            }
        );
        (out, err)
    };
    // One deadline covers both exit and EOF. On timeout, stop collecting output
    // before killing and reaping so output cannot bypass child diagnostics.
    let completed = tokio::time::timeout(bound, async {
        let (status, (stdout, stderr)) = tokio::join!(child.wait(), read);
        Output {
            status: status.expect("cannot wait for test child"),
            stdout,
            stderr,
        }
    })
    .await;
    match completed {
        Ok(output) => output,
        Err(_) => {
            let _ = child.kill().await;
            let state = child.wait().await;
            panic!(
                "waited {} s for {what}; child exit state: {state:?}",
                bound.as_secs()
            );
        }
    }
}

pub fn http_result<T>(what: &str, result: reqwest::Result<T>) -> reqwest::Result<T> {
    assert!(
        !result.as_ref().is_err_and(|error| error.is_timeout()),
        "waited {} s for {what}",
        HANG.as_secs()
    );
    result
}

pub async fn http<T>(
    what: &str,
    work: impl Future<Output = reqwest::Result<T>>,
) -> reqwest::Result<T> {
    http_result(what, future(what, HANG, work).await)
}
