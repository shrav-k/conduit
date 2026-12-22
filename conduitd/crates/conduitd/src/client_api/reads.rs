//! A cursor names a bounded slice of the original record IDs. It never
//! substitutes for a current client proof or for the current inspection set.
use super::*;
use conduit_controller::{Context, records};

const INVALID: &str = "IFC-068: expected a scoped export or a single inbox reference";
const UNAVAILABLE: &str = "ACC-037: this record cut is no longer available";
const PAGE: usize = 128;

#[derive(Clone)]
struct Cursor {
    owner: Principal,
    full: bool,
    records: Arc<Vec<String>>,
    offset: usize,
    expires: Time,
    gap: bool,
}
#[derive(Default)]
pub(crate) struct Pages(BTreeMap<String, Cursor>);

#[derive(Clone)]
enum Query {
    Feed(feed::Open),
    Lookup(Value),
    Inbox(Option<String>),
    Action(String, Option<String>),
    Invitation(String),
    Secret(Operation, String),
    Enrollment(String),
    Export(Cursor),
}
impl Query {
    fn project(
        &self,
        state: &State,
        ctx: &Context,
        who: &Principal,
        now: Time,
    ) -> Result<(Value, Option<usize>)> {
        let id = dispatch::identity(state, who)?;
        match self {
            Self::Feed(open) => {
                open.fence.check(state, ctx, who, now)?;
                Ok((Value::Null, None))
            }
            Self::Invitation(id) => {
                invitation::releasing(state, who, id, now).map(|()| (Value::Null, None))
            }
            Self::Enrollment(id) => {
                invitation::releasing_enrollment(state, who, id, now).map(|()| (Value::Null, None))
            }
            Self::Secret(op, invocation) => {
                private::check_dispatch(state, ctx, who, op, invocation, "succeeded")
                    .map(|(_, terms)| (terms, None))
            }
            Self::Action(id, issuance) => {
                invitation::action(state, who, id, issuance.as_deref(), now).map(|v| (v, None))
            }
            Self::Lookup(input) => task::lookup(state, ctx, who, input, now).map(|v| (v, None)),
            Self::Inbox(action) => {
                records::inbox(state, ctx, &id, &timestamp(now), action.as_deref())
                    .map(|v| (v, None))
            }
            Self::Export(cut) => records::client_export(
                state,
                ctx,
                &id,
                cut.full,
                &timestamp(now),
                &cut.records[cut.offset..],
                PAGE,
            ),
        }
    }
}

#[derive(Clone)]
pub(super) struct Read {
    query: Query,
    projection: String,
}
impl Read {
    pub(super) fn feed(open: feed::Open) -> Self {
        Self {
            query: Query::Feed(open),
            projection: String::new(),
        }
    }
    pub(super) fn follow(&self) -> Option<&feed::Open> {
        if let Query::Feed(open) = &self.query {
            Some(open)
        } else {
            None
        }
    }
    pub(super) fn lookup(input: Value, found: &Value) -> Result<Self> {
        Ok(Self {
            query: Query::Lookup(input),
            projection: digest(canonical(&(found, None::<usize>))?),
        })
    }
    pub(super) fn secret(operation: Operation, invocation: String, terms: &Value) -> Result<Self> {
        Ok(Self {
            query: Query::Secret(operation, invocation),
            projection: digest(canonical(&(terms, None::<usize>))?),
        })
    }

    pub(super) fn evidence(input: &Value, value: &Value) -> Result<Option<Self>> {
        let (query, projection) = if let Some(id) = input["action"].as_str() {
            (
                Query::Action(id.into(), input["issuanceId"].as_str().map(str::to_owned)),
                value,
            )
        } else if let Some(id) = input["invitationId"].as_str() {
            (Query::Invitation(id.into()), &Value::Null)
        } else {
            (
                Query::Enrollment(input["enrollment"].as_str().ok_or(INVALID)?.into()),
                &Value::Null,
            )
        };
        Ok(Some(Self {
            query,
            projection: digest(canonical(&(projection, None::<usize>))?),
        }))
    }

    pub(super) fn check(
        &self,
        state: &State,
        ctx: &Context,
        who: &Principal,
        now: Time,
    ) -> Result<()> {
        let permitted = self.query.project(state, ctx, who, now)?;
        if self.follow().is_none() && self.projection != digest(canonical(&permitted)?) {
            return Err(UNAVAILABLE.into());
        }
        Ok(())
    }
}

impl Writer<'_> {
    pub(super) fn read(
        &mut self,
        ctx: &Context,
        who: &Principal,
        path: &str,
        input: &Value,
        now: Time,
    ) -> Result<(Value, Read)> {
        let state = self.store.snapshot()?;
        who.recheck(&state)?;
        let fields = input.as_object().ok_or(INVALID)?;
        self.store
            .pages
            .0
            .retain(|_, c| now < c.expires && c.owner.recheck(&state).is_ok());
        let query = if path == "/client/inbox" {
            let action = match fields.len() {
                0 => None,
                1 => Some(
                    input["action"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .ok_or(INVALID)?
                        .to_owned(),
                ),
                _ => return Err(INVALID.into()),
            };
            Query::Inbox(action)
        } else {
            if fields.keys().any(|k| k != "scope" && k != "after") {
                return Err(INVALID.into());
            }
            let full = match input["scope"].as_str() {
                Some("full") => true,
                Some("filtered") => false,
                _ => return Err(INVALID.into()),
            };
            let cut = if let Some(after) = input.get("after") {
                self.store
                    .pages
                    .0
                    .get(&digest(after.as_str().ok_or(INVALID)?))
                    .filter(|p| {
                        p.full == full
                            && p.owner.client() == who.client()
                            && p.owner.interface() == who.interface()
                    })
                    .cloned()
                    .ok_or(INVALID)?
            } else {
                let ids = state
                    .records
                    .iter()
                    .map(|v| v["id"].as_str().map(str::to_owned).ok_or(UNAVAILABLE))
                    .collect::<std::result::Result<_, _>>()?;
                Cursor {
                    owner: who.clone(),
                    full,
                    records: Arc::new(ids),
                    offset: 0,
                    expires: now + Duration::minutes(5),
                    gap: false,
                }
            };
            Query::Export(cut)
        };
        let result = query.project(&state, ctx, who, now);
        drop(state);
        self.update(|state| {
            who.recheck(state)?;
            state.trust.active_mut()?.notices.push(
                json!({"rule":if path=="/client/inbox"{"IFC-079"}else{"REC-008"},
                "client":who.client(),"interface":who.interface(),"time":timestamp(now),
                "decision":if result.is_ok(){"allow"}else{"refused"}}),
            );
            Ok(())
        })?;
        let (mut value, offset) = result?;
        let projection = digest(canonical(&(&value, offset))?);
        if let Query::Export(cut) = &query {
            if let Some(offset) = offset {
                let next = random()?;
                let mut cursor = cut.clone();
                cursor.offset += offset;
                cursor.gap |= value["complete"] != true;
                self.store.pages.0.insert(digest(&next), cursor);
                value["next"] = json!(next);
                value["complete"] = json!(false);
            } else if cut.gap {
                value["complete"] = json!(false);
            }
        }
        Ok((value, Read { query, projection }))
    }
}
