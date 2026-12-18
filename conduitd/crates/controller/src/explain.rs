//! IFC-050 / ACC-056: public explanations, with disclosure determined by the sender.
use crate::{Context, Result, State, access, inventory, pending, schemas};
use chrono::{DateTime, FixedOffset};
use serde_json::{Value, json};
use std::cmp::Reverse;

/// Deciding metadata stays independent of the diagnostic's serialized ruleId.
pub(crate) struct Rejection {
    pub reason: &'static str,
    pub rule: String,
    pub diagnostics: Option<Value>,
    pub placement: Option<Box<crate::placement::Check>>,
}
impl Rejection {
    pub(crate) fn new(reason: &'static str, rule: &str) -> Self {
        Self {
            reason,
            rule: rule.into(),
            diagnostics: None,
            placement: None,
        }
    }
}

pub const REFUSAL_CAUSES: &[(&str, &str)] = &[
    (
        "CON-040",
        "Start within the remaining count and before the deadline.",
    ),
    (
        "ACC-061",
        "Choose an end within the granting Conduit's authority.",
    ),
    (
        "PROTO-006",
        "The operation's when: condition does not hold for this request.",
    ),
    (
        "PROTO-008",
        "The question waited past its bound on a session that cannot hold it.",
    ),
    (
        "PROTO-013",
        "Each update a push carries must be readable and under refs/heads/.",
    ),
    (
        "CON-036",
        "Placing on a Machine needs an open Conduit to it listing the operation.",
    ),
    (
        "ACC-001",
        "No open Conduit from the caller to the target as named lists the operation.",
    ),
    (
        "ACC-019",
        "Nothing is dispatched for an invocation that has ended.",
    ),
    (
        "ACC-024",
        "Only root acting for itself may close its own Conduits, except its three first-start declarations and Pool and Fleet defaults, which no request may close.",
    ),
    (
        "ACC-029",
        "The bound does not cover the request; restriction names it.",
    ),
    (
        "ACC-030",
        "Passing on access may not exceed the sender's bound; restriction names it.",
    ),
    (
        "ACC-032",
        "Reserved to root acting on its own behalf: only root's own request is dispatched, and no Conduit whose consumer is not root that lists it is registered or opened. If your task needs it, say so in your reply.",
    ),
    (
        "ACC-033",
        "The request needs the target described by its first fitting row. Tier 1 names it only if the request itself did, otherwise it describes that row without resolving an owner name.",
    ),
    (
        "ACC-034",
        "An onward request cannot proceed after a Conduit in its served chain closes.",
    ),
    (
        "ACC-039",
        "A retired consumer can send only requests of its own retirement; this cause does not reveal whether a named object is retired at tier 1.",
    ),
    (
        "ACC-053",
        "Lifting needs access listing lift and a bound covering the kept IDs and operations.",
    ),
    (
        "ACC-054",
        "Only root on its own behalf opens or registers a Conduit whose consumer is root.",
    ),
    (
        "ACC-055",
        "Reconciliation is limited by the bound or to invocations the holder sent.",
    ),
    (
        "ACC-057",
        "Only root acting for itself registers an Agent, Machine or value Resource.",
    ),
    (
        "LGN-012",
        "Only root may confirm a shared client ID in install.v1's confirmClientIds.",
    ),
    (
        "LGN-002",
        "No Conduit whose consumer is an Agent may be opened listing a login's guard control; an Interface's client tunes the levers.",
    ),
    (
        "CLT-004",
        "This client is frozen. Keep its key and seek a signed thaw (IFC-062).",
    ),
    (
        "CLT-009",
        "Use an Interface authorized to manage this subject.",
    ),
    (
        "CLT-010",
        "Obtain a fresh invitation for this purpose and verify the exact subject.",
    ),
    (
        "PND-017",
        "This client cannot read the requested evidence. No repair is safe to disclose.",
    ),
    (
        "REC-008",
        "Only an active root client may request a full export. Request a scoped export, or use an active root client.",
    ),
    ("SEC-026", "Use the private secret write route as root."),
    (
        "CNF-001",
        "Obtain a current signature for these terms from the required Interface.",
    ),
    (
        "CNF-006",
        "This admission is paused pending root's review. Only root can resume it with resume-approval.v1.",
    ),
    (
        "IFC-021",
        "A Resource makes requests only for an invocation it serves.",
    ),
    (
        "IFC-022",
        "No object was established by the presented proof.",
    ),
    (
        "IFC-026",
        "The implementation refused under the named restriction.",
    ),
    (
        "IFC-028",
        "The sender must serve the named invocation while it is in progress.",
    ),
    ("IFC-032", "No object was established."),
    (
        "LIF-034",
        "First-start objects are protected against retirement and unregistration.",
    ),
    (
        "PND-009",
        "Only an Interface acting on its own behalf may answer an action raised there, with the required Conduit; other consumers may not open a Conduit listing answer.",
    ),
    (
        "LGN-004",
        "Only an Interface acting on its own behalf may sign in with the required Conduit; a scoped Interface signs in only Agents of its scoped Fleets, and Resources remain root's; other consumers may not open a Conduit listing sign-in.",
    ),
    ("SEC-026", "Use the private secret write route as root."),
    (
        "SEC-007",
        "get-secret is never dispatched for an object request; the controller alone reads it.",
    ),
    (
        "SEC-008",
        "Only root on its own behalf opens a secret Conduit, for a Resource consumer.",
    ),
    (
        "SEC-010",
        "The controller reads a secret only through exactly one open Conduit of the object's own that lists it; more than one is open (SEC-007).",
    ),
];

const DISPATCH_RECORD_READ_BACK: &str = "Although the record could be read back, the write reported a failure, so the controller did not dispatch the request.";

pub(crate) fn dispatch_record_read_back(operation: &str, rule: &str) -> Value {
    json!({"ruleId":rule,"level":"error","message":{"text":
        format!("{operation} reports unavailable under {rule}: {DISPATCH_RECORD_READ_BACK}")
    }})
}

pub const REASON_CAUSES: &[(&str, &str)] = &[
    (
        "CON-040",
        "The controller could not establish the time or remaining assignment count. No turn started.",
    ),
    (
        "ACC-061",
        "The assignment deadline must still be in the future when opened.",
    ),
    (
        "IMP-013",
        "Included usage is spent or uncertain and no verifiable spending approval covers this turn. No model work started or remains queued.",
    ),
    (
        "LGN-006",
        "The login has no current allowance at dispatch. No model work started or remains queued.",
    ),
    (
        "ACC-014",
        "The enforcer cannot evaluate a required restriction on this operation.",
    ),
    (
        "PROTO-007",
        "The operation has reached its rate limit for this window.",
    ),
    ("MCH-005", "An object's Machine is fixed for its life."),
    (
        "MCH-009",
        "Setting up an object needs its Machine available: admitted, reachable, connected, on its declared platform, with its host chain available.",
    ),
    (
        "MCH-020",
        "No provider starts programs on that Machine in this version.",
    ),
    (
        "MCH-023",
        "A Machine becomes ready only by admission; it has no setup.",
    ),
    ("MCH-024", "A Machine's host is fixed for its life."),
    (
        "CLT-001",
        "Admission needs a live non-template Interface and a name not already admitted there.",
    ),
    (
        "CLT-003",
        "Removal needs a client admitted under the named Interface.",
    ),
    (
        "REC-007",
        "A request is dispatched only once its record is kept; the controller could not keep it, and keeps it if its store can be written while it runs.",
    ),
    (
        "SEC-016",
        "A secret is read only once the read's record is kept; the controller could not keep it, and keeps it if its store can be written while it runs.",
    ),
    (
        "ACC-015",
        "The implementation must support every carried filter.",
    ),
    (
        "ACC-037",
        "Access state must be established before deciding a request.",
    ),
    (
        "CON-024",
        "A non-management request requires its target to be ready.",
    ),
    ("CON-031", "Opening requires both ends to be live."),
    (
        "FST-006",
        "Protected first-start templates may be instantiated only by the controller.",
    ),
    (
        "IFC-026",
        "An implementation must be available and able to apply the named restriction.",
    ),
    (
        "IFC-036",
        "A request must meet the protocol and extension requirements.",
    ),
    (
        "LIF-009",
        "Replacement requires `nested` to name a declared Conduit whose object is retired or removed.",
    ),
    (
        "LIF-015",
        "Setup and change require an object that is not retired.",
    ),
    ("LIF-017", "Unregistering requires a retired object."),
    (
        "LIF-020",
        "Retiring a Pool or Fleet requires confirmed shutdown of every member.",
    ),
    (
        "LIF-032",
        "Setup and retirement must name an object other than a Conduit.",
    ),
    (
        "LIF-041",
        "Registration and opening must not match a retained tombstone.",
    ),
    (
        "NAM-026",
        "A requested operation must have an available selected implementation.",
    ),
    (
        "OPS-023",
        "A request must be readable before it can be decided.",
    ),
    (
        "LIF-031",
        "Name the template or object by reference; an own-behalf request cannot supply a resolved ID.",
    ),
    ("OPS-029", "A reference must name an object that exists."),
    (
        "OPS-014",
        "Only occurred: true is accepted when reconciling an invocation.",
    ),
    (
        "OPS-030",
        "Reconciliation requires an invocation whose outcome is unknown.",
    ),
    (
        "OPS-032",
        "A repeat must wait until its invocation has ended.",
    ),
    (
        "OPS-033",
        "Request arguments must conform to the operation contract.",
    ),
    (
        "OPS-034",
        "A repeat must be able to return its permitted retained result.",
    ),
    (
        "PKG-024",
        "Installation requires the archive to be available.",
    ),
    (
        "PKG-025",
        "An installed address and version must retain their original content.",
    ),
    (
        "PKG-029",
        "A package address must not be held by a submitted project.",
    ),
    (
        "MCH-006",
        "Retiring or unregistering a Machine requires no object to remain placed on it and no guest to name it as host.",
    ),
    ("POOL-004", "Registration requires a live owning Pool."),
    (
        "LGN-011",
        "Retiring a runtime provider requires no existing object to name it as runtime.",
    ),
    ("REV-002", "A change must name the current revision."),
    ("REV-011", "A change must name a revision."),
    (
        "REV-014",
        "Setup, retirement and change must wait for any dispatched setup, retirement or change to end.",
    ),
    (
        "SCH-001",
        "Schemas may use only keywords allowed by the schema profile.",
    ),
    (
        "SUB-009",
        "Replacing a template requires its current revision and a resolved replacement of the same kind and name.",
    ),
    (
        "TPL-013",
        "A requested control must be listed by the Type and present in the template.",
    ),
    (
        "CON-025",
        "A Conduit may be instantiated only while both ends are live.",
    ),
    (
        "TPL-102",
        "Instantiation requires from to resolve to a template of the same kind.",
    ),
    (
        "LIF-029",
        "Replacing a declared Conduit requires its previous object to be retired.",
    ),
    ("OBJ-025", "An object name must be unique within its kind."),
    (
        "OPS-010",
        "A repeated key must carry the same request contents.",
    ),
];

pub fn cause(reason: &str, rule: &str) -> Result<&'static str> {
    let table = if reason == "refused" {
        REFUSAL_CAUSES
    } else {
        REASON_CAUSES
    };
    table
        .iter()
        .find(|(id, _)| *id == rule)
        .map(|(_, text)| *text)
        .ok_or_else(|| format!("explanation has no cause for {rule} ({reason})"))
}

fn is_root(state: &State, sender: &Value, c: &Context) -> bool {
    sender.is_string()
        && state.objects.iter().any(|o| {
            o["id"] == *sender && o["from"] == c.qualified("root") && o.get("spec").is_none()
        })
}

fn visible_closed<'s: 'a, 'a>(
    state: &'s State,
    sender: &'a Value,
    c: &'a Context,
) -> impl Iterator<Item = (&'s String, &'s Value)> + 'a {
    let root = is_root(state, sender, c);
    state.tombstones.iter().filter(move |(_, stone)| {
        stone["object"]["kind"] == "Conduit"
            && stone["consumer"]["id"] == *sender
            && (root || inventory::visible(state, sender, stone, c))
    })
}

fn closed_time(stone: &Value) -> (Option<DateTime<FixedOffset>>, &str) {
    let time = stone["time"].as_str().unwrap_or_default();
    DateTime::parse_from_rfc3339(time).map_or((None, time), |instant| (Some(instant), ""))
}

fn closed_path<'a>(state: &'a State, route: &Value, c: &Context) -> Option<&'a Value> {
    let sender = route.get("consumer").filter(|sender| sender.is_string())?;
    let tool = route.get("tool");
    let local = tool
        .and_then(Value::as_str)
        .and_then(|tool| tool.split_once('.').map(|(local, _)| local));
    visible_closed(state, sender, c)
        .filter(|(_, stone)| match local {
            Some(local) => stone["localName"] == local,
            None => {
                tool.is_none()
                    && route["conduit"]
                        .as_str()
                        .is_some_and(|id| stone["object"]["id"] == id)
            }
        })
        .max_by_key(|(id, stone)| (closed_time(stone), Reverse(*id)))
        .map(|(_, stone)| stone)
}

fn sender_live_path(path: &Value, sender: &Value) -> bool {
    path["kind"] == "Conduit"
        && path["state"] != "retired"
        && path.get("spec").is_none()
        && access::id(&path["consumer"]) == sender
}

fn placement_target<'a>(state: &'a State, route: &Value) -> Option<&'a Value> {
    if route["placement"].is_string() {
        access::object_by_id(state, &route["target"])
    } else {
        access::fixed_object(state, &route["deniedMachine"], "Machine")
    }
}

fn named_objects(route: &Value) -> impl Iterator<Item = (&'static str, &Value)> {
    ["object", "conduit", "machine"]
        .into_iter()
        .filter_map(|key| {
            route["arguments"]
                .get(key)
                .map(|reference| (key, reference))
        })
}

fn resolve_named<'a>(state: &'a State, key: &str, reference: &Value) -> Option<&'a Value> {
    // Object strings are IDs; Machine strings are names.
    match (key, reference.is_string()) {
        ("machine", _) => access::fixed_object(state, reference, "Machine"),
        ("conduit", true) => access::object_by_id(state, reference)
            .or_else(|| access::fixed_object(state, reference, "Conduit")),
        (_, true) => access::object_by_id(state, reference),
        _ => access::object(state, reference),
    }
}

fn closed_operation<'a>(
    stone: &'a Value,
    route: &'a Value,
    c: &Context,
) -> std::borrow::Cow<'a, str> {
    let operation = route["operation"].as_str().unwrap_or_default();
    if let Some((_, name)) = route["tool"].as_str().and_then(|tool| tool.split_once('.')) {
        if let Some(listed) = crate::grants::entries(stone)
            .ok()
            .into_iter()
            .flatten()
            .map(|e| e.name)
            .find(|op| op.rsplit_once('#').is_some_and(|(_, n)| n == name))
        {
            return listed.into();
        }
        if c.core_environment.scopes.values().any(|scope| {
            scope.address == c.core_package
                && scope
                    .contracts
                    .get(name)
                    .is_some_and(|doc| doc["kind"] == "Operation")
        }) {
            return c.qualified(name).into();
        }
        return route["tool"].as_str().unwrap_or(operation).into();
    }
    operation.into()
}

fn answer_refusal_target<'a>(
    state: &'a State,
    route: &Value,
    c: &Context,
) -> Result<Option<&'a Value>> {
    let Some(sender) = access::object_by_id(state, &route["consumer"]) else {
        return Ok(None);
    };
    let Some(action) = pending::action_for_answer(
        state,
        sender,
        route["serving"].as_str(),
        &route["arguments"]["action"],
        c,
    ) else {
        return Ok(None);
    };
    let target = access::action_inspection_target(state, &action, c)?;
    Ok(access::object_by_id(state, target))
}

