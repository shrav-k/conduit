//! Registration only, between two ordinary controller runs in the tracker test.
//! A held scope includes the built-in project twice (contracts and indexes)
//! on every template, object and nested Conduit. Keep the definitions used
//! here, so later calls need not copy and commit unrelated contracts.

use conduitd::{Config, MissingExecutor, Shell, boundary, server};
use serde_json::json;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio::signal::unix::{SignalKind, signal};
use tokio_util::sync::CancellationToken;

#[tokio::main(flavor = "current_thread")]
async fn main() -> conduitd::Result<()> {
    let store = PathBuf::from(std::env::args_os().nth(1).expect("tracker fixture store"));
    if !store.join("fixture.json").is_file() {
        return Err("tracker registration requires the synthetic installation".into());
    }
    let mut context = boundary::context(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))?;
    // The owners already hold all their management operations. Leave the
    // controller's own schema environment and the installed packages intact.
    let builtin = context.builtin.as_mut().unwrap();
    let needed = [
        // Registration, schema resolution and package implementation checks.
        "register.v1",
        "propose-creation.v1",
        "approve-creation.v1",
        "qualified-reference.v1",
        "version.v1",
        "machine-provider.v1",
        "package-source.v1",
        // The secret provider and the team's reference to the shared login.
        "secret.v1",
        "get-secret.v1",
        "set-secret.v1",
        "secret-reference.v1",
        "name.v1",
        "id.v1",
    ];
    builtin
        .documents
        .retain(|doc| needed.contains(&doc["metadata"]["name"].as_str().unwrap()));
    builtin.manifest.as_mut().unwrap()["exports"]
        .as_array_mut()
        .unwrap()
        .retain(|name| needed.contains(&name.as_str().unwrap()));

    let shell = Arc::new(Shell::open_with_role(
        &store,
        context,
        Config::for_store(&store)?,
        Some(&conduitd::user_config::directory()?),
    )?);
    shell.submit(
        json!({"kind":"first-start","machine":conduitd::local_machine(Default::default())?}),
        &MissingExecutor,
    )?;
    let shutdown = CancellationToken::new();
    let stop = shutdown.clone();
    let mut terminate = signal(SignalKind::terminate()).map_err(|e| e.to_string())?;
    tokio::spawn(async move {
        terminate.recv().await;
        stop.cancel();
    });
    // No setup or provider calls in this phase. Signed requests still go
    // through the controller's client listener and the selected store.
    let socket = store.canonicalize().unwrap().join("client.sock");
    server::serve_with_ready(
        shell,
        Arc::new(server::ServingExecutor::new(Arc::new(MissingExecutor))),
        shutdown,
        || println!("{}", json!({"ready":{"socket":socket}})),
    )
    .await
}
