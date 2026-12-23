//! Access only: a permit is not an invocation or a dispatch. The next stage must consume
//! the permit atomically with this state. Identity and state availability are boundary facts.
use crate::{Allocation, Context, Evidence, Result, State, Transition, decision, pending, schemas};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{borrow::Cow, cell::OnceCell, collections::BTreeSet};

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Identity {
    None,
    Object {
        id: String,
        #[serde(default)]
        client: Option<Client>,
    },
    Unreadable,
}

/// Attribution, never a grant. Kept only inside record and invocation values.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Client {
    pub id: String,
    pub name: String,
}
impl Identity {
    pub fn is_current(&self, state: &State) -> bool {
        established(state, self).is_ok()
    }
    pub(crate) fn record_client(&self, state: &State, data: &mut Value) {
        if self.is_current(state)
            && let Self::Object {
                client: Some(client),
                ..
            } = self
        {
            data["client"] = json!(client);
        } else {
            // An explicit absence prevents a repeat inheriting the earlier caller's client.
            // The recorder removes this transient null before writing the record.
            data["client"] = Value::Null;
        }
    }
}

/// PND-013 and PND-014: the value of an Interface's `signInReturn`. Only PND-013's
/// checks read it, and its `Debug` form withholds it.
#[derive(Clone, Deserialize)]
#[serde(transparent)]
pub struct SignInReturn(pub Value);

impl std::fmt::Debug for SignInReturn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SignInReturn(withheld)")
    }
}

/// Its arguments, capabilities and sign-in values can carry a private value, such as a
/// refused `set-secret.v1` request's. Its `Debug` form withholds them, as `SignInReturn`'s
/// does.
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AccessRequest {
    pub identity: Identity,
    pub tool: String,
    pub arguments: Value,
    #[serde(default)]
    pub serving: Option<String>,
    #[serde(default = "yes")]
    pub readable: bool,
    #[serde(default = "yes")]
    pub authority_readable: bool,
    #[serde(default, rename = "clientCapabilities")]
    pub client_capabilities: Option<Value>,
    #[serde(default, rename = "signInLogin")]
    pub sign_in_login: Option<Value>,
    #[serde(default, rename = "signInReturn")]
    pub sign_in_return: Option<SignInReturn>,
}

impl std::fmt::Debug for AccessRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Naming every field makes a new one choose whether it is shown.
        let Self {
            identity,
            tool,
            arguments: _,
            serving,
            readable,
            authority_readable,
            client_capabilities: _,
            sign_in_login: _,
            sign_in_return: _,
        } = self;
        f.debug_struct("AccessRequest")
            .field("identity", identity)
            .field("tool", tool)
            .field("serving", serving)
            .field("readable", readable)
            .field("authority_readable", authority_readable)
            .finish_non_exhaustive()
    }
}
fn yes() -> bool {
    true
}
pub(crate) fn id(value: &Value) -> &Value {
    value.get("id").unwrap_or(value)
}
/// LIF-040 / ACC-053: a kept identity never resolves through a reused name.
pub(crate) fn object_by_id<'a>(state: &'a State, reference: &Value) -> Option<&'a Value> {
    state.objects.iter().find(|o| o["id"] == *id(reference))
}
pub(crate) fn object<'a>(state: &'a State, reference: &Value) -> Option<&'a Value> {
    object_in(&state.objects, reference)
}
/// Do not turn an invalid reference into a valid one by dropping extra fields.
pub(crate) fn reference_fields(reference: &Value) -> bool {
    reference.as_object().is_none_or(|fields| {
        fields
            .keys()
            .all(|key| matches!(key.as_str(), "name" | "kind" | "id"))
            && !(fields.contains_key("name") && fields.contains_key("id"))
    })
}
fn object_in<'a>(objects: &'a [Value], reference: &Value) -> Option<&'a Value> {
    if !reference_fields(reference) {
        return None;
    }
    objects.iter().find(|o| {
        o["id"] == *id(reference)
            || reference.as_str().is_some_and(|s| o["name"] == s)
            || reference.get("name").is_some_and(|n| o["name"] == *n)
                && reference.get("kind").is_none_or(|k| o["kind"] == *k)
    })
}
// OBJ-006: a bare name means the kind fixed by the governing reference schema.
pub(crate) fn fixed_object<'a>(
    state: &'a State,
    reference: &Value,
    kind: &str,
) -> Option<&'a Value> {
    if let Some(name) = reference.as_str() {
        object(state, &json!({"kind":kind,"name":name}))
    } else {
        object(state, reference)
    }
}

/// A fixed expiry is exclusive. An unreadable limit is never indefinite.
pub fn unexpired(path: &Value, at: &str) -> bool {
    let Some(limit) = path.get("expires") else {
        return true;
    };
    let parse = chrono::DateTime::parse_from_rfc3339;
    matches!((parse(at),limit.as_str().map(parse)),(Ok(now),Some(Ok(end))) if now<end)
}

/// IFC-016. Resolve the dispatch grant by identity even if another path now
/// publishes the same tool. A read bypasses only the rate limit.
pub fn continuation<'s>(
    state: &'s State,
    ctx: &Context,
    interface: &str,
    invocation: &Value,
    read: bool,
) -> Result<&'s Value> {
    const CLOSED: &str = "ACC-001: the original grant is no longer open for this operation";
    const MISSING: &str = "ACC-014: the controller cannot enforce this restriction";
    if invocation["sender"] != interface || invocation["caller"] != interface {
        return Err("IFC-016: continue from the initiating Interface".into());
    }
    let grant = object_by_id(state, &invocation["conduit"])
        .filter(|p| {
            open(p)
                && id(&p["consumer"]) == &invocation["sender"]
                && id(&p["target"]) == &invocation["target"]
        })
        .ok_or(CLOSED)?;
    object_by_id(state, &invocation["target"])
        .filter(|o| o["state"] != "retired")
        .ok_or(CLOSED)?;
    let entry = crate::grants::listed(grant)
        .map_err(|_| MISSING)?
        .into_iter()
        .find(|e| invocation["operation"] == e.name)
        .ok_or(CLOSED)?;
    if entry
        .limits
        .and_then(Value::as_object)
        .is_some_and(|m| m.keys().any(|k| !read || k != "rate"))
    {
        return Err(MISSING.into());
    }
    let prefix = format!("{}#", ctx.core_package);
    let filters = requirements(grant).filter(|r| {
        r["requirement"]
            .as_str()
            .is_some_and(|q| !q.starts_with(&prefix))
    });
    if !filters.eq(values(invocation, "filters")) {
        return Err(CLOSED.into());
    }
    Ok(grant)
}

pub(crate) fn open(path: &Value) -> bool {
    path["kind"] == "Conduit" && path["open"] == true && path["state"] == "ready"
}
fn values<'a>(v: &'a Value, key: &str) -> impl Iterator<Item = &'a Value> {
    v.get(key).and_then(Value::as_array).into_iter().flatten()
}
fn requirements(path: &Value) -> impl Iterator<Item = &Value> {
    path["requirements"]
        .as_object()
        .into_iter()
        .flat_map(|m| m.values())
}
pub(crate) fn bound<'a>(path: &'a Value, context: &Context) -> Option<&'a Value> {
    requirements(path).find(|r| r["requirement"] == context.qualified("bound.v1"))
}
pub(crate) fn covers(b: &Value, target: &Value) -> bool {
    values(&b["arguments"], "targets").any(|v| id(v) == &target["id"])
        || values(&b["arguments"], "pools").any(|v| {
            target["kind"] == "Pool" && id(v) == &target["id"]
                || target["kind"] == "Resource" && id(v) == id(&target["owner"])
        })
}
/// ACC-029 / ACC-030 / ACC-053: a bound is narrower when its Pools, targets and operations all
/// lie within the earlier bound's. A kept identity never resolves through a reused name, and a
/// target that has gone is judged from the kept kind and ownership (keep_bound_targets).
pub(crate) fn subset(new: &Value, old: &Value, state: &State) -> bool {
    values(&new["arguments"], "pools")
        .all(|p| values(&old["arguments"], "pools").any(|v| id(v) == id(p)))
        && values(&new["arguments"], "targets").all(|v| {
            values(&old["arguments"], "targets").any(|target| id(target) == id(v))
                || state
                    .bound_targets
                    .get(id(v).as_str().unwrap_or(""))
                    .or_else(|| object_by_id(state, v))
                    .is_some_and(|o| covers(old, o))
        })
        && values(&new["arguments"], "operations")
            .all(|op| values(&old["arguments"], "operations").any(|v| v == op))
}
/// The same rule on a publication view: a live target is read through the normalized view
/// (ACC-029), by ID only.
fn subset_in_view(
    new: &Value,
    old: &Value,
    view: &PublicationView<'_>,
    state: &State,
) -> Result<bool> {
    if !values(&new["arguments"], "pools")
        .all(|p| values(&old["arguments"], "pools").any(|v| id(v) == id(p)))
    {
        return Ok(false);
    }
    for v in values(&new["arguments"], "targets") {
        if values(&old["arguments"], "targets").any(|target| id(target) == id(v)) {
            continue;
        }
        let covered = match state.bound_targets.get(id(v).as_str().unwrap_or("")) {
            Some(kept) => covers(old, kept),
            None => view
                .find(|o| o["id"] == *id(v))?
                .is_some_and(|o| covers(old, o)),
        };
        if !covered {
            return Ok(false);
        }
    }
    Ok(values(&new["arguments"], "operations")
        .all(|op| values(&old["arguments"], "operations").any(|v| v == op)))
}