pub(crate) fn tier(state: &State, route: &Value, c: &Context) -> Result<u8> {
    let sender = &route["consumer"];
    if is_root(state, sender, c) {
        return Ok(2);
    }
    if !sender.is_string() {
        return Ok(1);
    }
    // A failed placement may have no qualifying grant. Inspect the
    // authorization target and placed subject independently of selection.
    if route["placement"].is_string() || route.get("deniedMachine").is_some() {
        let Some(target) = placement_target(state, route) else {
            return Ok(1);
        };
        if !access::may_inspect_unfiltered(state, sender, target, c)? {
            return Ok(1);
        }
        if let Some(subject) = route.get("object") {
            let Some(o) = access::object_by_id(state, subject) else {
                return Ok(1);
            };
            if !access::may_inspect_unfiltered(state, sender, o, c)? {
                return Ok(1);
            }
        }
        return Ok(2);
    }
    let view = access::PublicationView::new(state, c);
    let path = route["conduit"]
        .as_str()
        .map(|id| view.find(|p| p["id"] == id))
        .transpose()?
        .flatten()
        .filter(|path| sender_live_path(path, sender));
    let kept_path;
    let (path, op) = if let Some(path) = path {
        (path, route["operation"].as_str().unwrap_or_default().into())
    } else if let Some(stone) = closed_path(state, route, c) {
        // An ID reference cannot resolve to a different object with the ID as its name.
        kept_path = json!({"target":{"id":stone["target"]["id"]}});
        (&kept_path, closed_operation(stone, route, c))
    } else {
        return Ok(1);
    };
    // ACC-033 row 9 (enrollment) is missing from routing, so the default Conduit target cannot
    // establish disclosure; row 16 (sign-in.v1) stays at tier 1 so that a refusal discloses
    // nothing of the named object (LGN-004, OPS-023).
    if matches!(
        op.strip_prefix(&c.core_package)
            .and_then(|op| op.strip_prefix('#')),
        Some("enroll-machine.v1" | "admit-machine.v1" | "refuse-machine.v1" | "sign-in.v1")
    ) {
        return Ok(1);
    }
    let args = &route["arguments"];
    let mut routed_args;
    let routing_args = if route.get("conduit").is_some()
        && route.get("tool").is_none()
        && let Some(object) = args.get("object")
    {
        routed_args = args.clone();
        routed_args["object"] = object.clone();
        &routed_args
    } else {
        args
    };
    let (target, _) = if op == c.qualified("answer.v1") {
        (answer_refusal_target(state, route, c)?, None)
    } else {
        access::routing(state, &view, path, &op, routing_args, c)?
    };
    let Some(target) = target else {
        return Ok(1);
    };
    if !access::may_inspect_unfiltered(state, sender, target, c)? {
        return Ok(1);
    }
    if op == c.qualified("register.v1") {
        for doc in args["documents"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|d| d.get("from").is_some())
        {
            let family = match doc["kind"].as_str() {
                Some("Resource") => "Pool",
                Some("Agent") => "Fleet",
                _ => continue,
            };
            // Submit also finds an owner by ID; a name is tried first.
            if let Some(owner) = view
                .fixed(&doc["owner"], family)?
                .or_else(|| access::object_by_id(state, &doc["owner"]))
                .filter(|p| p["kind"] == family && p["state"] != "retired")
                && !access::may_inspect_unfiltered(state, sender, owner, c)?
            {
                return Ok(1);
            }
        }
    }
    for (key, reference) in named_objects(route) {
        let inspectable = match resolve_named(state, key, reference) {
            Some(object) => access::may_inspect_unfiltered(state, sender, object, c)?,
            None => access::may_inspect_missing(state, sender, c)?,
        };
        if !inspectable {
            return Ok(1);
        }
    }
    Ok(2)
}

/// A tool's spelling is resolved through the sending object, even for onward calls.
fn tool_path<'a>(state: &'a State, sender: &Value, tool: &str) -> Option<&'a Value> {
    let (local, _) = tool.split_once('.')?;
    state.objects.iter().find(|p| {
        p["kind"] == "Conduit"
            && p["state"] != "retired"
            && p["state"] != "closed"
            && !sender.is_null()
            && access::id(&p["consumer"]) == sender
            && p.get("local_name")
                .or_else(|| p["nested"].get("name"))
                .unwrap_or(&p["name"])
                == local
    })
}

/// REC-002: resolve only through the sender's Conduit and the contracts it names.
/// Only an unambiguous held identity is evidence for an unlisted spelling.
pub(crate) fn tool_operation(
    state: &State,
    sender: &Value,
    tool: &str,
    c: &Context,
) -> Option<String> {
    let path = tool_path(state, sender, tool)?;
    let (_, name) = tool.split_once('.')?;
    if path["protocol"] != "mcp" {
        return None;
    }
    let matches = |op: &str| {
        op.rsplit_once('#')
            .is_some_and(|(a, n)| !a.is_empty() && n == name)
    };
    let listed: std::collections::BTreeSet<_> = crate::grants::mcp_operations(path)
        .ok()?
        .filter(|s| matches(s))
        .collect();
    if !listed.is_empty() {
        return (listed.len() == 1).then(|| listed.first().unwrap().to_string());
    }
    if let Some(target) = access::object(state, &path["target"]) {
        let published = crate::registration::publication_object(target, c).ok()?;
        let (members, packages) =
            schemas::held_spellings(&published, name, &c.core_package).ok()?;
        for names in [members, packages] {
            if !names.is_empty() {
                return (names.len() == 1).then(|| names.first().unwrap().clone());
            }
        }
    }
    c.core_environment
        .scopes
        .values()
        .find(|scope| scope.address == c.core_package)
        .filter(|scope| {
            scope
                .contracts
                .get(name)
                .is_some_and(|op| op["kind"] == "Operation")
        })
        .map(|_| c.qualified(name))
}

pub(crate) fn access_route(state: &State, request: &access::AccessRequest, c: &Context) -> Value {
    let sender = access::established(state, &request.identity).ok();
    let sender_id = sender.map(|s| &s["id"]).unwrap_or(&Value::Null);
    let path = tool_path(state, sender_id, &request.tool);
    let operation =
        tool_operation(state, sender_id, &request.tool, c).unwrap_or_else(|| request.tool.clone());
    json!({"consumer":sender_id, "tool":request.tool,
        "operation":operation, "conduit":path.map(|p| &p["id"]), "target":path.map(|p| &p["target"]), "arguments":request.arguments,
        "serving":request.serving})
}

pub(crate) fn ids(request: &crate::Request, arguments: Value) -> Value {
    json!({"consumer":request.sender,"caller":request.caller,"conduit":request.conduit,
        "target":request.target,"operation":request.operation,"arguments":arguments})
}

fn acc033_target(state: &State, route: &Value, c: &Context, tier: u8) -> String {
    let args = &route["arguments"];
    let op = route["operation"].as_str().unwrap_or("");
    match op.strip_prefix(&format!("{}#", c.core_package)) {
        Some("register-replacement.v1") => "management".into(),
        Some("register.v1") => {
            if let Some(doc) = args["documents"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|d| {
                    (d["kind"] == "Resource" || d["kind"] == "Agent")
                        && d.get("from").is_some()
                        && access::fixed_object(
                            state,
                            &d["owner"],
                            if d["kind"] == "Agent" {
                                "Fleet"
                            } else {
                                "Pool"
                            },
                        )
                        .is_some_and(|p| {
                            p["state"] != "retired"
                                && !state.objects.iter().any(|path| {
                                    crate::permits(
                                        path,
                                        route["consumer"].as_str().unwrap_or(""),
                                        &p["id"],
                                        op,
                                    )
                                })
                        })
                })
            {
                let family = if doc["kind"] == "Agent" {
                    "Fleet"
                } else {
                    "Pool"
                };
                let owner = doc["owner"]
                    .as_str()
                    .or_else(|| doc["owner"]["name"].as_str());
                if let Some(owner) = owner {
                    return format!("management and the owning {family} {owner}");
                }
            }
            "management".into()
        }
        Some("open.v1" | "close.v1" | "lift.v1") => "access".into(),
        Some("answer.v1") => "the target that authorizes inspection of the action's subject".into(),
        Some("sign-in.v1") => "the named Agent's owning Fleet, from an Interface acting on its own behalf; a Resource only from root, through its owning Pool (LGN-004)".into(),
        Some("inspect.v1") if args["object"]["kind"] == "Machine" => {
            // ACC-056: tier 1 describes the rule from the written kind alone.
            if tier == 1 || access::object(state, &args["object"])
                .is_some_and(|o| o.get("spec").is_none() && o["state"] != "retired")
            {
                "the named Machine or to management".into()
            } else {
                "management".into()
            }
        }
        Some("set-up.v1" | "retire.v1" | "inspect.v1") => {
            let reference = &args["object"];
            let named = access::object(state, reference);
            match named {
                Some(o)
                    if o.get("spec").is_none()
                        && (o["kind"] == "Resource" || o["kind"] == "Agent") =>
                {
                    let family = if o["kind"] == "Agent" {
                        "Fleet"
                    } else {
                        "Pool"
                    };
                    if op == c.qualified("inspect.v1")
                        && !access::object(state, &o["owner"])
                            .is_some_and(|owner| owner["state"] != "retired")
                    {
                        "management".into()
                    } else {
                        format!(
                            "the owning {family} of the named {}",
                            o["kind"].as_str().unwrap()
                        )
                    }
                }
                _ => "management".into(),
            }
        }
        Some("retire-with-resources.v1" | "retire-with-agents.v1" | "list.v1") => {
            let target = access::object(state, &route["target"]);
            if target.is_some_and(|o| o["from"] == c.qualified("management")) {
                return "management".into();
            }
            if let Some(reference) = args.get("object")
                && let (Some(kind), Some(name)) =
                    (reference["kind"].as_str(), reference["name"].as_str())
            {
                return format!("the named {kind} {name}");
            }
            "the target of ACC-033's first fitting row".into()
        }
        Some("reconcile.v1") => {
            let invocation = state
                .invocations
                .iter()
                .find(|v| v["id"] == args["invocation"]);
            if let Some(v) = invocation
                && let Some(object) = access::object(state, v.get("object").unwrap_or(&v["target"]))
            {
                let target = if v["management"] == true {
                    access::object(state, &v["target"])
                } else if object["kind"] == "Resource" || object["kind"] == "Agent" {
                    access::object(state, &object["owner"])
                } else {
                    None
                }
                .filter(|o| o["state"] != "retired");
                if let Some(target) = target {
                    if target["from"] == c.qualified("access") {
                        return "access".into();
                    }
                    if target["kind"] == "Pool" {
                        return "the owning Pool of the named Resource".into();
                    }
                    if target["kind"] == "Fleet" {
                        return "the owning Fleet of the named Agent".into();
                    }
                }
            }
            "management".into()
        }
        Some("replace.v1" | "unregister.v1" | "install.v1" | "declare-lost.v1" | "purge.v1" | "admit-client.v1" | "remove-client.v1") => {
            "management".into()
        }
        _ if op.contains('#') => "the named object itself".into(),
        _ => "the target of ACC-033's first fitting row".into(),
    }
}

pub(crate) fn restricted_grant(path: Option<&Value>, operation: &str) -> String {
    let detail = path
        .map(|p| crate::grants::unavailable(p, operation))
        .unwrap_or_default();
    format!(
        "{detail} Use an unrestricted grant covering {operation} or enable the required evaluator."
    )
    .trim_start()
    .to_owned()
}

/// One diagnostic for a reason. Routes carry only the inputs already held at the deciding site.
pub(crate) fn diagnostic(
    state: &State,
    route: &Value,
    c: &Context,
    reason: &str,
    rule: &str,
) -> Result<Value> {
    let operation = route["operation"]
        .as_str()
        .ok_or("explanation lacks operation")?;
    let view = access::PublicationView::new(state, c);
    let path = route["conduit"]
        .as_str()
        .map(|id| view.find(|p| p["id"] == id))
        .transpose()?
        .flatten();
    let tool = route["tool"].as_str().map(str::to_owned).or_else(|| {
        path.and_then(|p| p["local_name"].as_str()).map(|local| {
            format!(
                "{local}.{}",
                operation
                    .rsplit_once('#')
                    .map_or(operation, |(_, name)| name)
            )
        })
    });
    let subject = tool.as_deref().unwrap_or(operation);
    let cause = cause(reason, rule)?;
    if reason != "refused" {
        let detail = if rule == "ACC-014" {
            restricted_grant(path, operation)
        } else if rule == "MCH-009" {
            access::object(state, &route["arguments"]["object"])
                .and_then(|o| crate::lifecycle::machine_unready(state, o))
                .unwrap_or_default()
        } else {
            String::new()
        };
        let detail = detail.trim_end_matches('.');
        let cause = if detail.is_empty() {
            cause.to_owned()
        } else {
            format!("{cause} {detail}.")
        };
        return Ok(
            json!({"ruleId":rule,"level":"error","message":{"text":format!("{} reports {reason} under {rule}: {cause}", route["tool"].as_str().unwrap_or(operation))}}),
        );
    }
    let tier = tier(state, route, c)?;
    let cause = if rule == "CON-040" {
        if crate::assignment::status(state, path.unwrap_or(&Value::Null), false)
            .is_some_and(|s| s["expired"] == true)
        {
            format!("{cause} The assignment deadline has passed. No turn started.")
        } else {
            format!("{cause} No assignment turns remain. No turn started.")
        }
    } else if rule == "ACC-001" && crate::assignment::worker(state, &route["target"]) {
        "Worker turns require the original open assignment and its Interface's admitted client. No work started.".into()
    } else if rule == "LGN-002" && route["guardControl"].is_object() {
        let reference = &route["arguments"]["conduit"];
        let named = reference
            .as_str()
            .or_else(|| reference["name"].as_str())
            .or_else(|| reference["id"].as_str())
            .unwrap_or_default();
        let control = &route["guardControl"];
        format!(
            "{cause} The Conduit `{named}` lists `{}`, the guard control of `{}`, its target's Type, which changes that login's usage levers; no Conduit whose consumer is an Agent may be opened listing it, whoever sends the open. Nothing was opened, not even the Conduit's other operations, and the Conduit stays as it was. A Conduit whose consumer is an Agent may still list the login's other operations: replace or register this one again without the guard control, then open it. An Interface's client tunes the levers through a Conduit of its own to the login.",
            control["control"].as_str().unwrap_or_default(),
            control["type"].as_str().unwrap_or_default()
        )
    } else if rule == "PND-009" && route["rootLoginNotice"] == true {
        "Only root answers a login Resource's notice.".into()
    } else if rule == "ACC-033" && route.get("loginPool").is_some() {
        "Registering the Agent also needs an open Conduit listing the operation to its login Resource's owning Pool.".into()
    } else if rule == "ACC-033" {
        let listing = if operation == c.qualified("inspect.v1")
            && route["arguments"]["object"]["kind"] == "Machine"
        {
            "inspect.v1"
        } else {
            "the operation"
        };
        format!(
            "The request needs an open Conduit listing {listing} to {}.",
            acc033_target(state, route, c, tier)
        )
    } else {
        cause.into()
    };
    let mut named = json!({});
    if let Some(tool) = &tool {
        named["tool"] = json!(tool);
    }
    if let Some(local) = path.and_then(|p| p["local_name"].as_str()) {
        named["conduit"] = json!(local);
    }
    let objects: Vec<_> = named_objects(route).collect();
    if !objects.is_empty() {
        named["objects"] = json!(objects.iter().map(|(_, value)| value).collect::<Vec<_>>());
    }
    let mut refusal = json!({"tier":tier,"operation":operation,"named":named,"cause":cause});
    if tier == 2 {
        let sender = &route["consumer"];
        let reading_consumer = route.get("readingConsumer");
        let conduit_consumer = reading_consumer.unwrap_or(sender);
        let path = path.filter(|path| is_root(state, sender, c) || sender_live_path(path, sender));
        let stone = path
            .is_none()
            .then(|| closed_path(state, route, c))
            .flatten();
        let presented = if let Some(path) = path {
            access::object(state, &path["target"])
        } else {
            stone.and_then(|stone| stone.get("target")).or_else(|| {
                reading_consumer.and_then(|_| access::object_by_id(state, &route["target"]))
            })
        };
        // The operation that tier() resolved, through a closed Conduit as well.
        let resolved = stone.map_or(operation.into(), |stone| closed_operation(stone, route, c));
        // PND-009 never resolves an action in the diagnostic, even at root.
        let placement = route["placement"].is_string() || route.get("deniedMachine").is_some();
        let target = if placement {
            placement_target(state, route)
        } else if let Some(pool) = route.get("loginPool") {
            access::object_by_id(state, pool)
        } else if resolved == c.qualified("answer.v1") && rule != "PND-009" {
            answer_refusal_target(state, route, c)?.or(presented)
        } else {
            presented
        };
        let mut conduits = vec![];
        if let Some(target) = target {
            refusal["target"] = inventory::object(target);
            if route.get("loginPool").is_some() {
                refusal["cause"] = json!(format!(
                    "{} The owning Pool is {}.",
                    cause,
                    crate::login_resource::label(target)
                ));
            }
            conduits.extend(
                state
                    .objects
                    .iter()
                    .filter(|p| {
                        sender_live_path(p, conduit_consumer)
                            && access::id(&p["target"]) == &target["id"]
                    })
                    .map(|p| {
                        let local = p
                            .get("local_name")
                            .or_else(|| p["nested"].get("name"))
                            .unwrap_or(&p["name"]);
                        let mut result = json!({
                            "name":p["name"], "as":local,
                            "state":if p["open"] == true { "open" } else { "registered" }
                        });
                        crate::grants::describe(p, &mut result);
                        result
                    }),
            );
            let mut closed: Vec<_> = visible_closed(state, conduit_consumer, c)
                .filter(|(_, stone)| stone["target"]["id"] == target["id"])
                .collect();
            closed.sort_by_cached_key(|(id, stone)| (closed_time(stone), *id));
            conduits.extend(closed.into_iter().map(|(_, stone)| {
                let mut result = json!({
                    "name":stone["object"]["name"], "as":stone["localName"], "state":"closed"
                });
                crate::grants::describe(stone, &mut result);
                result
            }));
        }
        refusal["exists"] = json!(
            (path.is_some() || (placement || reading_consumer.is_some()) && target.is_some())
                && objects
                    .iter()
                    .all(|(key, reference)| resolve_named(state, key, reference).is_some())
        );
        refusal["conduits"] = json!(conduits);
    }
    let mut diagnostic = json!({"ruleId":rule,"level":"error","message":{"text":format!("{subject} is refused under {rule}: {}", refusal["cause"].as_str().unwrap_or_default())},"properties":{"refusal":refusal}});
    if rule == "CON-036"
        && let Some(machine) = route.get("deniedMachine")
    {
        diagnostic["properties"]["machine"] = machine.clone();
        let placer = if operation == c.qualified("register.v1") {
            "registrant"
        } else {
            "sender"
        };
        diagnostic["message"]["text"] = json!(format!(
            "{subject} is refused under {rule}: {cause} The {placer} lacks that Conduit to Machine {machine}. Open a Conduit from the {placer} to this Machine listing {operation}."
        ));
    }
    if rule == "ACC-024" {
        let repair = if tier == 2
            && let Some(path) = resolve_named(state, "conduit", &route["arguments"]["conduit"])
        {
            if inventory::controller_made(path, c) && path["from"] != c.qualified("root-machine") {
                "This protected grant must stay open."
            } else {
                "Have root submit the close directly on its own behalf."
            }
        } else {
            "Keep protected grants open. For other root grants, have root submit the close directly."
        };
        diagnostic["message"]["text"] = json!(format!(
            "{subject} is refused under {rule}: {cause} {repair}"
        ));
    }
    Ok(diagnostic)
}

