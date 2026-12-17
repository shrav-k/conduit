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
    exchange::{Detail, Export, Inbox, Scope},
    operation::{Call, ClientList, Id, ListClients, Lookup, LookupResult, Outcome as End},
    request_key::Credential,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    path::Path,
    sync::{Mutex, MutexGuard},
};

pub(crate) const CLIENTS: &str = "github.com/shrav-k/conduit/core#list-clients.v1";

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
    authority: Authority,
    state: Mutex<State>,
}

enum Connection {
    Local(Client),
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
    }
}

pub(crate) enum Query {
    Generated(Call<Value>),
    Clients(Call<ClientList>),
    Inbox,
    Detail(Id),
    Records(Option<Export>),
    Lookup(Lookup),
}

pub(crate) enum Body {
    Generated(Value),
    Clients(ClientList),
    Inbox(Inbox),
    Detail(Detail),
    Records(Export),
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
        Self::new(Connection::Local(client), authority)
    }

    fn new(connection: Connection, authority: Authority) -> Result<Self, Local> {
        match &connection {
            Connection::Local(client) => authority.check(&Identity {
                installation: client.controller().into(),
                admission: client.client_id().into(),
                interface: client.interface().into(),
            })?,
            #[cfg(test)]
            Connection::Synthetic(_) => authority.check(&authority.identity)?,
        }
        Ok(Self {
            connection,
            authority,
            state: Mutex::new(State {
                active: true,
                windows: BTreeMap::new(),
                checks: BTreeMap::new(),
            }),
        })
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

    pub(crate) fn active(&self) -> bool {
        self.state().is_ok_and(|state| state.active)
    }

    pub(crate) fn check_identity(&self, identity: &Identity) -> Result<(), Local> {
        self.authority.check(identity)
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
        if read != Read::Inspect {
            self.authority.route(read.operation(), None, catalog)?;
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
                let grant = self.authority.route(read.operation(), selected, catalog)?;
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
                let grant = self.authority.route(CLIENTS, None, catalog)?;
                let call = ListClients {
                    interface: self.authority.root.name.parse()?,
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
        match &self.connection {
            #[cfg(test)]
            Connection::Synthetic(reply) => reply(query),
            Connection::Local(client) => {
                let actor = &self.authority.identity;
                match query {
                    Query::Generated(call) => {
                        receive(actor, client.call(call).await?, Body::Generated)
                    }
                    Query::Clients(call) => receive(actor, client.call(call).await?, Body::Clients),
                    Query::Inbox => receive(actor, client.inbox().await?, Body::Inbox),
                    Query::Detail(id) => receive(actor, client.detail(&id).await?, Body::Detail),
                    Query::Records(None) => {
                        receive(actor, client.export(Scope::Filtered).await?, Body::Records)
                    }
                    Query::Records(Some(page)) => {
                        receive(actor, page.next(client).await?, Body::Records)
                    }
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
            actor: self.authority.identity.clone(),
            invocation,
            outcome,
            needs_checking,
            check: ticket.saved.filter(|_| uncertain && !cut),
        });
        Ok(())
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
                p.generated(&self.authority, read, handle.as_ref(), value)
            }
            (Projection::Clients, Body::Clients(value)) => Ok(views::clients(value)),
            (Projection::Inbox, Body::Inbox(value)) => p.inbox(value),
            (Projection::Detail(handle), Body::Detail(value)) => p.detail(&handle, value),
            (Projection::Records, Body::Records(export)) => {
                let next = export.has_next().then(Handle::fresh).transpose()?;
                let view = p.records(&export.page, next.clone());
                p.next = next.map(|h| (h, export));
                Ok(view)
            }
            (Projection::Lookup(key), Body::Lookup(result)) => {
                let saved = state.checks.get(&key).ok_or(Local::Stale)?;
                let a = &result.authority;
                if saved.generation != window.generation
                    || a.interface.as_str() != self.authority.identity.interface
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