/// ACC-029 / ACC-053 / ACC-055: keep bound target kind and ownership independently of objects,
/// tombstones and records, since all three may disappear before a lift or reconciliation.
pub(crate) fn keep_bound_targets(state: &mut State, context: &Context) {
    let targets: Vec<_> = state
        .objects
        .iter()
        .filter_map(|o| bound(o, context))
        .flat_map(|b| values(&b["arguments"], "targets"))
        .filter_map(|r| object_by_id(state, r))
        .filter(|o| o["kind"] == "Resource" || o["kind"] == "Pool")
        .map(|o| {
            let mut target = json!({"kind":o["kind"],"id":o["id"]});
            if o["kind"] == "Resource" {
                target["owner"] = o["owner"].clone();
            }
            (o["id"].as_str().unwrap().to_owned(), target)
        })
        .collect();
    for (id, target) in targets {
        state.bound_targets.entry(id).or_insert(target);
    }
}

/// IFC-012/IFC-033: a call-local, objects-only publication view. Unread objects
/// are never normalized; templates borrow their unchanged stored representation.
pub struct PublicationView<'a> {
    pub(crate) admitted_clients: bool,
    instances: &'a crate::instances::History,
    objects: &'a [Value],
    context: &'a Context,
    normalized: Vec<OnceCell<Result<Cow<'a, Value>>>>,
}
impl<'a> PublicationView<'a> {
    pub fn new(state: &'a State, context: &'a Context) -> Self {
        // IFC-033: no records, invocations, snapshots or package files enter the view.
        Self {
            admitted_clients: matches!(state.trust, crate::authority::Trust::Active(_)),
            instances: &state.instances,
            objects: &state.objects,
            context,
            normalized: (0..state.objects.len()).map(|_| OnceCell::new()).collect(),
        }
    }
    fn at(&self, index: usize) -> Result<&Value> {
        // IFC-033: normalize a looked-up object at most once, including a failed lookup.
        self.normalized[index]
            .get_or_init(|| {
                let object = &self.objects[index];
                if object.get("spec").is_some() {
                    return Ok(Cow::Borrowed(object));
                }
                if object["kind"] == "Conduit" {
                    if ["consumer", "target"]
                        .iter()
                        .all(|key| object.get(key).is_some_and(|v| id(v) == v))
                        && object.get("local_name").is_some()
                    {
                        return Ok(Cow::Borrowed(object));
                    }
                    let mut o = object.clone();
                    for key in ["consumer", "target"] {
                        o[key] = id(&o[key]).clone();
                    }
                    o["local_name"] = o
                        .get("local_name")
                        .cloned()
                        .or_else(|| o["nested"].get("name").cloned())
                        .unwrap_or_else(|| o["name"].clone());
                    Ok(Cow::Owned(o))
                } else {
                    let normalized = crate::registration::publication_object(object, self.context)?;
                    Ok(if normalized == *object {
                        Cow::Borrowed(object)
                    } else {
                        Cow::Owned(normalized)
                    })
                }
            })
            .as_ref()
            .map(|o| o.as_ref())
            .map_err(Clone::clone)
    }
    pub fn find(&self, predicate: impl Fn(&Value) -> bool) -> Result<Option<&Value>> {
        // IFC-033: raw ID/name/kind selection does not normalize unrelated objects.
        self.objects
            .iter()
            .position(predicate)
            .map(|i| self.at(i))
            .transpose()
    }
    pub fn object(&self, reference: &Value) -> Result<Option<&Value>> {
        let Some(raw) = object_in(self.objects, reference) else {
            return Ok(None);
        };
        self.find(|o| std::ptr::eq(o, raw))
    }
    pub fn paths<'b>(
        &'b self,
        consumer: &'b Value,
    ) -> impl Iterator<Item = Result<&'b Value>> + 'b {
        // IFC-012: preserve open Conduit order, normalizing only matching paths.
        self.objects
            .iter()
            .enumerate()
            .filter(move |(_, o)| open(o) && id(&o["consumer"]) == consumer)
            .map(|(i, _)| self.at(i))
    }
    pub(crate) fn fixed(&self, reference: &Value, kind: &str) -> Result<Option<&Value>> {
        // ACC-024/OBJ-006: a bare name uses the governing reference kind.
        if let Some(name) = reference.as_str() {
            self.object(&json!({"kind":kind,"name":name}))
        } else {
            self.object(reference)
        }
    }
    pub(crate) fn management(&self, name: &str) -> Result<&Value> {
        // ACC-033: management/root reads use the same normalized objects as publication.
        self.find(|o| o["from"] == self.context.qualified(name))?
            .ok_or_else(|| format!("missing built-in {name}"))
    }
    fn owner(&self, object: &Value) -> Result<Option<&Value>> {
        // ACC-033: resolve the named object's owner in the publication view.
        self.object(&object["owner"])
    }
    fn current_path(&self, consumer: &Value, target: &Value, op: &str) -> Result<bool> {
        // ACC-033: preserve the current open-path scan and retired-target check.
        if target["state"] == "retired" {
            return Ok(false);
        }
        for path in self.paths(consumer) {
            let path = path?;
            if id(&path["target"]) == &target["id"] && crate::grants::includes(path, op) {
                return Ok(true);
            }
        }
        Ok(false)
    }
}
pub(crate) fn established<'a>(
    state: &'a State,
    identity: &Identity,
) -> std::result::Result<&'a Value, (&'static str, &'static str)> {
    match identity {
        Identity::Unreadable => Err(("unavailable", "ACC-037")),
        Identity::None => Err(("refused", "IFC-032")),
        // FLEET-004: no credential or presented server names a Fleet.
        Identity::Object { id: object, client } => state
            .objects
            .iter()
            .find(|o| {
                o["id"] == *object
                    && o.get("spec").is_none()
                    && o["kind"] != "Conduit"
                    && o["kind"] != "Fleet"
                    && match &state.trust {
                        crate::authority::Trust::Founding { .. } => false,
                        crate::authority::Trust::Active(a) if o["kind"] == "Interface" => {
                            o["state"] != "retired"
                                && client.as_ref().is_some_and(|client| {
                                    a.clients.get(&client.id).is_some_and(|c| {
                                        c.interface == *object
                                            && c.name == client.name
                                            && a.client_status(c) == "active"
                                    })
                                })
                        }
                        _ => client.as_ref().is_none_or(|client| {
                            o["kind"] == "Interface"
                                && o["_clients"].as_array().is_some_and(|clients| {
                                    clients.iter().any(|held| held["id"] == client.id)
                                })
                        }),
                    }
            })
            .ok_or(("refused", "IFC-022")),
    }
}
pub(crate) fn tools(
    view: &PublicationView<'_>,
    object: &str,
    context: &Context,
) -> Result<Vec<Value>> {
    // IFC-012/IFC-033: every tool in this list shares one publication view.
    let mut tools = vec![];
    visit_tools(view, object, context, |tool| tools.push(tool.clone()))?;
    tools.sort_by_key(|v| v["name"].as_str().unwrap_or("").to_owned());
    Ok(tools)
}
fn visit_tools(
    view: &PublicationView<'_>,
    object: &str,
    context: &Context,
    mut visit: impl FnMut(&Value),
) -> Result<()> {
    // IFC-033/IFC-038: publication errors also matter when no list must be collected.
    let consumer = json!(object);
    for path in view.paths(&consumer) {
        let path = path?;
        for op in crate::grants::mcp_operations(path)? {
            // CON-036 supplies an internal leg, never a Machine command.
            if (op == context.qualified("register.v1") || op == context.qualified("set-up.v1"))
                && view.object(&path["target"])?.is_some_and(machine_object)
            {
                continue;
            }
            let (published, _) = schemas::publish(
                view,
                object,
                path["id"].as_str().ok_or("missing Conduit ID")?,
                op,
                context,
            )?;
            if let Some(tool) = published.get("tool").filter(|v| !v.is_null()) {
                visit(tool);
            }
        }
    }
    Ok(())
}
pub(crate) fn list(t: &mut Transition, identity: &Identity, context: &Context) -> Result<()> {
    // IFC-012: publish the established consumer's private current list.
    match established(&t.state, identity) {
        Ok(object) => {
            t.reply = json!({"tools":tools(&PublicationView::new(&t.state, context),object["id"].as_str().ok_or("missing object ID")?,context)?, "cacheScope":"private", "capabilities":{"tools":{"listChanged":true}}});
            t.decisions.push(decision(
                "list-current-tools",
                &["IFC-012", "IFC-013", "IFC-033", "IFC-038", "CON-017"],
                &[],
                json!({}),
                vec![],
            ));
        }
        Err((reason, rule)) => {
            let diagnostic = crate::explain::diagnostic(
                &t.state,
                &json!({"operation":"tools/list","arguments":{}}),
                context,
                reason,
                rule,
            )?;
            t.reply = json!({"reason":reason,"diagnostics":[diagnostic]});
            t.decisions.push(decision(
                "reject-tool-list",
                &[rule, "OPS-023"],
                if rule == "ACC-037" { &["DL4"] } else { &[] },
                json!({}),
                vec![],
            ));
        }
    }
    Ok(())
}
/// The shell routes each returned notification to subscribed streams of that consumer.
/// Comparing state, rather than connections or prior calls, keeps the lists private.
pub fn tool_list_changes(before: &State, after: &State, context: &Context) -> Result<Vec<Value>> {
    // IFC-038: preserve the public error while retaining its consumer for differential checks.
    tool_list_changes_attributed(before, after, context).map_err(|(_, error)| error)
}
pub(crate) fn tool_list_changes_attributed(
    before: &State,
    after: &State,
    context: &Context,
) -> std::result::Result<Vec<Value>, (String, String)> {
    // IFC-038: unchanged dependencies imply equal lists, but publication can still fail.
    let consumers: BTreeSet<_> = before
        .objects
        .iter()
        .chain(&after.objects)
        .filter(|o| o["kind"] == "Conduit")
        .filter_map(|o| id(&o["consumer"]).as_str())
        .collect();
    let before_view = PublicationView::new(before, context);
    let after_view = PublicationView::new(after, context);
    let mut changes = vec![];
    for consumer in consumers {
        let old = list_dependencies(before, consumer);
        let new = list_dependencies(after, consumer);
        let changed = if old.is_some() && old == new {
            // IFC-033/IFC-038: validate once without collecting, cloning or sorting a list.
            visit_tools(&before_view, consumer, context, |_| {})
                .map_err(|error| (consumer.to_owned(), error))?;
            false
        } else {
            tools(&before_view, consumer, context)
                .and_then(|old| tools(&after_view, consumer, context).map(|new| old != new))
                .map_err(|error| (consumer.to_owned(), error))?
        };
        if changed {
            changes.push(json!({"consumer":consumer,"method":"notifications/tools/list_changed"}));
        }
    }
    Ok(changes)
}
fn list_dependencies<'a>(state: &'a State, consumer: &str) -> Option<Vec<(&'a Value, &'a Value)>> {
    // IFC-038: a missing target deliberately falls back to publication's original error.
    state
        .objects
        .iter()
        .filter(|o| open(o) && id(&o["consumer"]) == consumer)
        .map(|p| {
            state
                .objects
                .iter()
                .find(|o| o["id"] == *id(&p["target"]))
                .map(|target| (p, target))
        })
        .collect()
}

