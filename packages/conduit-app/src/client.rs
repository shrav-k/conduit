//! One admitted client per session. Prepare from trusted state, send once, and
//! serialize under the same lock that cuts off delivery on authority changes.
use crate::{
    Authority, Entry, Form, Handle, Identity, Local, Outcome, Read, Report, View, Window,
    WindowKind,
    catalog::Catalog,
    identity::Partition,
    results::{Received, receive},
    views,
};
use conduit_client::{
    Client,
    exchange::{Detail, Export, Inbox, Page, Scope},
    operation::{Call, ClientList, Id, ListClients, Lookup, LookupResult, Outcome as End},
    request_key::Credential,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    path::Path,
    sync::{Mutex, MutexGuard, OnceLock},
};

pub const CLIENTS: &str = "github.com/shrav-k/conduit/core#list-clients.v1";

/// These commands describe the read views offered by the two windows.
#[derive(Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub enum Command {
    Submit { form: Handle, entries: Vec<Entry> },
    Clients,
    Inbox,
    Detail(Handle),
    Records,
    Next(Handle),
    Check(Handle),
}

/// One owned client of root. The controller decides access, including confirmation.
/// Keep the connection in Rust and bind every view to this admission.
pub struct Session {
    connection: Connection,
    identity: Identity,
    installed: Option<crate::installed::Installed>,
    authority: Mutex<Inventory>,
    state: Mutex<State>,
}

// Keep the last verified grants for loss detection across a failed refresh.
// They cannot authorize a request while discovery is pending.
enum Inventory {
    Supplied(Authority),
    Discovered(Authority),
    Pending(Option<Authority>),
}

impl Inventory {
    fn verified(&self) -> Result<&Authority, Local> {
        match self {
            Self::Supplied(a) | Self::Discovered(a) => Ok(a),
            Self::Pending(_) => Err(Local::Route),
        }
    }

    fn suspend(&mut self) {
        let prior = match std::mem::replace(self, Self::Pending(None)) {
            Self::Supplied(a) | Self::Discovered(a) => Some(a),
            Self::Pending(prior) => prior,
        };
        *self = Self::Pending(prior);
    }
}

enum Connection {
    Local(OnceLock<Client>),
    #[cfg(test)]
    Synthetic(fn(Query) -> Result<Received<Body>, Local>),
}

struct State {
    active: bool,
    windows: BTreeMap<u64, Partition>,
    // Keep the initiating generation even when its reader has been discarded.
    checks: BTreeMap<Handle, Saved>,
}

struct Saved {
    generation: Handle,
    operation: &'static str,
    grant: String,
    target: String,
    correlation: String,
    uncertain: bool,
}

impl State {
    fn partition(&mut self, window: &Window, actual: u64) -> Result<&mut Partition, Local> {
        if !self.active || window.actual != actual {
            return Err(Local::Binding);
        }
        self.windows
            .get_mut(&actual)
            .filter(|p| p.generation == window.generation)
            .ok_or(Local::Binding)
    }
    fn finish(&mut self, key: Option<&Handle>, uncertain: bool) {
        if let Some(key) = key {
            if uncertain {
                if let Some(entry) = self.checks.get_mut(key) {
                    entry.uncertain = true;
                }
            } else {
                self.checks.remove(key);
            }
        }
    }

    fn revoke(&mut self) {
        self.active = false;
        self.windows.clear();
        self.checks.clear();
    }
}

// Only the client can create or consume a live export continuation. The
// synthetic responder can exercise the same partition with a decoded page.
pub(crate) enum Filtered {
    Client(Export),
    #[cfg(test)]
    Fixture(Page, bool),
}

impl Filtered {
    fn parts(&self) -> (&Page, bool) {
        match self {
            Self::Client(export) => (&export.page, export.has_next()),
            #[cfg(test)]
            Self::Fixture(page, more) => (page, *more),
        }
    }
}

pub(crate) enum Query {
    Generated(Call<Value>),
    Clients(Call<ClientList>),
    Inbox,
    Detail(Id),
    Records(Option<Filtered>),
    Lookup(Lookup),
}

pub(crate) enum Body {
    Generated(Value),
    Clients(ClientList),
    Inbox(Inbox),
    Detail(Detail),
    Records(Filtered),
    Lookup(LookupResult),
}

