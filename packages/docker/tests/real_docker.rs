//! The one test that needs a running Docker: the backend alone runs `/bin/cat`, echoes a line
//! through the attach, stops it and finds nothing by label; then, through the kit, a start from
//! an absent digest gives the whole refusal and leaves nothing.
mod support;
use bollard::{
    API_DEFAULT_VERSION, Docker,
    query_parameters::{
        ListContainersOptions, ListVolumesOptions, RemoveContainerOptions, RemoveVolumeOptions,
        StopContainerOptions,
    },
};
use docker::{DockerBackend, Ledger, local_hostname, reasons, shape};
use runtime_provider_kit::{CallContext, Machine, RunInput, RunState, RuntimeBackend};
use std::{collections::BTreeMap, path::PathBuf, sync::Arc, time::Duration};
use support::{IMAGE, OBJECT, Served};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio_util::sync::CancellationToken;

fn client(socket: &std::path::Path) -> Docker {
    Docker::connect_with_unix(socket.to_str().unwrap(), 60, API_DEFAULT_VERSION).unwrap()
}

/// IDs of the containers and names of the volumes labeled for this provider.
async fn labeled(docker: &Docker, provider: &str) -> (Vec<String>, Vec<String>) {
    let filters = Some(shape::label_filter(provider, None));
    let containers = docker
        .list_containers(Some(ListContainersOptions {
            all: true,
            filters: filters.clone(),
            ..Default::default()
        }))
        .await
        .unwrap()
        .into_iter()
        .filter_map(|container| container.id)
        .collect();
    let volumes = docker
        .list_volumes(Some(ListVolumesOptions { filters }))
        .await
        .unwrap()
        .volumes
        .unwrap_or_default()
        .into_iter()
        .map(|volume| volume.name)
        .collect();
    (containers, volumes)
}

/// On any exit, removes by ID what this test's own provider label still marks; this test's home
/// is new, so the label names only what this test made.
struct Leftovers {
    socket: PathBuf,
    provider: String,
}

impl Drop for Leftovers {
    fn drop(&mut self) {
        let (socket, provider) = (self.socket.clone(), self.provider.clone());
        let _ = std::thread::spawn(move || {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap()
                .block_on(async {
                    let docker = client(&socket);
                    let (containers, volumes) = labeled(&docker, &provider).await;
                    for id in containers {
                        let stop = StopContainerOptions {
                            t: Some(1),
                            signal: None,
                        };
                        let _ = docker.stop_container(&id, Some(stop)).await;
                        let _ = docker
                            .remove_container(&id, None::<RemoveContainerOptions>)
                            .await;
                    }
                    for name in volumes {
                        let _ = docker
                            .remove_volume(&name, None::<RemoveVolumeOptions>)
                            .await;
                    }
                })
        })
        .join();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs a running Docker Desktop; run by hand in a Docker window"]
async fn real_docker_runs_stops_and_leaves_nothing() {
    let socket = support::socket();
    assert!(
        socket.exists(),
        "Docker's socket is absent; run this test only in a Docker window"
    );
    let home = tempfile::tempdir().unwrap();
    let ledger = Arc::new(Ledger::open(home.path()).unwrap());
    let backend = Arc::new(
        DockerBackend::new(&support::settings(home.path(), &socket), ledger.clone()).unwrap(),
    );
    let _leftovers = Leftovers {
        socket: socket.clone(),
        provider: backend.provider().to_owned(),
    };
    let docker = client(&socket);
    let context = CallContext {
        config: support::config(IMAGE),
        provider: "p".into(),
        machine_id: "guest".into(),
        runtime_identity: support::RUNTIME.into(),
        instance: "direct".into(),
        revision: "r1".into(),
        machine: Machine {
            hostname: local_hostname().unwrap(),
            labels: BTreeMap::new(),
        },
    };
    let input: RunInput = serde_json::from_value(support::run_args(&["/bin/cat"])).unwrap();
    let cancel = CancellationToken::new();
    let staged = backend.stage(&context, &input, &cancel).await.unwrap();
    let lifetime = Duration::from_secs(600);
    let mut channel = backend
        .start(&context, OBJECT, staged, &cancel, lifetime)
        .await
        .expect("the backend started /bin/cat");
    let workload = serde_json::from_value(support::identity()["workload"].clone()).unwrap();
    backend.deliver(&mut channel, &workload).await.unwrap();
    let (containers, volumes) = labeled(&docker, backend.provider()).await;
    assert_eq!((containers.len(), volumes.len()), (1, 0));
    let (read, mut write) = tokio::io::split(channel);
    write.write_all(b"through the attach\n").await.unwrap();
    write.flush().await.unwrap();
    let mut line = String::new();
    tokio::time::timeout(
        Duration::from_secs(60),
        BufReader::new(read).read_line(&mut line),
    )
    .await
    .expect("the line came back within a minute")
    .unwrap();
    assert_eq!(line, "through the attach\n");
    assert_eq!(
        backend.state(&context, OBJECT).await.unwrap(),
        RunState::Running
    );
    // The end of stdin ends `cat`, as the end of the attach ends a server.
    write.shutdown().await.unwrap();
    drop(write);
    backend.stop(&context, OBJECT).await.expect("the stop");
    assert_eq!(
        backend.state(&context, OBJECT).await.unwrap(),
        RunState::Stopped
    );
    assert_eq!(
        labeled(&docker, backend.provider()).await,
        (Vec::new(), Vec::new())
    );

    let served = Served::new(backend.clone(), ledger).await;
    let result = served
        .call(
            "start-instance.v1",
            support::run_args(&["/bin/cat"]),
            support::config(&support::absent_image()),
        )
        .await;
    assert_eq!(support::outcome(&result), "failed");
    assert_eq!(
        support::text(&result),
        format!(
            "start did not complete (INST-004). {} The tree stopped. Check the program and provider before a fresh start.",
            reasons::IMAGE_ABSENT
        )
    );
    served.finish().await;
    assert_eq!(
        labeled(&docker, backend.provider()).await,
        (Vec::new(), Vec::new())
    );
}
