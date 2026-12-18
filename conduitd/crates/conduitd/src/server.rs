//! Loopback MCP adapter. Access, records and outcomes stay in the core.
mod feed;
use crate::{Execution, Executor, Result, RunIdentity, Shell, Ticket};
use axum::{
    Json, Router,
    body::{Body, to_bytes},
    extract::{Request, State},
    http::{HeaderMap, Method, StatusCode, header, request::Parts},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::any,
};
use chrono::{DateTime, Utc};
use conduit_controller::access::Identity;
use futures_util::StreamExt;
use rmcp::{
    ErrorData, RoleServer, ServerHandler,
    model::*,
    service::{RequestContext, SubscriptionContext},
    transport::streamable_http_server::{
        StreamableHttpServerConfig, StreamableHttpService,
        session::{SessionId, SessionManager, local::LocalSessionManager},
    },
};
use serde_json::{Value, json};
use std::{
    borrow::Cow,
    collections::BTreeMap,
    path::Path,
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicU8, AtomicUsize, Ordering},
    },
};
use tokio::{
    net::{TcpListener, TcpStream},
    sync::{broadcast, watch},
};
use tokio_util::sync::CancellationToken;

pub const REVISIONS: [&str; 3] = ["2025-06-18", "2025-11-25", "2026-07-28"];
// Executable controller operations. The inventory test in tests.rs checks
// this list and the unfinished list below against the manifest (MAN-012).
pub(crate) const EXECUTABLE_CONTROLLER_OPERATIONS: [&str; 30] = [
    "store-size.v1",
    "install.v1",
    "retire-with-resources.v1",
    "retire-with-agents.v1",
    "retire.v1",
    "unregister.v1",
    "set-up.v1",
    "open.v1",
    "close.v1",
    "register-replacement.v1",
    "register.v1",
    "replace.v1",
    "inspect.v1",
    "purge.v1",
    "admit-client.v1",
    "remove-client.v1",
    "freeze-client.v1",
    "unfreeze-client.v1",
    "freeze-interface.v1",
    "list-clients.v1",
    "enroll-confirmer.v1",
    "list-confirmers.v1",
    "revoke-confirmer.v1",
    "renew-codes.v1",
    "invite-client.v1",
    "reconcile.v1",
    "list.v1",
    "lift.v1",
    "answer.v1",
    "sign-in.v1",
];
// An order that builds one of these moves it to EXECUTABLE_CONTROLLER_OPERATIONS.
// A test in tests.rs checks both lists against the core package (MAN-012).
#[cfg(test)]
pub(crate) const UNFINISHED_CONTROLLER_OPERATIONS: [(&str, &str); 8] = [
    ("change-steward.v1", "V-18i"),
    ("transfer-root.v1", "V-18i"),
    ("resume-approval.v1", "V-18i"),
    ("admit-machine.v1", "V-13d"),
    ("refuse-machine.v1", "V-13d"),
    ("declare-lost.v1", "none yet: ROADMAP.md S3, AUDIT.md A35"),
    ("request-access.v1", "DEC-064"),
    ("withdraw-access-request.v1", "DEC-064"),
];
fn object(identity: &Authenticated) -> Value {
    let mut value = json!({"kind":"object","id":identity.id});
    if let Some(client) = &identity.client {
        value["client"] = json!(client);
    }
    value
}
pub(crate) fn tool_input(
    identity: Value,
    tool: &str,
    arguments: Value,
    serving: Value,
    key: Value,
) -> Value {
    json!({"kind":"invoke","request":{"identity":identity,"tool":tool,"arguments":arguments,"serving":serving},"key":key})
}
fn relay_owner(identity: &Authenticated) -> String {
    // IFC-049 binds state to the Interface and client ID, or no client. A JSON
    // pair is unambiguous even if an identifier contains punctuation.
    json!([
        identity.id,
        identity.client.as_ref().map(|client| &client.id)
    ])
    .to_string()
}
fn reference(value: &Value) -> &Value {
    value.get("id").unwrap_or(value)
}
async fn object_exists(shell: Arc<Shell>, identity: Authenticated) -> Result<bool> {
    tokio::task::spawn_blocking(move || {
        shell.state().map(|s| {
            Identity::Object {
                id: identity.id,
                client: identity.client,
            }
            .is_current(&s)
        })
    })
    .await
    .map_err(|_| "object observation task failed".to_string())?
}
fn internal(message: impl Into<String>) -> ErrorData {
    ErrorData::internal_error(message.into(), None)
}

// The publisher's decision names the exact held scope it resolved. Inspect that
// contract, rather than a current package or the implementation's source.
fn held_control(target: &Value, operation: &str, scope: &str, shell: &Shell) -> Result<bool> {
    let environment = target["held"]
        .get("environment")
        .or_else(|| target.get("schema_environment"));
    let env: conduit_controller::schemas::Environment = match environment {
        Some(value) => serde_json::from_value(value.clone()).map_err(|e| e.to_string())?,
        None => shell.context.core_environment.clone(),
    };
    let (_, name) = operation
        .split_once('#')
        .ok_or("invalid operation reference")?;
    let held = env.scopes.get(scope).ok_or("missing held scope")?;
    let contract = held.contracts.get(name).ok_or("missing held operation")?;
    Ok(contract["spec"].get("changes").is_some())
}

/// Compare actual publication with the dispatcher inventory from the I3 handoff.
/// This bounds implementation; it never filters the tool list or decides access.
pub fn unfinished(shell: &Shell, consumer: &str) -> Result<BTreeMap<String, String>> {
    // IFC-012/IFC-033: share one lazy object view for this publication inventory.
    let state = shell.state()?;
    let view = conduit_controller::access::PublicationView::new(&state, &shell.context);
    let mut found = BTreeMap::new();
    for path in state.objects.iter().filter(|o| {
        o["kind"] == "Conduit" && reference(&o["consumer"]) == consumer && o["open"] == true
    }) {
        let target = state
            .objects
            .iter()
            .find(|o| &o["id"] == reference(&path["target"]))
            .ok_or("missing publication target")?;
        for operation in path["operations"]
            .as_array()
            .ok_or("missing Conduit operations")?
        {
            let op = operation.as_str().ok_or("invalid operation")?;
            let (definition, publication) = conduit_controller::schemas::publish(
                &view,
                consumer,
                path["id"].as_str().ok_or("missing path ID")?,
                op,
                &shell.context,
            )?;
            if let Some(name) = definition["tool"]["name"].as_str() {
                let scope = publication.facts["scope"]
                    .as_str()
                    .ok_or("missing publication scope")?;
                let control = held_control(target, op, scope, shell)?;
                let controller = target["resolved_implementations"][op]["source"] == "controller"
                    || op.starts_with(&format!("{}#", shell.context.core_package));
                let implemented = EXECUTABLE_CONTROLLER_OPERATIONS
                    .iter()
                    .any(|name| op == format!("{}#{name}", shell.context.core_package));
                if control || (controller && !implemented) {
                    found.insert(name.into(), op.into());
                }
            }
        }
    }
    Ok(found)
}
pub fn preflight(shell: &Shell) -> Result<()> {
    for object in shell
        .state()?
        .objects
        .iter()
        .filter(|o| o.get("spec").is_none() && o["kind"] != "Conduit")
    {
        let Some(id) = object["id"].as_str() else {
            continue;
        };
        let limits = unfinished(shell, id)?;
        if !(object["kind"] == "Interface" && object["name"] == "root") && !limits.is_empty() {
            return Err(format!(
                "consumer {} would receive unfinished operations: {}",
                object["name"],
                limits.values().cloned().collect::<Vec<_>>().join(", ")
            ));
        }
    }
    Ok(())
}

#[derive(Clone)]
struct GuardTimers {
    shell: Weak<Shell>,
    executor: Weak<ServingExecutor>,
    runtime: tokio::runtime::Handle,
    shutdown: CancellationToken,
}