pub(crate) struct Verdict {
    pub(crate) reason: Option<&'static str>,
    pub(crate) rules: Vec<&'static str>,
    pub(crate) restriction: Option<Value>,
    pub(crate) route: Value,
    pub(crate) independent_schema_failures: Vec<String>,
    pub(crate) registration_location: Option<String>,
}
impl Verdict {
    fn reason(reason: &'static str, rule: &'static str) -> Self {
        Self {
            reason: Some(reason),
            rules: vec![rule],
            restriction: None,
            route: Value::Null,
            independent_schema_failures: Vec::new(),
            registration_location: None,
        }
    }
    fn restriction(reason: &'static str, rule: &'static str, r: &Value) -> Self {
        let mut v = Self::reason(reason, rule);
        v.restriction = Some(json!({"requirement":r["requirement"],"arguments":r["arguments"]}));
        v
    }
}

pub(crate) fn sectioned_wire_items(arguments: &Value) -> impl Iterator<Item = usize> + '_ {
    values(arguments, "documents")
        .enumerate()
        .filter_map(|(index, item)| {
            let keys = item.as_object()?;
            let sections = [
                "fleet",
                "pool",
                "templates",
                "interfaces",
                "agents",
                "resources",
                "pools",
                "conduits",
            ];
            (!keys.contains_key("kind")
                && !keys.contains_key("metadata")
                && !keys.contains_key("spec")
                && sections.iter().any(|section| keys.contains_key(*section)))
            .then_some(index)
        })
}
pub(crate) fn management<'a>(state: &'a State, name: &str, context: &Context) -> Result<&'a Value> {
    state
        .objects
        .iter()
        .find(|o| o["from"] == context.qualified(name))
        .ok_or_else(|| format!("missing built-in {name}"))
}
fn owner<'a>(state: &'a State, resource: &Value) -> Option<&'a Value> {
    object(state, &resource["owner"])
}
pub(crate) fn current_path(state: &State, consumer: &Value, target: &Value, op: &str) -> bool {
    has_current_path(state, consumer, target, op, |_| true)
}
fn has_current_path(
    state: &State,
    consumer: &Value,
    target: &Value,
    op: &str,
    accepts: impl Fn(&Value) -> bool,
) -> bool {
    target["state"] != "retired"
        && state.objects.iter().any(|p| {
            open(p)
                && id(&p["consumer"]) == consumer
                && id(&p["target"]) == &target["id"]
                && crate::grants::includes(p, op)
                && crate::grants::restriction(p, op).is_none()
                && accepts(p)
        })
}
/// CLT-009. At the change, check the same resolved management grant
/// against the current object graph, including nested endpoint references.
pub fn current_management_grant(
    state: &State,
    interface: &str,
    grant: &str,
    operation: &str,
) -> bool {
    let core = crate::grants::CORE;
    let management = format!("{core}#management");
    let qualified = format!("{core}#{operation}");
    state
        .objects
        .iter()
        .find(|o| o["from"] == management && o["first_start"] == true)
        .is_some_and(|target| {
            has_current_path(state, &json!(interface), target, &qualified, |p| {
                p["id"] == grant
            })
        })
}

/// OPS-036: package visibility requires inspect.v1 on management itself, independently
/// of the Pool authority needed to inspect the management Resource as an object.
pub(crate) fn may_inspect_packages(
    state: &State,
    actor: &Value,
    context: &Context,
) -> Result<bool> {
    Ok(current_path(
        state,
        actor,
        management(state, "management", context)?,
        &context.qualified("inspect.v1"),
    ))
}
fn machine_object(item: &Value) -> bool {
    item["kind"] == "Machine" && item.get("spec").is_none()
}
/// OPS-036 / ACC-033: listing never supplies inspection authority of its own.
pub(crate) fn may_inspect(
    state: &State,
    actor: &Value,
    item: &Value,
    context: &Context,
) -> Result<bool> {
    Ok(current_path(
        state,
        actor,
        inspection_route(state, item, context)?,
        &context.qualified("inspect.v1"),
    ) || (machine_object(item)
        && current_path(state, actor, item, &context.qualified("inspect.v1"))))
}
pub(crate) fn may_inspect_at(
    state: &State,
    actor: &Value,
    item: &Value,
    ctx: &Context,
    at: &str,
) -> Result<bool> {
    let through = |target: &Value| {
        has_current_path(state, actor, target, &ctx.qualified("inspect.v1"), |p| {
            unexpired(p, at)
        })
    };
    Ok(through(inspection_route(state, item, ctx)?) || (machine_object(item) && through(item)))
}

pub(crate) fn inspection_route<'a>(
    state: &'a State,
    item: &Value,
    context: &Context,
) -> Result<&'a Value> {
    let management = management(state, "management", context)?;
    Ok(
        if item.get("spec").is_none() && ["Resource", "Agent"].iter().any(|k| item["kind"] == *k) {
            owner(state, item)
                .filter(|o| o["state"] != "retired")
                .unwrap_or(management)
        } else {
            management
        },
    )
}

