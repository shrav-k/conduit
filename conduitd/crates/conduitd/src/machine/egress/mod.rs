//! The serving role owns the route. The proxy supplies a request on that route.
mod git;
mod registry;
pub(crate) use registry::{Delivery, Registry, serve};
pub(crate) mod receiver;
#[cfg(test)]
mod tests;

use super::Instance;
use conduit_controller::{State, grants};
use serde_json::{Value, json};
use std::time::Duration;
use url::Url;
use uuid::Uuid;

/// Selected by the serving role at delivery. The HTTP client cannot override these.
#[derive(Clone, Copy)]
pub(crate) struct ReplyLimits {
    pub max_bytes: usize,
    pub idle: Duration,
    pub total: Duration,
}

impl Default for ReplyLimits {
    fn default() -> Self {
        Self {
            max_bytes: 256 * 1024 * 1024,
            idle: Duration::from_secs(30),
            total: Duration::from_secs(600),
        }
    }
}

pub(crate) use conduit_controller::requests::git::Failure as Error;
use conduit_controller::requests::git::{Event, Facts, Operation};

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct RouteBinding {
    pub(crate) machine: String,
    pub(crate) epoch: u64,
    pub(crate) instance: Uuid,
    pub(crate) generation: u64,
    pub(crate) consumer: String,
    pub(crate) grant: String,
    pub(crate) revision: String,
    pub(crate) target: String,
    pub(crate) target_revision: String,
    pub(crate) repository: Url,
    name: String,
    credential: Option<String>,
}

fn object<'a>(state: &'a State, id: &str) -> Option<&'a Value> {
    state.objects.iter().find(|o| o["id"] == id)
}

impl RouteBinding {
    fn resolve(
        state: &State,
        instance: &Instance,
        generation: u64,
        epoch: u64,
        id: &str,
    ) -> Option<Self> {
        let path = object(state, id)?;
        let target = object(state, path["target"]["id"].as_str()?)?;
        let consumer = object(state, &instance.object)?;
        if path["kind"] != "Conduit"
            || target["kind"] != "Resource"
            || path["consumer"]["id"] != instance.object
            || consumer["machine"]["id"] != instance.machine
            || consumer["kind"] != "Agent"
            || consumer["state"] == "retired"
            || path["protocol"] != "git"
            || path["open"] != true
            || path["state"] != "ready"
            || target["type"] != "example.org/conduit/egress#repository.v1"
            || target["state"] == "retired"
            || state.core_status()?["epoch"] != epoch
        {
            return None;
        }
        let config = &target["config"];
        let raw = config["repository"].as_str()?;
        let repository = Url::parse(raw).ok()?;
        if repository.as_str() != raw
            || repository.scheme() != "https"
            || repository.domain().is_none()
            || !repository.username().is_empty()
            || repository.password().is_some()
            || repository.port().is_some()
            || repository.query().is_some()
            || repository.fragment().is_some()
            || repository.path().contains('%')
            || repository.path().ends_with('/')
            || repository.path().contains("//")
        {
            return None;
        }
        let credential = match &config["credential"] {
            Value::Null => None,
            v if v["kind"] == "Resource" => Some(v["id"].as_str()?.to_owned()),
            _ => return None,
        };
        Some(Self {
            machine: instance.machine.clone(),
            epoch,
            instance: instance.id,
            generation,
            consumer: instance.object.clone(),
            grant: id.into(),
            revision: path["revision"].as_str()?.into(),
            target: target["id"].as_str()?.into(),
            target_revision: target["revision"].as_str()?.into(),
            repository,
            credential,
            name: path
                .get("local_name")
                .unwrap_or(&path["name"])
                .as_str()?
                .into(),
        })
    }

    fn decide(
        &self,
        state: &State,
        op: &str,
        shape: Result<(), Error>,
        receiver: bool,
    ) -> Result<(), Error> {
        if shape == Err(Error::Unreadable) {
            return shape;
        }
        if state.stop.is_some() {
            return Err(Error::Stopping);
        }
        let path = object(state, &self.grant).ok_or(Error::Denied)?;
        if shape == Err(Error::Denied) {
            return shape;
        }
        let restriction = match grants::git_operation(path, op) {
            Err(e @ Error::Restricted(_)) => Some(e),
            Err(e) => return Err(e),
            Ok(()) => None,
        };
        if op == "push" {
            return Err(Error::Push);
        }
        shape?;
        if let Some(e) = restriction {
            return Err(e);
        }
        if self.credential.is_some() && !receiver {
            return Err(Error::Missing);
        }
        Ok(())
    }
}

struct Audit<'a> {
    shell: &'a crate::Shell,
    data: Facts,
}

impl<'a> Audit<'a> {
    fn new(shell: &'a crate::Shell, b: &RouteBinding, verb: &str) -> Self {
        Self {
            shell,
            data: Facts {
                invocation: Uuid::new_v4().to_string(),
                git_operation: match verb {
                    "fetch" => Operation::Fetch,
                    "push" => Operation::Push,
                    _ => Operation::Unknown,
                },
                consumer: b.consumer.clone(),
                conduit: b.grant.clone(),
                local_name: b.name.clone(),
                instance: b.instance.to_string(),
                machine: b.machine.clone(),
                epoch: b.epoch,
                generation: b.generation,
                grant_revision: b.revision.clone(),
                target: b.target.clone(),
                target_revision: b.target_revision.clone(),
            },
        }
    }

    fn keep(&self, event: Event) -> Result<(), Error> {
        let input = json!({"kind":"role-git","event":event,"data":self.data});
        match self.shell.commit_input(input, true) {
            Ok(commit) if commit.fault_endings.is_none() => Ok(()),
            _ => Err(Error::Record),
        }
    }

    fn decision(&self, result: Result<(), Error>) -> Result<(), Error> {
        let failure = result.as_ref().err().cloned();
        if matches!(
            result,
            Err(Error::Unknown | Error::Stopping | Error::Unreadable)
        ) {
            // The Instance is known, but no decision could be made. ACC-037
            // and unreadability take precedence even on a record fault.
            let _ = self.keep(Event::End {
                failure,
                sent: false,
            });
        } else {
            // A readable decision can survive a reported write failure. Wait
            // for confirmation before committing any ordinary refusal end.
            self.keep(Event::Decision(failure.clone()))?;
            if failure.is_some() {
                self.keep(Event::End {
                    failure,
                    sent: false,
                })?;
            }
        }
        result
    }
}