#[cfg(test)]
pub(crate) struct SubscriptionGate {
    pub arrived: tokio::sync::oneshot::Sender<()>,
    pub resume: tokio::sync::oneshot::Receiver<()>,
}

pub struct ServingExecutor {
    inner: Arc<dyn Executor>,
    changes: broadcast::Sender<String>,
    guard_timers: Mutex<Option<GuardTimers>>,
    stop_lock: tokio::sync::Mutex<()>,
    stop_started: CancellationToken,
    stop_finished: watch::Sender<Option<Result<()>>>,
    #[cfg(test)]
    pub(crate) sign_in_wait_limit: Option<chrono::TimeDelta>,
    #[cfg(test)]
    pub(crate) subscription_gate: Mutex<Option<SubscriptionGate>>,
}
impl ServingExecutor {
    pub fn new(inner: Arc<dyn Executor>) -> Self {
        Self {
            inner,
            changes: broadcast::channel(1024).0,
            guard_timers: Mutex::new(None),
            stop_lock: tokio::sync::Mutex::new(()),
            stop_started: CancellationToken::new(),
            stop_finished: watch::channel(None).0,
            #[cfg(test)]
            sign_in_wait_limit: None,
            #[cfg(test)]
            subscription_gate: Mutex::new(None),
        }
    }
}
#[cfg(test)]
impl ServingExecutor {
    async fn before_subscription(&self) {
        let gate = self.subscription_gate.lock().unwrap().take();
        if let Some(gate) = gate {
            let _ = gate.arrived.send(());
            let _ = gate.resume.await;
        }
    }
}
impl Executor for ServingExecutor {
    fn machine_dispatch(&self) -> Option<crate::runner::MachineDispatch<'_>> {
        self.inner.machine_dispatch()
    }
    fn private_holders(&self, resource: &str) -> Vec<String> {
        self.inner.private_holders(resource)
    }

    fn private_dispatch(
        &self,
        intent: crate::runner::PrivateCall<'_>,
    ) -> crate::runner::PrivateAnswer {
        self.inner.private_dispatch(intent)
    }

    fn dispatch(&self, v: &Value) -> Result<Execution> {
        self.inner.dispatch(v)
    }
    fn refresh_tools_and_call(&self, v: &Value) -> Result<Execution> {
        self.inner.refresh_tools_and_call(v)
    }
    fn builtin_runner(&self, v: &Value, i: Option<&RunIdentity>) -> Result<Execution> {
        self.inner.builtin_runner(v, i)
    }
    fn provider_call(&self, v: &Value, i: Option<&RunIdentity>) -> Result<Execution> {
        self.inner.provider_call(v, i)
    }
    fn cancel(&self, v: &Value) -> Result<Execution> {
        self.inner.cancel(v)
    }
    fn cancel_setup_parts(&self, v: &Value) -> Result<Execution> {
        self.inner.cancel_setup_parts(v)
    }
    fn guard_asks_started(&self, asks: &[Value]) -> Result<()> {
        self.inner.guard_asks_started(asks)?;
        let timers = self
            .guard_timers
            .lock()
            .map_err(|_| "guard timer lock poisoned")?
            .clone();
        let Some(timers) = timers else {
            return Ok(());
        };
        for ask in asks {
            let (Some(shell), Some(executor)) = (timers.shell.upgrade(), timers.executor.upgrade())
            else {
                break;
            };
            let invocation = ask["invocation"]
                .as_str()
                .ok_or("ask has no invocation")?
                .to_owned();
            let attempt = ask["attempt"].as_u64().ok_or("ask has no attempt")?;
            let start =
                DateTime::parse_from_rfc3339(ask["startedAt"].as_str().ok_or("ask has no start")?)
                    .map_err(|_| "invalid ask start")?
                    .with_timezone(&Utc);
            let limit = chrono::TimeDelta::from_std(shell.config.guard_ask_timeout)
                .map_err(|_| "guard ask timeout is too large")?;
            let expires = start
                .checked_add_signed(limit)
                .ok_or("guard ask deadline overflow")?;
            let shutdown = timers.shutdown.clone();
            timers.runtime.spawn(async move {
                let wait = (expires - Utc::now()).to_std().unwrap_or_default();
                tokio::select! {
                    biased;
                    _ = shutdown.cancelled() => return,
                    _ = tokio::time::sleep(wait) => {}
                }
                let _ = tokio::task::spawn_blocking(move || shell.submit(
                    json!({"kind":"guard-ask-deadline","invocation":invocation,"attempt":attempt}), executor.as_ref()
                )).await;
            });
        }
        Ok(())
    }
    fn tools_changed(&self, notifications: &[Value]) -> Result<()> {
        self.inner.tools_changed(notifications)?;
        for change in notifications {
            if let Some(id) = change["consumer"].as_str() {
                let _ = self.changes.send(id.into());
            }
        }
        Ok(())
    }
}
#[derive(Clone, PartialEq, Eq)]
struct Authenticated {
    id: String,
    client: Option<conduit_controller::access::Client>,
}
#[derive(Clone, Default)]
struct Audit {
    status: Arc<AtomicU8>,
    delivery: feed::Delivery,
}
#[derive(Clone)]
struct ResponseLifetime(CancellationToken);
// Hold shutdown until each tools/call response reaches its HTTP body, or its
// caller disconnects. GET notification streams are not calls waiting for replies.
struct CallResponse(Arc<AtomicUsize>);
impl Drop for CallResponse {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}
#[derive(Clone)]
struct SessionBinding(watch::Receiver<Option<SessionId>>);
#[derive(Clone)]
struct Handler {
    shell: Arc<Shell>,
    executor: Arc<ServingExecutor>,
    shutdown: CancellationToken,
    responses: Arc<AtomicUsize>,
    sessions: Arc<Mutex<BTreeMap<String, Authenticated>>>,
    session_manager: Arc<LocalSessionManager>,
    relay: Arc<Mutex<relay::States>>,
    https: bool,
}
impl Handler {
    fn address(&self) -> &str {
        if self.https {
            self.shell
                .config
                .controller_https_url
                .as_deref()
                .expect("https listener has an address")
        } else {
            &self.shell.config.controller_url
        }
    }
    fn identity(
        &self,
        context: &RequestContext<RoleServer>,
    ) -> std::result::Result<Authenticated, ErrorData> {
        context
            .extensions
            .get::<Parts>()
            .and_then(|p| p.extensions.get::<Authenticated>())
            .cloned()
            .ok_or_else(|| internal("missing authenticated request context"))
    }
    fn handled(&self, context: &RequestContext<RoleServer>) {
        if let Some(audit) = context
            .extensions
            .get::<Parts>()
            .and_then(|p| p.extensions.get::<Audit>())
        {
            audit.status.store(1, Ordering::SeqCst);
        }
    }
}
// Cancels if the handler is dropped, including while its blocking begin finishes.
struct Pending {
    shell: Arc<Shell>,
    executor: Arc<ServingExecutor>,
    ticket: Ticket,
    identity: Authenticated,
}
impl Drop for Pending {
    fn drop(&mut self) {
        if let Some(invocation) = self.ticket.invocation().map(str::to_owned)
            && self.ticket.try_reply().ok().flatten().is_none()
        {
            let shell = self.shell.clone();
            let executor = self.executor.clone();
            let identity = self.identity.clone();
            tokio::task::spawn_blocking(move || {
                if revoked_client(&shell, &identity) {
                    return Ok(());
                }
                shell
                    .begin(
                        json!({"kind":"cancel","invocation":invocation}),
                        executor.as_ref(),
                    )
                    .map(|_| ())
            });
        }
    }
}
fn revoked_client(shell: &Shell, identity: &Authenticated) -> bool {
    identity.client.is_some()
        && shell.state().is_ok_and(|state| {
            !Identity::Object {
                id: identity.id.clone(),
                client: identity.client.clone(),
            }
            .is_current(&state)
        })
}
pub(crate) fn end_sign_in_wait_at(
    shell: Arc<Shell>,
    executor: Arc<ServingExecutor>,
    shutdown: CancellationToken,
    invocation: String,
    attempt: u64,
    expires: DateTime<Utc>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        #[cfg(test)]
        let expires = executor
            .sign_in_wait_limit
            .map_or(expires, |limit| expires.min(Utc::now() + limit));
        let wait = (expires - Utc::now()).to_std().unwrap_or_default();
        tokio::select! {
            biased;
            _ = shutdown.cancelled() => return,
            _ = tokio::time::sleep(wait) => {}
        }
        let _ = tokio::task::spawn_blocking(move || {
            shell.submit(
                json!({"kind":"sign-in-wait-ended","invocation":invocation,"attempt":attempt}),
                executor.as_ref(),
            )
        })
        .await;
    })
}