pub const OUTCOME_CAUSES: &[(&str, &str)] = &[
    (
        "REC-007",
        "The controller could not record how the invocation ended, so its outcome is unknown; the controller keeps the record if its store can be written while it runs.",
    ),
    (
        "IFC-008",
        "The implementation rejected the declared Conduit extension revision and performed nothing.",
    ),
    (
        "IFC-010",
        "The plain implementation's answer does not establish whether the operation acted.",
    ),
    (
        "IFC-046",
        "The implementation rejected the parameter headers and the operation does not permit a resend.",
    ),
    (
        "IFC-047",
        "The implementation required an undeclared capability and performed nothing.",
    ),
    (
        "IMP-007",
        "The invocation was in progress when the controller restarted.",
    ),
    (
        "LIF-021",
        "The cascade was cancelled and dispatched no further retirement.",
    ),
    (
        "OPS-007",
        "The implementation gave no valid result establishing the outcome.",
    ),
    (
        "OPS-024",
        "The implementation answered this attempt as failed after an earlier attempt succeeded.",
    ),
    (
        "OPS-012",
        "The implementation answered this attempt as failed after an earlier attempt succeeded or had no answer.",
    ),
    (
        "OPS-027",
        "The invocation was cancelled without confirmation that nothing was done.",
    ),
];

pub(crate) fn outcome_cause(invocation: &Value, outcome: &str, rule: &str) -> Result<Value> {
    if rule == "OPS-037" {
        let mut cause = "The controller stopped before the call ended.".to_owned();
        if outcome == "unknown" {
            cause
                .push_str(" The effect may have occurred. Once the controller has started again, ");
            if invocation.get("key").is_some_and(Value::is_string) {
                cause.push_str(
                    "repeat with the same idempotency key; a repeat may still report unknown.",
                );
            } else {
                cause.push_str("reconcile under OPS-014 after checking whether the effect occurred, rather than make a new request.");
            }
        }
        return outcome_diagnostic(invocation, outcome, rule, &cause);
    }

    let cause = OUTCOME_CAUSES
        .iter()
        .find_map(|(id, cause)| (*id == rule).then_some(*cause))
        .ok_or_else(|| format!("no outcome cause for {rule}"))?;
    outcome_diagnostic(invocation, outcome, rule, cause)
}

pub(crate) fn outcome_diagnostic(
    invocation: &Value,
    outcome: &str,
    rule: &str,
    cause: &str,
) -> Result<Value> {
    let operation = invocation["operation"]
        .as_str()
        .ok_or("outcome explanation lacks operation")?;
    let subject = invocation["named_subject"]
        .as_str()
        .map_or_else(String::new, |subject| format!(" for {subject}"));
    Ok(json!({
        "ruleId":rule,"level":"error",
        "message":{"text":format!("{operation}{subject} ended {outcome} under {rule}: {cause}")}
    }))
}

pub(crate) fn settle_cause(
    invocation: &Value,
    outcome: &str,
    parts: &[Value],
) -> Result<Option<Vec<Value>>> {
    if outcome == "succeeded" {
        return Ok(None);
    }
    let part = parts
        .iter()
        .find(|p| {
            p["optional"] != true
                && p["outcome"] != "succeeded"
                && !(p["name"] == "account" && invocation["setup"]["accountCounted"].is_string())
        })
        .ok_or("unsucceeded invocation lacks an unsucceeded required part")?;
    let name = part["name"].as_str().ok_or("part lacks name")?;
    let status = part["outcome"].as_str().ok_or("part lacks outcome")?;
    let prefix = if invocation["cancelled"] == true {
        "The invocation was cancelled. "
    } else {
        ""
    };
    let cause = format!("{prefix}Required part {name} ended {status}.");
    let mut diagnostics = vec![outcome_diagnostic(invocation, outcome, "OPS-022", &cause)?];
    diagnostics.extend(parts.iter().flat_map(|part| {
        part["diagnostics"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|diagnostic| diagnostic["ruleId"] == "INST-009")
            .cloned()
    }));
    Ok(Some(diagnostics))
}

/// IFC-025: run after all diagnostics are final, once per returned or stored reply.
pub fn first_text(reply: &mut Value, c: &Context) {
    if reply["isError"] != true {
        return;
    }
    let status = reply["_meta"]
        .get(format!("{}reason", c.meta_prefix))
        .or_else(|| reply["_meta"].get(format!("{}outcome", c.meta_prefix)))
        .and_then(Value::as_str)
        .unwrap_or("");
    let messages: Vec<&str> = reply["structuredContent"]["diagnostics"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|d| d["level"] == "error")
        .filter_map(|d| d["message"]["text"].as_str())
        .collect();
    let text = if messages.is_empty() {
        status.into()
    } else {
        format!("{status}: {}", messages.join(" "))
    };
    let first = json!({"type":"text","text":text});
    if let Some(content) = reply["content"].as_array_mut() {
        if content.is_empty() {
            content.push(first);
        } else {
            content[0] = first;
        }
    } else {
        reply["content"] = json!([first]);
    }
}

fn guard_read(value: &Value) -> String {
    if value.is_null() {
        "not reported".into()
    } else if let Some(text) = value.as_str() {
        text.into()
    } else {
        value.to_string()
    }
}

fn guard_cannot_tell(report: &Value) -> &'static str {
    match report["cannotTell"].as_str().unwrap_or_default() {
        "never-observed" => "`limits` is `unknown`",
        "not-reported" => "the client gave no signal needed to decide",
        "stale" => "the needed observation is no longer current",
        "read-failed" => "the client's read failed",
        "read-timed-out" => "the client's read timed out",
        _ => "not reported",
    }
}

/// LGN-010: words for the caller alone, from the disclosure-checked form.
pub(crate) fn guard_warning(tool: &str, form: &Value) -> String {
    let login = crate::login_resource::label(&form["login"]);
    let report = &form["report"];
    let mut text = format!(
        "{tool} was dispatched under LGN-006 on a report that warns: the login {login} supplied the report. The call started model work and runs to its end. "
    );
    if report["reason"] == "cannot-tell" {
        text.push_str(&format!(
            "It cannot tell: {} ({}); lever `{}` has value `{}`. ",
            guard_read(&report["cannotTell"]),
            guard_cannot_tell(report),
            guard_read(&report["lever"]["pointer"]),
            guard_read(&report["lever"]["value"])
        ));
    } else {
        text.push_str(&format!(
            "Lever `{}` has value `{}`. Window {}, used percentage {} against this warning threshold, window resets at {}. ",
            guard_read(&report["lever"]["pointer"]),
            guard_read(&report["lever"]["value"]),
            guard_read(&report["window"]["id"]),
            guard_read(&report["window"]["usedPercent"]),
            guard_read(&report["window"]["resetsAt"])
        ));
    }
    if report["singleUse"] == true {
        text.push_str("The report allowed this call alone and is spent, so the login's next such call waits for a new ask. ");
    }
    text.push_str(&format!("Paid usage: possible {}, inUse {}, paid usage resets at {}. A later call on the login may be held. The report came from {}.",
        guard_read(&report["paidUsage"]["possible"]), guard_read(&report["paidUsage"]["inUse"]),
        guard_read(&report["paidUsage"]["resetsAt"]),
        form["reportInvocation"].as_str().map(|id| format!("ask {id}")).unwrap_or_else(|| "the login's ask".into())));
    text
}

