//! The backend: each run is one container and one volume, both labeled, made and removed over
//! Docker's API at the socket the program was given.
use crate::{
    channel::AttachChannel,
    ledger::{LEDGER_FILE, Ledger},
    reasons,
    settings::{Settings, image_reference, local_hostname, provider_label},
    shape::{self, BodyInput},
};
use async_trait::async_trait;
use bollard::{
    API_DEFAULT_VERSION, Docker, body_full,
    errors::Error,
    models::{ContainerSummary, Volume},
    query_parameters::{
        AttachContainerOptions, CreateContainerOptions, ListContainersOptions, ListVolumesOptions,
        RemoveContainerOptions, RemoveVolumeOptions, StartContainerOptions, StopContainerOptions,
        UploadToContainerOptions, WaitContainerOptions,
    },
};
use futures_util::StreamExt;
use runtime_provider_kit::{
    CallContext, Channel, Declaration, MachineSelector, RunInput, RunRecord, RunState,
    RuntimeBackend, StateStore, Unavailable, names,
};
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio_util::sync::CancellationToken;

type Outcome<T> = std::result::Result<T, Unavailable>;

/// Seconds a Docker call may take before it counts as no answer.
const ANSWER_SECONDS: u64 = 60;
/// Seconds between a stop's SIGTERM and Docker's SIGKILL.
const STOP_GRACE_SECONDS: i32 = 10;

pub struct DockerBackend {
    socket: PathBuf,
    provider: String,
    hostname: String,
    ledger: Arc<Ledger>,
    startup_problem: Mutex<Option<String>>,
}

/// A run made ready without touching Docker; memory only, so dropping it cleans it.
pub struct Staged {
    image: String,
    command: Vec<String>,
    environment: BTreeMap<String, String>,
    controller_url: String,
    archive: Vec<u8>,
}

impl DockerBackend {
    pub fn new(settings: &Settings, ledger: Arc<Ledger>) -> Result<Self, String> {
        Ok(Self {
            socket: settings.socket.clone(),
            provider: provider_label(&settings.home),
            hostname: local_hostname()?,
            ledger,
            startup_problem: Mutex::new(None),
        })
    }

    /// The value of every object's `conduit.provider` label.
    pub fn provider(&self) -> &str {
        &self.provider
    }

    /// The one line the program prints when the kit refuses to serve: what the inventory found,
    /// or else the kit's own refusals, which carry no reason.
    pub fn startup_refusal(&self) -> String {
        self.startup_problem
            .lock()
            .unwrap()
            .clone()
            .unwrap_or_else(|| {
                format!(
                    "the docker provider did not serve: its ledger {LEDGER_FILE} in CONDUIT_HOME \
                 could not be written, or a stop it owes could not be carried out at its start"
                )
            })
    }

    fn problem(&self, line: String) -> Unavailable {
        *self.startup_problem.lock().unwrap() = Some(line);
        Unavailable
    }

    fn client(&self) -> Outcome<Docker> {
        self.socket
            .to_str()
            .and_then(|socket| {
                Docker::connect_with_unix(socket, ANSWER_SECONDS, API_DEFAULT_VERSION).ok()
            })
            .ok_or_else(|| Unavailable::because(reasons::NO_ANSWER))
    }

    async fn containers(
        &self,
        docker: &Docker,
        object: Option<&str>,
    ) -> Result<Vec<ContainerSummary>, Error> {
        docker
            .list_containers(Some(ListContainersOptions {
                all: true,
                filters: Some(shape::label_filter(&self.provider, object)),
                ..Default::default()
            }))
            .await
    }

    async fn volumes(&self, docker: &Docker, object: Option<&str>) -> Result<Vec<Volume>, Error> {
        Ok(docker
            .list_volumes(Some(ListVolumesOptions {
                filters: Some(shape::label_filter(&self.provider, object)),
            }))
            .await?
            .volumes
            .unwrap_or_default())
    }

