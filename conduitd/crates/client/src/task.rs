//! IFC-072/073. Input state stays with the client that received it. Waiting
//! has no drop action, and only an explicit takeover invalidates prior reviews.
use crate::{
    Client, Error, Observation, Reply,
    challenge::{Pending, Plan},
    exchange::{Private, Protected, body},
    operation::{
        Completion, Decoder, Id, Name, Object, Outcome, TaskId, decode, object, present,
        projection, strict,
    },
    transport::{Live, Wire},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    sync::{Arc, LazyLock, Mutex, Weak},
};
use zeroize::Zeroizing;

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Page,
    Device,
    Service,
    Redirect,
}
#[derive(Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Delivery {
    Delivered,
    Undelivered,
    Refused,
}
#[derive(Serialize, Deserialize)]
pub enum MachineKind {
    Machine,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Machine {
    pub kind: MachineKind,
    pub name: Name,
    pub id: Id,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Login {
    pub name: Name,
    #[serde(rename = "return")]
    pub mode: Mode,
    pub machine: Machine,
    pub accepts_return: bool,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub returned: Option<Delivery>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub reason: Option<String>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub error: Option<String>,
}
impl Login {
    pub(crate) fn valid(&self, wire: &Wire) -> bool {
        matches!(
            wire.path.as_str(),
            "/client/task" | "/operations/sign-in.v1"
        ) && (!self.accepts_return || matches!(self.mode, Mode::Page | Mode::Redirect))
            && self.reason.is_some() == (self.returned == Some(Delivery::Refused))
            && wire
                .headers
                .get("conduit-sign-in-login")
                .is_none_or(|v| crate::request_key::login(&self.name) == *v)
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Action {
    Get,
    Takeover,
    Wait,
    Listen,
    Detach,
}
impl Action {
    fn name(self) -> &'static str {
        match self {
            Self::Get | Self::Takeover => "get",
            Self::Wait => "wait",
            Self::Listen => "listen",
            Self::Detach => "detach",
        }
    }
}

/// The accepted operation retains its exact decoder across continuation and handoff.
/// Serialization exposes only the stable task ID.
#[derive(Serialize)]
#[serde(transparent)]
pub struct Task<T> {
    id: TaskId,
    #[serde(skip)]
    operation: Option<String>,
    #[serde(skip)]
    decode: Decoder<T>,
}

impl<T> Task<T> {
    pub(crate) fn accepted(id: TaskId, operation: String, decode: Decoder<T>) -> Self {
        Self {
            id,
            operation: Some(operation),
            decode,
        }
    }

    pub fn id(&self) -> &TaskId {
        &self.id
    }

    pub fn operation(&self) -> Option<&str> {
        self.operation.as_deref()
    }

    fn completion(&self, result: Completion) -> Option<Completion<T>> {
        if result.outcome != Outcome::Succeeded || !result.valid(self.operation()) {
            return None;
        }
        let outputs = match result.outputs {
            Some(value) => Some((self.decode)(&serde_json::to_vec(&value).ok()?)?),
            None => None,
        };
        Some(Completion {
            outcome: result.outcome,
            outputs,
            content: result.content,
        })
    }
}

impl<T> From<&Task<T>> for Task<T> {
    fn from(task: &Task<T>) -> Self {
        Self {
            id: task.id.clone(),
            operation: task.operation.clone(),
            decode: task.decode.clone(),
        }
    }
}

// Rejoining from an ID alone has no declaration to recover.
impl From<&TaskId> for Task<Object> {
    fn from(id: &TaskId) -> Self {
        Self {
            id: id.clone(),
            operation: None,
            decode: Arc::new(decode),
        }
    }
}

pub enum Update<T = Object> {
    Pending(TaskId),
    Detached(TaskId),
    InputReady(TaskId),
    Input(Input<T>),
    Ended {
        task_id: TaskId,
        result: Completion<T>,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Prompt {
    pub message: Private,
    pub url: Private,
}

pub struct Input<T = Object> {
    client: Client,
    task: Task<T>,
    valid: Live,
    state: Private,
    accepts_return: bool,
    prompt: Prompt,
}
#[derive(Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Via {
    Listener,
    Paste,
}

pub enum Response {
    Accept,
    Decline,
    Cancel,
    SignIn { value: Private, via: Via },
    Value(Private),
}

// Only liveness is shared across clients in this process. The controller
// checks remote takeover, expiry and use, including races with a final send.
type Identity = (String, String, TaskId);
static GENERATIONS: LazyLock<Mutex<BTreeMap<Identity, Weak<()>>>> = LazyLock::new(Default::default);
fn generation(client: &Client, task: &TaskId, replace: bool) -> Live {
    let key = (
        client.selection().controller.clone(),
        client.interface().into(),
        task.clone(),
    );
    let mut map = GENERATIONS.lock().unwrap_or_else(|p| p.into_inner());
    map.retain(|_, v| v.strong_count() > 0);
    let generation = if replace {
        None
    } else {
        map.get(&key).and_then(Weak::upgrade)
    }
    .unwrap_or_default();
    map.insert(key.clone(), Arc::downgrade(&generation));
    Arc::new(move || {
        GENERATIONS
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(&key)
            .is_some_and(|w| w.as_ptr() == Arc::as_ptr(&generation))
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Waiting<'a> {
    task_id: TaskId,
    state: String,
    #[serde(borrow, default, deserialize_with = "present")]
    input: Option<&'a serde_json::value::RawValue>,
    #[serde(default, deserialize_with = "present")]
    request_state: Option<Private>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Detached {
    task_id: TaskId,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Ended {
    task_id: TaskId,
    state: String,
    result: Completion,
}

fn url_allowed(prompt: &Prompt, device: bool) -> bool {
    let Ok(u) = url::Url::parse(prompt.url.expose()) else {
        return false;
    };
    let mut names = std::collections::BTreeSet::new();
    !prompt.message.expose().trim().is_empty()
        && u.scheme() == "https"
        && u.host().is_some()
        && u.username().is_empty()
        && u.password().is_none()
        && u.fragment().is_none()
        && (!device || u.query().is_none())
        && u.query_pairs().all(|(k, _)| names.insert(k))
}

fn task_plan<T: 'static>(
    client: &Client,
    handle: Task<T>,
    action: Option<Action>,
    request: Zeroizing<Vec<u8>>,
    valid: Live,
) -> Plan<Update<T>> {
    let task = handle.id.clone();
    let client = client.clone();
    let active = valid.clone();
    let mut wire = Wire::private("task", request);
    // Takeover supersedes existing input state, unlike a passive get.
    wire.read_only = matches!(
        action,
        Some(Action::Get | Action::Wait | Action::Listen | Action::Detach)
    );
    Plan {
        client: client.clone(),
        valid,
        wire,
        finish: Box::new(move |wire, reply| {
            let status = reply.status;
            let mut result = reply.interpret(&wire, |raw| {
                if status == 200 {
                    let parsed = Protected(strict(raw)?);
                    let end: Ended = projection(&parsed.0)?;
                    if end.task_id != task || end.state != "ended" {
                        return None;
                    }
                    return Some(Update::Ended {
                        task_id: end.task_id,
                        result: handle.completion(end.result)?,
                    });
                }
                if action == Some(Action::Detach) {
                    let id = decode::<Detached>(raw)?.task_id;
                    return (id == task).then_some(Update::Detached(id));
                }
                if !object(raw) {
                    return None;
                }
                let pending: Waiting = serde_json::from_slice(raw).ok()?;
                if pending.task_id != task {
                    return None;
                }
                let get = matches!(action, Some(Action::Get | Action::Takeover));
                match (pending.state.as_str(), pending.input, pending.request_state) {
                    ("pending", None, None) => Some(Update::Pending(task.clone())),
                    ("input", None, None) if !get => Some(Update::InputReady(task.clone())),
                    ("input", Some(prompt), Some(state)) if get && !state.expose().is_empty() => {
                        // Struct derives also accept sequences. Inspect the borrowed
                        // value before allocating the two protected fields.
                        let bytes = prompt.get().as_bytes();
                        if !object(bytes) {
                            return None;
                        }
                        let prompt = serde_json::from_slice(bytes).ok()?;
                        Some(Update::Input(Input {
                            client: client.clone(),
                            task: handle,
                            valid: active.clone(),
                            state,
                            accepts_return: false,
                            prompt,
                        }))
                    }
                    _ => None,
                }
            })?;
            if matches!(
                result.observation,
                Observation::Succeeded(_) | Observation::Failed(_) | Observation::Unknown(_)
            ) && result.invocation.is_none()
            {
                return Err(wire.reply_error("IFC-072"));
            }
            if let Observation::Progress(Update::Input(input)) = &mut result.observation {
                let login = result.sign_in_login.as_ref();
                if !url_allowed(&input.prompt, login.is_some_and(|l| l.mode == Mode::Device)) {
                    return Err(wire.reply_error("IFC-049"));
                }
                input.accepts_return = login.is_some_and(|l| l.accepts_return);
                if action == Some(Action::Takeover) {
                    input.valid = generation(&client, &task, true)
                } else if !active() {
                    return Err(Error::Stale);
                }
            } else if matches!(
                result.observation,
                Observation::Succeeded(_) | Observation::Failed(_) | Observation::Unknown(_)
            ) || action == Some(Action::Takeover)
                && matches!(result.observation, Observation::Progress(_))
            {
                drop(generation(&client, &task, true));
            }
            Ok(result)
        }),
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Request<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    exchange: Option<&'static str>,
    task_id: &'a TaskId,
    action: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    takeover: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    request_state: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    response: Option<Answer<'a>>,
}
#[derive(Serialize)]
struct Return<'a> {
    value: &'a str,
    via: &'a Via,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Answer<'a> {
    action: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    sign_in_return: Option<Return<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    value: Option<&'a str>,
}
impl<'a> Request<'a> {
    fn new(task_id: &'a TaskId, action: &'static str) -> Self {
        Self {
            exchange: None,
            task_id,
            action,
            takeover: None,
            request_state: None,
            response: None,
        }
    }
    fn ask(&mut self) -> Result<Wire, Error> {
        self.exchange = Some("task");
        Ok(Wire::private("challenge", body(self)?))
    }
}

impl Client {
    /// Pass an accepted task to keep its typed result, or a TaskId for an
    /// untyped rejoin. Dropping a wait or listen never cancels the task.
    pub async fn task<T: 'static>(
        &self,
        task: impl Into<Task<T>>,
        action: Action,
    ) -> Result<Reply<Update<T>>, Error> {
        let task = task.into();
        let mut request = Request::new(task.id(), action.name());
        request.takeover = (action == Action::Takeover).then_some(true);
        let valid = generation(self, task.id(), false);
        let bytes = body(&request)?;
        task_plan(self, task, Some(action), bytes, valid)
            .execute()
            .await
    }

    pub async fn cancel<T: 'static>(
        &self,
        task: impl Into<Task<T>>,
    ) -> Result<Reply<Pending<Update<T>>>, Error> {
        let task = task.into();
        let mut request = Request::new(task.id(), "cancel");
        let valid = generation(self, task.id(), false);
        let bytes = body(&request)?;
        let ask = request.ask()?;
        task_plan(self, task, None, bytes, valid)
            .challenge(ask)
            .await
    }
}

impl<T: 'static> Input<T> {
    pub fn prompt(&self) -> &Prompt {
        &self.prompt
    }
    pub fn task_id(&self) -> &TaskId {
        self.task.id()
    }
    fn request<'b>(&'b self, answer: &'b Response) -> Result<Request<'b>, Error> {
        if !(self.valid)() {
            return Err(Error::Stale);
        }
        let mut request = Request::new(self.task.id(), "input");
        request.request_state = Some(self.state.expose());
        let mut result = Answer {
            action: "accept",
            value: None,
            sign_in_return: None,
        };
        match answer {
            Response::Accept => (),
            Response::Decline => result.action = "decline",
            Response::Cancel => result.action = "cancel",
            Response::Value(value) => result.value = Some(value.expose()),
            Response::SignIn { value, via } => {
                if !self.accepts_return
                    || value.expose().len() > 8192
                    || !value.expose().bytes().all(|b| (32..=126).contains(&b))
                {
                    return Err(Error::input(
                        "IFC-049 sign-in return disallowed or malformed. Check the login mode and supply at most 8192 printable ASCII bytes.",
                    ));
                }
                result.sign_in_return = Some(Return {
                    value: value.expose(),
                    via,
                });
            }
        }
        request.response = Some(result);
        Ok(request)
    }
    pub async fn submit(self, answer: Response) -> Result<Reply<Update<T>>, Error> {
        let bytes = body(&self.request(&answer)?)?;
        task_plan(&self.client, self.task, None, bytes, self.valid)
            .execute()
            .await
    }
    pub async fn challenge(self, answer: Response) -> Result<Reply<Pending<Update<T>>>, Error> {
        let mut request = self.request(&answer)?;
        let bytes = body(&request)?;
        let ask = request.ask()?;
        task_plan(&self.client, self.task, None, bytes, self.valid)
            .challenge(ask)
            .await
    }
}