/// LGN-006's caller diagnostic uses only the already disclosure-checked form.
pub(crate) fn guard_hold(tool: &str, form: &Value) -> String {
    let login = crate::login_resource::label(&form["login"]);
    let report = &form["report"];
    let ask = form["reportInvocation"]
        .as_str()
        .map(|id| format!("ask {id}"))
        .unwrap_or_else(|| "the login's ask".into());
    let refusal = if report.is_null() {
        "it has no report that allows this call"
    } else {
        "its guard report says model work may not start on it now"
    };
    let retry = if form["retryAt"].is_null() {
        "after the lift".into()
    } else {
        format!("at {}", guard_read(&form["retryAt"]))
    };
    let mut text = format!(
        "{tool} reports unavailable under LGN-006: {login}: {refusal}. The call was not dispatched and started no model work; nothing of it is queued. A call sent again {retry} is decided afresh. Once dispatched, a call runs to its end; the guard never stops it. "
    );
    if !report.is_null() {
        let reason = match report["reason"].as_str().unwrap_or_default() {
            "included-spent" => "included usage is not allowed and paidUsage refuses",
            "paid-in-use" => "paid usage is in use and paidUsage is refuse",
            "paid-possible" => "paid usage is possible and paidUsage is refuse-if-possible",
            "paid-from-first-token" => {
                "billing declares paid-from-first-token and paidUsage refuses"
            }
            "threshold" => "refused at the package lever's window-percentage threshold",
            "cannot-tell" => "the observation cannot decide, so whenUnknown decides",
            _ => "the report refuses model work",
        };
        text.push_str(&format!("The report from {ask} says {}: {reason}; lever `{}` has value `{}`. Window {}, used percentage {}, observedAt {}, window resets at {}. Paid usage: possible {}, inUse {}, paid usage resets at {}. ",
            guard_read(&report["reason"]), guard_read(&report["lever"]["pointer"]),guard_read(&report["lever"]["value"]),guard_read(&report["window"]["id"]),guard_read(&report["window"]["usedPercent"]),guard_read(&report["observedAt"]),guard_read(&report["window"]["resetsAt"]),guard_read(&report["paidUsage"]["possible"]),guard_read(&report["paidUsage"]["inUse"]),guard_read(&report["paidUsage"]["resetsAt"])));
        if report["reason"] == "cannot-tell" {
            let why = guard_cannot_tell(report);
            text.push_str(&format!("It cannot tell: {why}. "));
        }
    } else if let Some(cause) = form["noReport"].as_str() {
        let why = match cause {
            "failed" => "failed",
            "unknown" => "ended unknown (including an ask ended at a restart)",
            "deadline" => "passed DL21",
            "not-dispatched" => "could not be dispatched",
            _ => "gave no report",
        };
        text.push_str(&format!("No report from {ask}: it {why}. "));
    } else {
        let allowed = form["singleUse"]
            .as_str()
            .map(|id| format!("call {id}"))
            .unwrap_or_else(|| "a call of an Agent of the login".into());
        text.push_str(&format!("The single-use report from {ask} allowed {allowed} and was spent at once. The caller need not wait for that call to end before sending again. "));
    }
    let pointer = guard_read(&form["levers"]["pointer"]);
    let control = guard_read(&form["levers"]["control"]);
    if form["lifts"] == "lever-change" {
        text.push_str(&format!("Waiting alone does not lift this; a change of `{pointer}` by the control `{control}` on `{login}`, sent by an Interface, does."));
    } else {
        let lift = match form["lifts"].as_str().unwrap_or_default() {
            "at-time" if form["noReport"].is_string() => {
                "when 60 seconds have passed since the ask ended, even if a newer report is kept meanwhile"
            }
            "at-time" => "when the report's validity ends",
            "newer-report" => "once a newer observation says otherwise",
            "after-call" => {
                "another call took the report; retryAt is a retry time, not an earliest permitted retry or a guarantee that the allowed call has ended"
            }
            _ => "as the report says",
        };
        text.push_str(&format!(
            "The hold lifts {}: {lift}; retryAt {}.",
            guard_read(&form["lifts"]),
            guard_read(&form["retryAt"])
        ));
        if form["lifts"] == "newer-report" {
            text.push_str(&format!(" For this report, retryAt {} is when its validity ends. Unless the report ends sooner, calls on the login are held at once until then and no ask is made; the first call at or after retryAt asks the login afresh.",guard_read(&form["retryAt"])));
        }
        if !report.is_null() {
            text.push_str(&format!(" A change of the levers at `{pointer}` by the control `{control}` on `{login}`, sent by an Interface, also ends the report."));
        } else if form["noReport"].is_string() {
            text.push_str(" A lever change does not shorten the 60 seconds.");
        }
    }
    text
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::{
        Evidence, Transition,
        access::{AccessRequest, Identity},
    };
    use std::collections::BTreeMap;

    #[test]
    fn settle_cause_skips_a_counted_account_check() {
        let setup = json!({
            "operation":"set-up.v1",
            "setup":{"accountCounted":"failed"}
        });
        let parts = json!([
            {"name":"account","outcome":"failed"},
            {"name":"hook","outcome":"failed"}
        ]);
        let cause = settle_cause(&setup, "unknown", parts.as_array().unwrap())
            .unwrap()
            .unwrap();
        assert!(
            cause[0]["message"]["text"]
                .as_str()
                .unwrap()
                .ends_with("Required part hook ended failed.")
        );
    }

    #[test]
    fn outcome_causes_are_sentences_and_unknown_rules_are_errors() {
        for (rule, cause) in OUTCOME_CAUSES {
            let body = cause
                .strip_suffix('.')
                .unwrap_or_else(|| panic!("{rule}: {cause}"));
            assert!(
                !body.trim().is_empty() && !body.contains(['.', '?', '!']),
                "{rule}: {cause}"
            );
        }
        let error =
            outcome_cause(&json!({"operation":"test#work.v1"}), "unknown", "ZZZ-999").unwrap_err();
        assert!(error.contains("ZZZ-999"), "{error}");
    }

    pub(crate) fn assert_cause(reply: &Value, rule: &str, text: &str) {
        let diagnostics = reply["structuredContent"]["diagnostics"]
            .as_array()
            .unwrap();
        assert_eq!(diagnostics.len(), 1, "{reply}");
        assert_eq!(diagnostics[0]["ruleId"], rule);
        assert_eq!(diagnostics[0]["level"], "error");
        let message = diagnostics[0]["message"]["text"].as_str().unwrap();
        assert!(message.contains(text), "{message}");
    }

    pub(crate) fn fixture() -> (State, Context) {
        fixture_with_operations(&[])
    }

    fn fixture_with_operations(extra: &[&str]) -> (State, Context) {
        let core = "test.core";
        let mut contracts = BTreeMap::new();
        for name in [
            "list.v1",
            "retire.v1",
            "open.v1",
            "close.v1",
            "register.v1",
            "register-replacement.v1",
            "reconcile.v1",
            "get-secret.v1",
            "reserved.v1",
            "set-up.v1",
            "control.v1",
        ]
        .into_iter()
        .chain(extra.iter().copied())
        {
            contracts.insert(name.into(),json!({"kind":"Operation","metadata":{"name":name},"spec":{"inputSchema":{"type":"object"},"reservedToRoot":name == "reserved.v1"}}));
        }
        contracts.insert(
            "type.v1".into(),
            json!({"kind":"Type","metadata":{"name":"type.v1"},"spec":{"controls":[],"offers":["#test.v1"]}}),
        );
        let operations = contracts
            .iter()
            .filter(|(_, d)| d["kind"] == "Operation")
            .map(|(name, _)| format!("#{name}"))
            .collect::<Vec<_>>();
        contracts.insert(
            "test.v1".into(),
            json!({"kind":"Capability","spec":{"operations":operations}}),
        );
        let env = schemas::Environment {
            scopes: BTreeMap::from([(
                "core".into(),
                schemas::Scope {
                    address: core.into(),
                    version: None,
                    manifest: BTreeMap::new(),
                    contracts,
                    exports: None,
                },
            )]),
        };
        let c = Context {
            builtin: None,
            core_package: core.into(),
            meta_prefix: "test/".into(),
            templates: BTreeMap::new(),
            record_source: "urn:test".into(),
            core_environment: env.clone(),
        };
        let mut state = State {
            started: true,
            ..State::default()
        };
        for (id, kind) in [
            ("root", "Interface"),
            ("agent", "Agent"),
            ("other", "Interface"),
            ("management", "Resource"),
            ("access", "Resource"),
            ("owners", "Pool"),
        ] {
            state.objects.push(json!({"kind":kind,"id":id,"name":id,"from":c.qualified(id),"type":c.qualified("type.v1"),"state":"ready","config":{},"schema_environment":env,"contract_scope":"core"}));
        }
        for consumer in ["root", "agent", "other"] {
            for target in ["management", "access"] {
                state.objects.push(json!({"kind":"Conduit","id":format!("{consumer}-{target}"),"name":format!("{consumer}-{target}"),"consumer":consumer,"target":target,"local_name":target,"state":"ready","open":true,
                    "protocol":"mcp","operations":[c.qualified("list.v1"),c.qualified("retire.v1"),c.qualified("register.v1"),c.qualified("register-replacement.v1"),c.qualified("reconcile.v1"),c.qualified("open.v1"),c.qualified("close.v1"),c.qualified("set-up.v1"),c.qualified("get-secret.v1"),c.qualified("reserved.v1")] }));
            }
        }
        (state, c)
    }
    pub(crate) fn evidence() -> Evidence {
        Evidence {
            state_bytes: None,
            time: "2026-11-09T13:00:00Z".into(),
            ids: (1..50)
                .map(|n| format!("00000000-0000-4000-8046-a0000000{n:04}"))
                .collect(),
            revisions: vec![],
            suffixes: vec![],
        }
    }
    pub(crate) fn transition(state: State) -> Transition {
        Transition {
            state,
            decisions: vec![],
            records: vec![],
            external_intents: vec![],
            reply: Value::Null,
            request_replies: vec![],
            input_required: vec![],
            validated_reason: None,
        }
    }
    fn request(sender: &str, tool: &str, args: Value) -> AccessRequest {
        AccessRequest {
            identity: Identity::Object {
                id: sender.into(),
                client: None,
            },
            tool: tool.into(),
            arguments: args,
            serving: None,
            readable: true,
            authority_readable: true,
            client_capabilities: None,
            sign_in_login: None,
            sign_in_return: None,
        }
    }

    #[test]
    fn refused_request_records_the_operation_its_tool_resolves_to() {
        let (mut s, c) = inspector_fixture();
        let mut environment = json!({"scopes":{
            "implementation":{"address":"example.org/implementation","version":null,
                "manifest":{"example.org/tracker":"tracker"},"contracts":{}},
            "tracker":{"address":"example.org/tracker","version":null,"manifest":{},
                "contracts":{
                    "working.v1":{"kind":"Capability","spec":{"operations":["#read.v1"]}},
                    "read.v1":{"kind":"Operation","spec":{}},
                    "create.v1":{"kind":"Operation","spec":{}}
                }}
        }});
        environment["scopes"]["core"] =
            serde_json::to_value(&c.core_environment.scopes["core"]).unwrap();
        environment["scopes"]["implementation"]["contracts"]["worker.v1"] =
            json!({"kind":"Type","spec":{"offers":["example.org/tracker#working.v1"]}});
        item_mut(&mut s, "x")["type"] = json!("example.org/implementation#worker.v1");
        item_mut(&mut s, "x")["schema_environment"] = environment.clone();
        item_mut(&mut s, "x")["contract_scope"] = json!("implementation");
        item_mut(&mut s, "x")["schema_environment"]["scopes"]["implementation"]["contracts"]["only-target.v1"] =
            json!({"kind":"Operation","spec":{}});
        let path = item_mut(&mut s, "v-x");
        path["schema_environment"] = environment;
        path["contract_scope"] = json!("implementation");
        path["protocol"] = json!("mcp");
        path["operations"] = json!(["example.org/tracker#read.v1"]);
        assert!(tool_operation(&s, &json!("v"), "x.only-target.v1", &c).is_none());
        for (tool, operation) in [
            (
                "x.create.v1",
                Some("example.org/tracker#create.v1".to_owned()),
            ),
            ("x.list.v1", Some(c.qualified("list.v1"))),
            ("missing.create.v1", None),
            ("x.unknown.v1", None),
            ("x.only-target.v1", None),
        ] {
            let r = request("v", tool, json!({}));
            for invoke in [false, true] {
                let mut t = transition(s.clone());
                if invoke {
                    crate::requests::invoke(&mut t, &evidence(), &r, None, &c).unwrap();
                } else {
                    access::decide(&mut t, &evidence(), &r, &c).unwrap();
                }
                assert!(t.external_intents.is_empty());
                assert_eq!(t.records.len(), 2);
                for (record, event) in t.records.iter().zip(["access-decision", "request-ended"]) {
                    assert_eq!(record["type"], event);
                    let data = &record["data"];
                    assert_eq!(data["reason"], "refused");
                    assert_eq!(data["ruleId"], "ACC-001");
                    assert_eq!(data["tool"], tool);
                    assert!(data.get("_resolveOperation").is_none());
                    assert_eq!(
                        data.get("operation"),
                        operation.as_ref().map(|op| json!(op)).as_ref()
                    );
                }
                let diagnostics = if invoke {
                    &t.reply["error"]["data"]["diagnostics"]
                } else {
                    &t.reply["diagnostics"]
                };
                assert_eq!(
                    diagnostics[0]["properties"]["refusal"]["operation"],
                    operation.as_deref().unwrap_or(tool)
                );
            }
        }
        for invoke in [false, true] {
            for (readable, authority_readable) in [(false, false), (true, false), (false, true)] {
                let mut t = transition(s.clone());
                let mut r = request("v", "x.create.v1", json!({}));
                r.readable = readable;
                r.authority_readable = authority_readable;
                if invoke {
                    crate::requests::invoke(&mut t, &evidence(), &r, None, &c).unwrap();
                } else {
                    access::decide(&mut t, &evidence(), &r, &c).unwrap();
                }
                assert_eq!(t.records.len(), 2);
                for record in &t.records {
                    if authority_readable {
                        assert_eq!(record["data"]["operation"], "example.org/tracker#create.v1");
                    } else {
                        assert!(
                            record["data"].get("operation").is_none(),
                            "unestablished authority must prevent resolution even when the request is unreadable"
                        );
                    }
                    assert!(record["data"].get("_resolveOperation").is_none());
                    assert_eq!(
                        record["data"]["reason"],
                        if readable { "unavailable" } else { "invalid" }
                    );
                    assert_eq!(
                        record["data"]["ruleId"],
                        if readable { "ACC-037" } else { "OPS-023" }
                    );
                }
            }
        }
        for invoke in [false, true] {
            let mut stopping = transition(s.clone());
            stopping.state.stop = Some(crate::stop::StopState::Asked);
            let r = request("v", "x.create.v1", json!({}));
            if invoke {
                crate::requests::invoke(&mut stopping, &evidence(), &r, None, &c).unwrap();
            } else {
                assert!(
                    crate::stop::reject_input(
                        &mut stopping,
                        &crate::Input::Access {
                            evidence: evidence(),
                            request: r
                        },
                        &c,
                    )
                    .unwrap()
                );
            }
            assert!(!stopping.records.is_empty());
            for record in &stopping.records {
                assert!(
                    record["data"].get("operation").is_none(),
                    "OPS-037 must not resolve the tool of a request the controller does not take"
                );
                assert!(record["data"].get("_resolveOperation").is_none());
                assert_eq!(record["data"]["ruleId"], "OPS-037");
            }
        }
        // Root uses the same held offers. Clearing the path's own scope changes nothing.
        item_mut(&mut s, "v-x")["consumer"] = json!("root");
        item_mut(&mut s, "v-x")["schema_environment"] = json!({});
        assert_eq!(
            tool_operation(&s, &json!("root"), "x.create.v1", &c).as_deref(),
            Some("example.org/tracker#create.v1")
        );
        for state in ["closed", "retired"] {
            item_mut(&mut s, "v-x")["state"] = json!(state);
            assert!(tool_operation(&s, &json!("root"), "x.create.v1", &c).is_none());
        }
    }

    fn inspector_fixture() -> (State, Context) {
        let (mut s, c) = fixture();
        for (id, kind) in [
            ("v", "Interface"),
            ("x", "Resource"),
            ("p", "Pool"),
            ("sys", "Pool"),
        ] {
            s.objects.push(json!({"kind":kind,"id":id,"name":id,"state":"ready",
                "type":c.qualified("type.v1"),"config":{},"schema_environment":c.core_environment,"contract_scope":"core"}));
        }
        item_mut(&mut s, "x")["owner"] = json!("p");
        item_mut(&mut s, "management")["owner"] = json!("sys");
        s.objects.push(
            json!({"kind":"Conduit","id":"v-x","name":"v-x","local_name":"x",
            "consumer":"v","target":"x","open":true,"state":"ready","protocol":"mcp","operations":[]}),
        );
        (s, c)
    }

    fn item_mut<'a>(s: &'a mut State, id: &str) -> &'a mut Value {
        s.objects.iter_mut().find(|o| o["id"] == id).unwrap()
    }

    fn inspection(s: &mut State, target: &str, c: &Context) {
        let id = format!("v-{target}");
        s.objects.push(
            json!({"kind":"Conduit","id":id,"name":id,"local_name":target,"consumer":"v",
            "target":target,"open":true,"state":"ready","protocol":"mcp","operations":[c.qualified("inspect.v1")]}),
        );
    }

    fn refusal(s: &State, c: &Context, route: &Value, rule: &str) -> Value {
        diagnostic(s, route, c, "refused", rule).unwrap()["properties"]["refusal"].clone()
    }

    fn expected_inspection(s: &State, c: &Context, sender: &str, id: &str, expected: bool) {
        let item = access::object_by_id(s, &json!(id)).unwrap();
        let sender = json!(sender);
        assert_eq!(access::may_inspect(s, &sender, item, c).unwrap(), expected);
        assert_eq!(
            access::may_inspect_unfiltered(s, &sender, item, c).unwrap(),
            expected
        );
    }

    #[test]
    fn tier_two_requires_an_open_unfiltered_inspection_path_for_interfaces_and_agents() {
        let (mut s, c) = inspector_fixture();
        let route = access_route(&s, &request("v", "x.ping.v1", json!({})), &c);
        inspection(&mut s, "p", &c);
        let expected =
            json!([{"name":"v-x","as":"x","state":"open","protocol":"mcp","operations":[]}]);
        for kind in ["Interface", "Agent"] {
            item_mut(&mut s, "v")["kind"] = json!(kind);
            expected_inspection(&s, &c, "v", "x", true);
            let r = refusal(&s, &c, &route, "ACC-001");
            assert_eq!(r["tier"], 2);
            assert_eq!(r["target"], json!({"kind":"Resource","id":"x","name":"x"}));
            assert_eq!(r["conduits"], expected);
        }
        for (field, value) in [
            ("open", json!(false)),
            ("operations", json!([])),
            (
                "requirements",
                json!({"filter":{"requirement":"example.org/p#filter.v1"}}),
            ),
            (
                "requirements",
                json!({"bound":{"requirement":c.qualified("bound.v1")}}),
            ),
        ] {
            let mut changed = s.clone();
            item_mut(&mut changed, "v-p")[field] = value.clone();
            let want = if value.get("bound").is_some() { 2 } else { 1 };
            assert_eq!(refusal(&changed, &c, &route, "ACC-001")["tier"], want);
            if value.get("filter").is_none() {
                expected_inspection(&changed, &c, "v", "x", want == 2);
            }
        }
    }

    #[test]
    fn tier_two_checks_named_objects_and_uses_management_itself_for_missing_objects() {
        let (mut s, c) = inspector_fixture();
        inspection(&mut s, "p", &c);
        let mut route = access_route(&s, &request("v", "x.ping.v1", json!({"object":"p"})), &c);
        expected_inspection(&s, &c, "v", "x", true);
        expected_inspection(&s, &c, "v", "p", false);
        expected_inspection(&s, &c, "v", "management", false);
        assert_eq!(refusal(&s, &c, &route, "ACC-001")["tier"], 1);
        route["arguments"]["object"] = json!("missing");
        assert_eq!(refusal(&s, &c, &route, "ACC-001")["tier"], 1);
        for target in ["sys", "management"] {
            let mut changed = s.clone();
            inspection(&mut changed, target, &c);
            expected_inspection(&changed, &c, "v", "x", true);
            expected_inspection(&changed, &c, "v", "management", target == "sys");
            let r = refusal(&changed, &c, &route, "ACC-001");
            if target == "management" {
                assert_eq!(r["tier"], 2);
                assert_eq!(r["exists"], false);
            } else {
                assert_eq!(r["tier"], 1);
                assert!(r.get("exists").is_none());
            }
        }
        // Without a live owner, both readings route a missing object to management itself.
        let mut ownerless = s.clone();
        item_mut(&mut ownerless, "management")
            .as_object_mut()
            .unwrap()
            .remove("owner");
        expected_inspection(&ownerless, &c, "v", "management", false);
        assert_eq!(refusal(&ownerless, &c, &route, "ACC-001")["tier"], 1);
        inspection(&mut ownerless, "management", &c);
        expected_inspection(&ownerless, &c, "v", "management", true);
        let r = refusal(&ownerless, &c, &route, "ACC-001");
        assert_eq!(r["tier"], 2);
        assert_eq!(r["exists"], false);
    }

    #[test]
    fn tier_two_checks_the_pool_that_authorizes_retirement() {
        let (mut s, c) = inspector_fixture();
        inspection(&mut s, "p", &c);
        let route = access_route(&s, &request("v", "p.retire.v1", json!({"object":"x"})), &c);
        assert_eq!(route["operation"], c.qualified("retire.v1"));
        expected_inspection(&s, &c, "v", "x", true);
        expected_inspection(&s, &c, "v", "p", false);
        assert_eq!(refusal(&s, &c, &route, "ACC-001")["tier"], 1);
        inspection(&mut s, "management", &c);
        expected_inspection(&s, &c, "v", "x", true);
        expected_inspection(&s, &c, "v", "p", true);
        assert_eq!(refusal(&s, &c, &route, "ACC-001")["tier"], 2);
    }

    fn assert_refusal_records(t: &Transition, refusal: &Value, tier: u8) {
        assert_eq!(refusal["tier"], tier);
        for event in ["access-decision", "request-ended"] {
            let data = &t.records.iter().find(|r| r["type"] == event).unwrap()["data"];
            assert_eq!(data["refusalTier"], refusal["tier"]);
            assert!(data.get("exists").is_none() && data.get("conduits").is_none());
            assert!(data["target"].is_null() || data["target"].is_string());
        }
    }

    #[test]
    fn id_retirement_checks_the_pool_and_records_the_diagnostic_tier() {
        let (mut s, c) = inspector_fixture();
        item_mut(&mut s, "x")["owner"] = json!("sys");
        inspection(&mut s, "sys", &c);
        for tier in [1, 2] {
            expected_inspection(&s, &c, "v", "x", true);
            expected_inspection(&s, &c, "v", "sys", tier == 2);
            let t = crate::step(
                &s,
                crate::Input::Request {
                    evidence: evidence(),
                    object: "x".into(),
                    request: crate::Request {
                        sender: "v".into(),
                        caller: "v".into(),
                        conduit: "v-sys".into(),
                        target: "sys".into(),
                        operation: c.qualified("retire.v1"),
                    },
                },
                &c,
            )
            .unwrap();
            assert_refusal_records(
                &t,
                &t.reply["diagnostics"][0]["properties"]["refusal"],
                tier,
            );
            if tier == 1 {
                inspection(&mut s, "management", &c);
            }
        }
    }

    #[test]
    fn id_refusal_cannot_use_a_foreign_live_conduit_for_disclosure() {
        let (mut s, c) = inspector_fixture();
        inspection(&mut s, "p", &c);
        inspection(&mut s, "management", &c);
        expected_inspection(&s, &c, "v", "p", true);
        expected_inspection(&s, &c, "v", "x", true);
        expected_inspection(&s, &c, "v", "management", false);

        let request = crate::Request {
            sender: "v".into(),
            caller: "v".into(),
            conduit: "root-management".into(),
            target: "management".into(),
            operation: c.qualified("retire.v1"),
        };
        let t = crate::step(
            &s,
            crate::Input::Request {
                evidence: evidence(),
                object: "x".into(),
                request,
            },
            &c,
        )
        .unwrap();
        let r = &t.reply["diagnostics"][0]["properties"]["refusal"];
        assert_refusal_records(&t, r, 1);
        assert_eq!(r["operation"], c.qualified("retire.v1"));
        assert_eq!(
            r["named"],
            json!({"tool":"management.retire.v1","conduit":"management","objects":["x"]})
        );
        for key in ["target", "exists", "conduits"] {
            assert!(r.get(key).is_none());
        }

        let root_route =
            json!({"consumer":"root","conduit":"v-x","operation":c.qualified("retire.v1")});
        let r = refusal(&s, &c, &root_route, "ACC-001");
        assert_eq!(r["tier"], 2);
        assert_eq!(r["target"], json!({"kind":"Resource","name":"x","id":"x"}));
        assert_eq!(r["exists"], true);
        assert_eq!(r["conduits"], json!([]));
    }

    #[test]
    fn unimplemented_authorizing_routes_keep_non_root_refusals_at_tier_one() {
        let (mut s, c) = inspector_fixture();
        inspection(&mut s, "p", &c);
        expected_inspection(&s, &c, "v", "x", true);
        expected_inspection(&s, &c, "v", "p", false);
        expected_inspection(&s, &c, "v", "management", false);
        // sign-in.v1's route is built (order 048a-5b); its tier 1 is pinned by
        // sign_in_access_refuses_out_of_scope_callers_without_detail.
        for op in ["enroll-machine.v1", "admit-machine.v1", "refuse-machine.v1"] {
            let operation = c.qualified(op);
            item_mut(&mut s, "v-x")["operations"] = json!([operation]);
            let route = access_route(
                &s,
                &request("v", &format!("x.{op}"), json!({"object":"x"})),
                &c,
            );
            let r = refusal(&s, &c, &route, "ACC-001");
            assert_eq!(r["operation"], operation);
            assert_eq!(r["tier"], 1, "{op}");
            assert!(r.get("target").is_none());
        }
    }

    fn sign_in_fixture() -> (State, Context) {
        let (mut state, mut c) = fixture();
        let operation = c.qualified("sign-in.v1");
        let contracts = &mut c.core_environment.scopes.get_mut("core").unwrap().contracts;
        contracts.insert(
            "sign-in.v1".into(),
            json!({"kind":"Operation","metadata":{"name":"sign-in.v1"},
                "spec":{"inputSchema":{"type":"object","required":["object"],
                    "properties":{"object":{"type":"object"}}},
                    "outputSchema":{"type":"object","required":["modelAccount"],
                        "properties":{"modelAccount":{"type":"string"}}},"effect":"Sign in"}}),
        );
        for name in ["fleet-management.v1", "pool-management.v1"] {
            contracts.insert(
                name.into(),
                json!({"kind":"Capability","metadata":{"name":name},
                    "spec":{"operations":[operation]}}),
            );
        }
        contracts.get_mut("type.v1").unwrap()["spec"]["offers"] =
            json!(["#test.v1", "#fleet-management.v1", "#pool-management.v1"]);
        for (id, name, kind, owner) in [
            ("f", "f", "Fleet", None),
            ("f2", "f2", "Fleet", None),
            ("p", "p", "Pool", None),
            ("v", "v", "Interface", None),
            ("w", "w", "Interface", None),
            ("signed-object-id", "signed", "Agent", Some("f")),
            ("s2", "s2", "Agent", Some("f")),
            ("x", "x", "Resource", Some("p")),
        ] {
            let mut object = json!({"id":id,"name":name,"kind":kind,"state":"ready",
                "type":c.qualified("type.v1"),"config":{},"schema_environment":c.core_environment,
                "contract_scope":"core"});
            if let Some(owner) = owner {
                object["owner"] = json!(owner);
            }
            state.objects.push(object);
        }
        for (id, consumer, target) in [
            ("r-f", "root", "f"),
            ("r-p", "root", "p"),
            ("v-f", "v", "f"),
            ("v-f2", "v", "f2"),
            ("v-p", "v", "p"),
            ("s2-f", "s2", "f"),
        ] {
            state.objects.push(
                json!({"kind":"Conduit","id":id,"name":id,"local_name":target,
                "consumer":consumer,"target":target,"state":"ready","open":true,
                "protocol":"mcp","operations":[operation]}),
            );
        }
        state.objects.push(
            json!({"kind":"Conduit","id":"w-v","name":"w-v","local_name":"v",
            "consumer":"w","target":"v","state":"ready","open":true,"protocol":"mcp","operations":[]}),
        );
        state
            .invocations
            .push(json!({"id":"call","target":"v","caller":"w",
            "conduit":"w-v","state":"in-progress"}));
        (state, c)
    }

    #[test]
    fn sign_in_access_refuses_out_of_scope_callers_without_detail() {
        let (mut state, c) = sign_in_fixture();
        let unscoped = state.clone();
        for target in ["f", "f2"] {
            state
                .objects
                .push(json!({"kind":"Conduit","id":format!("v-inspect-{target}"),
                "name":format!("v-inspect-{target}"),"local_name":format!("inspect-{target}"),
                "consumer":"v","target":target,"open":true,"state":"ready",
                "protocol":"mcp","operations":[c.qualified("inspect.v1")]}));
        }
        let signed = json!({"kind":"Agent","name":"signed"});
        let resource = json!({"kind":"Resource","name":"x"});
        let evidence = evidence();
        let view = access::PublicationView::new(&state, &c);
        for (sender, tool, subject) in [
            ("root", "f.sign-in.v1", &signed),
            ("root", "p.sign-in.v1", &resource),
            ("v", "f.sign-in.v1", &signed),
        ] {
            let request = request(sender, tool, json!({"object":subject}));
            let verdict = access::evaluate(&state, &view, &request, &c, false).unwrap();
            assert_eq!(verdict.reason, None, "{sender} {tool}");
            let mut route = verdict.route;
            route["tool"] = json!(request.tool);
            assert!(
                crate::sign_in::preflight(&state, &route, &request, &evidence.time, &c).is_ok(),
                "{sender} {tool}"
            );
        }

        let missing = json!({"kind":"Agent","name":"nobody"});
        for (state, sender, tool, subject, serving, rule) in [
            (&state, "v", "f2.sign-in.v1", &signed, None, "ACC-033"),
            (&state, "s2", "f.sign-in.v1", &signed, None, "LGN-004"),
            (&state, "v", "p.sign-in.v1", &resource, None, "ACC-033"),
            (
                &state,
                "v",
                "f.sign-in.v1",
                &signed,
                Some("call"),
                "LGN-004",
            ),
            (
                &state,
                "v",
                "f2.sign-in.v1",
                &missing,
                Some("call"),
                "LGN-004",
            ),
            (&state, "v", "f.sign-in.v1", &missing, None, "ACC-033"),
            (&unscoped, "v", "f.sign-in.v1", &signed, None, "ACC-033"),
        ] {
            let mut request = request(sender, tool, json!({"object":subject}));
            request.serving = serving.map(str::to_owned);
            let mut t = transition(state.clone());
            access::decide(&mut t, &evidence, &request, &c).unwrap();
            assert_eq!(t.reply["reason"], "refused", "{sender} {tool}: {}", t.reply);
            let diagnostics = t.reply["diagnostics"].as_array().unwrap();
            assert_eq!(diagnostics.len(), 1);
            let diagnostic = &diagnostics[0];
            assert_eq!(diagnostic["ruleId"], rule, "{sender} {tool}: {}", t.reply);
            let refusal = &diagnostic["properties"]["refusal"];
            assert_eq!(refusal["tier"], 1);
            for key in ["target", "conduits", "exists"] {
                assert!(refusal.get(key).is_none(), "{sender} {tool}: {refusal}");
            }
            let cause = if rule == "LGN-004" {
                "Only an Interface acting on its own behalf may sign in with the required Conduit; a scoped Interface signs in only Agents of its scoped Fleets, and Resources remain root's; other consumers may not open a Conduit listing sign-in."
            } else {
                concat!(
                    "the named Agent's owning Fleet, from an Interface acting on its own behalf; ",
                    "a Resource only from root, through its owning Pool (LGN-004)."
                )
            };
            assert!(
                diagnostic["message"]["text"]
                    .as_str()
                    .unwrap()
                    .ends_with(cause)
            );
            let reply = t.reply.to_string();
            for detail in [
                "signed-object-id",
                "account",
                "in progress",
                "conflict",
                "invalid",
            ] {
                assert!(!reply.contains(detail), "{sender} {tool}: {reply}");
            }
        }
    }

    #[test]
    fn sign_in_rejects_a_resolved_object_after_access() {
        let (state, c) = sign_in_fixture();
        let args = json!({"object":{"kind":"Agent","id":"signed-object-id"}});
        let reason = format!("{}reason", c.meta_prefix);
        for (sender, tool) in [("root", "f.sign-in.v1"), ("v", "f2.sign-in.v1")] {
            let mut request = request(sender, tool, args.clone());
            request.client_capabilities = Some(json!({"elicitation":{"url":{}}}));
            let mut t = transition(state.clone());
            crate::requests::invoke(&mut t, &evidence(), &request, None, &c).unwrap();
            if sender == "root" {
                assert_eq!(t.reply["_meta"][&reason], "invalid");
                assert_cause(&t.reply, "LIF-031", "Agent/signed-object-id");
            } else {
                assert_eq!(t.reply["_meta"][&reason], "refused");
                assert_eq!(
                    t.reply["structuredContent"]["diagnostics"][0]["ruleId"],
                    "ACC-033"
                );
            }
            assert!(t.external_intents.is_empty());
            assert_eq!(t.state.invocations, state.invocations);
        }
    }

    #[test]
    fn sign_in_keyed_repeats_require_url_elicitation() {
        let (mut state, c) = sign_in_fixture();
        let operation = c.qualified("sign-in.v1");
        let hook = c.qualified("model-account-hook.v1");
        let outcome = format!("{}outcome", c.meta_prefix);
        let reason = format!("{}reason", c.meta_prefix);
        let fleet = item_mut(&mut state, "f");
        fleet["resolved_implementations"][&operation] = json!({"source":"controller","item":{}});
        let agent = item_mut(&mut state, "signed-object-id");
        let mut environment = c.core_environment.clone();
        let contracts = &mut environment.scopes.get_mut("core").unwrap().contracts;
        contracts.get_mut("type.v1").unwrap()["spec"]["signIn"] =
            json!({"modelAccount":"/account"});
        contracts.insert(
            "model-account-hook.v1".into(),
            json!({"kind":"Operation",
            "metadata":{"name":"model-account-hook.v1"},"spec":{"outputSchema":{"type":"object",
                "required":["modelAccount"],"properties":{"modelAccount":{"type":["string","null"]}}}}}),
        );
        let indexes = json!({"core":contracts});
        agent["held"] =
            json!({"environment":environment,"indexes":indexes,"contexts":{},"scope":"core"});
        agent["config"] = json!({"account":"primary-account"});
        agent["resolved_implementations"][&hook] =
            json!({"source":"project","item":{"command":["test"]}});

        let args = json!({"object":{"kind":"Agent","name":"signed"}});
        let without_url = request("root", "f.sign-in.v1", args);
        let mut with_url = without_url.clone();
        with_url.client_capabilities = Some(json!({"elicitation":{"url":{}}}));
        let invoke = |state: &State, request: &AccessRequest| {
            let mut t = transition(state.clone());
            let mut fresh = evidence();
            fresh.ids.retain(|id| !state.allocated_ids.contains(id));
            crate::requests::invoke(&mut t, &fresh, request, Some("same-key".into()), &c).unwrap();
            t
        };
        let pending = invoke(&state, &with_url);
        assert_eq!(pending.reply["pending"], true, "{}", pending.reply);
        assert_eq!(pending.external_intents.len(), 1);
        let mut fresh = evidence();
        fresh
            .ids
            .retain(|id| !pending.state.allocated_ids.contains(id));
        let ready = crate::step(
            &pending.state,
            crate::Input::Complete {
                evidence: fresh.clone(),
                invocation: pending.reply["hook"].as_str().unwrap().into(),
                attempt: 1,
                completion: crate::requests::advertised_extension(&c),
            },
            &c,
        )
        .unwrap();
        fresh
            .ids
            .retain(|id| !ready.state.allocated_ids.contains(id));
        let ended = crate::step(
            &ready.state,
            crate::Input::Complete {
                evidence: fresh,
                invocation: pending.reply["hook"].as_str().unwrap().into(),
                attempt: 1,
                completion: crate::requests::Completion::Result {
                    result: json!({"isError":false,
                        "_meta":{&outcome:"succeeded"},
                "structuredContent":{"modelAccount":"primary-account"}}),
                },
            },
            &c,
        )
        .unwrap();
        assert_eq!(
            ended.reply["_meta"][&outcome], "succeeded",
            "{}",
            ended.reply
        );

        for state in [&pending.state, &ended.state] {
            let rejected = invoke(state, &without_url);
            let error = &rejected.reply["error"];
            assert_eq!(error["code"], -32021, "{}", rejected.reply);
            assert_eq!(error["data"][&reason], "invalid");
            assert_eq!(
                error["data"]["requiredCapabilities"],
                json!({"elicitation":{"url":{}}})
            );
            assert_eq!(error["data"]["diagnostics"][0]["ruleId"], "IFC-049");
            assert!(rejected.external_intents.is_empty());
            assert_eq!(rejected.state.invocations, state.invocations);
        }
        let replayed = invoke(&ended.state, &with_url);
        assert_eq!(
            replayed.reply["structuredContent"],
            json!({"modelAccount":"primary-account"})
        );
        assert!(replayed.external_intents.is_empty());
    }

    #[test]
    fn answer_refusals_disclose_only_the_authority_the_caller_may_inspect() {
        let (mut s, c) = inspector_fixture();
        let operation = c.qualified("answer.v1");
        item_mut(&mut s, "v-x")["operations"] = json!([operation]);
        inspection(&mut s, "p", &c);
        s.invocations.push(
            json!({"id":"setup","operation":c.qualified("set-up.v1"),"object":"x",
            "state":"failed","ended":{"time":"2026-11-09T12:00:00Z","outcome":"failed"}}),
        );
        let route = |state: &State, action| {
            access_route(
                state,
                &request(
                    "v",
                    "x.answer.v1",
                    json!({"action":action,"answer":"dismissed"}),
                ),
                &c,
            )
        };
        let wrong_target = refusal(&s, &c, &route(&s, "setup"), "ACC-033");
        assert_eq!(wrong_target["tier"], 1);
        assert!(wrong_target.get("target").is_none());

        inspection(&mut s, "management", &c);
        let wrong_target = refusal(&s, &c, &route(&s, "setup"), "ACC-033");
        assert_eq!(wrong_target["tier"], 2);
        assert_eq!(wrong_target["target"]["id"], "p");
        assert_eq!(wrong_target["conduits"][0]["as"], "p");

        // Through a closed Conduit whose kept target, x, is not the authorizing one, p.
        let mut closed_state = s.clone();
        closed_state.objects.retain(|o| o["id"] != "v-x");
        let mut closed = stone(&closed_state, "answer", "v", "x", "2026-11-11T13:00:00Z");
        closed["localName"] = json!("x");
        closed["operations"] = json!([operation]);
        closed_state.tombstones.insert("answer".into(), closed);
        let closed_route = route(&closed_state, "setup");
        assert_eq!(closed_route["conduit"], Value::Null);
        let wrong_target = refusal(&closed_state, &c, &closed_route, "ACC-033");
        assert_eq!(wrong_target["tier"], 2);
        assert_eq!(wrong_target["target"]["id"], "p");
        assert_eq!(wrong_target["conduits"][0]["as"], "p");
        item_mut(&mut closed_state, "v-p")["open"] = json!(false);
        let ineligible = refusal(&closed_state, &c, &route(&closed_state, "setup"), "PND-009");
        assert_eq!(ineligible["tier"], 1);
        assert_eq!(
            ineligible,
            refusal(
                &closed_state,
                &c,
                &route(&closed_state, "missing"),
                "PND-009"
            )
        );

        item_mut(&mut s, "v-p")["open"] = json!(false);
        let ineligible = refusal(&s, &c, &route(&s, "setup"), "PND-009");
        assert_eq!(ineligible["tier"], 1);
        assert_eq!(
            ineligible,
            refusal(&s, &c, &route(&s, "missing"), "PND-009")
        );

        item_mut(&mut s, "root-management")["operations"] = json!([operation]);
        let root = |action| {
            access_route(
                &s,
                &request("root", "management.answer.v1", json!({"action":action})),
                &c,
            )
        };
        let mut serving = root("setup");
        serving["serving"] = json!("parent");
        let unknown = refusal(&s, &c, &root("missing"), "PND-009");
        assert_eq!(unknown["tier"], 2);
        assert_eq!(unknown["target"]["id"], "management");
        assert_eq!(unknown, refusal(&s, &c, &serving, "PND-009"));
    }

    fn submit_registration(s: &State, c: &Context, owner: &str) -> Transition {
        crate::step(
            s,
            crate::Input::Submit {
                evidence: evidence(),
                request: crate::Request {
                    sender: "v".into(),
                    caller: "v".into(),
                    conduit: "v-register".into(),
                    target: "management".into(),
                    operation: c.qualified("register.v1"),
                },
                documents: vec![json!({"kind":"Resource","from":"template","owner":owner})],
            },
            c,
        )
        .unwrap()
    }

    fn registration_fixture() -> (State, Context) {
        let (mut s, c) = inspector_fixture();
        s.objects.push(
            json!({"kind":"Conduit","id":"v-register","name":"v-register",
            "local_name":"register","consumer":"v","target":"management","open":true,
            "state":"ready","protocol":"mcp","operations":[c.qualified("register.v1")]}),
        );
        inspection(&mut s, "sys", &c);
        (s, c)
    }

    #[test]
    fn tier_two_checks_management_and_the_live_registration_owner() {
        let (mut s, c) = registration_fixture();
        for tier in [1, 2] {
            expected_inspection(&s, &c, "v", "management", true);
            expected_inspection(&s, &c, "v", "p", tier == 2);
            let t = submit_registration(&s, &c, "p");
            let diagnostic = &t.reply["diagnostics"][0];
            assert_eq!(diagnostic["ruleId"], "ACC-033");
            assert_eq!(t.reply["reason"], "refused");
            assert!(
                t.records
                    .iter()
                    .filter(|r| r["data"].get("ruleId").is_some())
                    .all(|r| r["data"]["ruleId"] == "ACC-033")
            );
            assert_refusal_records(&t, &diagnostic["properties"]["refusal"], tier);
            inspection(&mut s, "management", &c);
        }
    }

    #[test]
    fn registration_owner_given_by_id_needs_inspection_of_that_pool() {
        let (mut s, c) = registration_fixture();
        item_mut(&mut s, "p")["name"] = json!("pool-p");
        expected_inspection(&s, &c, "v", "management", true);
        expected_inspection(&s, &c, "v", "p", false);
        let t = submit_registration(&s, &c, "p");
        let diagnostic = &t.reply["diagnostics"][0];
        assert_eq!(diagnostic["ruleId"], "ACC-033");
        assert_refusal_records(&t, &diagnostic["properties"]["refusal"], 1);
    }

    #[test]
    fn invoke_and_access_record_the_diagnostic_tier() {
        let (mut s, c) = inspector_fixture();
        inspection(&mut s, "p", &c);
        expected_inspection(&s, &c, "v", "x", true);
        let r = request("v", "x.ping.v1", json!({}));
        let t = crate::step(
            &s,
            crate::Input::Invoke {
                evidence: evidence(),
                request: r.clone(),
                key: None,
                archive: None,
            },
            &c,
        )
        .unwrap();
        assert_refusal_records(
            &t,
            &t.reply["error"]["data"]["diagnostics"][0]["properties"]["refusal"],
            2,
        );
        let mut t = transition(s);
        access::decide(&mut t, &evidence(), &r, &c).unwrap();
        assert_refusal_records(&t, &t.reply["diagnostics"][0]["properties"]["refusal"], 2);
    }

    fn stone(s: &State, id: &str, consumer: &str, target: &str, time: &str) -> Value {
        json!({"id":id,"object":{"kind":"Conduit","id":format!("closed-{id}"),"name":id},
            "consumer":inventory::endpoint(s, &json!(consumer)),"target":inventory::endpoint(s, &json!(target)),
            "time":time,"localName":"y","protocol":"mcp","operations":["example.org/p#op"]})
    }

    #[test]
    fn closed_conduits_follow_live_ones_and_only_the_senders_are_used() {
        let (mut s, c) = inspector_fixture();
        let route = access_route(&s, &request("root", "y.op", json!({})), &c);
        expected_inspection(&s, &c, "root", "x", false);
        s.tombstones.insert(
            "a-later".into(),
            stone(&s, "a-later", "root", "x", "2026-11-11T13:00:00.001Z"),
        );
        let r = refusal(&s, &c, &route, "ACC-001");
        assert_eq!(r["target"], json!({"kind":"Resource","name":"x","id":"x"}));
        assert_eq!(r["exists"], false);
        assert_eq!(
            r["conduits"],
            json!([{"name":"a-later","as":"y","state":"closed","protocol":"mcp","operations":["example.org/p#op"]}])
        );
        item_mut(&mut s, "v-x")["consumer"] = json!("root");
        s.tombstones.insert(
            "z-earlier".into(),
            stone(&s, "z-earlier", "root", "x", "2026-11-11T13:00:00Z"),
        );
        s.tombstones.insert(
            "foreign".into(),
            stone(&s, "foreign", "agent", "management", "2026-11-11T13:00:02Z"),
        );
        let r = refusal(&s, &c, &route, "ACC-001");
        assert_eq!(r["target"]["id"], "x");
        let names: Vec<_> = r["conduits"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| &p["name"])
            .collect();
        assert_eq!(json!(names), json!(["v-x", "z-earlier", "a-later"]));
        let by_id =
            json!({"consumer":"root","conduit":"closed-z-earlier","operation":"example.org/p#op"});
        assert_eq!(refusal(&s, &c, &by_id, "ACC-001"), {
            let mut expected = r;
            expected["named"] = json!({});
            expected["operation"] = json!("example.org/p#op");
            expected
        });
        let route = access_route(&s, &request("agent", "y.op", json!({})), &c);
        expected_inspection(&s, &c, "agent", "management", false);
        let r = refusal(&s, &c, &route, "ACC-001");
        assert_eq!(r["tier"], 1);
        assert_eq!(r["operation"], "y.op");
        assert_eq!(r["named"], json!({"tool":"y.op"}));
        for key in ["target", "exists", "conduits"] {
            assert!(r.get(key).is_none());
        }
    }

    #[test]
    fn closed_conduit_routes_controller_operations_without_reconstructing_the_tool() {
        let (mut s, c) = inspector_fixture();
        for target in ["management", "p"] {
            inspection(&mut s, target, &c);
        }
        expected_inspection(&s, &c, "v", "management", false);
        expected_inspection(&s, &c, "v", "p", true);
        expected_inspection(&s, &c, "v", "x", true);
        let mut closed = stone(&s, "retire", "v", "management", "2026-11-11T13:00:00Z");
        closed["localName"] = json!("m");
        closed["operations"] = json!([c.qualified("retire.v1")]);
        s.tombstones.insert("retire".into(), closed);
        let route = access_route(&s, &request("v", "m.retire.v1", json!({"object":"x"})), &c);
        let r = refusal(&s, &c, &route, "ACC-001");
        assert_eq!(r["tier"], 2);
        assert_eq!(r["operation"], "m.retire.v1");
        assert!(r["named"].get("conduit").is_none());
        s.tombstones.get_mut("retire").unwrap()["operations"] = json!(["example.org/p#retire.v1"]);
        assert_eq!(refusal(&s, &c, &route, "ACC-001")["tier"], 1);
        s.tombstones.get_mut("retire").unwrap()["operations"] = json!([]);
        assert_eq!(refusal(&s, &c, &route, "ACC-001")["tier"], 2);
    }

    #[test]
    fn tier_two_omits_a_tombstone_outside_the_senders_inventory_visibility() {
        let (mut s, c) = inspector_fixture();
        inspection(&mut s, "p", &c);
        s.objects
            .push(json!({"kind":"Pool","name":"q","id":"q","state":"ready"}));
        expected_inspection(&s, &c, "v", "x", true);
        expected_inspection(&s, &c, "v", "q", false);
        let mut closed = stone(&s, "hidden", "v", "x", "2026-11-11T13:00:00Z");
        closed["target"]["owner"] = json!({"kind":"Pool","name":"q","id":"q"});
        s.tombstones.insert("hidden".into(), closed);
        let route = access_route(&s, &request("v", "x.op", json!({})), &c);
        let r = refusal(&s, &c, &route, "ACC-001");
        assert_eq!(r["tier"], 2);
        assert_eq!(
            r["conduits"],
            json!([{"name":"v-x","as":"x","state":"open","protocol":"mcp","operations":[]}])
        );
        let hidden_route = access_route(&s, &request("v", "y.op", json!({})), &c);
        assert_eq!(refusal(&s, &c, &hidden_route, "ACC-001")["tier"], 1);
    }
    fn verdict(s: &State, c: &Context, r: &AccessRequest) -> String {
        let v = access::evaluate(s, &access::PublicationView::new(s, c), r, c, true).unwrap();
        assert_eq!(v.reason, Some("refused"));
        v.rules[0].into()
    }
    #[test]
    fn retired_sender_precedes_missing_tool() {
        let (mut s, c) = fixture();
        s.objects[1]["state"] = json!("retired");
        assert_eq!(
            verdict(&s, &c, &request("agent", "absent.list.v1", json!({}))),
            "ACC-039"
        );
    }
    #[test]
    fn secret_on_presented_conduit_is_sec007() {
        let (s, c) = fixture();
        assert_eq!(
            verdict(
                &s,
                &c,
                &request("agent", "management.get-secret.v1", json!({}))
            ),
            "SEC-007"
        );
    }
    #[test]
    fn secret_operations_cannot_be_called_by_an_actor() {
        let (mut s, c) = fixture_with_operations(&["set-secret.v1"]);
        s.objects.push(json!({"kind":"Conduit","id":"serve-agent","name":"serve-agent","consumer":"root","target":"agent","state":"ready","open":true,"protocol":"mcp","operations":[]}));
        s.invocations.push(json!({"id":"call","target":"agent","caller":"root","conduit":"serve-agent","state":"in-progress","filters":[]}));
        for (op, rule) in [("get-secret.v1", "SEC-007"), ("set-secret.v1", "SEC-026")] {
            for (sender, serving) in [("root", None), ("agent", None), ("agent", Some("call"))] {
                let path = item_mut(&mut s, &format!("{sender}-management"));
                path["operations"] = json!([c.qualified(op)]);
                let mut r = request(
                    sender,
                    &format!("management.{op}"),
                    json!({"value":"sensitive-test-fragment"}),
                );
                r.serving = serving.map(str::to_owned);
                let mut t = transition(s.clone());
                crate::requests::invoke(&mut t, &evidence(), &r, None, &c).unwrap();
                assert!(t.external_intents.is_empty());
                assert!(
                    t.records.iter().any(|r| r["data"]["ruleId"] == rule),
                    "{sender}: {op}"
                );
                assert!(
                    !serde_json::to_string(&t.state)
                        .unwrap()
                        .contains("sensitive-test-fragment")
                );
                assert!(!t.reply.to_string().contains("sensitive-test-fragment"));
            }
        }
        s.objects.push(json!({"kind":"Conduit","id":"forbidden","name":"forbidden","consumer":"other","target":"management","state":"registered","open":false,"operations":[c.qualified("set-secret.v1")]}));
        assert_eq!(
            verdict(
                &s,
                &c,
                &request("root", "access.open.v1", json!({"conduit":"forbidden"}))
            ),
            "SEC-026"
        );
    }
    #[test]
    fn secret_on_unready_conduit_is_acc001() {
        let (mut s, c) = fixture();
        s.objects
            .iter_mut()
            .find(|o| o["id"] == "agent-management")
            .unwrap()["state"] = json!("registered");
        assert_eq!(
            verdict(
                &s,
                &c,
                &request("agent", "management.get-secret.v1", json!({}))
            ),
            "ACC-001"
        );
    }
    #[test]
    fn reserved_operation_precedes_routing() {
        let (mut s, c) = fixture();
        s.objects[3]["state"] = json!("retired");
        assert_eq!(
            verdict(
                &s,
                &c,
                &request("agent", "management.reserved.v1", json!({}))
            ),
            "ACC-032"
        );
    }
    #[test]
    fn agent_registration_precedes_routing() {
        let (s, c) = fixture();
        assert_eq!(
            verdict(
                &s,
                &c,
                &request(
                    "agent",
                    "access.register.v1",
                    json!({"documents":[{"kind":"Agent","from":"x"}]})
                )
            ),
            "ACC-057"
        );
    }
    #[test]
    fn bound_precedes_root_consumer_and_secret_open_checks() {
        let (mut s, c) = fixture();
        s.objects
            .iter_mut()
            .find(|o| o["id"] == "agent-access")
            .unwrap()["requirements"] = json!({"limit":{"requirement":c.qualified("bound.v1"),"arguments":{"targets":[],"pools":[],"operations":[]}}});
        s.objects.push(json!({"kind":"Conduit","id":"named","name":"named","consumer":"root","target":"management","state":"registered","open":false,"operations":[c.qualified("get-secret.v1")]}));
        let r = request("agent", "access.open.v1", json!({"conduit":"named"}));
        assert_eq!(verdict(&s, &c, &r), "ACC-029");
        s.objects.last_mut().unwrap()["consumer"] = json!("agent");
        assert_eq!(verdict(&s, &c, &r), "ACC-029");
    }
    #[test]
    fn registration_owner_authority_precedes_root_consumer() {
        let (s, c) = fixture();
        assert_eq!(
            verdict(
                &s,
                &c,
                &request(
                    "agent",
                    "management.register.v1",
                    json!({"documents":[{"kind":"Resource","from":"x","owner":"owners"},{"kind":"Conduit","consumer":"root"}]})
                )
            ),
            "ACC-033"
        );
    }
    #[test]
    fn registration_boundary_orders_acc001_acc057_acc033() {
        let (mut s, c) = fixture();
        s.objects.push(
            json!({"kind":"Fleet","id":"fleet-owners","name":"fleet-owners","state":"ready"}),
        );
        let req = crate::Request {
            sender: "agent".into(),
            caller: "agent".into(),
            conduit: "agent-management".into(),
            target: "management".into(),
            operation: c.qualified("register.v1"),
        };
        for (permitted, kind, want) in [
            (false, "Agent", "ACC-001"),
            (true, "Agent", "ACC-057"),
            (true, "Resource", "ACC-033"),
        ] {
            let mut t = transition(s.clone());
            if !permitted {
                t.state
                    .objects
                    .iter_mut()
                    .find(|o| o["id"] == req.conduit)
                    .unwrap()["open"] = json!(false);
            }
            let empty = crate::packages::Project {
                manifest: None,
                documents: vec![],
                directory: None,
            };
            let project = crate::packages::Project {
                documents: vec![
                    json!({"kind":kind,"from":"x","owner":if kind == "Agent" {"fleet-owners"} else {"owners"}}),
                ],
                ..empty.clone()
            };
            assert!(!t.state.objects.iter().any(|path| crate::permits(
                path,
                &req.sender,
                &project.documents[0]["owner"],
                &req.operation,
            )));
            crate::registration::register(&mut t, vec![], empty, project, &evidence(), &req, &c)
                .unwrap();
            assert_eq!(t.reply["diagnostics"][0]["ruleId"], want);
            assert!(
                t.records
                    .iter()
                    .all(|r| r["data"]["ruleId"] == want && r["data"]["refusalTier"] == 1)
            );
        }
    }
    #[test]
    fn ids_request_missing_authority_precedes_lif034() {
        let (mut s, c) = fixture();
        s.objects[5]["first_start"] = json!(true);
        let req = crate::Request {
            sender: "agent".into(),
            caller: "agent".into(),
            conduit: "missing".into(),
            target: "management".into(),
            operation: c.qualified("retire.v1"),
        };
        let t = crate::step(
            &s,
            crate::Input::Request {
                evidence: evidence(),
                request: req,
                object: "owners".into(),
            },
            &c,
        )
        .unwrap();
        assert_eq!(t.reply["diagnostics"][0]["ruleId"], "ACC-001");
    }
    #[test]
    fn tiers_and_ids_conduit_follow_sender() {
        let (s, c) = fixture();
        for (sender, want) in [
            (Some("root"), 2),
            (Some("agent"), 1),
            (Some("other"), 1),
            (None, 1),
        ] {
            let route = json!({"consumer":sender,"conduit":sender.map(|s|format!("{s}-management")),"operation":c.qualified("list.v1"),"arguments":{}});
            let d = diagnostic(&s, &route, &c, "refused", "ACC-001").unwrap();
            let r = &d["properties"]["refusal"];
            assert_eq!(r["tier"], want);
            if want == 1 {
                for k in ["target", "exists", "conduits"] {
                    assert!(r.get(k).is_none());
                }
            } else {
                assert_eq!(r["target"]["id"], "management");
                assert_eq!(r["conduits"][0]["as"], "management");
            }
        }
    }
    #[test]
    fn operation_identification_ignores_open_and_operation_list() {
        let (mut s, c) = fixture();
        let path = s
            .objects
            .iter_mut()
            .find(|o| o["id"] == "agent-management")
            .unwrap();
        path["open"] = json!(false);
        path["operations"] = json!([]);
        assert_eq!(
            access_route(&s, &request("agent", "management.list.v1", json!({})), &c)["operation"],
            c.qualified("list.v1")
        );
        for tool in ["absent.list.v1", "management.missing.v1"] {
            assert_eq!(
                access_route(&s, &request("agent", tool, json!({})), &c)["operation"],
                tool
            );
        }
    }
    /// A package's operation may share an export name with the core's
    /// (spec/interface/implementation.yaml): the refusal names the package's.
    #[test]
    fn operation_identification_names_the_package_operation_on_a_name_collision() {
        let (mut s, c) = fixture();
        let mut env: schemas::Environment =
            serde_json::from_value(s.objects[0]["schema_environment"].clone()).unwrap();
        let mut project = env.scopes["core"].clone();
        project.address = "example.org/p".into();
        project
            .contracts
            .retain(|name, _| name == "list.v1" || name == "type.v1");
        project.contracts.get_mut("list.v1").unwrap()["spec"]["reservedToRoot"] = json!(true);
        project.contracts.insert(
            "cap.v1".into(),
            json!({"kind":"Capability","spec":{"operations":[]}}),
        );
        project.contracts.insert(
            "type.v1".into(),
            json!({"kind":"Type","spec":{"offers":["#cap.v1"]}}),
        );
        env.scopes.insert("project".into(), project);
        s.objects.push(json!({"kind":"Resource","id":"files","name":"files","from":c.qualified("files"),"type":"example.org/p#type.v1","state":"ready","config":{},"schema_environment":env,"contract_scope":"project"}));
        s.objects.push(json!({"kind":"Conduit","id":"agent-files","name":"agent-files","consumer":"agent","target":"files","local_name":"files","state":"ready","open":true,"operations":["example.org/p#list.v1"],"protocol":"mcp","schema_environment":env,"contract_scope":"project"}));
        let want = json!("example.org/p#list.v1");
        let r = request("agent", "files.list.v1", json!({}));
        assert_eq!(access_route(&s, &r, &c)["operation"], want);
        // access::decide, refused after selection found the Conduit's operation.
        let mut t = transition(s.clone());
        access::decide(&mut t, &evidence(), &r, &c).unwrap();
        assert_eq!(t.reply["reason"], "refused", "{}", t.reply);
        assert_eq!(
            t.reply["diagnostics"][0]["ruleId"], "ACC-032",
            "{}",
            t.reply
        );
        assert_eq!(
            t.reply["diagnostics"][0]["properties"]["refusal"]["operation"],
            want
        );
        // A refusal before selection: the unopened Conduit lists no operation, so the
        // spelling resolves in its Capability's package.
        let path = s
            .objects
            .iter_mut()
            .find(|o| o["id"] == "agent-files")
            .unwrap();
        path["open"] = json!(false);
        path["operations"] = json!([]);
        assert_eq!(access_route(&s, &r, &c)["operation"], want);
        let result = crate::step(
            &s,
            crate::Input::Invoke {
                evidence: evidence(),
                key: None,
                archive: None,
                request: r,
            },
            &c,
        )
        .unwrap();
        let d = &result.reply["error"]["data"]["diagnostics"][0];
        assert_eq!(d["ruleId"], "ACC-001", "{}", result.reply);
        assert_eq!(d["properties"]["refusal"]["operation"], want);
    }
    #[test]
    fn operation_identification_names_a_dependency_operation_the_conduit_does_not_list() {
        let (mut s, c) = fixture();
        let mut env: schemas::Environment =
            serde_json::from_value(s.objects[0]["schema_environment"].clone()).unwrap();
        let mut dep = env.scopes["core"].clone();
        dep.address = "example.org/dep".into();
        let fetch = dep.contracts["list.v1"].clone();
        dep.contracts.clear();
        dep.contracts.insert("fetch.v1".into(), fetch);
        dep.exports = Some(vec!["fetch.v1".into()]);
        let mut adapter = env.scopes["core"].clone();
        adapter.address = "example.org/adapter".into();
        adapter.contracts.retain(|name, _| name == "type.v1");
        adapter.contracts.insert(
            "cap.v1".into(),
            json!({"kind":"Capability","spec":{"operations":["example.org/dep#fetch.v1"]}}),
        );
        adapter
            .manifest
            .insert("example.org/dep".into(), "dep".into());
        env.scopes.insert("dep".into(), dep);
        adapter.contracts.insert(
            "type.v1".into(),
            json!({"kind":"Type","spec":{"offers":["#cap.v1"]}}),
        );
        env.scopes.insert("adapter".into(), adapter);
        let target = json!({"schema_environment":env,"contract_scope":"adapter"});
        assert!(schemas::operation(&target, "example.org/dep#fetch.v1", &c.core_package).is_ok());
        s.objects.push(json!({"kind":"Resource","id":"files","name":"files","from":c.qualified("files"),"type":"example.org/adapter#type.v1","state":"ready","config":{},"schema_environment":env,"contract_scope":"adapter"}));
        s.objects.push(json!({"kind":"Conduit","id":"agent-files","name":"agent-files","consumer":"agent","target":"files","local_name":"files","state":"ready","open":false,"protocol":"mcp","operations":[],"schema_environment":env,"contract_scope":"adapter"}));
        let r = request("agent", "files.fetch.v1", json!({}));
        assert_eq!(
            access_route(&s, &r, &c)["operation"],
            "example.org/dep#fetch.v1"
        );
    }
    #[test]
    fn named_uses_sender_on_onward_calls_and_keeps_object_order() {
        let (s, c) = fixture();
        let mut r = request(
            "agent",
            "management.list.v1",
            json!({"machine":"n","conduit":"c","object":"o"}),
        );
        r.serving = Some("root-call".into());
        let route = access_route(&s, &r, &c);
        assert_eq!(route["conduit"], "agent-management");
        let d = diagnostic(&s, &route, &c, "refused", "ACC-001").unwrap();
        let named = &d["properties"]["refusal"]["named"];
        assert_eq!(named["objects"], json!(["o", "c", "n"]));
        assert_eq!(named["conduit"], "management");
        let d = diagnostic(
            &s,
            &access_route(&s, &request("agent", "absent.list.v1", json!({})), &c),
            &c,
            "refused",
            "ACC-001",
        )
        .unwrap();
        assert!(d["properties"]["refusal"]["named"].get("conduit").is_none());
    }
    #[test]
    fn acc033_target_forms_do_not_resolve_hidden_owner_names() {
        let (mut s, c) = fixture();
        s.objects
            .push(json!({"kind":"Resource","id":"resource","name":"r","owner":"owners"}));
        s.objects
            .push(json!({"kind":"Agent","id":"peer","name":"peer","owner":"owners"}));
        for (op, args, target, want) in [
            ("register.v1", json!({}), "management", "management"),
            ("open.v1", json!({}), "access", "access"),
            (
                "retire-with-resources.v1",
                json!({"object":{"kind":"Pool","name":"as-written"}}),
                "owners",
                "the named Pool as-written",
            ),
            (
                "retire.v1",
                json!({"object":{"kind":"Resource","name":"r"}}),
                "management",
                "the owning Pool of the named Resource",
            ),
            (
                "retire.v1",
                json!({"object":{"kind":"Agent","name":"peer"}}),
                "management",
                "the owning Fleet of the named Agent",
            ),
            (
                "register.v1",
                json!({"documents":[{"kind":"Resource","from":"x","owner":"owners"}]}),
                "management",
                "management and the owning Pool owners",
            ),
            (
                "register.v1",
                json!({"documents":[{"kind":"Agent","from":"x","owner":{"kind":"Fleet","name":"owners"}}]}),
                "management",
                "management",
            ),
            ("control.v1", json!({}), "owners", "the named object itself"),
        ] {
            let route = json!({"consumer":"agent","operation":c.qualified(op),"arguments":args,"target":target});
            assert_eq!(acc033_target(&s, &route, &c, 1), want);
        }
        s.objects[5]["kind"] = json!("Fleet");
        let route = json!({"consumer":"agent","operation":c.qualified("register.v1"),"arguments":{"documents":[{"kind":"Agent","from":"x","owner":"owners"}]}});
        assert_eq!(
            acc033_target(&s, &route, &c, 1),
            "management and the owning Fleet owners"
        );
    }
    #[test]
    fn acc033_target_machine_inspection_respects_disclosure_and_templates() {
        let (mut state, c) = fixture();
        let mut route = json!({"consumer":"agent","operation":c.qualified("inspect.v1"),
            "tool":"other.inspect.v1","arguments":{"object":{"kind":"Machine","name":"lab"}}});
        let cause = "The request needs an open Conduit listing inspect.v1 to the named Machine or to management.";
        // The written reference can name a missing object, a template or a Machine.
        for subject in [
            None,
            Some(json!({"kind":"Machine","name":"lab","id":"template","spec":{}})),
            Some(json!({"kind":"Machine","name":"lab","id":"computer","state":"registered"})),
        ] {
            if let Some(item) = &subject {
                state.objects.push(item.clone());
            }
            let d = diagnostic(&state, &route, &c, "refused", "ACC-033").unwrap();
            assert_eq!(d["properties"]["refusal"]["tier"], 1);
            assert_eq!(d["properties"]["refusal"]["cause"], cause);
            assert_eq!(
                d["message"]["text"],
                format!("other.inspect.v1 is refused under ACC-033: {cause}")
            );
            let target = if subject
                .as_ref()
                .is_some_and(|item| item.get("spec").is_none())
            {
                "the named Machine or to management"
            } else {
                "management"
            };
            assert_eq!(acc033_target(&state, &route, &c, 2), target);
            if subject.is_some() {
                state.objects.pop();
            }
        }
        route["operation"] = json!(c.qualified("retire.v1"));
        assert_eq!(acc033_target(&state, &route, &c, 1), "management");
    }

    #[test]
    fn setup_and_retirement_keep_owner_requirement_when_owner_is_retired() {
        let (mut state, c) = fixture();
        for (kind, family) in [("Resource", "Pool"), ("Agent", "Fleet")] {
            state.objects.push(
                json!({"kind":family,"id":"retired-owner","name":"hidden-owner","state":"retired"}),
            );
            state
                .objects
                .push(json!({"kind":kind,"id":"member","name":"member","owner":"retired-owner"}));
            for op in ["set-up.v1", "retire.v1"] {
                let args = json!({"object":{"kind":kind,"name":"member"}});
                let r = request("root", &format!("management.{op}"), args);
                assert_eq!(verdict(&state, &c, &r), "ACC-033");
                let d = diagnostic(
                    &state,
                    &access_route(&state, &r, &c),
                    &c,
                    "refused",
                    "ACC-033",
                )
                .unwrap();
                assert_eq!(
                    d["properties"]["refusal"]["cause"],
                    format!(
                        "The request needs an open Conduit listing the operation to the owning {family} of the named {kind}."
                    )
                );
                assert!(
                    !d["message"]["text"]
                        .as_str()
                        .unwrap()
                        .contains("hidden-owner")
                );
            }
            let route = json!({"operation":c.qualified("inspect.v1"),"arguments":{"object":{"kind":kind,"name":"member"}}});
            assert_eq!(acc033_target(&state, &route, &c, 2), "management");
            state.objects.pop();
            state.objects.pop();
        }
    }

    #[test]
    fn tools_list_refusal_has_no_tool_and_tier_one() {
        let (s, c) = fixture();
        let mut t = transition(s);
        access::list(&mut t, &Identity::None, &c).unwrap();
        let r = &t.reply["diagnostics"][0]["properties"]["refusal"];
        assert_eq!(r["operation"], "tools/list");
        assert_eq!(r["named"], json!({}));
        assert_eq!(r["tier"], 1);
    }
    #[test]
    fn tables_are_explicit_and_selected_by_reason() {
        for table in [REFUSAL_CAUSES, REASON_CAUSES] {
            for (_, text) in table {
                assert!(!text.is_empty() && text.ends_with('.'));
            }
        }
        assert_ne!(
            cause("refused", "IFC-026").unwrap(),
            cause("unavailable", "IFC-026").unwrap()
        );
        assert_eq!(
            cause("refused", "IFC-026").unwrap(),
            REFUSAL_CAUSES
                .iter()
                .find(|(r, _)| *r == "IFC-026")
                .unwrap()
                .1
        );
        assert!(
            cause("invalid", "MISSING-000")
                .unwrap_err()
                .contains("MISSING-000")
        );
        let (s, c) = fixture();
        assert!(
            diagnostic(
                &s,
                &json!({"operation":"tools/list"}),
                &c,
                "invalid",
                "MISSING-000"
            )
            .is_err()
        );
    }
    #[test]
    fn error_text_uses_final_diagnostics_and_keeps_plain_content() {
        let (_, c) = fixture();
        for outcome in ["failed", "unknown"] {
            let mut reply = json!({"isError":true,"_meta":{"test/outcome":outcome},"content":[{"type":"text"},{"type":"text","text":"plain"}]});
            first_text(&mut reply, &c);
            assert_eq!(reply["content"][0]["text"], outcome);
            assert!(reply.get("structuredContent").is_none());
            reply["structuredContent"] =
                json!({"diagnostics":[{"level":"error","message":{"text":"final"}}]});
            first_text(&mut reply, &c);
            assert_eq!(reply["content"][0]["text"], format!("{outcome}: final"));
            assert_eq!(reply["content"][1]["text"], "plain");
        }
    }
    #[test]
    fn unreadable_authority_does_not_disclose_named_path_facts() {
        let (s, c) = fixture();
        let mut r = request("root", "management.list.v1", json!({}));
        r.authority_readable = false;
        let t = crate::step(
            &s,
            crate::Input::Invoke {
                evidence: evidence(),
                request: r,
                key: None,
                archive: None,
            },
            &c,
        )
        .unwrap();
        assert_eq!(
            t.reply["structuredContent"]["diagnostics"][0]["ruleId"],
            "ACC-037"
        );
        for record in &t.records {
            assert_eq!(record["data"]["ruleId"], "ACC-037");
            for key in ["conduit", "target", "operation"] {
                assert!(record["data"].get(key).is_none());
            }
        }
    }

    #[test]
    fn protocol_error_carries_message_diagnostic_and_record_rule() {
        let (s, c) = fixture();
        let t = crate::step(
            &s,
            crate::Input::Invoke {
                evidence: evidence(),
                request: request("root", "absent.list.v1", json!({})),
                key: None,
                archive: None,
            },
            &c,
        )
        .unwrap();
        assert_eq!(t.reply["error"]["code"], -32602);
        assert_eq!(t.reply["error"]["data"]["test/reason"], "refused");
        let d = &t.reply["error"]["data"]["diagnostics"][0];
        assert_eq!(d["ruleId"], "ACC-001");
        assert_eq!(
            t.reply["error"]["message"],
            format!(
                "No tool named absent.list.v1 is presented to this object. {}",
                d["message"]["text"].as_str().unwrap()
            )
        );
        assert!(t.records.iter().all(|r| r["data"]["ruleId"] == "ACC-001"
            && r["data"]["refusalTier"] == 2
            && r["data"].get("conduits").is_none()));
        let (state, context) = fixture();
        let malformed = crate::step(
            &state,
            crate::Input::Invoke {
                evidence: evidence(),
                request: request("root", "nope.bad#spelling", json!({})),
                key: None,
                archive: None,
            },
            &context,
        )
        .unwrap();
        assert_eq!(
            malformed.reply["error"]["data"]["diagnostics"][0]["properties"]["refusal"]["operation"],
            "nope.bad#spelling"
        );
        assert!(
            malformed
                .records
                .iter()
                .all(|r| r["data"].get("operation").is_none())
        );
    }
    #[test]
    fn tier_two_exists_resolves_ids_and_typed_names() {
        let (mut state, c) = fixture();
        state
            .objects
            .push(json!({"kind":"Machine","id":"machine-id","name":"local"}));
        let base = json!({"consumer":"root","conduit":"root-management", "operation":c.qualified("retire.v1")});
        for (arguments, exists) in [
            (json!({"object":"machine-id"}), true),
            (json!({"object":"machine-id"}), true),
            (json!({"object":"root-management"}), true),
            (json!({"conduit":"root-management"}), true),
            (json!({"conduit":"agent-management"}), true),
            (json!({"object":"local"}), false),
            (json!({"object":"local"}), false),
            (json!({"conduit":"missing"}), false),
            (json!({"machine":{"kind":"Machine","name":"local"}}), true),
            (json!({"machine":"local"}), true),
            (json!({"machine":"missing"}), false),
            (json!({"object":"machine-id","conduit":"missing"}), false),
        ] {
            let mut route = base.clone();
            route["arguments"] = arguments.clone();
            let diagnostic = diagnostic(&state, &route, &c, "refused", "LIF-034").unwrap();
            let refusal = &diagnostic["properties"]["refusal"];
            assert_eq!(refusal["exists"], exists, "{arguments}");
            let objects: Vec<_> = ["object", "conduit", "machine"]
                .into_iter()
                .filter_map(|key| arguments.get(key).cloned())
                .collect();
            assert_eq!(refusal["named"]["objects"], json!(objects));
        }
        // A Conduit's name can differ from its ID; only the conduit argument uses that name.
        state
            .objects
            .push(json!({"kind":"Conduit","id":"path-id","name":"bare-path"}));
        for (key, exists) in [
            ("conduit", true),
            ("object", false),
            ("object", false),
            ("machine", false),
        ] {
            let mut route = base.clone();
            route["arguments"] = json!({key:"bare-path"});
            assert_eq!(
                diagnostic(&state, &route, &c, "refused", "ACC-001").unwrap()["properties"]["refusal"]
                    ["exists"],
                exists
            );
        }
    }

    #[test]
    fn pool_replacement_explains_the_missing_declaration() {
        let (s, c) = fixture();
        let access = crate::step(
            &s,
            crate::Input::Access {
                evidence: evidence(),
                request: request(
                    "root",
                    "management.register-replacement.v1",
                    json!({"object":{"kind":"Pool","name":"owners"},"nested":"seat"}),
                ),
            },
            &c,
        )
        .unwrap();
        assert_eq!(access.reply["diagnostics"][0]["ruleId"], "LIF-009");
        let result = crate::step(
            &s,
            crate::Input::Invoke {
                evidence: evidence(),
                key: None,
                archive: None,
                request: request(
                    "root",
                    "management.register-replacement.v1",
                    json!({"object":{"kind":"Pool","name":"owners"},"nested":"seat"}),
                ),
            },
            &c,
        )
        .unwrap();
        let diagnostic = &result.reply["structuredContent"]["diagnostics"][0];
        assert_eq!(diagnostic["ruleId"], "LIF-009");
        assert!(
            diagnostic["message"]["text"]
                .as_str()
                .unwrap()
                .contains("nested")
        );
        assert!(result.external_intents.is_empty());
    }

    #[test]
    fn reconciliation_description_follows_authorizing_target_and_retired_fallback() {
        let (mut state, c) = fixture();
        state
            .objects
            .push(json!({"kind":"Resource","id":"resource","name":"member","owner":"owners"}));
        state
            .objects
            .push(json!({"kind":"Fleet","id":"fleet","name":"hidden-fleet","state":"ready"}));
        state
            .objects
            .push(json!({"kind":"Agent","id":"peer","name":"peer","owner":"fleet"}));
        for (invocation, want) in [
            (
                json!({"target":"resource"}),
                "the owning Pool of the named Resource",
            ),
            (
                json!({"target":"peer"}),
                "the owning Fleet of the named Agent",
            ),
            (
                json!({"management":true,"object":"resource","target":"owners"}),
                "the owning Pool of the named Resource",
            ),
            (
                json!({"management":true,"object":"peer","target":"fleet"}),
                "the owning Fleet of the named Agent",
            ),
            (
                json!({"management":true,"target":"management"}),
                "management",
            ),
            (json!({"management":true,"target":"access"}), "access"),
            (
                json!({"management":true,"object":"missing","target":"owners"}),
                "management",
            ),
            (json!({"target":"other"}), "management"),
        ] {
            let mut invocation = invocation;
            invocation["id"] = json!("prior");
            state.invocations = vec![invocation.clone()];
            let route = access_route(
                &state,
                &request(
                    "root",
                    "management.reconcile.v1",
                    json!({"invocation":"prior"}),
                ),
                &c,
            );
            assert_eq!(acc033_target(&state, &route, &c, 2), want, "{invocation}");
            let result = crate::step(
                &state,
                crate::Input::Invoke {
                    evidence: evidence(),
                    key: None,
                    archive: None,
                    request: request(
                        "root",
                        "management.reconcile.v1",
                        json!({"invocation":"prior"}),
                    ),
                },
                &c,
            )
            .unwrap();
            if want != "management" {
                let diagnostic = &result.reply["structuredContent"]["diagnostics"][0];
                assert_eq!(diagnostic["ruleId"], "ACC-033", "{invocation}");
                assert!(
                    diagnostic["message"]["text"]
                        .as_str()
                        .unwrap()
                        .contains(want)
                );
                assert!(
                    !diagnostic["message"]["text"]
                        .as_str()
                        .unwrap()
                        .contains("hidden-fleet")
                );
            }
            for object in &mut state.objects {
                if object["id"] == "owners" || object["id"] == "fleet" {
                    object["state"] = json!("retired");
                }
            }
            if want != "access" {
                assert_eq!(
                    acc033_target(&state, &route, &c, 2),
                    "management",
                    "{invocation}"
                );
            }
            for object in &mut state.objects {
                if object["id"] == "owners" || object["id"] == "fleet" {
                    object["state"] = json!("ready");
                }
            }
        }
    }

    #[test]
    fn replacing_live_declared_conduit_returns_conflict_diagnostic_and_record() {
        let (mut state, c) = fixture();
        state
            .objects
            .iter_mut()
            .find(|o| o["id"] == "other")
            .unwrap()["conduits"] = json!({"channel":{}});
        state.objects.push(
            json!({"kind":"Conduit","id":"channel-id","name":"channel","state":"ready",
            "nested":{"parent":"other","slot":"conduits","name":"channel"}}),
        );
        let result = crate::step(
            &state,
            crate::Input::Invoke {
                evidence: evidence(),
                key: None,
                archive: None,
                request: request(
                    "root",
                    "management.register-replacement.v1",
                    json!({"object":{"kind":"Interface","name":"other"},"nested":"channel"}),
                ),
            },
            &c,
        )
        .unwrap();
        assert_eq!(result.reply["_meta"]["test/reason"], "conflict");
        assert_eq!(
            result.reply["structuredContent"]["diagnostics"][0]["ruleId"],
            "LIF-029"
        );
        assert!(
            result.reply["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("LIF-029")
        );
        assert!(result.records.iter().any(|r| r["type"] == "request-ended"
            && r["data"]["reason"] == "conflict"
            && r["data"]["ruleId"] == "LIF-029"));
        assert!(result.external_intents.is_empty());
    }
    #[test]
    fn held_offer_skew_is_unavailable_but_a_missing_contract_omits_the_tool() {
        let (mut state, c) = fixture();
        let op = c.qualified("list.v1");
        let r = request("root", "management.list.v1", json!({}));
        // Resolve the same listed operation against the target's held version.
        let scope = &mut item_mut(&mut state, "management")["schema_environment"]["scopes"]["core"];
        scope["version"] = json!("1.0.0");
        scope["contracts"]["test.v1"]["spec"]["operations"] = json!([]);
        for missing in [false, true] {
            if missing {
                item_mut(&mut state, "management")["schema_environment"]["scopes"]["core"]
                    ["contracts"].as_object_mut().unwrap().remove("list.v1").unwrap();
            }
            let view = access::PublicationView::new(&state, &c);
            let (published, _) =
                schemas::publish(&view, "root", "root-management", &op, &c).unwrap();
            assert_eq!(published["tool"].is_null(), missing, "{published}");
            let (reason, rule) = if missing {
                ("refused", "ACC-001")
            } else {
                ("unavailable", "NAM-026")
            };
            for invoke in [false, true] {
                let mut t = transition(state.clone());
                if invoke {
                    crate::requests::invoke(&mut t, &evidence(), &r, None, &c).unwrap()
                } else {
                    access::decide(&mut t, &evidence(), &r, &c).unwrap()
                }
                let reply = t.reply.to_string();
                assert!(reply.contains(reason) && reply.contains(rule), "{reply}");
                assert!(t.external_intents.is_empty());
                assert_eq!(state.objects, t.state.objects);
                assert!(t.records.iter().all(|r| r["data"]["event"] != "dispatched"));
            }
        }
    }

    #[test]
    fn tombstone_matches_names_across_replacement_and_distinguishes_protocols() {
        let (mut state, c) = fixture();
        let old = stone(
            &state,
            "kept",
            "other",
            "management",
            "2026-11-11T13:00:00Z",
        );
        state.tombstones.insert("kept".into(), old);
        item_mut(&mut state, "management")["id"] = json!("new-target");
        let mut path = json!({"kind":"Conduit","consumer":"other","target":"new-target",
            "local_name":"renamed","protocol":"mcp","operations":{(c.qualified("list.v1")):{}}});
        assert!(inventory::matching(&state, &path).is_some());
        path["protocol"] = json!("http");
        path["operations"] = json!([]);
        assert!(inventory::matching(&state, &path).is_none());
        path["local_name"] = json!("y");
        assert!(inventory::matching(&state, &path).is_some());
        path["consumer"] = json!("root");
        assert!(inventory::matching(&state, &path).is_none());
        path["consumer"] = json!("other");
        path["local_name"] = json!("renamed");
        path.as_object_mut().unwrap().remove("protocol");
        path["operations"] = json!([c.qualified("get-secret.v1")]);
        assert!(inventory::matching(&state, &path).is_none());
        let kept = state.tombstones.get_mut("kept").unwrap();
        kept.as_object_mut().unwrap().remove("protocol");
        kept["operations"] = path["operations"].clone();
        assert!(inventory::matching(&state, &path).is_some());
    }

    #[test]
    fn restricted_direct_open_and_raw_spelling_have_no_effect() {
        let (mut state, c) = fixture();
        let op = c.qualified("open.v1");
        state.objects.push(json!({"kind":"Conduit","name":"sample","id":"sample","local_name":"sample",
            "target":"management","consumer":"other","state":"registered","protocol":"mcp","operations":[]}));
        for (limits, names) in [
            (json!({"when":"true"}), json!(["when"])),
            (json!({"rate":{"calls":1,"per":"5m"}}), json!(["rate"])),
            (
                json!({"when":"true","rate":{"calls":1,"per":"5m"}}),
                json!(["when", "rate"]),
            ),
        ] {
            item_mut(&mut state, "root-access")["operations"] = json!({(&op):limits});
            for local in ["access", "guessed"] {
                item_mut(&mut state, "root-access")["local_name"] = json!(local);
                let r = request(
                    "root",
                    &format!("{local}.open.v1"),
                    json!({"conduit":"sample"}),
                );
                for invoke in [false, true] {
                    let mut t = transition(state.clone());
                    if invoke {
                        crate::requests::invoke(&mut t, &evidence(), &r, None, &c).unwrap()
                    } else {
                        access::decide(&mut t, &evidence(), &r, &c).unwrap()
                    }
                    let result = t.reply.to_string();
                    for expected in ["unavailable", "ACC-014", "root-access", "open.v1"] {
                        assert!(result.contains(expected), "{result}");
                    }
                    assert_eq!(t.state.objects, state.objects);
                    assert!(t.external_intents.is_empty());
                    assert_eq!(t.records.len(), 2);
                    for record in &t.records {
                        assert_eq!(record["data"]["restriction"], names);
                        assert_ne!(record["type"], "invocation-dispatched");
                    }
                    if invoke {
                        first_text(&mut t.reply, &c);
                        assert_eq!(
                            t.reply["content"][0]["text"],
                            format!(
                                "unavailable: {local}.open.v1 reports unavailable under ACC-014: The enforcer cannot evaluate a required restriction on this operation. ACC-014: Conduit root-access cannot evaluate the restriction on {op}. Nothing was dispatched. Use an unrestricted grant covering {op} or enable the required evaluator."
                            )
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn bound_covers_the_whole_map_for_open_close_and_nested_access() {
        let (mut state, c) = fixture();
        let read = c.qualified("list.v1");
        let write = c.qualified("inspect.v1");
        let bound = json!({"requirement":c.qualified("bound.v1"),"arguments":{"targets":["management"],"operations":[read]}});
        let path = item_mut(&mut state, "root-access");
        path["requirements"] = json!({"limit":bound});
        path["operations"] = json!([c.qualified("open.v1"), c.qualified("close.v1"), read]);
        state.objects.push(json!({"kind":"Conduit","name":"sample","id":"sample","local_name":"sample","consumer":"other","state":"registered","requirements":{"narrow":bound}}));
        for (protocol, target, operations, rule) in [
            (
                "mcp",
                "management",
                json!({(&read):{},(&write):{}}),
                "ACC-029",
            ),
            ("mcp", "access", json!({(&read):{},(&write):{}}), "ACC-030"),
            ("http", "management", json!([]), "ACC-029"),
            ("filesystem", "management", json!(["read"]), "ACC-029"),
            ("git", "management", json!({"fetch":{}}), "ACC-029"),
        ] {
            for tool in ["access.open.v1", "access.close.v1"] {
                let o = item_mut(&mut state, "sample");
                o["target"] = json!(target);
                o["protocol"] = json!(protocol);
                o["operations"] = operations.clone();
                o["open"] = json!(tool == "access.close.v1");
                o["state"] = if o["open"] == true {
                    json!("ready")
                } else {
                    json!("registered")
                };
                let mut t = transition(state.clone());
                access::decide(
                    &mut t,
                    &evidence(),
                    &request("root", tool, json!({"conduit":"sample"})),
                    &c,
                )
                .unwrap();
                assert_eq!(
                    t.reply["diagnostics"][0]["ruleId"], rule,
                    "{tool} {protocol}: {}",
                    t.reply
                );
                assert_eq!(t.state.objects, state.objects);
                assert!(t.external_intents.is_empty());
            }
        }
    }

    #[test]
    fn pool_cannot_route_register_replacement() {
        let (mut state, c) = fixture();
        state.objects.push(json!({"kind":"Conduit","name":"pool","id":"pool","local_name":"pool","consumer":"root","target":"owners","protocol":"mcp","operations":[c.qualified("register-replacement.v1")],"open":true,"state":"ready"}));
        let mut t = transition(state);
        access::decide(
            &mut t,
            &evidence(),
            &request(
                "root",
                "pool.register-replacement.v1",
                json!({"object":"other"}),
            ),
            &c,
        )
        .unwrap();
        assert_eq!(
            t.reply["diagnostics"][0]["ruleId"], "ACC-033",
            "{}",
            t.reply
        );
        assert!(t.external_intents.is_empty());
    }
}