pub(crate) fn action_inspection_target<'a>(
    state: &'a State,
    action: &Value,
    context: &Context,
) -> Result<&'a Value> {
    if action["kind"] == "notice" {
        if let Some(resource) =
            pending::login_notice_resource(state, action).and_then(|id| object_by_id(state, id))
        {
            return Ok(&inspection_route(state, resource, context)?["id"]);
        }
        let fleet = pending::notice_fleet(state, action)
            .and_then(|id| object_by_id(state, id))
            .filter(|fleet| fleet["state"] != "retired");
        let target = match fleet {
            Some(fleet) => fleet,
            None => management(state, "management", context)?,
        };
        return Ok(&target["id"]);
    }
    let subject_id = &action["subject"][0]["id"];
    let subject = subject_id
        .as_str()
        .and_then(|_| object_by_id(state, subject_id));
    let target = match subject {
        Some(subject) => inspection_route(state, subject, context)?,
        None => management(state, "management", context)?,
    };
    Ok(&target["id"])
}
/// ACC-056: inspection for refusal disclosure must have an unfiltered path.
pub(crate) fn may_inspect_unfiltered(
    state: &State,
    actor: &Value,
    item: &Value,
    context: &Context,
) -> Result<bool> {
    Ok(unfiltered_inspection_path(
        state,
        actor,
        inspection_route(state, item, context)?,
        context,
    ) || (machine_object(item) && unfiltered_inspection_path(state, actor, item, context)))
}
pub(crate) fn may_inspect_missing(state: &State, actor: &Value, context: &Context) -> Result<bool> {
    Ok(unfiltered_inspection_path(
        state,
        actor,
        management(state, "management", context)?,
        context,
    ))
}
fn unfiltered_inspection_path(
    state: &State,
    actor: &Value,
    target: &Value,
    context: &Context,
) -> bool {
    let core_prefix = format!("{}#", context.core_package);
    has_current_path(
        state,
        actor,
        target,
        &context.qualified("inspect.v1"),
        |p| {
            !requirements(p).any(|r| {
                r["requirement"]
                    .as_str()
                    .is_some_and(|q| !q.starts_with(&core_prefix))
            })
        },
    )
}
/// First matching row of ACC-033. Unknown named objects are diagnosed only after access.
pub(crate) fn routing<'a>(
    state: &State,
    view: &'a PublicationView<'_>,
    path: &'a Value,
    op: &str,
    args: &Value,
    context: &Context,
) -> Result<(Option<&'a Value>, Option<&'a Value>)> {
    // ACC-033: only reconciliation invocation reads use the transition State.
    let mgmt = view.management("management")?;
    let core_op = op.strip_prefix(&format!("{}#", context.core_package));
    let named = match core_op {
        Some("inspect.v1") if args.get("instance").is_some() => {
            let row = crate::instances::resolve(view.instances, &args["instance"], |key| {
                let Some(o) = view.object(&json!(key))? else {
                    return Ok(false);
                };
                let target = view
                    .owner(o)?
                    .filter(|p| p["state"] != "retired")
                    .unwrap_or(mgmt);
                view.current_path(id(&path["consumer"]), target, op)
            })?;
            match row {
                Ok(row) => view.object(&json!(row.key.object))?,
                Err(_) => None,
            }
        }
        Some("inspect.v1" | "unregister.v1") => view.object(&args["object"])?,
        Some("replace.v1") => view.find(|o| {
            o["kind"] == args["template"]["kind"]
                && o["name"] == args["template"]["metadata"]["name"]
                && o.get("spec").is_some()
        })?,
        Some("set-up.v1" | "retire.v1" | "sign-in.v1") => view.object(&args["object"])?,
        Some("open.v1" | "close.v1") => view.fixed(&args["conduit"], "Conduit")?,
        Some("declare-lost.v1") => view.fixed(&args["machine"], "Machine")?,
        _ => None,
    };
    let route = match core_op {
        Some("list.v1") => view.object(&path["target"])?.filter(|o| {
            o["from"] == context.qualified("management")
                || o["kind"] == "Pool"
                || o["kind"] == "Fleet"
                || machine_object(o)
        }),
        Some(
            "register.v1" | "replace.v1" | "unregister.v1" | "install.v1" | "declare-lost.v1"
            | "purge.v1" | "admit-client.v1" | "remove-client.v1",
        ) => Some(mgmt),
        Some("set-up.v1" | "retire.v1" | "sign-in.v1") => match named {
            Some(o)
                if (o["kind"] == "Resource" || o["kind"] == "Agent") && o.get("spec").is_none() =>
            {
                view.owner(o)?.filter(|p| p["state"] != "retired")
            }
            _ => Some(mgmt),
        },
        Some("inspect.v1") => match named {
            None if args.get("instance").is_some() => view.object(&path["target"])?.filter(|p| {
                matches!(p["kind"].as_str(), Some("Pool" | "Fleet")) || p["id"] == mgmt["id"]
            }),
            Some(o)
                if machine_object(o)
                    && o["state"] != "retired"
                    && id(&path["target"]) == &o["id"] =>
            {
                Some(o)
            }
            Some(o)
                if (o["kind"] == "Resource" || o["kind"] == "Agent") && o.get("spec").is_none() =>
            {
                view.owner(o)?
                    .filter(|p| p["state"] != "retired")
                    .or(Some(mgmt))
            }
            _ => Some(mgmt),
        },
        Some("answer.v1") => match args["action"]
            .as_str()
            .and_then(|id| pending::action_named(state, id, None, context))
        {
            Some(action) => {
                if action["kind"] == "notice"
                    && crate::admission::machine_action(&action)
                    && id(&path["target"]) == &action["subject"][0]["id"]
                {
                    return Ok((view.object(&path["target"])?, named));
                }
                let target = action_inspection_target(state, &action, context)?;
                view.object(&json!({"id":target}))?
            }
            None => None,
        },
        Some("admit-machine.v1" | "refuse-machine.v1") => Some(mgmt),
        Some("open.v1" | "close.v1" | "lift.v1") => Some(view.management("access")?),
        Some("reconcile.v1") => {
            let invocation = state
                .invocations
                .iter()
                .find(|v| v["id"] == args["invocation"]);
            match invocation {
                Some(v) => match view.object(v.get("object").unwrap_or(&v["target"]))? {
                    None => Some(mgmt),
                    Some(_) if v["management"] == true => view
                        .object(&v["target"])?
                        .filter(|p| p["state"] != "retired")
                        .or(Some(mgmt)),
                    Some(o) if o["kind"] == "Resource" || o["kind"] == "Agent" => view
                        .owner(o)?
                        .filter(|p| p["state"] != "retired")
                        .or(Some(mgmt)),
                    _ => Some(mgmt),
                },
                None => Some(mgmt),
            }
        }
        _ => view
            .object(&path["target"])?
            .filter(|o| o["state"] != "retired"),
    };
    Ok((route, named))
}

pub(crate) fn serving_failure<'a>(
    state: &'a State,
    invocation: &'a Value,
) -> Result<Option<&'static str>> {
    let mut cursor = Some(invocation);
    let mut seen = BTreeSet::new();
    while let Some(v) = cursor {
        if !seen.insert(v["id"].to_string()) {
            return Err("cyclic serving chain".into());
        }
        if v["state"] != "in-progress" {
            return Ok(Some("ACC-019"));
        }
        if v["hook"] != true {
            let Some(path) = state
                .objects
                .iter()
                .find(|p| p["id"] == v["conduit"] && open(p))
            else {
                return Ok(Some("ACC-034"));
            };
            if self::object(state, &path["consumer"])
                .is_some_and(|c| c["state"] == "retired" && v["retirement_of"] != c["id"])
            {
                return Ok(Some("ACC-039"));
            }
        }
        cursor = match v.get("serving").and_then(Value::as_str) {
            None => None,
            Some(parent) => Some(
                state
                    .invocations
                    .iter()
                    .find(|v| v["id"] == parent)
                    .ok_or("broken serving chain")?,
            ),
        };
    }
    Ok(None)
}

pub(crate) fn evaluate(
    state: &State,
    view: &PublicationView<'_>,
    request: &AccessRequest,
    context: &Context,
    defer: bool,
) -> Result<Verdict> {
    evaluate_keyed(state, view, request, context, defer, None)
}

pub(crate) fn evaluate_keyed(
    state: &State,
    view: &PublicationView<'_>,
    request: &AccessRequest,
    context: &Context,
    defer: bool,
    key: Option<&str>,
) -> Result<Verdict> {
    if !request.readable {
        return Ok(Verdict::reason("invalid", "OPS-023"));
    }
    // ACC-037 explicitly forbids even reading a named object on this branch.
    if !request.authority_readable {
        return Ok(Verdict::reason("unavailable", "ACC-037"));
    }
    let object = match established(state, &request.identity) {
        Ok(o) => o,
        Err((reason, rule)) => return Ok(Verdict::reason(reason, rule)),
    };
    let mut caller = object["id"].clone();
    let mut filters = vec![];
    if let Some(serving) = &request.serving {
        let Some(invocation) = state.invocations.iter().find(|v| {
            v["id"] == *serving
                && v["target"] == object["id"]
                && v["state"] == "in-progress"
                && v.get("guard_wait").is_none()
        }) else {
            return Ok(Verdict::reason("refused", "IFC-028"));
        };
        caller = invocation["caller"].clone();
        filters.extend(values(invocation, "filters").cloned());
        if let Some(rule) = serving_failure(state, invocation)? {
            return Ok(Verdict::reason("refused", rule));
        }
    } else if object["kind"] != "Agent" && object["kind"] != "Interface" {
        return Ok(Verdict::reason("refused", "IFC-021"));
    }
    if object["state"] == "retired"
        && !request.serving.as_ref().is_some_and(|serving| {
            state
                .invocations
                .iter()
                .any(|v| v["id"] == *serving && v["retirement_of"] == object["id"])
        })
    {
        return Ok(Verdict::reason("refused", "ACC-039"));
    }
    let object = view
        .find(|o| o["id"] == object["id"])?
        .ok_or("missing established object")?;
    let mut selected = None;
    for path in view.paths(&object["id"]) {
        let path = path?;
        let local = path["local_name"].as_str().ok_or("missing local name")?;
        for op in crate::grants::mcp_operations(path)? {
            if op
                .rsplit_once('#')
                .is_some_and(|(_, name)| request.tool == format!("{local}.{name}"))
            {
                selected = Some((path, op));
            }
        }
    }
    let Some((path, op)) = selected else {
        return Ok(Verdict::reason("refused", "ACC-001"));
    };
    let mut verdict = evaluate_path(
        state, view, request, context, object, &caller, filters, path, op, defer, key,
    )?;
    if verdict.route.is_null() {
        verdict.route = json!({"consumer":object["id"],"caller":caller,"conduit":path["id"],"target":path["target"],"operation":op});
    }
    if verdict.rules.contains(&"ACC-014")
        && let Some(blocked) = state
            .objects
            .iter()
            .find(|p| p["id"] == verdict.route["conduit"])
    {
        verdict.route["restriction"] = crate::grants::restriction_names(blocked, op);
    }
    Ok(verdict)
}

