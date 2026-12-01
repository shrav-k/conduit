mod wait_support;
use provider_ssh_runtime::ssh::{Executor, Invocation, ProcessExecutor};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

fn waits_for_eof() -> Invocation {
    Invocation {
        program: "/bin/sh".into(),
        args: vec!["-c".into(), "/bin/cat; printf eof-received".into()],
    }
}

#[tokio::test]
async fn command_drops_stdin_after_delivery_so_child_can_exit() {
    let output = wait_support::future(
        "command exit after stdin EOF",
        wait_support::HANG,
        ProcessExecutor.execute(waits_for_eof(), b"synthetic-input\n".to_vec()),
    )
    .await
    .unwrap();
    assert!(output.success);
    assert_eq!(output.stdout, b"synthetic-input\neof-received");
}

#[tokio::test]
async fn session_shutdown_closes_stdin_and_preserves_stdout_until_eof() {
    let mut session = ProcessExecutor
        .session(waits_for_eof(), tempfile::tempfile().unwrap())
        .await
        .unwrap();
    session
        .channel
        .write_all(b"synthetic-session\n")
        .await
        .unwrap();
    session.channel.shutdown().await.unwrap();
    session.channel.shutdown().await.unwrap();
    assert!(session.channel.write_all(b"after shutdown").await.is_err());
    session.channel.flush().await.unwrap();
    let mut output = vec![];
    wait_support::future(
        "session shutdown delivering EOF to the child and ending its session",
        wait_support::HANG,
        async {
            session.channel.read_to_end(&mut output).await.unwrap();
            session.ended.cancelled().await;
        },
    )
    .await;
    assert_eq!(output, b"synthetic-session\neof-received");
}
