//! The refusals that need no Docker, as whole answers through the kit. Staging and start are
//! the docker backend's own; only inventory, stop and state stand in, since no Docker answers.
mod support;
use async_trait::async_trait;
use docker::{DockerBackend, Ledger, Staged, reasons};
use runtime_provider_kit::{
    CallContext, Channel, Cleanup, Declaration, Observation, Result, RunInput, RunRecord, RunState,
    RuntimeBackend,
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
    ) -> std::result::Result<Channel, runtime_provider_kit::StartFailed> {
        self.0
            .start(context, object, staged, cancel, lifetime)
            .await
    }
    async fn deliver(
        &self,
        channel: &mut Channel,
        workload: &runtime_provider_kit::Identity,
    ) -> Result<()> {
        self.0.deliver(channel, workload).await
    }
    async fn stop(&self, _: &CallContext, _: &str) -> Result<()> {
        Ok(())
    }
    async fn observe(&self, _: &CallContext, _: &str) -> Result<Observation> {
        Ok(Observation {
            presence: Cleanup::Absent,
            ..RunState::Stopped.into()
        })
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
            "Arguments do not match the operation schema (IFC-055). Supply the required fields, including the Instance, object and Machine IDs and runtimeIdentity for Instance calls.".to_owned(),
        ),
        (
            arguments,
            IMAGE.to_owned(),
            format!("Staging failed (INST-003). {} Check the selected program and provider settings.", reasons::PACKAGE_ARGUMENTS),
        ),
        (
            support::run_args(&["/bin/cat"]),
            "rust:1.97.1-bookworm".to_owned(),
            format!("Staging failed (INST-003). {} Check the selected program and provider settings.", reasons::IMAGE_FORM),
        ),
        (
            support::run_args(&["/bin/cat"]),
            IMAGE.to_owned(),
            format!(
                "start did not complete (INST-004). {} The tree stopped. Check the program and provider before a fresh start.",
                reasons::NO_ANSWER
            ),
        ),
    ];
    for (i, (mut arguments, image, expected)) in cases.into_iter().enumerate() {
        arguments["instance"] = json!(format!("i-{i}"));
        let result = served
            .call("start-instance.v1", arguments, support::config(&image))
            .await;
        assert_eq!(support::outcome(&result), "failed");
        assert_eq!(support::text(&result), expected);
    }
    assert_eq!(
        reasons::IMAGE_ABSENT,
        "the image that `image` names is not on this Docker host, and the docker provider pulls \
         nothing"
    );
    for step in ["container", "attach", "start"] {
        assert_eq!(reasons::refused(step), format!("Docker refused the {step}"));
    }
    served.finish().await;
    let ledger = std::fs::read_to_string(home.path().join(docker::LEDGER_FILE)).unwrap();
    assert!(ledger.contains(support::RUNTIME));
    assert!(!ledger.contains("synthetic"), "the ledger kept an input");
    assert!(!Path::new(&socket).exists());
}