// SCH-009/010: a default can supply a map whose children are governed by a
// schema already visited (including a $ref sibling or the other control schema).
// Filling only adds absent properties. Each further pass must reach a deeper map.
fn fill_arguments(supplied: &Value, fill: impl Fn(&Value) -> Result<Value>) -> Result<Value> {
    let mut current = Cow::Borrowed(supplied);
    for _ in 0..=conduit_loader::MAX_DEPTH {
        let next = fill(&current)?;
        if next == *current {
            return Ok(next);
        }
        current = Cow::Owned(next);
    }
    Err("SUB-011: default expansion exceeds DL10 nesting limit".into())
}

pub(crate) struct CompletedArguments<'a> {
    pub(crate) arguments: Value,
    schema: Value,
    template_scope: &'a str,
    narrowings: Vec<(&'a str, &'a Value, &'a Value)>,
}

// OPS-026/037: shutdown must recognize the same arguments that access
// validates and sends to the invocation digest, without deciding access here.
pub(crate) fn complete_arguments<'a>(
    env: &schemas::Environment,
    scope: &str,
    spec: &Value,
    target: &'a Value,
    op: &str,
    supplied: &'a Value,
    context: &Context,
) -> Result<CompletedArguments<'a>> {
    let schema = spec
        .get("inputSchema")
        .cloned()
        .unwrap_or(json!({"type":"object"}));
    let control = crate::revisions::is_control(spec);
    // TPL-011: retain the same supplied inputs and held roots for defaulting
    // and LIF-031. Publication wraps them in allOf for validation only.
    let template_scope = target["template_scope"]
        .as_str()
        .or_else(|| target["contract_scope"].as_str())
        .ok_or("missing target contract scope")?;
    let narrowings: Vec<_> = target["controls"][op]["inputs"]
        .as_object()
        .filter(|_| control)
        .into_iter()
        .flatten()
        .filter_map(|(name, input)| Some((name.as_str(), &input["schema"], supplied.get(name)?)))
        .collect();
    let arguments = fill_arguments(supplied, |current| {
        if !control {
            return env.fill(scope, &schema, current, true, &context.core_package);
        }
        // OPS-026: leave omitted settings alone, even if they have defaults.
        let mut filled = env.fill_control_inputs(scope, &schema, current, &context.core_package)?;
        for &(name, narrowing, _) in &narrowings {
            filled[name] = env.fill(
                template_scope,
                narrowing,
                &filled[name],
                false,
                &context.core_package,
            )?;
        }
        Ok(filled)
    })?;
    Ok(CompletedArguments {
        arguments,
        schema,
        template_scope,
        narrowings,
    })
}