impl ServerHandler for Handler {
    fn supported_protocol_versions(&self) -> Cow<'static, [ProtocolVersion]> {
        Cow::Owned(
            REVISIONS
                .iter()
                .map(|v| serde_json::from_value(json!(v)).unwrap())
                .collect(),
        )
    }
    fn get_info(&self) -> ServerConfig {
        serde_json::from_value(json!({"protocolVersion":"2026-07-28","capabilities":{"resources":{"subscribe":true},"tools":{"listChanged":true},"extensions":{format!("{}implementation-interface",self.shell.context.meta_prefix):{"revision":"v0"}}},"serverInfo":{"name":"conduit","version":wire_version()}})).unwrap()
    }
    async fn initialize(
        &self,
        request: InitializeRequestParams,
        context: RequestContext<RoleServer>,
    ) -> std::result::Result<InitializeResult, ErrorData> {
        let identity = self.identity(&context)?;
        context.peer.set_peer_info(request.clone());
        let result = self.negotiate_initialize(&request)?;
        if result.protocol_version != ProtocolVersion::V_2026_07_28 {
            // The HTTP adapter learns the new session ID only after initialize
            // returns. Share that binding with this session's notification task.
            let mut binding = context
                .extensions
                .get::<Parts>()
                .and_then(|p| p.extensions.get::<SessionBinding>())
                .ok_or_else(|| internal("missing session binding"))?
                .0
                .clone();
            let manager = self.session_manager.clone();
            let sessions = self.sessions.clone();
            #[cfg(test)]
            self.executor.before_subscription().await;
            let mut changes = self.executor.changes.subscribe();
            if !object_exists(self.shell.clone(), identity.clone())
                .await
                .map_err(internal)?
            {
                return Err(ErrorData::invalid_request(
                    "Interface or client admission ended under IFC-022",
                    None,
                ));
            }
            let peer = context.peer;
            let shutdown = self.shutdown.clone();
            let shell = self.shell.clone();
            tokio::spawn(async move {
                loop {
                    tokio::select! {
                        _=shutdown.cancelled()=>break,
                        event=changes.recv()=>match event {
                            Ok(id) if id == identity.id => {
                                let exists = object_exists(shell.clone(), identity.clone()).await.unwrap_or(false);
                                if !exists {
                                    let session = binding.wait_for(Option::is_some).await.ok().and_then(|value| value.clone());
                                    if let Some(session) = session { let _ = manager.close_session(&session).await; sessions.lock().unwrap().remove(session.as_ref()); }
                                    break;
                                }
                                if peer.notify_tool_list_changed().await.is_err(){break;}
                            }
                            Err(broadcast::error::RecvError::Closed)=>break,
                            Err(broadcast::error::RecvError::Lagged(_))=>{
                                let session = binding.wait_for(Option::is_some).await
                                    .ok().and_then(|value| value.clone());
                                if let Some(session) = session {
                                    let _ = manager.close_session(&session).await;
                                    sessions.lock().unwrap().remove(session.as_ref());
                                }
                                break;
                            },
                            _=>{if peer.is_transport_closed(){break;}}
                        }
                    }
                }
            });
        }
        Ok(result)
    }
    async fn discover(
        &self,
        _: RequestContext<RoleServer>,
    ) -> std::result::Result<DiscoverResult, ErrorData> {
        Ok(DiscoverResult::from_server_info(
            self.supported_protocol_versions().into_owned(),
            self.get_info(),
        )
        .with_cache_scope(CacheScope::Private))
    }
    async fn list_tools(
        &self,
        _: Option<PaginatedRequestParams>,
        context: RequestContext<RoleServer>,
    ) -> std::result::Result<ListToolsResult, ErrorData> {
        let identity = self.identity(&context)?;
        let shell = self.shell.clone();
        let executor = self.executor.clone();
        let reply = tokio::task::spawn_blocking(move || {
            shell.submit(
                json!({"kind":"list-tools","identity":object(&identity)}),
                executor.as_ref(),
            )
        })
        .await
        .map_err(|_| internal("list task failed"))?
        .map_err(internal)?;
        serde_json::from_value(reply).map_err(|_| internal("invalid core tool list"))
    }
    fn accepted_subscription_filter(
        &self,
        requested: &SubscriptionFilter,
    ) -> Option<SubscriptionFilter> {
        let mut accepted = SubscriptionFilter::new();
        accepted.tools_list_changed = requested.tools_list_changed;
        accepted.resource_subscriptions = requested.resource_subscriptions.clone();
        Some(accepted)
    }
    async fn listen(&self, context: SubscriptionContext) -> std::result::Result<(), ErrorData> {
        let identity = self.identity(context.request_context())?;
        #[cfg(test)]
        self.executor.before_subscription().await;
        let mut changes = self.executor.changes.subscribe();
        if !object_exists(self.shell.clone(), identity.clone())
            .await
            .map_err(internal)?
        {
            return Ok(());
        }
        let hints = feed::hints(self, &context);
        tokio::pin!(hints);
        loop {
            tokio::select! {
                finished=&mut hints=>return finished,
                _=context.cancelled()=>return Ok(()),
                _=self.shutdown.cancelled()=>return Ok(()),
                event=changes.recv(), if context.accepted().tools_list_changed==Some(true)=>match event {
                    Ok(id) if id == identity.id=> {
                        if !object_exists(self.shell.clone(), identity.clone()).await.map_err(internal)? { return Ok(()); }
                        context.sink().notify_tool_list_changed().await.map_err(|_|internal("subscription closed"))?;
                    },
                    Err(_)=>return Ok(()),
                    _=>{}
                }
            }
        }
    }
    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> std::result::Result<CallToolResponse, ErrorData> {
        let identity = self.identity(&context)?;
        if let Some(local) = feed::route(&self.shell, &identity.id, &request.name) {
            self.handled(&context);
            return feed::call(
                self,
                &context,
                &identity.id,
                &local,
                json!(request.arguments),
            )
            .await;
        }
        let response_lifetime = context
            .extensions
            .get::<Parts>()
            .and_then(|p| p.extensions.get::<ResponseLifetime>())
            .ok_or_else(|| internal("missing response lifetime"))?
            .0
            .clone();
        // OPS-037 admission comes before the unfinished-operation check while
        // stopping. A stop can also arrive while the inventory task is running.
        if stop_state(&self.shell).await.map_err(internal)?.is_none() {
            let shell = self.shell.clone();
            let consumer = identity.clone();
            let inventory = tokio::task::spawn_blocking(move || unfinished(&shell, &consumer.id))
                .await
                .map_err(|_| internal("tool inventory task failed"))?;
            if stop_state(&self.shell).await.map_err(internal)?.is_none()
                && let Some(op) = inventory.map_err(internal)?.get(request.name.as_ref())
            {
                self.handled(&context);
                return Err(internal(format!("operation {op} is unfinished")));
            }
        }
        let meta = serde_json::to_value(&context.meta).map_err(|_| internal("invalid metadata"))?;
        let prefix = &self.shell.context.meta_prefix;
        let serving = meta
            .get(format!("{prefix}serving"))
            .cloned()
            .unwrap_or(Value::Null);
        let key = meta
            .get(format!("{prefix}idempotencyKey"))
            .cloned()
            .unwrap_or(Value::Null);
        for field in ["serving", "idempotencyKey"] {
            if let Some(value) = meta.get(format!("{prefix}{field}"))
                && value.as_str().is_none_or(str::is_empty)
            {
                record_rejection(
                    self,
                    Some(&identity),
                    &json!({"params":{"name":request.name,"arguments":request.arguments,"_meta":meta}}),
                    false,
                )
                .await
                .map_err(internal)?;
                self.handled(&context);
                return Err(ErrorData::invalid_params(
                    format!("{field} must be a nonempty string"),
                    Some(
                        json!({format!("{prefix}reason"):"invalid","diagnostics":[{"ruleId":"IFC-036","level":"error","message":{"text":format!("{field} must be a nonempty string")}}]}),
                    ),
                ));
            }
        }
        let retry = match (request.request_state.as_deref(), request.input_responses) {
            (None, None) => Ok(None),
            (Some(state), Some(responses)) => {
                let taken = self
                    .relay
                    .lock()
                    .map_err(|_| internal("relay lock poisoned"))?
                    .take(state, &relay_owner(&identity), &request.name, Utc::now());
                taken.into_result().map(|(invocation, attempt)| {
                    Some(json!({
                        "kind":"respond","invocation":invocation,"attempt":attempt,
                        "identity":object(&identity),"responses":responses,"meta":meta
                    }))
                })
            }
            _ => Err("a retry carries both requestState and inputResponses"),
        };
        let input = match retry {
            Ok(Some(input)) => input,
            Ok(None) => {
                let mut input = tool_input(
                    object(&identity),
                    request.name.as_ref(),
                    json!(request.arguments.unwrap_or_default()),
                    serving,
                    key,
                );
                input["request"]
                    .as_object_mut()
                    .unwrap()
                    .extend(sign_in_members(&meta, prefix));
                if let Some(value) = meta
                    .get(format!("{prefix}signInReturn"))
                    .filter(|v| !v.is_null())
                {
                    input["request"]["signInReturn"] = value.clone();
                }
                input
            }
            Err(text) => {
                record_rejection(
                    self,
                    Some(&identity),
                    &json!({"params":{"name":request.name,"arguments":request.arguments,"_meta":meta}}),
                    false,
                )
                .await
                .map_err(internal)?;
                self.handled(&context);
                return Err(ErrorData::invalid_params(
                    text,
                    Some(json!({
                        format!("{prefix}reason"): "invalid",
                        "diagnostics": [{"ruleId":"IFC-049","level":"error","message":{"text":text}}]
                    })),
                ));
            }
        };
        let shell = self.shell.clone();
        let executor = self.executor.clone();
        let pending_identity = identity.clone();
        let pending = tokio::task::spawn_blocking(move || {
            let ticket = shell.begin(input, executor.as_ref())?;
            Ok::<_, String>(Pending {
                shell,
                executor,
                ticket,
                identity: pending_identity,
            })
        })
        .await
        .map_err(|_| internal("invoke task failed"))?
        .map_err(internal)?;
        self.handled(&context);
        loop {
            if let Some(reply) = pending.ticket.try_reply().map_err(internal)? {
                if let Some(value) = reply.get("inputRequired") {
                    let result = match self.relay.lock() {
                        Ok(mut states) => relay::relay(
                            value,
                            &mut states,
                            &relay_owner(&identity),
                            &request.name,
                            Utc::now(),
                        ),
                        Err(_) => Err("relay lock poisoned".into()),
                    };
                    return match result {
                        Ok(result) => {
                            let (Some(invocation), Some(attempt), Some(expires)) = (
                                value["invocation"].as_str(),
                                value["attempt"].as_u64(),
                                value["expires"]
                                    .as_str()
                                    .and_then(|expires| DateTime::parse_from_rfc3339(expires).ok()),
                            ) else {
                                return Err(internal("invalid core input request"));
                            };
                            drop(end_sign_in_wait_at(
                                self.shell.clone(),
                                self.executor.clone(),
                                self.shutdown.clone(),
                                invocation.to_owned(),
                                attempt,
                                expires.with_timezone(&Utc),
                            ));
                            Ok(CallToolResponse::InputRequired(result))
                        }
                        Err(mut text) => {
                            if let Some(invocation) = pending.ticket.invocation() {
                                let shell = self.shell.clone();
                                let executor = self.executor.clone();
                                let input = json!({"kind":"cancel","invocation":invocation});
                                let cancelled = tokio::task::spawn_blocking(move || {
                                    shell.begin(input, executor.as_ref())
                                })
                                .await
                                .unwrap_or_else(|error| {
                                    Err(format!("cancel task failed: {error}"))
                                });
                                if let Err(error) = cancelled {
                                    text.push_str(&format!(
                                        "; cancelling invocation {invocation} failed too: {error}"
                                    ));
                                }
                            }
                            Err(internal(text))
                        }
                    };
                }
                if let Some(error) = reply.get("error") {
                    return Err(serde_json::from_value(error.clone())
                        .map_err(|_| internal("invalid core protocol error"))?);
                }
                return serde_json::from_value::<CallToolResult>(reply)
                    .map(Into::into)
                    .map_err(|_| internal("invalid core MCP result"));
            }
            tokio::select! {
                _=async { tokio::select! { _=context.ct.cancelled()=>{}, _=response_lifetime.cancelled()=>{} } }=> {
                    if !revoked_client(&self.shell, &identity) && let Some(invocation)=pending.ticket.invocation() {
                        let shell=self.shell.clone(); let executor=self.executor.clone();let invocation=invocation.to_owned();
                        tokio::task::spawn_blocking(move ||shell.begin(json!({"kind":"cancel","invocation":invocation}),executor.as_ref())).await.map_err(|_|internal("cancel task failed"))?.map_err(internal)?;
                    }
                    return Err(internal("request cancelled"));
                }
                _=tokio::time::sleep(std::time::Duration::from_millis(10))=>{}
            }
        }
    }
}
pub(crate) fn sign_in_members(meta: &Value, prefix: &str) -> serde_json::Map<String, Value> {
    let mut members = serde_json::Map::new();
    for (key, value) in [
        (
            "clientCapabilities",
            &meta["io.modelcontextprotocol/clientCapabilities"],
        ),
        ("signInLogin", &meta[format!("{prefix}signInLogin")]),
    ] {
        if !value.is_null() {
            members.insert(key.to_owned(), value.clone());
        }
    }
    members
}