enum Projection {
    Generated(Read, Option<Handle>, Option<String>),
    Clients,
    Inbox,
    Detail(Handle),
    Records,
    Lookup(Handle),
}

pub(crate) struct Ticket {
    generation: Handle,
    sequence: u64,
    projection: Projection,
    saved: Option<Handle>,
}

impl Session {
    /// The native host supplies the verified credential and the inventory for
    /// that exact selection. Switching selection requires invalidating this session.
    pub fn connect(
        path: &Path,
        credential: Credential,
        authority: Authority,
    ) -> Result<Self, Local> {
        Self::from_client(Client::new(path, credential)?, authority)
    }

    /// Bind the verified snapshot to the client that owns the socket pin.
    pub fn from_client(client: Client, authority: Authority) -> Result<Self, Local> {
        Self::new(Connection::Local(OnceLock::from(client)), authority)
    }

    fn new(connection: Connection, authority: Authority) -> Result<Self, Local> {
        match &connection {
            Connection::Local(slot) => {
                let client = slot.get().ok_or(Local::Binding)?;
                authority.check(&Identity {
                    installation: client.controller().into(),
                    admission: client.client_id().into(),
                    interface: client.interface().into(),
                })?;
            }
            #[cfg(test)]
            Connection::Synthetic(_) => authority.check(&authority.identity)?,
        }
        Ok(Self {
            connection,
            identity: authority.identity.clone(),
            installed: None,
            authority: Mutex::new(Inventory::Supplied(authority)),
            state: Mutex::new(State {
                active: true,
                windows: BTreeMap::new(),
                checks: BTreeMap::new(),
            }),
        })
    }

    pub(crate) fn pinned(identity: Identity, installed: crate::installed::Installed) -> Self {
        Self {
            connection: Connection::Local(OnceLock::new()),
            identity,
            installed: Some(installed),
            authority: Mutex::new(Inventory::Pending(None)),
            state: Mutex::new(State {
                active: true,
                windows: BTreeMap::new(),
                checks: BTreeMap::new(),
            }),
        }
    }

    fn preflight(&self) -> Result<(), Local> {
        if let Some(host) = &self.installed {
            host.check()?;
        }
        match &self.connection {
            Connection::Local(slot) => match slot.get() {
                Some(client) => self.verify_client(client),
                None if self.installed.is_some() => Ok(()),
                None => Err(Local::Binding),
            },
            #[cfg(test)]
            Connection::Synthetic(_) => Ok(()),
        }
    }

    fn verify_client(&self, client: &Client) -> Result<(), Local> {
        self.verify_selection(client.controller(), client.client_id(), client.interface())
    }

    fn verify_selection(
        &self,
        installation: &str,
        admission: &str,
        interface: &str,
    ) -> Result<(), Local> {
        if installation != self.identity.installation
            || admission != self.identity.admission
            || interface != self.identity.interface
        {
            return Err(Local::Binding);
        }
        Ok(())
    }

    pub(crate) fn publish<T>(&self, action: impl FnOnce() -> Result<T, Local>) -> Result<T, Local> {
        let mut state = self.state()?;
        if !state.active || self.preflight().is_err() {
            state.revoke();
            return Err(Local::Binding);
        }
        action()
    }

    pub(crate) fn renew(&self, window: &Window, actual: u64) -> Result<(), Local> {
        let mut state = self.state()?;
        let p = state.partition(window, actual)?;
        p.actions.clear();
        p.selections.clear();
        p.forms.clear();
        let old = std::mem::take(&mut state.checks);
        for (key, check) in old {
            let key = if check.generation == window.generation && check.uncertain {
                Handle::fresh()?
            } else {
                key
            };
            state.checks.insert(key, check);
        }
        Ok(())
    }
    pub(crate) fn checks(&self, window: &Window) -> Result<Vec<Handle>, Local> {
        Ok(self
            .state()?
            .checks
            .iter()
            .filter(|(_, s)| s.generation == window.generation && s.uncertain)
            .map(|(k, _)| k.clone())
            .collect())
    }

    #[cfg(test)]
    pub(crate) fn synthetic(authority: Authority) -> Result<Self, Local> {
        Self::with_responder(authority, |_| Err(Local::Unavailable))
    }