#[allow(clippy::too_many_arguments)]
fn evaluate_path(
    state: &State,
    view: &PublicationView<'_>,
    request: &AccessRequest,
    context: &Context,
    object: &Value,
    caller: &Value,
    mut filters: Vec<Value>,
    path: &Value,
    op: &str,
    defer: bool,
    key: Option<&str>,
) -> Result<Verdict> {
    // ACC-024/ACC-033/ACC-039/ACC-054: objects come from view, invocations from State.
    let target = view
        .object(&path["target"])?
        .ok_or("missing Conduit target")?;

    let (env, scope, contract) = match schemas::operation(target, op, &context.core_package) {
        Ok(c) => c,
        Err(e) if e.starts_with("SCH-015: unresolved") => {
            return Ok(Verdict::reason("refused", "ACC-001"));
        }
        Err(e) => return Err(e),
    };
    if (contract["spec"]["startsModelWork"] == true
        && crate::assignment::worker(state, &target["id"])
        || path.get("assignment").is_some())
        && (path.get("assignment").is_none()
            || op != crate::assignment::TURN
            || request.serving.is_some()
            || object["kind"] != "Interface"
            || !matches!(
                &request.identity,
                Identity::Object {
                    client: Some(_),
                    ..
                }
            ))
    {
        return Ok(Verdict::reason("refused", "ACC-001"));
    }
    let (publication, publication_decision) = schemas::publish(
        view,
        object["id"].as_str().ok_or("missing object ID")?,
        path["id"].as_str().ok_or("missing Conduit ID")?,
        op,
        context,
    )?;
    if matches!(
        publication_decision.action.as_str(),
        "omit-unavailable-tool" | "omit-missing-contract"
    ) {
        return Ok(Verdict::reason("refused", "ACC-001"));
    }
    let root = view.management("root")?;
    if crate::admission::handles(op, context)
        && (contract["spec"]["reservedToRoot"] != true || *caller != root["id"])
        || contract["spec"]["reservedToRoot"] == true
            && (object["id"] != root["id"] || request.serving.is_some())
    {
        return Ok(Verdict::reason("refused", "ACC-032"));
    }
    let registration = op == context.qualified("register.v1");
    let proposing = op == context.qualified(crate::proposals::PROPOSE);
    let deciding = op == context.qualified(crate::proposals::APPROVE);
    if proposing || deciding {
        if request.serving.is_some()
            || object["id"] != *caller
            || !(object["kind"] == "Interface" || proposing && object["kind"] == "Agent")
        {
            return Ok(Verdict::reason(
                "refused",
                if proposing { "PRP-002" } else { "PRP-004" },
            ));
        }
        if !crate::proposals::permits_route(
            object,
            target,
            root,
            view.management("management")?,
            &request.arguments,
        ) {
            return Ok(Verdict::reason("refused", "ACC-033"));
        }
        if deciding && state.trust.active().is_err() {
            return Ok(Verdict::reason("refused", "PRP-004"));
        }
        if !crate::proposals::may_edit(state, &request.arguments, object, path) {
            return Ok(Verdict::reason("refused", "PRP-002"));
        }
    }
    // ACC-057 precedes owner authority and validity.
    if object["id"] != root["id"] || request.serving.is_some() {
        if registration {
            let documents = request.arguments["documents"]
                .as_array()
                .map_or(&[][..], Vec::as_slice);
            if let Some(subject) = crate::registration::restricted_submission(
                state,
                documents,
                request.arguments.get("manifest"),
                &state.preinstalled_snapshots,
                context,
            ) {
                let mut verdict = Verdict::reason("refused", "ACC-057");
                if subject.value_resource {
                    verdict.registration_location = Some(subject.wire_location());
                }
                return Ok(verdict);
            }
        }
        if registration
            && request.arguments["template"]["kind"] == "Agent"
            && request.arguments["template"].get("from").is_some()
        {
            return Ok(Verdict::reason("refused", "ACC-057"));
        }
    }
    if op == context.qualified("install.v1")
        && request.arguments.get("confirmClientIds").is_some()
        && (object["id"] != root["id"] || request.serving.is_some())
    {
        return Ok(Verdict::reason("refused", "LGN-012"));
    }
    if op == context.qualified("set-secret.v1") {
        return Ok(Verdict::reason("refused", "SEC-026"));
    }
    if op == context.qualified("get-secret.v1") {
        return Ok(Verdict::reason("refused", "SEC-007"));
    }
    if op == context.qualified("answer.v1")
        && !pending::may_answer(
            state,
            object,
            request.serving.as_deref(),
            &request.arguments["action"],
            context,
        )
    {
        return Ok(Verdict::reason("refused", "PND-009"));
    }
    if op == context.qualified("answer.v1")
        && object["id"] != root["id"]
        && let Some(action) = pending::action_for_answer(
            state,
            object,
            request.serving.as_deref(),
            &request.arguments["action"],
            context,
        )
        && pending::login_notice_resource(state, &action).is_some()
    {
        let mut verdict = Verdict::reason("refused", "PND-009");
        verdict.route = json!({"consumer":object["id"],"caller":caller,"conduit":path["id"],"target":path["target"],"operation":op,"rootLoginNotice":true});
        return Ok(verdict);
    }
    let sign_in = op == context.qualified("sign-in.v1");
    // ACC-056 puts caller eligibility before ACC-033 routing.
    if sign_in && (request.serving.is_some() || object["kind"] != "Interface") {
        return Ok(Verdict::reason("refused", "LGN-004"));
    }
    // OPS-009: decide a non-dispatch repeat against the original
    // authorizing target. Never consult a successor to authorize it.
    // Publication, the current grant and disclosure checks still apply.
    let removal_repeat = (op == context.qualified("retire.v1")
        || op == context.qualified("unregister.v1"))
        && key.is_some_and(|key| {
            state.invocations.iter().any(|v| {
                v["key"] == key
                    && v["sender"] == object["id"]
                    && v["caller"] == *caller
                    && v["target"] == target["id"]
                    && v["operation"] == op
                    && v["arguments"] == request.arguments
                    && (v["state"] == "succeeded"
                        || v["state"] == "in-progress"
                        || v["state"] == "unknown" && contract["spec"]["deduplicates"] != true)
            })
        });
    let (route, named) = if removal_repeat {
        (Some(target), None)
    } else {
        routing(state, view, path, op, &request.arguments, context)?
    };
    if route.is_none_or(|r| r["id"] != path["target"]) {
        return Ok(Verdict::reason("refused", "ACC-033"));
    }
    // ACC-033 row 16, LGN-004: an Interface on its own behalf; a Resource is root's.
    if sign_in
        && object["id"] != root["id"]
        && (named.is_none_or(|o| o["kind"] != "Agent")
            || !state.objects.iter().any(|conduit| {
                id(&conduit["target"]) == &target["id"]
                    && crate::inventory::is_scope_conduit(object, conduit, state, context)
            }))
    {
        return Ok(Verdict::reason("refused", "ACC-033"));
    }
    let mut blocked_leg = None;
    if registration {
        for doc in values(&request.arguments, "documents").filter(|d| {
            (d["kind"] == "Resource" || d["kind"] == "Agent") && d.get("from").is_some()
        }) {
            let family = if doc["kind"] == "Agent" {
                "Fleet"
            } else {
                "Pool"
            };
            if let Some(pool) = view
                .fixed(&doc["owner"], family)?
                .filter(|p| p["kind"] == family && p["state"] != "retired")
            {
                if view.current_path(&object["id"], pool, op)? {
                    blocked_leg = blocked_leg
                        .or_else(|| crate::grants::blocked(state, &object["id"], &pool["id"], op));
                    continue;
                }
                return Ok(Verdict::reason("refused", "ACC-033"));
            }
        }
        // ACC-056 group 4: check all Pool owners before any placement.
        for reference in crate::registration::early_placements(
            request.arguments["documents"]
                .as_array()
                .map_or(&[][..], Vec::as_slice),
        ) {
            if let Some(machine) = view.fixed(reference, "Machine")?
                && machine_object(machine)
                && machine["state"] != "retired"
            {
                if view.current_path(&object["id"], machine, op)? {
                    continue;
                }
                let mut verdict = Verdict::reason("refused", "CON-036");
                verdict.route = json!({"consumer":object["id"],"caller":caller,"conduit":path["id"],"target":path["target"],"operation":op,"deniedMachine":machine["name"]});
                return Ok(verdict);
            }
        }
    }
    if let Some(p) = blocked_leg {
        let mut verdict = Verdict::reason("unavailable", "ACC-014");
        verdict.route = json!({"consumer":object["id"],"caller":caller,"conduit":p["id"],"target":p["target"],"operation":op});
        return Ok(verdict);
    }
    let opening = op == context.qualified("open.v1");
    let closing = op == context.qualified("close.v1");
    if let Some(conduit) = named.filter(|_| opening || closing) {
        let access_target = id(&conduit["target"]) == &view.management("access")?["id"];
        let old = bound(path, context);
        let new = bound(conduit, context);
        // Compare the named operations before disclosing validity. The
        // caller's bound precedes both root and secret restrictions.
        let subject = crate::grants::entries(conduit)?;
        let allowed = if old.is_some() && conduit["protocol"] != "mcp" {
            false
        } else if access_target {
            (match (new, old) {
                (_, None) => true,
                (None, Some(_)) => false,
                (Some(new), Some(old)) => subset_in_view(new, old, view, state)?,
            }) && (!opening && old.is_none()
                || subject
                    .iter()
                    .all(|entry| crate::grants::includes(path, entry.name)))
        } else {
            match old {
                None => true,
                Some(b) => {
                    view.object(&conduit["target"])?
                        .is_some_and(|t| covers(b, t))
                        && subject.iter().all(|entry| {
                            values(&b["arguments"], "operations").any(|v| v == entry.name)
                        })
                }
            }
        };
        if !allowed {
            return Ok(match old {
                Some(b) => Verdict::restriction(
                    "refused",
                    if access_target { "ACC-030" } else { "ACC-029" },
                    b,
                ),
                None => Verdict::reason("refused", "ACC-030"),
            });
        }
    }
    // ACC-053 and ACC-055 are access decisions, before any outcome/conflict disclosure.
    if op == context.qualified("lift.v1") {
        let stone = request.arguments["id"]
            .as_str()
            .and_then(|id| state.tombstones.get(id));
        if stone.is_none_or(|stone| !crate::inventory::covered(state, path, stone, context, false))
            && bound(path, context).is_some()
        {
            return Ok(Verdict::restriction(
                "refused",
                "ACC-053",
                bound(path, context).unwrap(),
            ));
        }
    }
    if op == context.qualified("reconcile.v1") && object["id"] != root["id"] {
        let invocation = state
            .invocations
            .iter()
            .find(|v| v["id"] == request.arguments["invocation"]);
        let allowed = if target["from"] == context.qualified("access")
            && bound(path, context).is_some()
        {
            invocation.is_some_and(|v| {
                let held = if v["operation"] == context.qualified("lift.v1") {
                    v.get("lifted_tombstone").or_else(|| v["arguments"]["id"].as_str().and_then(|id| state.tombstones.get(id))).cloned()
                } else {
                    v.get("access_subject").cloned().or_else(|| self::object(state, &v["arguments"]["conduit"]).map(|o| json!({"object":{"kind":"Conduit"},"target":crate::inventory::object(self::object(state,&o["target"]).unwrap_or(&Value::Null)),"operations":o["operations"],"protocol":o["protocol"],"bound":bound(o, context)})))
                };
                held.is_some_and(|stone| crate::inventory::covered(state,path,&stone,context,v["operation"] == context.qualified("open.v1")))
            })
        } else if target["kind"] == "Pool" || target["kind"] == "Fleet" {
            invocation.is_some_and(|v| {
                v["sender"] == object["id"]
                    || target["kind"] == "Fleet"
                        && (v["sender"] == target["id"]
                            // LIF-040 / ACC-055: a sender is matched by its kept ID only, never
                            // through a name that a later object may reuse.
                            || object_by_id(state, &v["sender"]).is_some_and(|sender| {
                                sender["kind"] == "Agent" && id(&sender["owner"]) == &target["id"]
                            }))
            })
        } else {
            true
        };
        if !allowed {
            return Ok(match bound(path, context) {
                Some(b) if target["from"] == context.qualified("access") => {
                    Verdict::restriction("refused", "ACC-055", b)
                }
                _ => Verdict::reason("refused", "ACC-055"),
            });
        }
    }
    if registration {
        // ACC-054 / SEC-008 / OPS-023: decide authority before validating any document.
        // An onward request, including one whose sender is root, is not root's own act.
        if (object["id"] != root["id"] || request.serving.is_some())
            && values(&request.arguments, "documents")
                .any(|doc| crate::registration::root_consumed(state, doc, root))
        {
            return Ok(Verdict::reason("refused", "ACC-054"));
        }
    }
    let root_own = object["id"] == root["id"] && request.serving.is_none();
    let restriction = if registration {
        crate::registration::reserved_submission(
            state,
            request.arguments["documents"]
                .as_array()
                .map_or(&[][..], Vec::as_slice),
            request.arguments.get("manifest"),
            crate::packages::catalog_entries(state, state.preinstalled_snapshots.clone()),
            context,
            root_own,
        )
    } else {
        None
    };
    if let Some(restriction) = restriction {
        let mut verdict = Verdict::reason("refused", restriction.rule);
        verdict.registration_location = Some(restriction.location());
        return Ok(verdict);
    }
    if named.is_some_and(|o| {
        o["first_start"] == true
            && (["retire.v1", "unregister.v1"]
                .iter()
                .any(|name| op == context.qualified(name))
                || op == context.qualified("declare-lost.v1") && o["kind"] == "Machine")
    }) {
        return Ok(Verdict::reason("refused", "LIF-034"));
    }
    // OPS-023: after caller, route and first-start protection, before validity or conflict.
    if op == context.qualified("unregister.v1")
        && named.is_some_and(|o| {
            crate::retirement::data(state, o) == Some(crate::ResourceData::Retained)
        })
    {
        return Ok(Verdict::reason("refused", "LIF-035"));
    }
    if let Some(conduit) = named.filter(|_| opening || closing) {
        // ACC-024 follows ordinary close and bound coverage. The Machine
        // exception needs all of the generated path's provenance, not a name.
        if closing && id(&conduit["consumer"]) == &root["id"] {
            let machine_default = conduit["provenance"]["cause"] == "default"
                && conduit["from"] == context.qualified("root-machine")
                && view.object(&conduit["target"])?.is_some_and(machine_object);
            if object["id"] != root["id"]
                || request.serving.is_some()
                || (crate::inventory::controller_made(conduit, context) && !machine_default)
            {
                return Ok(Verdict::reason("refused", "ACC-024"));
            }
        }
        if opening {
            // ACC-054 / SEC-008: an onward request is never root's own act.
            if id(&conduit["consumer"]) == &root["id"]
                && (object["id"] != root["id"] || request.serving.is_some())
            {
                return Ok(Verdict::reason("refused", "ACC-054"));
            }
            for entry in crate::grants::entries(conduit)? {
                if entry.name == context.qualified("set-secret.v1") {
                    return Ok(Verdict::reason("refused", "SEC-026"));
                }
                if entry.name == context.qualified("get-secret.v1")
                    && (object["id"] != root["id"]
                        || request.serving.is_some()
                        || view
                            .object(&conduit["consumer"])?
                            .is_none_or(|c| c["kind"] != "Resource"))
                {
                    return Ok(Verdict::reason("refused", "SEC-008"));
                }
            }
            // ACC-056: SEC-008 precedes ACC-032 regardless of operation-list order.
            if crate::grants::entries(conduit)?
                .iter()
                .any(|e| e.name == context.qualified("set-secret.v1"))
            {
                return Ok(Verdict::reason("refused", "SEC-026"));
            }
            let subject = crate::grants::listed_in(conduit, &context.core_package)?;
            if id(&conduit["consumer"]) != &root["id"]
                && view.object(&conduit["target"])?.is_some_and(|target| {
                    subject.iter().map(|e| e.name).any(|operation| {
                        schemas::operation(target, operation, &context.core_package).is_ok_and(
                            |(_, _, contract)| contract["spec"]["reservedToRoot"] == true,
                        )
                    })
                })
            {
                return Ok(Verdict::reason("refused", "ACC-032"));
            }
            if view
                .object(&conduit["consumer"])?
                .is_some_and(|consumer| consumer["kind"] == "Agent")
                && let Some(target) = view.object(&conduit["target"])?
                && let Some(control) = crate::guard::control(target, context)?
                && subject.iter().any(|e| e.name == control["control"])
            {
                let mut verdict = Verdict::reason("refused", "LGN-002");
                verdict.route = json!({"consumer":object["id"],"caller":caller,
                    "conduit":path["id"],"target":path["target"],"operation":op,
                    "guardControl":control,"arguments":request.arguments,"dispatched":false});
                return Ok(verdict);
            }
        }
    }
    if publication["reason"] == "invalid" {
        return Ok(Verdict::reason("invalid", "TPL-013"));
    }
    // An authored replacement cannot move an existing object or change a guest's host.
    // These invalid requests keep the fixed-identity rule even though replace accepts templates.
    if op == context.qualified("replace.v1") {
        let document = &request.arguments["template"];
        if document.get("from").is_some()
            && let Some(old) = state.objects.iter().find(|o| {
                o.get("spec").is_none()
                    && o["kind"] == document["kind"]
                    && o["name"] == document["metadata"]["name"]
            })
        {
            for (key, rule) in [("machine", "MCH-005"), ("host", "MCH-024")] {
                let old_id = old.get(key).map(id);
                let proposed = document.get(key).map(|reference| {
                    let reference = reference
                        .as_str()
                        .map(|name| json!({"kind":"Machine","name":name}))
                        .unwrap_or_else(|| reference.clone());
                    self::object(state, &reference)
                        .map(|o| o["id"].clone())
                        .unwrap_or(reference)
                });
                if old_id != proposed.as_ref() {
                    return Ok(Verdict::reason("invalid", rule));
                }
            }
        }
    }
    let CompletedArguments {
        arguments: args,
        schema,
        template_scope,
        narrowings,
    } = complete_arguments(
        &env,
        &scope,
        &contract["spec"],
        target,
        op,
        &request.arguments,
        context,
    )?;
    let validator = schemas::standalone_validator(&publication["tool"]["inputSchema"], &args)?;
    if !validator.is_valid(&args)? {
        // SCT-001 and SUB-005 distinguish a sectioned document on the framed-only wire.
        if registration || proposing {
            let items: BTreeSet<_> = sectioned_wire_items(&request.arguments).collect();
            if !items.is_empty() {
                let mut verdict = Verdict::reason("invalid", "SUB-005");
                verdict.rules.push("SCT-001");
                // OPS-033 still governs failures outside the rejected sectioned items.
                for error in validator.iter_errors(&args)? {
                    let pointer = error.instance_path().as_str();
                    let sectioned = pointer
                        .strip_prefix("/documents/")
                        .and_then(|path| path.split('/').next())
                        .and_then(|index| index.parse::<usize>().ok())
                        .is_some_and(|index| items.contains(&index));
                    if !sectioned {
                        verdict.independent_schema_failures.push(pointer.into());
                    }
                }
                if !verdict.independent_schema_failures.is_empty() {
                    verdict.independent_schema_failures.sort_unstable();
                    verdict.rules.push("OPS-033");
                }
                return Ok(verdict);
            }
        }
        return Ok(Verdict::reason("invalid", "SCH-001"));
    }
    // LIF-031 applies to the caller's reference input. Authored references inside
    // registration documents are checked separately under OBJ-009.
    if request.serving.is_none()
        && !registration
        && !proposing
        && op != context.qualified("replace.v1")
    {
        let has_id = |scope: &str, schema: &Value, supplied: &Value, filled: &Value| {
            crate::registration::request_has_id(
                &env,
                scope,
                schema,
                supplied,
                filled,
                &context.core_package,
            )
        };
        if has_id(&scope, &schema, &request.arguments, &args)? {
            return Ok(Verdict::reason("invalid", "LIF-031"));
        }
        for (name, narrowing, supplied) in narrowings {
            if has_id(template_scope, narrowing, supplied, &args[name])? {
                return Ok(Verdict::reason("invalid", "LIF-031"));
            }
        }
    }
    if [
        "inspect.v1",
        "set-up.v1",
        "retire.v1",
        "replace.v1",
        "unregister.v1",
        "open.v1",
        "close.v1",
        "declare-lost.v1",
    ]
    .iter()
    .any(|name| op == context.qualified(name))
        && named.is_none()
        && !removal_repeat
        && !(op == context.qualified("inspect.v1") && args.get("instance").is_some())
    {
        // A successful close removes its subject. Only the exact retained
        // repeat may still resolve it, under the current path's whole bound.
        let held = key
            .filter(|_| closing)
            .and_then(|key| {
                state.invocations.iter().find(|v| {
                    v["key"] == key
                        && v["sender"] == object["id"]
                        && v["caller"] == *caller
                        && v["target"] == target["id"]
                        && v["operation"] == op
                        && v["arguments"] == args
                        && v["state"] == "succeeded"
                        && v.get("serving").and_then(Value::as_str) == request.serving.as_deref()
                })
            })
            .and_then(|v| v.get("access_subject"));
        let Some(held) = held else {
            if closing && let Some(b) = bound(path, context) {
                return Ok(Verdict::restriction("refused", "ACC-029", b));
            }
            return Ok(Verdict::reason("invalid", "OPS-029"));
        };
        if let Some(b) = bound(path, context)
            && !crate::inventory::covered(state, path, held, context, false)
        {
            let rule = if held["target"]["id"] == view.management("access")?["id"] {
                "ACC-030"
            } else {
                "ACC-029"
            };
            return Ok(Verdict::restriction("refused", rule, b));
        }
    }
    if registration {
        for d in values(&request.arguments, "documents")
            .filter(|d| d["kind"] == "Resource" && d.get("from").is_some())
        {
            if view
                .fixed(&d["owner"], "Pool")?
                .is_some_and(|p| p["state"] == "retired")
            {
                return Ok(Verdict::reason("invalid", "POOL-004"));
            }
        }
    }
    if (registration || proposing)
        && let Some(index) = values(&request.arguments, "documents").position(|d| {
            crate::PROTECTED_TEMPLATES
                .iter()
                .any(|n| d["from"] == context.qualified(n))
        })
    {
        let mut verdict = Verdict::reason("invalid", "FST-006");
        verdict.registration_location = Some(format!("/documents/{index}/from"));
        return Ok(verdict);
    }
    // CON-024 classifies the operation by its management capability, not its runner.
    let management_verb = context
        .core_environment
        .scopes
        .values()
        .flat_map(|scope| scope.contracts.values())
        .filter(|doc| {
            doc["kind"] == "Capability"
                && [
                    "object-management.v1",
                    "pool-management.v1",
                    "fleet-management.v1",
                    "access-control.v1",
                ]
                .iter()
                .any(|name| doc["metadata"]["name"] == *name)
        })
        .any(|doc| values(&doc["spec"], "operations").any(|operation| operation == op));
    if !defer && target["state"] != "ready" && !management_verb {
        return Ok(Verdict::reason("unavailable", "CON-024"));
    }
    if !defer && !schemas::offered_operation(target, op, &context.core_package)? {
        return Ok(Verdict::reason("unavailable", "NAM-026"));
    }
    // ACC-033 row 0 evaluates kind on each selected member route.
    if !(deciding && crate::proposals::kind_only(path, op))
        && let Some((reason, rule)) = crate::grants::restriction(path, op)
    {
        return Ok(Verdict::reason(reason, rule));
    }
    for filter in &filters {
        if !defer
            && !crate::registration::supports_filter(target, op, &filter["requirement"], context)?
        {
            return Ok(Verdict::restriction("unavailable", "ACC-015", filter));
        }
    }
    filters.extend(
        requirements(path)
            .filter(|r| {
                r["requirement"]
                    .as_str()
                    .is_some_and(|q| !q.starts_with(&format!("{}#", context.core_package)))
            })
            .cloned(),
    );
    Ok(Verdict {
        reason: None,
        rules: vec![
            "ACC-001", "ACC-002", "ACC-003", "ACC-008", "ACC-009", "ACC-016", "ACC-017", "ACC-029",
            "ACC-030", "ACC-033", "ACC-036", "ACC-024", "ACC-053", "ACC-055", "ACC-057", "IFC-012",
            "IFC-020", "IFC-022",
        ],
        restriction: None,
        independent_schema_failures: Vec::new(),
        registration_location: None,
        route: json!({"consumer":object["id"],"caller":caller,"conduit":path["id"],"target":target["id"],"operation":op,"arguments":args,"filters":filters,"restrictionMode":"mediated"}),
    })
}

