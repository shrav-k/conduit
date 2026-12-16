//! The backend: each run is one container labeled by Instance, made and removed over
//! Docker's API at the socket the program was given.
use crate::{
    channel::AttachChannel,
    ledger::{LEDGER_FILE, Ledger},
    reasons,
    settings::{Settings, image_reference, provider_label},
    shape::{self, BodyInput},
};
use async_trait::async_trait;
use bollard::{
    API_DEFAULT_VERSION, Docker,
    errors::Error,
    models::ContainerSummary,
    query_parameters::{
        AttachContainerOptions, CreateContainerOptions, ListContainersOptions,
        RemoveContainerOptions, StartContainerOptions, StopContainerOptions, WaitContainerOptions,
    },
};
use futures_util::StreamExt;
use runtime_provider_kit::{
    CallContext, Channel, Cleanup, Declaration, Identity, MachineSelector, Observation, RunInput,
    RunRecord, RuntimeBackend, StartFailed, StateStore, Unavailable,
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

    ledger: Arc<Ledger>,
    startup_problem: Mutex<Option<String>>,
}

/// A run made ready without touching Docker; memory only, so dropping it cleans it.
pub struct Staged {
    image: String,
    command: Vec<String>,
    environment: BTreeMap<String, String>,
}

impl DockerBackend {
    pub fn new(settings: &Settings, ledger: Arc<Ledger>) -> Result<Self, String> {
        Ok(Self {
            socket: settings.socket.clone(),
            provider: provider_label(&settings.home),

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
            .ok_or_else(|| Unavailable::diagnostic(reasons::NO_ANSWER))
    }

    async fn containers(
        &self,
        docker: &Docker,
        object: Option<(&str, &CallContext)>,
    ) -> Result<Vec<ContainerSummary>, Error> {
        docker
            .list_containers(Some(ListContainersOptions {
                all: true,
                filters: Some(shape::label_filter(&self.provider, object)),
                ..Default::default()
            }))
            .await
    }

    async fn launch(
        &self,
        docker: &Docker,
        object: &str,
        context: &CallContext,
        staged: Staged,
        cancel: &CancellationToken,
    ) -> Outcome<Channel> {
        unless_cancelled(cancel)?;
        let body = shape::create_body(&BodyInput {
            image: &staged.image,
            command: &staged.command,
            environment: &staged.environment,
            context,
            provider: &self.provider,
            object,
        });
        let container = docker
            .create_container(None::<CreateContainerOptions>, body)
            .await
            .map_err(|error| match status(&error) {
                // Docker answers a create naming an absent image 404; nothing is pulled.
                Some(404) => Unavailable::diagnostic(reasons::IMAGE_ABSENT),
                _ => refusal(&error, "container"),
            })?
            .id;
        unless_cancelled(cancel)?;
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

    /// Remove only this unit and confirm by the same complete label set.
    async fn remove_run(
        &self,
        docker: &Docker,
        object: &str,
        context: &CallContext,
    ) -> Outcome<()> {
        let listed = |result: Result<Vec<_>, Error>| result.map_err(|_| Unavailable);
        let containers = listed(self.containers(docker, Some((object, context))).await)?;
        if containers.is_empty() {
            return Ok(());
        }
        for container in containers {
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
        let containers = listed(self.containers(docker, Some((object, context))).await)?;
        if containers.is_empty() {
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
        Some(_) => Unavailable::diagnostic(reasons::refused(step)),
        None => Unavailable::diagnostic(reasons::NO_ANSWER),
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
                hostname: None,
                labels: BTreeMap::new(),
            }],
        }
    }

    /// Report only units present in Docker. The kit independently loads the ledger,
    /// including ended rows and interrupted starts with no surviving container.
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
        let by_id: BTreeMap<_, _> = records
            .iter()
            .map(|record| (&record.context.instance, record))
            .collect();
        let mut observed = BTreeMap::new();
        for container in containers {
            let matched = container.labels.as_ref().and_then(|labels| {
                let record = *by_id.get(labels.get(shape::INSTANCE_LABEL)?)?;
                shape::labels(&self.provider, &record.object, &record.context)
                    .iter()
                    .all(|(key, value)| labels.get(key) == Some(value))
                    .then_some(record)
            });
            let Some(record) = matched else {
                return Err(self.problem(format!(
                    "Docker holds container {} labeled for this provider with no record in its \
                     ledger; the docker provider does not serve until it is removed by its ID",
                    container.id.as_deref().unwrap_or("without an ID")
                )));
            };
            // stop() reconciles every container with this complete tuple in one pass.
            observed.insert(&record.context.instance, record);
        }
        Ok(observed.into_values().cloned().collect())
    }

    async fn stage(
        &self,
        context: &CallContext,
        input: &RunInput,
        cancel: &CancellationToken,
    ) -> Outcome<Staged> {
        if !input.package_arguments.is_empty() {
            return Err(Unavailable::diagnostic(reasons::PACKAGE_ARGUMENTS));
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
        unless_cancelled(cancel)?;
        Ok(Staged {
            image,
            command,
            environment: input.environment.clone(),
        })
    }

    async fn start(
        &self,
        context: &CallContext,
        object: &str,
        staged: Staged,
        cancel: &CancellationToken,
        _lifetime: Duration,
    ) -> Result<Channel, StartFailed> {
        // Without a client no request was sent, so nothing was made.
        let docker = self.client().map_err(|reason| StartFailed {
            reason,
            cleanup: Cleanup::Absent,
        })?;
        match self.launch(&docker, object, context, staged, cancel).await {
            Ok(channel) => Ok(channel),
            // The adapter removes what it made and reports that proof once, by the tuple's
            // complete label set, so the kit never repeats a confirmed cleanup.
            Err(reason) => Err(StartFailed {
                reason,
                cleanup: match self.remove_run(&docker, object, context).await {
                    Ok(()) => Cleanup::Absent,
                    Err(_) => Cleanup::Unknown,
                },
            }),
        }
    }

    async fn deliver(&self, channel: &mut Channel, workload: &Identity) -> Outcome<()> {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let bytes =
            zeroize::Zeroizing::new(serde_json::to_vec(&workload.files).map_err(|_| Unavailable)?);
        if bytes.len() > 262144 {
            return Err(Unavailable);
        }
        channel
            .write_u32(bytes.len() as u32)
            .await
            .map_err(|_| Unavailable)?;
        channel.write_all(&bytes).await.map_err(|_| Unavailable)?;
        channel.flush().await.map_err(|_| Unavailable)?;
        let mut ack = [0; 2];
        channel
            .read_exact(&mut ack)
            .await
            .map_err(|_| Unavailable)?;
        if &ack != b"OK" {
            return Err(Unavailable);
        }
        Ok(())
    }

    async fn stop(&self, context: &CallContext, object: &str) -> Outcome<()> {
        let docker = self.client().map_err(|_| Unavailable)?;
        self.remove_run(&docker, object, context).await
    }

    /// One list by all five labels. An exited container is present until it is removed.
    async fn observe(&self, context: &CallContext, object: &str) -> Outcome<Observation> {
        let docker = self.client().map_err(|_| Unavailable)?;
        let containers = self
            .containers(&docker, Some((object, context)))
            .await
            .map_err(|_| Unavailable)?;
        let states: Vec<_> = containers.iter().map(|container| container.state).collect();
        Ok(Observation {
            presence: if containers.is_empty() {
                Cleanup::Absent
            } else {
                Cleanup::Present
            },
            ..shape::run_state(&states).into()
        })
    }
}