async fn record_rejection(
    handler: &Handler,
    identity: Option<&Authenticated>,
    body: &Value,
    readable: bool,
) -> Result<()> {
    let shell = handler.shell.clone();
    let executor = handler.executor.clone();
    let identity = identity.map(object).unwrap_or(json!({"kind":"none"}));
    let meta = &body["params"]["_meta"];
    let valid_metadata = |field| {
        meta.get(format!("{}{field}", shell.context.meta_prefix))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
    };
    let mut input = json!({"kind":"invoke","request":{"identity":identity,"tool":body["params"]["name"].as_str().unwrap_or(""),"arguments":body["params"].get("arguments").cloned().unwrap_or(json!({})),"readable":readable,"serving":valid_metadata("serving")},"key":valid_metadata("idempotencyKey")});
    input["request"]
        .as_object_mut()
        .unwrap()
        .extend(sign_in_members(meta, &shell.context.meta_prefix));
    tokio::task::spawn_blocking(move || shell.submit(input, executor.as_ref()))
        .await
        .map_err(|_| "rejection task failed")??;
    Ok(())
}
fn unauthorized() -> Response {
    (
        StatusCode::UNAUTHORIZED,
        [("www-authenticate", "Bearer error=\"invalid_token\"")],
    )
        .into_response()
}
async fn verified_object(
    shell: &Arc<Shell>,
    headers: &HeaderMap,
    https: bool,
) -> Result<Option<Authenticated>> {
    let token = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .map(str::to_owned);
    // Verification reads the committed state under the writer mutex.
    let shell = shell.clone();
    // IFC-042: the listener selects the token audience.
    let identity = tokio::task::spawn_blocking(move || {
        if https {
            shell.verify_https_token(token.as_deref())
        } else {
            shell.verify_token(token.as_deref())
        }
    })
    .await
    .map_err(|_| "token verification task failed")??;
    Ok(match identity {
        Identity::Object { id, client } => Some(Authenticated { id, client }),
        _ => None,
    })
}
fn origin_allowed(headers: &HeaderMap, controller_url: &str) -> bool {
    let origin = url::Url::parse(controller_url)
        .unwrap()
        .origin()
        .ascii_serialization();
    headers
        .get_all("origin")
        .iter()
        .all(|value| value == origin.as_str())
}
async fn records(State(shell): State<Arc<Shell>>, method: Method, headers: HeaderMap) -> Response {
    if method != Method::GET {
        return (StatusCode::METHOD_NOT_ALLOWED, [(header::ALLOW, "GET")]).into_response();
    }
    if !origin_allowed(&headers, &shell.config.controller_url) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let identity = match verified_object(&shell, &headers, false).await {
        Ok(Some(identity)) if identity.client.is_none() => identity,
        Ok(Some(_)) => return unauthorized(),
        Ok(None) => return unauthorized(),
        Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    };
    let response = tokio::task::spawn_blocking(move || -> Result<Response> {
        let state = shell.state()?;
        if !state.objects.iter().any(|object| {
            object["id"] == identity.id
                && object["kind"] == "Interface"
                && object["name"] == "root"
                && object.get("spec").is_none()
        }) {
            return Ok(StatusCode::FORBIDDEN.into_response());
        }
        drop(state);
        let export = shell.submit(json!({"kind":"export-records"}), &crate::MissingExecutor)?;
        Ok(Json(export).into_response())
    })
    .await;
    match response {
        Ok(Ok(response)) => response,
        _ => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}
async fn authenticate(State(handler): State<Handler>, request: Request, next: Next) -> Response {
    let (mut parts, body) = request.into_parts();
    let identity = match verified_object(&handler.shell, &parts.headers, handler.https).await {
        Ok(identity) => identity,
        Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    };
    let bytes = match to_bytes(body, 4 * 1024 * 1024).await {
        Ok(b) => b,
        Err(_) => {
            if record_rejection(&handler, identity.as_ref(), &Value::Null, false)
                .await
                .is_err()
            {
                return StatusCode::INTERNAL_SERVER_ERROR.into_response();
            }
            return StatusCode::PAYLOAD_TOO_LARGE.into_response();
        }
    };
    let value: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    if !origin_allowed(&parts.headers, handler.address()) {
        if record_rejection(&handler, identity.as_ref(), &value, false)
            .await
            .is_err()
        {
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
        return StatusCode::FORBIDDEN.into_response();
    }
    let Some(identity) = identity else {
        if value["method"] == "tools/call"
            && !matches!(
                serde_json::from_slice::<ClientJsonRpcMessage>(&bytes),
                Ok(ClientJsonRpcMessage::Request(JsonRpcRequest {
                    request: ClientRequest::CallToolRequest(_),
                    ..
                }))
            )
        {
            // IFC-036: rmcp owns malformed-protocol responses at /mcp. IFC-042:
            // unmatched paths still require valid credentials before the fallback.
            // With no established identity, an unreadable call has no record.
            return if parts.uri.path() == "/mcp" {
                next.run(Request::from_parts(parts, Body::from(bytes)))
                    .await
            } else {
                unauthorized()
            };
        }
        if value["method"] == "tools/call"
            && record_rejection(&handler, None, &value, true)
                .await
                .is_err()
        {
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
        return unauthorized();
    };
    if let Some(session) = parts
        .headers
        .get("mcp-session-id")
        .and_then(|v| v.to_str().ok())
    {
        let matches = handler
            .sessions
            .lock()
            .unwrap()
            .get(session)
            .is_none_or(|owner| owner == &identity);
        if !matches {
            if value["method"] == "tools/call"
                && record_rejection(&handler, Some(&identity), &value, false)
                    .await
                    .is_err()
            {
                return StatusCode::INTERNAL_SERVER_ERROR.into_response();
            }
            return unauthorized();
        }
    }
    let call_response = (value["method"] == "tools/call").then(|| {
        handler.responses.fetch_add(1, Ordering::SeqCst);
        CallResponse(handler.responses.clone())
    });
    let mut audit = Audit::default();
    audit.delivery.gate = parts
        .extensions
        .get::<axum::extract::ConnectInfo<crate::client_api::AgentGate>>()
        .map(|c| c.0.clone());
    let one_read = parts.version == axum::http::Version::HTTP_11
        && (value["method"] == "subscriptions/listen"
            && value["params"]["notifications"]["resourceSubscriptions"].is_array()
            || value["method"] == "tools/call"
                && value["params"]["name"]
                    .as_str()
                    .is_some_and(|n| feed::route(&handler.shell, &identity.id, n).is_some()));
    let response_lifetime = CancellationToken::new();
    let response_guard = response_lifetime.clone().drop_guard();
    let (session_binding, session_receiver) = watch::channel(None);
    parts.extensions.insert(SessionBinding(session_receiver));
    parts.extensions.insert(ResponseLifetime(response_lifetime));
    parts.extensions.insert(identity.clone());
    parts.extensions.insert(audit.clone());
    let prefix = &handler.shell.context.meta_prefix;
    let meta = &value["params"]["_meta"];
    let carries = meta
        .as_object()
        .is_some_and(|m| m.keys().any(|k| k.starts_with(prefix)));
    let declares = meta["io.modelcontextprotocol/clientCapabilities"]["extensions"]
        [format!("{prefix}implementation-interface")]["revision"]
        == "v0";
    if carries && !declares {
        if record_rejection(&handler, Some(&identity), &value, false)
            .await
            .is_err()
        {
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
        return (StatusCode::BAD_REQUEST,axum::Json(json!({"jsonrpc":"2.0","id":value["id"],"error":{"code":-32021,"message":"Missing required client capability","data":{"requiredCapabilities":{"extensions":{format!("{prefix}implementation-interface"): {"revision":"v0"}}},format!("{prefix}reason"):"invalid","diagnostics":[{"ruleId":"IFC-036","level":"error","message":{"text":"Missing required client capability"}}]}}}))).into_response();
    }
    parts.extensions.insert(audit.delivery.clone());
    let mut value = value;
    let bytes = if audit
        .delivery
        .subscribe(&handler.shell, &identity.id, &mut value)
    {
        parts.headers.remove(header::CONTENT_LENGTH);
        axum::body::Bytes::from(value.to_string())
    } else {
        bytes
    };
    let response = next
        .run(Request::from_parts(parts, Body::from(bytes)))
        .await;
    if let Some(session) = response
        .headers()
        .get("mcp-session-id")
        .and_then(|v| v.to_str().ok())
    {
        handler
            .sessions
            .lock()
            .unwrap()
            .insert(session.into(), identity.clone());
        let _ = session_binding.send(Some(session.to_owned().into()));
    }
    let response = if !response.status().is_success() {
        let (parts, body) = response.into_parts();
        let bytes = match to_bytes(body, 4 * 1024 * 1024).await {
            Ok(b) => b,
            Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        };
        let error: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        // IFC-036/OPS-023: transport failures (including fallback 404s) remain
        // unreadable requests, recorded as invalid on both listeners.
        if error["error"]["code"] != json!(ErrorCode::UNSUPPORTED_PROTOCOL_VERSION)
            && audit.status.swap(2, Ordering::SeqCst) == 0
            && record_rejection(&handler, Some(&identity), &value, false)
                .await
                .is_err()
        {
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
        Response::from_parts(parts, Body::from(bytes))
    } else {
        response
    };
    let (mut parts, body) = response.into_parts();
    parts.headers.remove("content-length");
    if one_read {
        parts.headers.insert(
            header::CONNECTION,
            header::HeaderValue::from_static("close"),
        );
    }
    parts.headers.insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("no-store"),
    );
    let stream = body.into_data_stream();
    // rmcp emits each JSON reply or SSE event as a frame (as in experiment 008).
    let output = futures_util::stream::unfold(
        (
            stream,
            handler,
            identity,
            audit,
            value,
            response_guard,
            call_response,
        ),
        |(mut stream, handler, identity, audit, request, response_guard, mut call_response)| async move {
            let chunk = stream.next().await?;
            let chunk = match chunk {
                Ok(bytes) => {
                    let text = String::from_utf8_lossy(&bytes);
                    let data_line = text.lines().find(|line| line.starts_with("data:"));
                    let data = data_line
                        .and_then(|line| line.strip_prefix("data:"))
                        .map(str::trim)
                        .unwrap_or(text.as_ref());
                    let mut value: Value = serde_json::from_str(data).unwrap_or(Value::Null);
                    if value.get("id") == request.get("id")
                        && (value.get("result").is_some() || value.get("error").is_some())
                    {
                        drop(call_response.take());
                    }
                    let end = if request["method"] == "subscriptions/listen"
                        && value.get("id") == request.get("id")
                        && value["result"].is_object()
                    {
                        audit.delivery.hint_end()
                    } else {
                        None
                    };
                    let rewrite = if value.get("error").is_some()
                        && value["error"]["code"] != json!(ErrorCode::UNSUPPORTED_PROTOCOL_VERSION)
                        && audit.status.load(Ordering::SeqCst) != 1
                    {
                        if audit.status.swap(2, Ordering::SeqCst) == 0
                            && record_rejection(&handler, Some(&identity), &request, false)
                                .await
                                .is_err()
                        {
                            return None;
                        }
                        if !value["error"]["data"].is_object() {
                            let previous = value["error"]["data"].clone();
                            value["error"]["data"] = if previous.is_null() {
                                json!({})
                            } else {
                                json!({"detail":previous})
                            };
                        }
                        value["error"]["data"]
                            [format!("{}reason", handler.shell.context.meta_prefix)] =
                            json!("invalid");
                        if value["error"]["data"].get("diagnostics").is_none() {
                            value["error"]["data"]["diagnostics"] = json!([{"ruleId":"IFC-036","level":"error","message":{"text":value["error"]["message"]}}]);
                        }
                        true
                    } else if let Some(end) = end {
                        value["result"]["_meta"]
                            [format!("{}end", handler.shell.context.meta_prefix)] = end;
                        true
                    } else {
                        false
                    };
                    if rewrite {
                        if data_line.is_some() {
                            Ok(text
                                .split_inclusive('\n')
                                .map(|line| {
                                    if line.starts_with("data:") {
                                        format!("data: {value}\n")
                                    } else {
                                        line.into()
                                    }
                                })
                                .collect::<String>()
                                .into())
                        } else {
                            Ok(value.to_string().into())
                        }
                    } else if request["method"] == "subscriptions/listen"
                        && value["method"] == "notifications/resources/updated"
                    {
                        Ok(audit.delivery.track_hint(bytes)?)
                    } else {
                        Ok(bytes)
                    }
                }
                Err(e) => Err(e),
            };
            if !audit.delivery.authorize(&handler.shell) {
                return None;
            }
            Some((
                chunk,
                (
                    stream,
                    handler,
                    identity,
                    audit,
                    request,
                    response_guard,
                    call_response,
                ),
            ))
        },
    );
    Response::from_parts(parts, Body::from_stream(output))
}

fn session_manager(config: &crate::Config) -> LocalSessionManager {
    let mut manager = LocalSessionManager::default();
    // rmcp counts messages and HTTP session events as activity, not a running
    // handler. Leave time for the call's deadline and its reply before expiry.
    // If no longer Duration is representable, disable the idle limit.
    manager.session_config.keep_alive = config
        .call_timeout
        .checked_add(std::time::Duration::from_secs(60));
    manager
}

/// Each listener owns its Handler, session map and session manager.
pub(crate) fn listener_router(
    shell: Arc<Shell>,
    executor: Arc<ServingExecutor>,
    shutdown: CancellationToken,
    responses: Arc<AtomicUsize>,
    https: bool,
) -> Router {
    // 074: a session outlives the calls it carries (call_timeout plus 60 seconds).
    let session_manager = Arc::new(session_manager(&shell.config));
    let handler = Handler {
        shell: shell.clone(),
        executor,
        shutdown: shutdown.clone(),
        responses,
        sessions: Arc::default(),
        session_manager,
        relay: Arc::default(),
        https,
    };
    let mut config = StreamableHttpServerConfig::default();
    config.cancellation_token = shutdown;
    if https {
        // DL13/IFC-042: preserve the HTTPS authority; no loopback Host entry.
        let url = url::Url::parse(handler.address()).expect("checked https address");
        config.allowed_hosts =
            vec![url[url::Position::BeforeHost..url::Position::AfterPort].into()];
    }
    let service = StreamableHttpService::new(
        {
            let handler = handler.clone();
            move || Ok(handler.clone())
        },
        handler.session_manager.clone(),
        config,
    );
    let router = Router::new()
        .route_service("/mcp", service)
        // IFC-042: authentication also wraps fallback paths on both listeners.
        .layer(middleware::from_fn_with_state(handler, authenticate));
    if https
        || !shell
            .state()
            .is_ok_and(|s| matches!(s.trust, conduit_controller::authority::Trust::Empty))
    {
        router
    } else {
        // Legacy, unfounded library stores only. The daemon refuses these.
        router.route("/records", any(records).with_state(shell))
    }
}

/// OPS-037 / DL20: shared by startup signals and the library's serving token.
/// `force` is a second signal; the deadline starts with the first ask.
pub async fn stop(
    shell: Arc<Shell>,
    executor: Arc<ServingExecutor>,
    means: &str,
    force: CancellationToken,
) -> Result<()> {
    let _stop = executor.stop_lock.lock().await;
    executor.stop_started.cancel();
    let result = stop_inner(shell, executor.clone(), means, force).await;
    executor.stop_finished.send_replace(Some(result.clone()));
    result
}
async fn stop_inner(
    shell: Arc<Shell>,
    executor: Arc<ServingExecutor>,
    means: &str,
    force: CancellationToken,
) -> Result<()> {
    let report = matches!(means, "SIGTERM" | "SIGINT");
    if report {
        eprintln!(
            "conduitd run: stopping (OPS-037); waiting up to {} seconds for calls in progress; send SIGTERM or Ctrl-C again to cut them now.",
            shell.config.grace_period.as_secs()
        );
    }
    let deadline = tokio::time::Instant::now()
        .checked_add(shell.config.grace_period)
        .ok_or("grace period is too large")?;
    stop_input(
        shell.clone(),
        executor.clone(),
        json!({"kind":"stop","means":means}),
    )
    .await?;
    loop {
        // serve's final recovery can already have cleared the completed stop.
        // Never ask for a second stop after that recovery.
        if stop_state(&shell).await? != Some(conduit_controller::StopState::Asked) {
            if report {
                eprintln!("conduitd run: stopped (OPS-037); cut 0 call(s).");
            }
            return Ok(());
        }
        tokio::select! {
            biased;
            _ = force.cancelled() => break,
            _ = tokio::time::sleep_until(deadline) => break,
            _ = tokio::time::sleep(std::time::Duration::from_millis(10)) => {}
        }
    }
    if report {
        eprintln!("conduitd run: grace period ended (OPS-037); cutting remaining calls.");
    }
    let reply = stop_input_reply(
        shell,
        executor.clone(),
        json!({"kind":"stop","graceEnded":true}),
    )
    .await?;
    if report {
        eprintln!(
            "conduitd run: stopped (OPS-037); cut {} call(s).",
            reply["cut"].as_array().map_or(0, Vec::len)
        );
    }
    Ok(())
}
async fn stop_input_reply(
    shell: Arc<Shell>,
    executor: Arc<ServingExecutor>,
    input: Value,
) -> Result<Value> {
    tokio::task::spawn_blocking(move || shell.submit(input, executor.as_ref()))
        .await
        .map_err(|_| "controller stop task failed")?
}
async fn stop_input(shell: Arc<Shell>, executor: Arc<ServingExecutor>, input: Value) -> Result<()> {
    stop_input_reply(shell, executor, input).await.map(|_| ())
}
async fn stop_result(executor: &ServingExecutor) -> Result<()> {
    let mut result = executor.stop_finished.subscribe();
    loop {
        if let Some(result) = result.borrow().clone() {
            return result;
        }
        result.changed().await.map_err(|_| "stop driver ended")?;
    }
}

pub(crate) async fn drain_responses(responses: &AtomicUsize) {
    // DL20: a stalled response must not keep shutdown open indefinitely.
    let _ = tokio::time::timeout(std::time::Duration::from_secs(3), async {
        while responses.load(Ordering::SeqCst) != 0 {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await;
}
async fn stop_state(shell: &Arc<Shell>) -> Result<Option<conduit_controller::StopState>> {
    let shell = shell.clone();
    tokio::task::spawn_blocking(move || shell.state().map(|state| state.stop))
        .await
        .map_err(|_| "stop observation task failed")?
}
async fn wait_for_stop(shell: &Arc<Shell>) -> Result<()> {
    while stop_state(shell).await? != Some(conduit_controller::StopState::Stopped) {
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    Ok(())
}

/// Binds only loopback endpoints. The caller owns executor lifetime/setup.
pub async fn serve(
    shell: Arc<Shell>,
    executor: Arc<ServingExecutor>,
    shutdown: CancellationToken,
) -> Result<()> {
    serve_with_ready(shell, executor, shutdown, || {}).await
}

/// Reports readiness after binding the listener and constructing the HTTP router.
pub async fn serve_with_ready(
    shell: Arc<Shell>,
    executor: Arc<ServingExecutor>,
    shutdown: CancellationToken,
    ready: impl FnOnce(),
) -> Result<()> {
    if executor.stop_started.is_cancelled() {
        stop_result(&executor).await?;
        return stop_input(shell, executor, json!({"kind":"recover"})).await;
    }
    if shutdown.is_cancelled() || stop_state(&shell).await?.is_some() {
        if stop_state(&shell).await?.is_none() {
            stop(
                shell.clone(),
                executor.clone(),
                "token",
                CancellationToken::new(),
            )
            .await?;
        } else {
            wait_for_stop(&shell).await?;
            drop(executor.stop_lock.lock().await);
        }
        return stop_input(shell, executor, json!({"kind":"recover"})).await;
    }
    preflight(&shell)?;
    shell.config.validate_serve()?;
    let url =
        url::Url::parse(&shell.config.controller_url).map_err(|_| "invalid controller address")?;
    if url.path() != "/mcp" || url.query().is_some() {
        return Err("controller address must have path /mcp and no query".into());
    }
    let ip = match url.host() {
        Some(url::Host::Ipv4(ip)) if ip.is_loopback() => std::net::IpAddr::V4(ip),
        Some(url::Host::Ipv6(ip)) if ip.is_loopback() => std::net::IpAddr::V6(ip),
        Some(url::Host::Domain("localhost")) => std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST),
        _ => return Err("controller must bind loopback".into()),
    };
    let port = url.port_or_known_default().ok_or("controller needs port")?;
    if port == 0 {
        return Err("controller needs a fixed nonzero port".into());
    }
    // A connecting Instance may observe the TCP port as soon as it binds.
    // Prepare the private listener first and drop it on any later bind error.
    let clients = crate::client_api::service::bind(&shell)?;
    let first_address = std::net::SocketAddr::new(ip, port);
    let listener = TcpListener::bind(first_address)
        .await
        .map_err(|e| format!("cannot bind {first_address}: {e}"))?;
    // DL13: bind both before serving either; validate_serve checked loopback/nonzero.
    let second = if shell.config.controller_https_url.is_some() {
        let address = shell.config.https_listen.expect("checked https listener");
        Some(
            TcpListener::bind(address)
                .await
                .map_err(|e| format!("cannot bind {address}: {e}"))?,
        )
    } else {
        None
    };
    let ended = CancellationToken::new();
    let responses = Arc::new(AtomicUsize::new(0));
    // DL21 bounds asks of the work in progress, which goes on through OPS-037's
    // grace period: the deadlines end only when serving has ended.
    *executor
        .guard_timers
        .lock()
        .map_err(|_| "guard timer lock poisoned")? = Some(GuardTimers {
        shell: Arc::downgrade(&shell),
        executor: Arc::downgrade(&executor),
        runtime: tokio::runtime::Handle::current(),
        shutdown: ended.clone(),
    });
    let run = |listener, https| {
        let router = listener_router(
            shell.clone(),
            executor.clone(),
            ended.clone(),
            responses.clone(),
            https,
        );
        let ended = ended.clone();
        let shutdown = shutdown.clone();
        async move {
            let result = axum::serve(
                crate::client_api::AgentListener(listener),
                router.into_make_service_with_connect_info::<crate::client_api::AgentGate>(),
            )
            .with_graceful_shutdown(ended.cancelled_owned())
            .await;
            if result.is_err() {
                shutdown.cancel();
            }
            result.map_err(|e| e.to_string())
        }
    };
    if !shutdown.is_cancelled() && stop_state(&shell).await?.is_none() {
        ready();
    }
    let stopping = async {
        let result = async {
            tokio::select! {
                biased;
                // D-04: a commit whose outcome is unknown ends serving; the store's refusal
                // names it.
                _ = shell.outcome_unknown.cancelled() => {
                    stop_state(&shell).await?;
                    return Err("store commit outcome unknown (D-04)".to_string());
                }
                _ = executor.stop_started.cancelled() => stop_result(&executor).await?,
                _ = shutdown.cancelled() => stop(
                    shell.clone(), executor.clone(), "token", CancellationToken::new(),
                ).await?,
            }
            // The signal driver must finish delivering the cut's intents before
            // recovery can clear the stop and before main shuts down the runner.
            drop(executor.stop_lock.lock().await);
            drain_responses(&responses).await;
            Ok::<(), String>(())
        }
        .await;
        ended.cancel();
        result
    };
    let client_service = async {
        if let Some(socket) = clients {
            let result = crate::client_api::service::serve(
                socket,
                shell.clone(),
                executor.clone(),
                ended.clone(),
            )
            .await;
            if result.is_err() {
                shutdown.cancel()
            }
            return result;
        }
        Ok::<(), String>(())
    };
    let (first, second, local, stopped) = tokio::join!(
        run(listener, false),
        async {
            if let Some(listener) = second {
                run(listener, true).await
            } else {
                Ok(())
            }
        },
        client_service,
        stopping
    );
    stopped?;
    local?;
    first?;
    second?;
    tokio::task::spawn_blocking(move || shell.submit(json!({"kind":"recover"}), executor.as_ref()))
        .await
        .map_err(|_| "shutdown recovery failed")??;
    Ok(())
}

mod relay;
#[cfg(test)]
mod session_tests;

fn client_token(directory: &Path, asked: &str) -> Result<String> {
    let state = crate::store::read_committed_document(directory)?;
    let (kind, name) = asked
        .split_once('/')
        .map_or((None, asked), |(k, n)| (Some(k), n));
    let id = state["objects"]
        .as_array()
        .ok_or("missing objects")?
        .iter()
        .find(|o| o.get("spec").is_none()
            && ["Agent", "Interface", "Resource", "Pool"].iter().any(|k| o["kind"] == *k)
            && kind.is_none_or(|k| o["kind"] == k)
            && (o["name"] == name || o["id"] == name))
        .and_then(|o| o["id"].as_str())
        .ok_or_else(|| format!("tools for {asked}: object does not exist; submit its object document first (use conduit inspect to see registered objects)"))?;
    String::from_utf8(crate::store::private_read(
        &directory.join("client-tokens").join(id),
    ).map_err(|_| format!("tools for {asked}: object exists but has no presented tools yet (client identity is unavailable); set it up with conduit call through its management Conduit, then open its access Conduits"))?)
    .map_err(|_| "invalid client token file".into())
}

pub(crate) fn root_client_token(directory: &Path) -> Result<String> {
    let id = crate::store::private_read(&directory.join(crate::ROOT_CLIENT_ID_FILE)).map_err(
        |_| "root client identity is unavailable. Restart conduitd run with this build.",
    )?;
    let id = std::str::from_utf8(&id).map_err(|_| "invalid root client ID")?;
    uuid::Uuid::parse_str(id).map_err(|_| "invalid root client ID")?;
    let token = crate::store::private_read(&directory.join("client-tokens").join(id))
        .map_err(|_| "root client identity is unavailable")?;
    String::from_utf8(token).map_err(|_| "invalid client token file".into())
}

/// Store owner helper for an export through the serving shell.
pub async fn records_client(directory: &Path) -> Result<Value> {
    #[cfg(feature = "store-checks")]
    if crate::client_api::fixture::enabled(directory) {
        return crate::client_api::fixture::export(directory).await;
    }
    let config = crate::Config::for_store(directory)?;
    let endpoint = url::Url::parse(&config.controller_url)
        .and_then(|url| url.join("/records"))
        .map_err(|_| "invalid controller URL")?;
    let connect_timeout = std::time::Duration::from_secs(2);
    let unanswered = || {
        format!(
            "another process holds the store and conduitd run does not answer at {}",
            config.controller_url
        )
    };
    let token = match root_client_token(directory) {
        Ok(token) => token,
        Err(error) => {
            let host = match endpoint.host().ok_or("missing controller host")? {
                url::Host::Ipv6(ip) => ip.to_string(),
                host => host.to_string(),
            };
            let port = endpoint
                .port_or_known_default()
                .ok_or("missing controller port")?;
            tokio::time::timeout(connect_timeout, TcpStream::connect((host.as_str(), port)))
                .await
                .map_err(|_| unanswered())?
                .map_err(|_| unanswered())?;
            return Err(error);
        }
    };
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(connect_timeout)
        .read_timeout(config.call_timeout)
        .build()
        .map_err(|e| e.to_string())?;
    let response = client
        .get(endpoint)
        .bearer_auth(token)
        .send()
        .await
        .map_err(|_| unanswered())?;
    if response.status() != StatusCode::OK {
        return Err(format!(
            "record export at {} returned HTTP {}",
            config.controller_url,
            response.status()
        ));
    }
    let bytes = response
        .bytes()
        .await
        .map_err(|_| "could not read record export")?;
    let mut decoder = serde_json::Deserializer::from_slice(&bytes);
    decoder.disable_recursion_limit();
    let export =
        serde::Deserialize::deserialize(&mut decoder).map_err(|_| "invalid record export")?;
    decoder.end().map_err(|_| "invalid record export")?;
    Ok(export)
}

/// Store owner helper: no lease, recovery, direct invoke or cached permit.
pub async fn client(
    directory: &Path,
    caller: Option<&str>,
    tool: Option<&str>,
    arguments: Value,
) -> Result<Value> {
    client_inner(directory, caller, tool, arguments, None).await
}

pub(crate) async fn probe_root(directory: &Path, verified_url: Option<&str>) -> Result<()> {
    let probe = client_inner(directory, None, None, json!({}), verified_url);
    if verified_url.is_some() {
        tokio::time::timeout(std::time::Duration::from_secs(31), probe)
            .await
            .map_err(|error| format!("root probe timed out: {error}"))?
            .map_err(|cause| crate::user_config::escape_line_breaks(&cause))?;
    } else {
        probe.await?;
    }
    Ok(())
}

async fn client_inner(
    directory: &Path,
    caller: Option<&str>,
    tool: Option<&str>,
    arguments: Value,
    verified_url: Option<&str>,
) -> Result<Value> {
    use rmcp::{
        ServiceExt,
        transport::{
            StreamableHttpClientTransport,
            streamable_http_client::StreamableHttpClientTransportConfig,
        },
    };
    let controller_url = match verified_url {
        Some(url) => url.to_owned(),
        None => crate::Config::for_store(directory)?.controller_url,
    };
    let quiet = verified_url.is_some();
    let asked = caller.unwrap_or("root");
    #[cfg(feature = "store-checks")]
    if matches!(asked, "root" | "Interface/root") && crate::client_api::fixture::enabled(directory)
    {
        return crate::client_api::fixture::send(directory, tool, arguments).await;
    }
    let token = client_token(directory, asked)?;
    let display_error = |error: String| {
        if quiet && !token.is_empty() {
            error.replace(token.as_str(), "[redacted]")
        } else {
            error
        }
    };
    let mut initialized = None;
    for attempt in 1..=3 {
        let mut http = reqwest::Client::builder().retry(reqwest::retry::never());
        if quiet {
            http = http.no_proxy().redirect(reqwest::redirect::Policy::none());
        }
        let transport = StreamableHttpClientTransport::with_client(
            http.build().map_err(|e| e.to_string())?,
            StreamableHttpClientTransportConfig::with_uri(controller_url.clone())
                .auth_header(token.clone())
                .reinit_on_expired_session(false),
        );
        let started = std::time::Instant::now();
        let error =
            match tokio::time::timeout(std::time::Duration::from_secs(10), ().serve(transport))
                .await
            {
                Ok(Ok(service)) => {
                    initialized = Some(service);
                    break;
                }
                Ok(Err(error)) => format!("{error}"),
                Err(_) => "timed out".into(),
            };
        let message = format!(
            "controller session initialization at {} failed after {:.3} seconds (attempt {attempt}/3): {error}; start conduitd run for store {} and check its diagnostics",
            controller_url,
            started.elapsed().as_secs_f64(),
            directory.display()
        );
        if attempt == 3 {
            return Err(display_error(message));
        }
        if !quiet {
            eprintln!("{message}; retrying initialization only");
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    let service = initialized.ok_or("controller initialization did not complete")?;
    let response: Result<Value> = async {
        if let Some(tool) = tool {
            let request = serde_json::from_value(json!({"name":tool,"arguments":arguments}))
                .map_err(|_| "arguments must be a JSON object")?;
            serde_json::to_value(
                service
                    .call_tool(request)
                    .await
                    .map_err(|e| e.to_string())?,
            )
            .map_err(|e| e.to_string())
        } else {
            serde_json::to_value(service.list_tools(None).await.map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())
        }
    }
    .await;
    let shutdown = service
        .cancel()
        .await
        .map_err(|_| "client shutdown failed".to_string());
    // Preserve the request failure if cleanup also fails, and describe cleanup
    // failures through the same context when the request succeeded.
    let response = response.and_then(|value| shutdown.map(|_| value));
    if !quiet
        && tool.is_none()
        && response
            .as_ref()
            .is_ok_and(|r| r["tools"].as_array().is_some_and(Vec::is_empty))
    {
        eprintln!(
            "tools for {asked}: object exists but has no presented tools yet; set up its targets and open its Conduits, then run tools again"
        );
    }
    if let Ok(reply) = &response {
        crate::author::note_unanswered(reply);
    }
    response.map_err(|error| {
        display_error(format!("{} for {asked} failed: {error}; check conduit tools and the serving controller's diagnostics; this request was not retried", tool.unwrap_or("tools/list")))
    })
}

pub(crate) fn wire_version() -> &'static str {
    concat!(env!("CARGO_PKG_VERSION"), "+", env!("CLI_GIT_COMMIT"))
}