pub(crate) fn decide(
    t: &mut Transition,
    evidence: &Evidence,
    request: &AccessRequest,
    context: &Context,
) -> Result<()> {
    let mut verdict = evaluate(
        &t.state,
        &PublicationView::new(&t.state, context),
        request,
        context,
        false,
    )?;
    verdict.rules.extend([
        "OPS-023", "IFC-025", "REC-001", "REC-002", "REC-003", "INST-011", "ACC-036",
    ]);
    let reason = verdict.reason;
    let mut refusal_tier = None;
    t.reply = match reason {
        Some(reason) => {
            let mut reply = json!({"reason":reason});
            if let Some(restriction) = &verdict.restriction {
                reply["restriction"] = restriction.clone();
            }
            let explanation = if reason == "refused" {
                let mut route = crate::explain::access_route(&t.state, request, context);
                // An operation that selection found is exact: keep it over the spelling's.
                if verdict.route["operation"].is_string() {
                    route["operation"] = verdict.route["operation"].clone();
                }
                // Keep the verdict's explanation facts on decision-only refusals too.
                for field in ["guardControl", "rootLoginNotice", "deniedMachine"] {
                    if let Some(value) = verdict.route.get(field) {
                        route[field] = value.clone();
                    }
                }
                refusal_tier = Some(crate::explain::tier(&t.state, &route, context)?);
                route
            } else if verdict.rules.contains(&"ACC-014") {
                verdict.route.clone()
            } else {
                json!({"tool":request.tool,"operation":request.tool})
            };
            reply["diagnostics"] = json!([crate::explain::diagnostic(
                &t.state,
                &explanation,
                context,
                reason,
                verdict.rules[0]
            )?]);
            reply
        }
        None => json!({"permitted":true,"request":verdict.route}),
    };
    if !request.readable && established(&t.state, &request.identity).is_err() {
        t.decisions.push(decision(
            "unreadable-unidentified-request",
            &["IFC-036", "REC-001", "OPS-023"],
            &[],
            json!({}),
            vec![],
        ));
        return Ok(());
    }
    let mut data = json!({"tool":request.tool,"permitted":reason.is_none(),"dispatched":false});
    for key in [
        "caller",
        "consumer",
        "conduit",
        "target",
        "operation",
        "restriction",
    ] {
        if let Some(value) = verdict.route.get(key) {
            data[key] = value.clone();
        }
    }
    // OPS-023 can report invalid while ACC-037's condition still forbids resolution.
    if data.get("operation").is_none_or(Value::is_null) {
        data["_resolveOperation"] = json!(request.authority_readable);
    }
    if let Some(serving) = &request.serving {
        data["serving"] = json!(serving);
    }
    if let Some(reason) = reason {
        data["reason"] = json!(reason);
        data["ruleId"] = json!(verdict.rules[0]);
        if let Some(tier) = refusal_tier {
            data["refusalTier"] = json!(tier);
        }
    }
    if let Some(restriction) = verdict.restriction {
        data["restriction"] = restriction;
    }
    if data.get("caller").is_none()
        && let Ok(object) = established(&t.state, &request.identity)
    {
        data["consumer"] = object["id"].clone();
        if request.serving.is_none() {
            data["caller"] = object["id"].clone();
        } else if let Some(parent) = request.serving.as_ref().and_then(|s| {
            t.state
                .invocations
                .iter()
                .find(|v| v["id"] == *s && v["target"] == object["id"])
        }) {
            data["caller"] = parent["caller"].clone();
        }
    }
    request.identity.record_client(&t.state, &mut data);
    if data.get("caller").is_none() {
        data["identity"] = json!(match request.identity {
            Identity::Unreadable => "unreadable",
            _ => "not-established",
        });
    }
    if let Some(arguments) = verdict.route.get("arguments") {
        data["arguments"] = arguments.clone();
    }
    let mut allocation = Allocation {
        evidence,
        cursor: 0,
    };
    for event in if reason.is_some() {
        vec!["access-decision", "request-ended"]
    } else {
        vec!["access-decision"]
    } {
        crate::requests::record(t, &mut allocation, context, event, data.clone())?;
    }
    t.decisions.push(decision(
        "decide-current-access",
        &verdict.rules,
        if reason == Some("unavailable") && verdict.rules.contains(&"ACC-037") {
            &["DL4", "DL8"]
        } else {
            &["DL8"]
        },
        json!({"reason":reason,"permitted":reason.is_none()}),
        vec![],
    ));
    Ok(())
}