    async fn launch(
        &self,
        docker: &Docker,
        object: &str,
        staged: Staged,
        cancel: &CancellationToken,
    ) -> Outcome<Channel> {
        let volume = docker
            .create_volume(shape::volume_request(&self.provider, object))
            .await
            .map_err(|error| refusal(&error, "volume"))?;
        unless_cancelled(cancel)?;
        let body = shape::create_body(&BodyInput {
            image: &staged.image,
            command: &staged.command,
            environment: &staged.environment,
            controller_url: &staged.controller_url,
            provider: &self.provider,
            object,
            volume: &volume.name,
        });
        let container = docker
            .create_container(None::<CreateContainerOptions>, body)
            .await
            .map_err(|error| match status(&error) {
                // Docker answers a create naming an absent image 404; nothing is pulled.
                Some(404) => Unavailable::because(reasons::IMAGE_ABSENT),
                _ => refusal(&error, "container"),
            })?
            .id;
        unless_cancelled(cancel)?;
        docker
            .upload_to_container(
                &container,
                Some(UploadToContainerOptions {
                    path: shape::VOLUME_TARGET.to_owned(),
                    ..Default::default()
                }),
                body_full(staged.archive.into()),
            )
            .await
            .map_err(|error| refusal(&error, "identity files"))?;
        // Attached before the start, as `docker run` does, so no output is lost and the end of
        // the attach closes the container's stdin.
        let attached = docker
            .attach_container(
                &container,
                Some(AttachContainerOptions {
                    stream: true,
                    stdin: true,
                    stdout: true,
                    stderr: true,
                    logs: false,
                    detach_keys: None,
                }),
            )
            .await
            .map_err(|error| refusal(&error, "attach"))?;
        unless_cancelled(cancel)?;
        docker
            .start_container(&container, None::<StartContainerOptions>)
            .await
            .map_err(|error| refusal(&error, "start"))?;
        Ok(Box::new(AttachChannel::new(
            attached.output,
            attached.input,
        )))
    }

    /// Stops and removes every container, then every volume, labeled for this provider and
    /// object; succeeds only when a list by both labels then finds neither. A Docker error is
    /// unavailable, never a stop.
    async fn remove_run(&self, docker: &Docker, object: &str) -> Outcome<()> {
        let listed = |result: Result<Vec<_>, Error>| result.map_err(|_| Unavailable);
        for container in listed(self.containers(docker, Some(object)).await)? {
            let Some(id) = container.id else {
                continue;
            };
            let stopped = docker
                .stop_container(
                    &id,
                    Some(StopContainerOptions {
                        t: Some(STOP_GRACE_SECONDS),
                        signal: None,
                    }),
                )
                .await;
            if gone(stopped)? {
                continue;
            }
            let mut exit = docker.wait_container(
                &id,
                Some(WaitContainerOptions {
                    condition: "not-running".to_owned(),
                }),
            );
            while let Some(step) = exit.next().await {
                match step {
                    // A non-zero exit is still an exit.
                    Ok(_) | Err(Error::DockerContainerWaitError { .. }) => {}
                    Err(error) if status(&error) == Some(404) => break,
                    Err(_) => return Err(Unavailable),
                }
            }
            gone(
                docker
                    .remove_container(&id, None::<RemoveContainerOptions>)
                    .await,
            )?;
        }
        for volume in self
            .volumes(docker, Some(object))
            .await
            .map_err(|_| Unavailable)?
        {
            gone(
                docker
                    .remove_volume(&volume.name, None::<RemoveVolumeOptions>)
                    .await,
            )?;
        }
        let containers = listed(self.containers(docker, Some(object)).await)?;
        let volumes = self
            .volumes(docker, Some(object))
            .await
            .map_err(|_| Unavailable)?;
        if containers.is_empty() && volumes.is_empty() {
            Ok(())
        } else {
            Err(Unavailable)
        }
    }
}

fn status(error: &Error) -> Option<u16> {
    match error {
        Error::DockerResponseServerError { status_code, .. } => Some(*status_code),
        _ => None,
    }
}

// Docker's own text is never passed on: it can carry paths and values.
fn refusal(error: &Error, step: &str) -> Unavailable {
    match status(error) {
        Some(_) => Unavailable::because(reasons::refused(step)),
        None => Unavailable::because(reasons::NO_ANSWER),
    }
}

/// Ok(true) when Docker no longer has the object.
fn gone<T>(result: Result<T, Error>) -> Outcome<bool> {
    match result {
        Ok(_) => Ok(false),
        Err(error) if status(&error) == Some(404) => Ok(true),
        Err(_) => Err(Unavailable),
    }
}

fn unless_cancelled(cancel: &CancellationToken) -> Outcome<()> {
    if cancel.is_cancelled() {
        Err(Unavailable)
    } else {
        Ok(())
    }
}

