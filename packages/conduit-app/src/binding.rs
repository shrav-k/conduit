//! Application commands. Each command consumes the entire IPC body, including its envelope.
use crate::{
    Command, Entry, Form, Handle, Identity, Local, Outcome, Read, Report, Session, View, Window,
    WindowKind,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Caller {
    Main,
    Records,
}

impl Caller {
    pub fn from_labels(window: &str, webview: &str) -> Result<Self, Local> {
        match (window, webview) {
            ("main", "main") => Ok(Self::Main),
            ("records", "records") => Ok(Self::Records),
            _ => Err(Local::Binding),
        }
    }
}

// These native slots have one webview each. The reader also tracks each opening by generation.
const MAIN: u64 = 1;
const RECORDS: u64 = 2;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Empty {}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Selection {
    generation: String,
    entry: EntryRef,
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
enum EntryRef {
    Action(Handle),
    Check(Handle),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Submission {
    generation: String,
    form: Handle,
    entries: Vec<Entry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Open {
    generation: String,
    reference: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Next {
    generation: String,
    next: Handle,
}

#[derive(Serialize)]
struct Missing {
    read: Read,
    reason: Local,
}

#[derive(Serialize)]
#[serde(tag = "page", rename_all = "kebab-case")]
enum Page<'a> {
    Dashboard {
        generation: &'a str,
        forms: Vec<Form>,
        missing: Vec<Missing>,
        report: &'a Report,
    },
    Read {
        generation: &'a str,
        reference: Option<&'a str>,
        report: &'a Report,
    },
    Records {
        generation: &'a str,
        invocation: Option<&'a str>,
        report: &'a Report,
    },
}

struct Anchor {
    reference: String,
    invocation: Option<String>,
}

struct Records {
    window: Arc<Window>,
    generation: String,
    invocation: Option<String>,
    started: bool,
}

#[derive(Default)]
struct State {
    generation: String,
    anchor: Option<Anchor>,
    forms: BTreeMap<Handle, Read>,
    listed: bool,
    records: Option<Records>,
    active: bool,
}

impl State {
    fn verify(&self, generation: &str) -> Result<(), Local> {
        if !self.active {
            Err(Local::Binding)
        } else if generation.is_empty() || generation != self.generation {
            Err(Local::Stale)
        } else {
            Ok(())
        }
    }
}

fn token() -> Result<String, Local> {
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes).map_err(|_| Local::Unavailable)?;
    Ok(format!("{:032x}", u128::from_le_bytes(bytes)))
}

fn parse<T: DeserializeOwned>(body: Value) -> Result<T, Local> {
    if !body.is_object() {
        return Err(Local::Input);
    }
    serde_json::from_value(body).map_err(|_| Local::Input)
}

/// The native selection must stay fixed for this reader's lifetime. Invalidate before
/// replacing it, including on a change of admission or a revoked authorization.
pub struct Reader {
    session: Session,
    identity: Identity,
    main: Window,
    state: Mutex<State>,
}

impl Reader {
    pub fn new(session: Session, identity: Identity) -> Result<Self, Local> {
        session.check_identity(&identity)?;
        let main = session.open(MAIN, WindowKind::Main)?;
        Ok(Self {
            session,
            identity,
            main,
            state: Mutex::new(State {
                active: true,
                ..State::default()
            }),
        })
    }

    fn state(&self) -> Result<MutexGuard<'_, State>, Local> {
        self.state.lock().map_err(|_| Local::Binding)
    }

    /// Check after dispatch, outside the delivery callback. A late reply can
    /// invalidate the session even if its window closed before delivery.
    pub fn active(&self) -> bool {
        self.session.active() && self.state().is_ok_and(|state| state.active)
    }

    pub fn invalidate(&self) -> Result<(), Local> {
        *self.state()? = State::default();
        self.session.invalidate()
    }

    pub fn close_records(&self) -> Result<(), Local> {
        let old = self.state()?.records.take();
        if let Some(old) = old {
            self.session.close(&old.window, RECORDS)?;
        }
        Ok(())
    }

    fn open(&self, request: Open) -> Result<(), Local> {
        let invocation = {
            let s = self.state()?;
            s.verify(&request.generation)?;
            if s.records.is_some() {
                return Err(Local::Stale);
            }
            s.anchor
                .as_ref()
                .filter(|a| a.reference == request.reference)
                .ok_or(Local::Stale)?
                .invocation
                .clone()
        };
        let generation = token()?;
        let window = Arc::new(self.session.open(RECORDS, WindowKind::Records)?);
        let mut state = self.state()?;
        state.verify(&request.generation)?;
        if !state
            .anchor
            .as_ref()
            .is_some_and(|a| a.reference == request.reference)
        {
            return Err(Local::Stale);
        }
        state.records = Some(Records {
            window,
            generation,
            invocation,
            started: false,
        });
        Ok(())
    }

    // Session::read publishes synchronously under its delivery lock. Invalidation takes
    // neither lock across an await. Never reenter the session from the callback.
    fn delivery(&self, report: &Report) -> Result<MutexGuard<'_, State>, Local> {
        let mut state = self.state()?;
        if !state.active || report.actor != self.identity {
            *state = State::default();
            return Err(Local::Binding);
        }
        if report.outcome.cuts_access() {
            *state = State::default();
        }
        Ok(state)
    }

    async fn main_read(
        &self,
        name: &str,
        body: Value,
        reply: impl FnOnce(Value),
    ) -> Result<(), Local> {
        let mut forms = Vec::new();
        let mut missing = Vec::new();
        let (generation, command) = match name {
            "refresh" => {
                parse::<Empty>(body)?;
                let generation = token()?;
                {
                    let mut state = self.state()?;
                    if !state.active {
                        return Err(Local::Binding);
                    }
                    state.generation.clone_from(&generation);
                    state.anchor = None;
                    state.forms.clear();
                    state.listed = false;
                }
                for read in [
                    Read::List,
                    Read::Inspect,
                    Read::StoreSize,
                    Read::Issues,
                    Read::Issue,
                ] {
                    // The core independently checks the exact export, class, schema and route
                    // at preparation. No operation name or grant is accepted over IPC.
                    match self.session.form(&self.main, MAIN, read) {
                        Ok(form) => forms.push(form),
                        Err(reason) => missing.push(Missing { read, reason }),
                    }
                }
                (generation, Command::Inbox)
            }
            "select_entry" => {
                let request: Selection = parse(body)?;
                (
                    request.generation,
                    match request.entry {
                        EntryRef::Action(h) => Command::Detail(h),
                        EntryRef::Check(h) => Command::Check(h),
                    },
                )
            }
            "submit_read" => {
                let request: Submission = parse(body)?;
                (
                    request.generation,
                    Command::Submit {
                        form: request.form,
                        entries: request.entries,
                    },
                )
            }
            _ => return Err(Local::Binding),
        };
        {
            let mut state = self.state()?;
            state.verify(&generation)?;
            if let Command::Submit { form, .. } = &command {
                // Selections in Session outlive a failed refresh. They stay unusable
                // here until a new list succeeds in this generation.
                match state.forms.get(form).ok_or(Local::Stale)? {
                    Read::Inspect if !state.listed => return Err(Local::Stale),
                    Read::List => state.listed = false,
                    _ => (),
                }
            }
        }
        let mut result = Err(Local::Stale);
        self.session
            .read(&self.main, MAIN, command, |report| {
                result = (|| {
                    let mut state = self.delivery(report)?;
                    if state.active {
                        state.verify(&generation)?;
                    }
                    let page = if name == "refresh" {
                        if state.active
                            && matches!(report.outcome, Outcome::Succeeded(View::Inbox(_)))
                        {
                            state.forms =
                                forms.iter().map(|f| (f.handle.clone(), f.read)).collect();
                        } else {
                            forms.clear();
                            missing.clear();
                        }
                        Page::Dashboard {
                            generation: &generation,
                            forms,
                            missing,
                            report,
                        }
                    } else {
                        // Looking at an inbox item leaves the underlying Records selection intact.
                        if !matches!(report.outcome, Outcome::Succeeded(View::Detail { .. })) {
                            let anchor = match &report.outcome {
                                Outcome::Succeeded(View::Objects { .. }) => {
                                    state.listed = true;
                                    Some(None)
                                }
                                Outcome::Succeeded(View::Lookup { invocation, .. }) => {
                                    Some(Some(invocation.clone()))
                                }
                                Outcome::Succeeded(_) => report.invocation.clone().map(Some),
                                _ => None,
                            };
                            state.anchor = match anchor {
                                Some(invocation) => Some(Anchor {
                                    reference: token()?,
                                    invocation,
                                }),
                                None => None,
                            };
                        }
                        Page::Read {
                            generation: &generation,
                            reference: state.anchor.as_ref().map(|a| a.reference.as_str()),
                            report,
                        }
                    };
                    reply(serde_json::to_value(page).map_err(|_| Local::Schema)?);
                    Ok(())
                })();
            })
            .await?;
        result
    }

    async fn records_page(&self, body: Value, reply: impl FnOnce(Value)) -> Result<(), Local> {
        let (window, generation, command) = {
            let mut state = self.state()?;
            let bound = state.records.as_mut().ok_or(Local::Binding)?;
            let command = if bound.started {
                let request: Next = parse(body)?;
                if request.generation != bound.generation {
                    return Err(Local::Stale);
                }
                Command::Next(request.next)
            } else {
                parse::<Empty>(body)?;
                bound.started = true;
                Command::Records
            };
            (bound.window.clone(), bound.generation.clone(), command)
        };
        let mut result = Err(Local::Stale);
        self.session
            .read(&window, RECORDS, command, |report| {
                result = (|| {
                    let state = self.delivery(report)?;
                    let scope = state
                        .records
                        .as_ref()
                        .filter(|r| r.generation == generation);
                    if state.active && scope.is_none() {
                        return Err(Local::Stale);
                    }
                    let invocation = scope.and_then(|r| r.invocation.as_deref());
                    let page = records_projection(&generation, invocation, report)?;
                    reply(page);
                    Ok(())
                })();
            })
            .await?;
        result
    }
}

pub(crate) fn records_projection(
    generation: &str,
    invocation: Option<&str>,
    report: &Report,
) -> Result<Value, Local> {
    let mut page = serde_json::to_value(Page::Records {
        generation,
        invocation,
        report,
    })
    .map_err(|_| Local::Schema)?;
    if let Outcome::Succeeded(view) = &report.outcome {
        let View::Records { .. } = view else {
            return Err(Local::Binding);
        };
        if let Some(invocation) = invocation {
            let data = &mut page["report"]["outcome"]["result"]["data"];
            data["records"]
                .as_array_mut()
                .ok_or(Local::Schema)?
                .retain(|r| r["invocation"].as_str() == Some(invocation));
            // A gap on any page prevents completeness. Withhold unrelated record IDs.
            data["gaps"] = Value::Array(Vec::new());
        }
    }
    Ok(page)
}

/// The unconnected production shell has no source of observations.
#[derive(Default)]
pub struct Bridge {
    pub reader: Option<Reader>,
    main_busy: std::sync::atomic::AtomicBool,
    records_busy: std::sync::atomic::AtomicBool,
}

impl Bridge {
    pub fn bound(reader: Reader) -> Self {
        Self {
            reader: Some(reader),
            ..Self::default()
        }
    }

    /// The caller comes from the native window. Only the resolver for this invocation
    /// may receive the reply. The host opens one fixed Records view on a successful bind.
    pub async fn dispatch(
        &self,
        caller: Caller,
        name: &str,
        body: Value,
        open: impl FnOnce() -> Result<(), Local>,
        reply: impl FnOnce(Value),
    ) -> Result<(), Local> {
        use std::sync::atomic::Ordering;
        if !crate::commands::COMMANDS.contains(&name)
            || (caller == Caller::Records) != (name == "records_page")
        {
            return Err(Local::Binding);
        }
        let reader = self.reader.as_ref().ok_or(Local::Unavailable)?;
        let busy = match caller {
            Caller::Records => &self.records_busy,
            Caller::Main => &self.main_busy,
        };
        if busy.swap(true, Ordering::AcqRel) {
            return Err(Local::Stale);
        }
        let result = match name {
            "open_records" => parse(body)
                .and_then(|request| reader.open(request))
                .and_then(|()| {
                    if let Err(reason) = open() {
                        reader.close_records()?;
                        return Err(reason);
                    }
                    reply(Value::Null);
                    Ok(())
                }),
            "records_page" => reader.records_page(body, reply).await,
            _ => reader.main_read(name, body, reply).await,
        };
        busy.store(false, Ordering::Release);
        result
    }
}