#[cfg(test)]
mod notification_tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn pool_key_is_a_sectioned_wire_item() {
        let arguments = json!({"documents": [
            {"apiVersion": "github.com/shrav-k/conduit/v0", "pool": "team"},
            {"apiVersion": "github.com/shrav-k/conduit/v0", "kind": "Pool", "from": "basis"}
        ]});
        assert_eq!(sectioned_wire_items(&arguments).collect::<Vec<_>>(), [0]);
    }

    #[test]
    fn unchanged_dependencies_preserve_publication_error_and_consumer() {
        // IFC-033/IFC-038: an unchanged invalid tool must still fail after an earlier consumer.
        let context = Context {
            builtin: None,
            core_package: "test.core".into(),
            meta_prefix: "test/".into(),
            templates: BTreeMap::new(),
            own_launch_receiver: false,
            credential_enforcer: false,
            record_source: "urn:test".into(),
            core_environment: schemas::Environment {
                scopes: BTreeMap::from([(
                    "core".into(),
                    schemas::Scope {
                        address: "test.core".into(),
                        version: None,
                        manifest: BTreeMap::new(),
                        contracts: BTreeMap::new(),
                        exports: None,
                    },
                )]),
            },
        };
        let state = State {
            objects: vec![
                json!({"kind":"Resource","id":"target"}),
                json!({"kind":"Conduit","id":"first-path","consumer":"a-first",
                    "target":"target","state":"ready","open":true,"protocol":"mcp","operations":[]}),
                json!({"kind":"Conduit","id":"invalid-path","consumer":"b-failing",
                    "target":"target","state":"ready","open":true,
                    "protocol":"mcp","operations":["example.org/list#act.v1"]}),
            ],
            ..State::default()
        };
        let view = PublicationView::new(&state, &context);
        let expected = tools(&view, "b-failing", &context).unwrap_err();
        assert!(expected.starts_with("NAM-014:"));
        assert_eq!(
            tool_list_changes(&state, &state, &context),
            Err(expected.clone())
        );
        assert_eq!(
            tool_list_changes_attributed(&state, &state, &context),
            Err(("b-failing".into(), expected))
        );
    }
}