#[async_trait]
impl RuntimeBackend for DockerBackend {
    type Staged = Staged;

    fn declaration(&self) -> Declaration {
        Declaration {
            registry_types: Vec::new(),
            transports: Vec::new(),
            command: true,
            packaged_programs: false,
            machines: vec![MachineSelector {
                hostname: Some(self.hostname.clone()),
                labels: BTreeMap::new(),
            }],
        }
    }

    /// The ledger's records; refused while Docker does not answer, and while Docker holds an
    /// object labeled for this provider that no record names.
    async fn inventory(&self) -> Outcome<Vec<RunRecord>> {
        let records = self.ledger.load().await.map_err(|_| {
            self.problem(format!(
                "the docker provider cannot read its ledger {LEDGER_FILE} in CONDUIT_HOME"
            ))
        })?;
        let no_answer = || self.problem(reasons::NO_ANSWER.to_owned());
        let docker = self.client().map_err(|_| no_answer())?;
        let containers = self
            .containers(&docker, None)
            .await
            .map_err(|_| no_answer())?;
        let volumes = self.volumes(&docker, None).await.map_err(|_| no_answer())?;
        let recorded = |labels: Option<&std::collections::HashMap<String, String>>| {
            labels
                .and_then(|labels| labels.get(shape::OBJECT_LABEL))
                .is_some_and(|object| records.iter().any(|record| &record.object == object))
        };
        for container in &containers {
            if !recorded(container.labels.as_ref()) {
                return Err(self.problem(format!(
                    "Docker holds container {} labeled for this provider with no record in its \
                     ledger; the docker provider does not serve until it is removed by its ID",
                    container.id.as_deref().unwrap_or("without an ID")
                )));
            }
        }
        for volume in &volumes {
            if !recorded(Some(&volume.labels)) {
                return Err(self.problem(format!(
                    "Docker holds volume {} labeled for this provider with no record in its \
                     ledger; the docker provider does not serve until it is removed by its name",
                    volume.name
                )));
            }
        }
        Ok(records)
    }

    async fn stage(
        &self,
        context: &CallContext,
        input: &RunInput,
        cancel: &CancellationToken,
    ) -> Outcome<Staged> {
        if !input.secrets.environment.is_empty() || !input.secrets.package_arguments.is_empty() {
            return Err(Unavailable::because(reasons::SECRETS));
        }
        if !input.package_arguments.is_empty() {
            return Err(Unavailable::because(reasons::PACKAGE_ARGUMENTS));
        }
        let image = image_reference(&context.config)?;
        let command = input.item["command"]
            .as_array()
            .and_then(|items| {
                items
                    .iter()
                    .map(|item| item.as_str().map(str::to_owned))
                    .collect::<Option<Vec<_>>>()
            })
            .filter(|command| !command.is_empty())
            .ok_or(Unavailable)?;
        let controller_url = input
            .identity
            .environment
            .get(names::CONTROLLER_URL_VARIABLE)
            .cloned()
            .ok_or(Unavailable)?;
        let archive = shape::identity_archive(&input.identity.files).map_err(|_| Unavailable)?;
        unless_cancelled(cancel)?;
        Ok(Staged {
            image,
            command,
            environment: input.environment.clone(),
            controller_url,
            archive,
        })
    }

    async fn start(
        &self,
        _context: &CallContext,
        object: &str,
        staged: Staged,
        cancel: &CancellationToken,
        _lifetime: Duration,
    ) -> Outcome<Channel> {
        let docker = self.client()?;
        let launched = self.launch(&docker, object, staged, cancel).await;
        if launched.is_err() {
            // A failed or cancelled start removes what it made; the kit's stop then confirms it.
            let _ = self.remove_run(&docker, object).await;
        }
        launched
    }

    async fn stop(&self, _context: &CallContext, object: &str) -> Outcome<()> {
        let docker = self.client().map_err(|_| Unavailable)?;
        self.remove_run(&docker, object).await
    }

    async fn state(&self, _context: &CallContext, object: &str) -> Outcome<RunState> {
        let docker = self.client().map_err(|_| Unavailable)?;
        let containers = self
            .containers(&docker, Some(object))
            .await
            .map_err(|_| Unavailable)?;
        let states: Vec<_> = containers.iter().map(|container| container.state).collect();
        Ok(shape::run_state(&states))
    }
}