    #[cfg(test)]
    pub(crate) fn with_responder(
        authority: Authority,
        respond: fn(Query) -> Result<Received<Body>, Local>,
    ) -> Result<Self, Local> {
        Self::new(Connection::Synthetic(respond), authority)
    }

    fn state(&self) -> Result<MutexGuard<'_, State>, Local> {
        self.state.lock().map_err(|_| Local::Binding)
    }

    fn inventory(&self) -> Result<MutexGuard<'_, Inventory>, Local> {
        self.authority.lock().map_err(|_| Local::Binding)
    }

    pub(crate) fn active(&self) -> bool {
        self.state().is_ok_and(|state| state.active)
    }

    pub(crate) fn check_identity(&self, identity: &Identity) -> Result<(), Local> {
        self.verify_selection(
            &identity.installation,
            &identity.admission,
            &identity.interface,
        )?;
        self.preflight()
    }

    pub fn open(&self, actual: u64, kind: WindowKind) -> Result<Window, Local> {
        let mut state = self.state()?;
        if !state.active {
            return Err(Local::Binding);
        }
        let generation = Handle::fresh()?;
        state
            .windows
            .insert(actual, Partition::new(kind, generation.clone()));
        Ok(Window { actual, generation })
    }

    pub fn close(&self, window: &Window, actual: u64) -> Result<(), Local> {
        let mut state = self.state()?;
        state.partition(window, actual)?;
        state.windows.remove(&actual);
        Ok(())
    }

    /// Call synchronously before switching client, replacing the authorized
    /// inventory, or processing revocation or freeze. No thaw by reusing a window.
    pub fn invalidate(&self) -> Result<(), Local> {
        self.state()?.revoke();
        Ok(())
    }

    pub fn form(&self, window: &Window, actual: u64, read: Read) -> Result<Form, Local> {
        let mut state = self.state()?;
        let p = state.partition(window, actual)?;
        if p.kind != WindowKind::Main {
            return Err(Local::Binding);
        }
        let catalog = Catalog::pinned()?;
        let inventory = self.inventory()?;
        let authority = inventory.verified()?;
        if read != Read::Inspect {
            authority.route(read.operation(), None, catalog)?;
        }
        let handle = Handle::fresh()?;
        p.forms.retain(|_, v| *v != read);
        p.forms.insert(handle.clone(), read);
        Ok(Form {
            handle,
            read,
            root: catalog.reads[&read].fields.clone(),
        })
    }

    pub(crate) fn prepare(
        &self,
        window: &Window,
        actual: u64,
        command: Command,
    ) -> Result<(Ticket, Query), Local> {
        self.prepare_from(window, actual, command, Catalog::pinned()?)
    }

    pub(crate) fn prepare_from(
        &self,
        window: &Window,
        actual: u64,
        command: Command,
        catalog: &Catalog,
    ) -> Result<(Ticket, Query), Local> {
        let mut state = self.state()?;
        let p = state.partition(window, actual)?;
        if matches!(command, Command::Records | Command::Next(_)) != (p.kind == WindowKind::Records)
        {
            return Err(Local::Binding);
        }
        let mut ticket = Ticket {
            generation: p.generation.clone(),
            sequence: p.sequence.checked_add(1).ok_or(Local::Stale)?,
            saved: None,
            projection: Projection::Inbox,
        };
        let auth = self.inventory()?;
        let mut save = None;
        let query = match command {
            Command::Submit { form, entries } => {
                let read = *p.forms.get(&form).ok_or(Local::Stale)?;
                let definition = &catalog.reads[&read];
                let (mut body, handle) = definition.fields.arguments(entries)?;
                let selected = handle
                    .as_ref()
                    .map(|h| p.selections.get(h).ok_or(Local::Stale))
                    .transpose()?;
                let grant = auth
                    .verified()?
                    .route(read.operation(), selected, catalog)?;
                if let Some(item) = selected {
                    if read != Read::Inspect {
                        return Err(Local::Input);
                    }
                    body["object"] = json!({"name":item.target.name,"kind":item.target.kind});
                    body["expectedId"] = json!(item.target.id);
                }
                let call = definition.descriptor.prepare(
                    &grant.local,
                    &serde_json::to_vec(&body).map_err(|_| Local::Input)?,
                )?;
                let correlation = call.correlation().ok_or(Local::Unavailable)?.to_owned();
                save = Some((read.operation(), grant, correlation));
                let issue = body.get("issue").and_then(Value::as_str).map(str::to_owned);
                ticket.projection = Projection::Generated(read, handle, issue);
                Query::Generated(call)
            }
            Command::Clients => {
                let authority = auth.verified()?;
                let grant = authority.route(CLIENTS, None, catalog)?;
                let call = ListClients {
                    interface: authority.root.name.parse()?,
                }
                .prepare(&grant.local)?;
                let correlation = call.correlation().ok_or(Local::Unavailable)?.to_owned();
                save = Some((CLIENTS, grant, correlation));
                ticket.projection = Projection::Clients;
                Query::Clients(call)
            }
            Command::Inbox => {
                // A failed refresh must not carry actions into a new dashboard.
                // Outstanding request checks belong to the window, not the inbox.
                p.actions.clear();
                Query::Inbox
            }
            Command::Detail(handle) => {
                let id = p.actions.get(&handle).ok_or(Local::Stale)?.parse()?;
                ticket.projection = Projection::Detail(handle);
                Query::Detail(id)
            }
            Command::Records => {
                p.next = None;
                p.gap = false;
                ticket.projection = Projection::Records;
                Query::Records(None)
            }
            Command::Next(handle) => {
                if !p.next.as_ref().is_some_and(|(h, _)| *h == handle) {
                    return Err(Local::Stale);
                }
                ticket.projection = Projection::Records;
                Query::Records(p.next.take().map(|(_, page)| page))
            }
            Command::Check(handle) => {
                let saved = state
                    .checks
                    .get(&handle)
                    .filter(|s| s.generation == window.generation && s.uncertain)
                    .ok_or(Local::Stale)?;
                ticket.projection = Projection::Lookup(handle);
                Query::Lookup(Lookup::Correlation(saved.correlation.clone()))
            }
        };
        if let Some((operation, grant, correlation)) = save {
            let key = Handle::fresh()?;
            ticket.saved = Some(key.clone());
            state.checks.insert(
                key,
                Saved {
                    generation: window.generation.clone(),
                    operation,
                    grant: grant.id.clone(),
                    target: grant.target.id.clone(),
                    correlation,
                    uncertain: false,
                },
            );
        }
        state.partition(window, actual)?.sequence = ticket.sequence;
        Ok((ticket, query))
    }

    /// The callback must deliver directly to the invoking window without
    /// reentering this session or enqueuing a later unguarded broadcast.
    pub async fn read(
        &self,
        window: &Window,
        actual: u64,
        command: Command,
        publish: impl FnOnce(&Report),
    ) -> Result<(), Local> {
        let (ticket, query) = self.prepare(window, actual, command)?;
        let result = self.send(query).await;
        self.deliver(window, actual, ticket, result, publish)
    }

    async fn send(&self, query: Query) -> Result<Received<Body>, Local> {
        self.preflight()?;
        if !self.active() {
            return Err(Local::Binding);
        }
        let ordinary = matches!(query, Query::Generated(_) | Query::Clients(_));
        tokio::time::timeout(std::time::Duration::from_secs(20), self.exchange(query))
            .await
            .map_err(|_| {
                if ordinary {
                    Local::Uncertain
                } else {
                    Local::Unread
                }
            })?
    }
    async fn exchange(&self, query: Query) -> Result<Received<Body>, Local> {
        match &self.connection {
            #[cfg(test)]
            Connection::Synthetic(reply) => reply(query),
            Connection::Local(slot) => {
                // Keep the known selection on a first transient failure. Once
                // connected, never silently follow a replacement socket.
                if slot.get().is_none() {
                    let host = self.installed.as_ref().ok_or(Local::Binding)?;
                    let client = host.connect()?;
                    self.verify_client(&client)?;
                    let _ = slot.set(client);
                    self.preflight()?;
                }
                let client = slot.get().ok_or(Local::Binding)?;
                let actor = &self.identity;
                match query {
                    Query::Generated(call) => {
                        receive(actor, client.call(call).await?, Body::Generated)
                    }
                    Query::Clients(call) => receive(actor, client.call(call).await?, Body::Clients),
                    Query::Inbox => receive(actor, client.inbox().await?, Body::Inbox),
                    Query::Detail(id) => receive(actor, client.detail(&id).await?, Body::Detail),
                    Query::Records(None) => {
                        receive(actor, client.export(Scope::Filtered).await?, |page| {
                            Body::Records(Filtered::Client(page))
                        })
                    }
                    Query::Records(Some(Filtered::Client(page))) => {
                        receive(actor, page.next(client).await?, |page| {
                            Body::Records(Filtered::Client(page))
                        })
                    }
                    #[cfg(test)]
                    Query::Records(Some(Filtered::Fixture(..))) => Err(Local::Binding),
                    Query::Lookup(lookup) => {
                        receive(actor, client.lookup(lookup).await?, Body::Lookup)
                    }
                }
            }
        }
    }

    pub(crate) fn deliver(
        &self,
        window: &Window,
        actual: u64,
        ticket: Ticket,
        result: Result<Received<Body>, Local>,
        publish: impl FnOnce(&Report),
    ) -> Result<(), Local> {
        let mut state = self.state()?;
        if self.preflight().is_err() {
            state.revoke();
            return Err(Local::Binding);
        }
        // IFC-079 rechecks one action at delivery. Expiry or a concurrent
        // answer says nothing about the other grants or the admission.
        let mut result = result;
        if let (Projection::Detail(handle), Ok(received)) = (&ticket.projection, &mut result)
            && matches!(&received.result, Err(Outcome::Refused(d)) if d.status == 403 && d.rule == "PND-009")
        {
            if let Ok(p) = state.partition(window, actual) {
                p.actions.remove(handle);
            }
            received.result = Err(Outcome::Local(Local::ActionGone));
        }
        let current = state.partition(window, actual).and_then(|p| {
            if ticket.generation == p.generation && ticket.sequence == p.sequence {
                Ok(())
            } else {
                Err(Local::Stale)
            }
        });
        if let Err(error) = current {
            // A superseded read cannot publish. A later arrival reporting loss of
            // authority must still cut the other readers of this admission.
            let uncertain = match &result {
                Ok(received) => match &received.result {
                    Err(reason) if reason.cuts_access() => {
                        state.revoke();
                        false
                    }
                    Err(Outcome::Unknown(_)) => true,
                    _ => false,
                },
                Err(reason @ (Local::Binding | Local::Replaced)) => {
                    state.revoke();
                    *reason == Local::Binding
                }
                Err(e) => e.uncertain(),
            };
            state.finish(ticket.saved.as_ref(), uncertain);
            return Err(error);
        }
        let (invocation, outcome) = match result {
            Err(err) => (None, Outcome::Local(err)),
            Ok(received) => (
                received.invocation,
                match received.result {
                    Ok(body) => {
                        match self.project(&mut state, window, actual, ticket.projection, body) {
                            Ok(view) => Outcome::Succeeded(view),
                            Err(err) => Outcome::Local(err),
                        }
                    }
                    Err(reason) => reason,
                },
            ),
        };
        let uncertain = match &outcome {
            Outcome::Unknown(_) | Outcome::Local(Local::Binding) => true,
            Outcome::Local(e) => e.uncertain(),
            _ => false,
        };
        state.finish(ticket.saved.as_ref(), uncertain);
        let cut = outcome.cuts_access();
        if cut {
            state.revoke();
        }
        let needs_checking = if cut {
            0
        } else {
            state
                .checks
                .values()
                .filter(|s| s.generation == window.generation && s.uncertain)
                .count()
        };
        publish(&Report {
            actor: self.identity.clone(),
            invocation,
            outcome,
            needs_checking,
            check: ticket.saved.filter(|_| uncertain && !cut),
        });
        Ok(())
    }

    // On an installed client refresh the grant inventory through the protected
    // management route. Until both reads match there are no usable forms.
    pub(crate) async fn discover(&self) -> Result<(), Outcome> {
        if matches!(
            *self.inventory().map_err(Outcome::Local)?,
            Inventory::Supplied(_)
        ) {
            return Ok(());
        }
        self.discover_inventory().await
    }

    pub(crate) async fn discover_inventory(&self) -> Result<(), Outcome> {
        self.inventory().map_err(Outcome::Local)?.suspend();
        let list = self.bootstrap(Read::List, json!({})).await?;
        let objects = crate::installed::listed(&list, &self.identity).map_err(Outcome::Local)?;
        let subject = json!({
            "object": {"kind":"Interface", "name":"root"},
            "expectedId": self.identity.interface
        });
        let inspect = self.bootstrap(Read::Inspect, subject).await?;
        let next = crate::installed::inventory(self.identity.clone(), objects, &inspect)
            .map_err(Outcome::Local)?;
        let mut auth = self.inventory().map_err(Outcome::Local)?;
        if matches!(&*auth, Inventory::Pending(Some(prior)) if !next.retains(prior)) {
            return Err(Outcome::Local(Local::Binding));
        }
        *auth = Inventory::Discovered(next);
        Ok(())
    }

    async fn bootstrap(&self, read: Read, body: Value) -> Result<Value, Outcome> {
        let catalog = Catalog::pinned().map_err(Outcome::Local)?;
        if !catalog.management.iter().any(|op| op == read.operation()) {
            return Err(Outcome::Local(Local::Route));
        }
        let def = &catalog.reads[&read];
        let call = def
            .descriptor
            .prepare(
                "management",
                &serde_json::to_vec(&body).map_err(|_| Outcome::Local(Local::Schema))?,
            )
            .map_err(|e| Outcome::Local(e.into()))?;
        let received = self
            .send(Query::Generated(call))
            .await
            .map_err(Outcome::Local)?;
        match received.result? {
            Body::Generated(value) if def.output.is_valid(&value) => Ok(value),
            _ => Err(Outcome::Local(Local::Unread)),
        }
    }

    fn project(
        &self,
        state: &mut State,
        window: &Window,
        actual: u64,
        projection: Projection,
        body: Body,
    ) -> Result<View, Local> {
        let p = state.partition(window, actual)?;
        match (projection, body) {
            (Projection::Generated(read, handle, issue), Body::Generated(value)) => {
                if read == Read::Issue
                    && (issue.is_none()
                        || value["issue"]["identifier"].as_str() != issue.as_deref())
                {
                    return Err(Local::Uncertain);
                }
                p.generated(self.inventory()?.verified()?, read, handle.as_ref(), value)
            }
            (Projection::Clients, Body::Clients(value)) => {
                let mut ids = std::collections::BTreeSet::new();
                if !value.clients.iter().all(|r| ids.insert(r.id.as_str()))
                    || !value.clients.iter().any(|r| {
                        r.id.as_str() == self.identity.admission
                            && matches!(r.state, conduit_client::operation::State::Active)
                    })
                {
                    return Err(Local::Binding);
                }
                Ok(views::clients(value))
            }
            (Projection::Inbox, Body::Inbox(value)) => p.inbox(value),
            (Projection::Detail(handle), Body::Detail(value)) => p.detail(&handle, value),
            (Projection::Records, Body::Records(export)) => {
                let (page, more) = export.parts();
                let next = more.then(Handle::fresh).transpose()?;
                let view = p.records(page, next.clone());
                p.next = next.map(|h| (h, export));
                Ok(view)
            }
            (Projection::Lookup(key), Body::Lookup(result)) => {
                let saved = state.checks.get(&key).ok_or(Local::Stale)?;
                let a = &result.authority;
                if saved.generation != window.generation
                    || a.interface.as_str() != self.identity.interface
                    || a.operation.as_str() != saved.operation
                    || a.conduit.as_str() != saved.grant
                    || a.target.as_str() != saved.target
                {
                    return Err(Local::Binding);
                }
                let outcome = result.result.map(|r| match r.outcome {
                    End::Succeeded => "succeeded",
                    End::Unknown => "unknown",
                    End::Failed => "failed",
                });
                if matches!(outcome, Some("succeeded" | "failed")) {
                    state.checks.remove(&key);
                }
                Ok(View::Lookup {
                    invocation: result.invocation.as_str().into(),
                    attempt: result.attempt.to_string(),
                    outcome,
                })
            }
            _ => Err(Local::Binding),
        }
    }
}
