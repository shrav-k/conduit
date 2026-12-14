//! The refusals that need no Docker, as whole answers through the kit. Staging and start are
//! the docker backend's own; only inventory, stop and state stand in, since no Docker answers.
mod support;
use async_trait::async_trait;
use docker::{DockerBackend, Ledger, Staged, reasons};
use runtime_provider_kit::{
    CallContext, Channel, Declaration, Result, RunInput, RunRecord, RunState, RuntimeBackend,
};
use serde_json::json;
use std::{path::Path, sync::Arc, time::Duration};
use support::{IMAGE, Served};
use tokio_util::sync::CancellationToken;

struct NoDocker(DockerBackend);

#[async_trait]
impl RuntimeBackend for NoDocker {
    type Staged = Staged;
    fn declaration(&self) -> Declaration {
        self.0.declaration()
    }
    async fn inventory(&self) -> Result<Vec<RunRecord>> {
        Ok(Vec::new())
    }
    async fn stage(
        &self,
        context: &CallContext,
        input: &RunInput,
        cancel: &CancellationToken,
    ) -> Result<Staged> {
        self.0.stage(context, input, cancel).await
    }
    async fn start(
        &self,
        context: &CallContext,
        object: &str,
        staged: Staged,
        cancel: &CancellationToken,
        lifetime: Duration,
    ) -> Result<Channel> {
        self.0
            .start(context, object, staged, cancel, lifetime)
            .await
    }
    async fn stop(&self, _: &CallContext, _: &str) -> Result<()> {
        Ok(())
    }
    async fn state(&self, _: &CallContext, _: &str) -> Result<RunState> {
        Ok(RunState::Stopped)
    }
}

#[tokio::test]
async fn refusals_that_need_no_docker_are_whole_answers() {
    let home = tempfile::tempdir().unwrap();
    let ledger = Arc::new(Ledger::open(home.path()).unwrap());
    // No Docker answers at this socket: the path does not exist, so nothing is reached.
    let socket = home.path().join("absent/docker.sock");
    let backend =
        DockerBackend::new(&support::settings(home.path(), &socket), ledger.clone()).unwrap();
    let served = Served::new(Arc::new(NoDocker(backend)), ledger).await;
    let mut secrets = support::run_args(&["/bin/cat"]);
    secrets["secrets"] = json!({"environment":{"TOKEN":"synthetic secret"}});
    let mut arguments = support::run_args(&["/bin/cat"]);
    arguments["packageArguments"] = json!({"mode":"fast"});
    let cases = [
        (
            secrets,
            IMAGE.to_owned(),
            format!("staging failed: {}", reasons::SECRETS),
        ),
        (
            arguments,
            IMAGE.to_owned(),
            format!("staging failed: {}", reasons::PACKAGE_ARGUMENTS),
        ),
        (
            support::run_args(&["/bin/cat"]),
            "rust:1.97.1-bookworm".to_owned(),
            format!("staging failed: {}", reasons::IMAGE_FORM),
        ),
        (
            support::run_args(&["/bin/cat"]),
            IMAGE.to_owned(),
            format!(
                "start did not complete: {}; tree stopped",
                reasons::NO_ANSWER
            ),
        ),
    ];
    for (arguments, image, expected) in cases {
        let result = served
            .call("run.v1", arguments, support::config(&image))
            .await;
        assert_eq!(support::outcome(&result), "failed");
        assert_eq!(support::text(&result), expected);
    }
    assert_eq!(
        reasons::SECRETS,
        "the docker provider takes no secrets in this version; a secret given as a variable \
         would be readable in the container's configuration"
    );
    assert_eq!(
        reasons::IMAGE_ABSENT,
        "the image that `image` names is not on this Docker host, and the docker provider pulls \
         nothing"
    );
    for step in ["volume", "container", "identity files", "attach", "start"] {
        assert_eq!(reasons::refused(step), format!("Docker refused the {step}"));
    }
    served.finish().await;
    let ledger = std::fs::read_to_string(home.path().join(docker::LEDGER_FILE)).unwrap();
    assert!(!ledger.contains("synthetic"), "the ledger kept an input");
    assert!(!Path::new(&socket).exists());
}
