//! CNF-010 through CNF-012. The resolver supplies effects from its plan, never
//! from a client's description. An enclosing plan accumulates each part.
use crate::{Context, Result, schemas};
use chrono::{DateTime, Utc};
use serde_json::Value;

#[derive(Default, Clone, Copy, PartialEq, Eq, Debug)]
pub struct Requirement {
    signature: bool,
    destroys: bool,
    root_key: bool,
}

pub enum Effect {
    Ordinary,
    Signed,
    RootKey,
    Retirement {
        ends_work: bool,
        has_clients: bool,
    },
    SecretReplacement,
    Grant {
        root: bool,
        sensitive: bool,
        expires: Option<DateTime<Utc>>,
        ceiling: Option<DateTime<Utc>>,
    },
}

impl Requirement {
    /// Include a controller operation's installed declaration, even for an
    /// otherwise empty plan. Missing and ill-typed declarations fail closed.
    pub fn controller(context: &Context, name: &str) -> Result<Self> {
        let contract = context
            .core_environment
            .scopes
            .get("core")
            .and_then(|s| s.contracts.get(name))
            .ok_or("CTR-002: missing controller operation")?;
        Self::declared(contract)
    }

    pub fn installed(context: &Context, target: &Value, qualified: &str) -> Result<Self> {
        let (_, _, doc) = schemas::operation(target, qualified, &context.core_package)?;
        Self::declared(&doc)
    }

    /// Read the CTR-002 declaration on an operation document. MCP hints carry no authority.
    pub fn declared(contract: &Value) -> Result<Self> {
        if contract["kind"] != "Operation" || !contract["spec"].is_object() {
            return Err("CTR-002: expected an installed operation".into());
        }
        let destroys = match contract["spec"].get("destroysData") {
            None => false,
            Some(Value::Bool(b)) => *b,
            _ => return Err("CTR-002: invalid destruction declaration".into()),
        };
        Ok(Self {
            destroys,
            ..Self::default()
        })
    }

    pub fn include(&mut self, part: Self) {
        self.signature |= part.signature;
        self.destroys |= part.destroys;
        self.root_key |= part.root_key;
    }

    pub fn with(mut self, effect: Effect) -> Result<Self> {
        match effect {
            Effect::Ordinary => (),
            Effect::Signed => self.signature = true,
            Effect::RootKey => self.root_key = true,
            Effect::SecretReplacement => self.destroys = true,
            Effect::Retirement {
                ends_work,
                has_clients,
            } => {
                self.signature |= ends_work || has_clients;
            }
            Effect::Grant {
                root,
                sensitive,
                expires,
                ceiling,
            } => {
                if !root
                    && let Some(limit) = ceiling
                    && expires.is_none_or(|end| end > limit)
                {
                    return Err("CNF-011: the grant would outlast the grantor's authority".into());
                }
                self.signature |= sensitive || expires.is_none();
            }
        }
        Ok(self)
    }

    /// Resolve the private exchange before the daemon binds the locator.
    pub fn secret(ctx: &Context, exchange: &str) -> Result<(&'static str, Self)> {
        let (operation, effect) = match exchange {
            "secret-write" => ("set-secret.v1", Effect::SecretReplacement),
            "secret-read" => ("get-secret.v1", Effect::Signed),
            _ => return Err("IFC-068: unknown secret exchange".into()),
        };
        Ok((operation, Self::controller(ctx, operation)?.with(effect)?))
    }

    pub fn opening(ctx: &Context, grant: &Value, root: bool) -> Result<Self> {
        let declaration = Self::controller(ctx, "open.v1")?;
        if access::open(grant) {
            return Ok(declaration);
        }
        // The current open contract carries no expiry (CNF-011).
        declaration.with(Effect::Grant {
            root,
            sensitive: false,
            expires: None,
            ceiling: None,
        })
    }

    pub fn signed(self) -> bool {
        self.signature || self.hardware()
    }
    pub fn hardware(self) -> bool {
        self.destroys || self.root_key
    }
    pub fn destroys_data(self) -> bool {
        self.destroys
    }
    pub fn required_class(self) -> &'static str {
        if self.hardware() { "hardware" } else { "any" }
    }
}

use crate::{
    State, access,
    authority::{Approval, Class, Trust},
    packages,
};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};

/// Fully resolved terms at the dispatch boundary. Never decoded from the wire.
#[derive(Clone)]
pub struct Resolved {
    pub terms: Value,
    pub requirement: Requirement,
}

/// The embedding verifier returns this only for a verified answer and process
/// token. The controller still checks the unspent participants at commit.
pub struct Verified {
    pub approving_client: String,
    pub live: Option<crate::admission::HostResponse>,
    pub program_check: &'static str,
    pub id: String,
    pub key: String,
    pub revision: String,
    pub signed_at: String,
}

pub type Verify<'a> = dyn FnMut(&State, &Resolved) -> Result<Option<Verified>> + 'a;

/// Physical facts are observed under the same writer as dispatch. No
/// clearance is carried in the JSON representation of an Input.
pub struct Review<'a> {
    pub verify: &'a mut Verify<'a>,
}

fn reference(o: &Value) -> Value {
    json!({"kind":o["kind"],"id":o["id"],"name":o["name"],"revision":o["revision"]})
}

fn fingerprint(v: &Value) -> Result<String> {
    Ok(packages::bytes_digest(
        &serde_json_canonicalizer::to_vec(v).map_err(|e| e.to_string())?,
    ))
}

pub fn retirement(state: &State, subject: &Value, ctx: &Context) -> Result<(Requirement, Value)> {
    let a = state.trust.active()?;
    let id = subject["id"]
        .as_str()
        .ok_or("LIF-031: missing retirement identity")?;
    let clients = subject["kind"] == "Interface"
        && a.clients.values().any(|c| !c.removed && c.interface == id);
    let mut work: Vec<_> = state
        .invocations
        .iter()
        .filter(|v| {
            v["state"] == "in-progress"
                && (v["target"] == id || v["sender"] == id || v["object"] == id)
        })
        .map(|v| json!({"invocation":v["id"],"attempt":v["attempt"]}))
        .collect();
    let running = subject["status"]["conditions"]
        .as_array()
        .and_then(|conditions| conditions.iter().find(|v| v["type"] == "running"));
    if running.is_some_and(|r| r["status"] != "false") {
        work.push(json!({"running":running}));
    }
    let requirement = Requirement::controller(ctx, "retire.v1")?.with(Effect::Retirement {
        ends_work: !work.is_empty(),
        has_clients: clients,
    })?;
    let mut terms = json!({"object":reference(subject),"deletesResourceData":false,
        "endsWork":work,"endsAdmissions":clients});
    if !subject["volume"].is_null() {
        terms["temporaryVolume"] = json!(crate::retirement::temporary_home(subject));
    }
    Ok((requirement, terms))
}

/// A registration trial can allocate related objects in the same batch.
/// Only pre-existing IDs and revisions are stable between preview and spend.
/// The batch itself is bound in full by the operation inputs.
pub(crate) fn value_part(state: &State, trial: &State, object: &Value) -> Result<Value> {
    let binding = |r: &Value| -> Result<Value> {
        if let Some(o) = access::object_by_id(state, r) {
            return Ok(reference(o));
        }
        let o = access::object_by_id(trial, r).ok_or("ACC-057: unresolved value reference")?;
        Ok(json!({"kind":o["kind"],"name":o["name"]}))
    };
    let from = &object["from"];
    let template = if from.get("id").is_some() {
        binding(from)?
    } else {
        from.clone()
    };
    let value = &object["config"]["value"];
    if !(value.is_string() || value.is_boolean() || value.is_number()) {
        return Err("OBJ-009: expected a typed private value".into());
    }
    Ok(
        json!({"effect":"set-private-value","kind":"Resource","name":object["name"],
        "template":template,"type":object["type"],"owner":binding(&object["owner"])?,
        "machine":object["config"].get("machine").map(binding).transpose()?,
        "packages":object["packages"],"value":value}),
    )
}

pub(crate) enum Resolution {
    Signed(Resolved),
    Unsigned,
    Rejected(crate::explain::Rejection),
}

/// Called only after access, effective defaults and the repeat decision.
/// Only qualified identities select conditional effects. An installed
/// operation of another package with the same export retains its own mark.
pub(crate) fn resolve(
    state: &State,
    ctx: &Context,
    route: &Value,
    contract: &Value,
    key: Option<&str>,
    values: &[Value],
    now: &str,
) -> Result<Resolution> {
    let Trust::Active(a) = &state.trust else {
        return Ok(Resolution::Unsigned);
    };
    let mut required = Requirement::declared(contract)?;
    let op = route["operation"]
        .as_str()
        .ok_or("OPS-023: missing operation")?;
    let args = &route["arguments"];
    let target = access::object_by_id(state, &route["target"]).ok_or("ACC-001: missing target")?;
    let grant = access::object_by_id(state, &route["conduit"]).ok_or("ACC-001: missing grant")?;
    let mut targets = vec![reference(target)];
    let mut parts = vec![];
    let mut constraints = json!({"filters":route["filters"],"contract":fingerprint(contract)?});
    let core = op
        .split_once('#')
        .filter(|(package, _)| *package == ctx.core_package)
        .map(|(_, name)| name);
    let mut effect = contract["spec"]["effect"]
        .as_str()
        .unwrap_or("Apply the resolved operation")
        .to_owned();
    match core {
        Some("admit-machine.v1" | "refuse-machine.v1") => {
            required = required.with(Effect::Signed)?;
            let id = args["action"]
                .as_str()
                .ok_or("OPS-023: missing admission ID")?;
            if let Some(review) = crate::admission::reference(state, id) {
                constraints["actionRevision"] = json!(review.digest);
                constraints["admission"] = json!(review);
            }
        }
        Some("purge.v1") => {
            if !required.destroys_data() {
                return Err("CNF-010: purge requires a destructive declaration".into());
            }
            if let Some(id) = args.get("resourceId") {
                let Some(o) = access::object_by_id(state, id) else {
                    return Ok(Resolution::Rejected(crate::explain::Rejection::new(
                        "invalid", "OPS-029",
                    )));
                };
                let Some(binding) = crate::cleanup::binding(state, ctx, o, None) else {
                    return Ok(Resolution::Rejected(crate::cleanup::unverified()));
                };
                targets.push(reference(o));
                effect = format!(
                    "Permanently erase the data of retired Resource {} at revision {} on Machine {}. Keep its records and retirement.",
                    id.as_str().ok_or("OPS-029: missing ID")?,
                    args["revision"]
                        .as_str()
                        .ok_or("REV-002: missing revision")?,
                    binding["machine"]
                        .as_str()
                        .ok_or("LIF-035: missing Machine ID")?
                );
                parts.push(binding);
            }
        }
        Some("install.v1" | "sign-in.v1" | "declare-lost.v1" | "lift.v1") => {
            required = required.with(Effect::Signed)?;
        }
        Some("register.v1") if !values.is_empty() => {
            // ACC-057 is checked before preflight. Never authorize an onward
            // value setting, even if the original caller was root.
            if route["consumer"] != a.root || route["caller"] != a.root {
                return Err("ACC-057: private values require root".into());
            }
            required = required.with(Effect::Signed)?;
            parts.extend_from_slice(values);
            constraints["valueTemplate"] = json!(fingerprint(ctx.template("value")?)?);
        }
        Some("set-up.v1") => {
            // LGN-013, CON-004, CNF-011. The login grant has no expiry.
            // Sign its complete open request with setup, including the
            // sender's access route and both endpoints, before either runs.
            if let Some(opening) = crate::lifecycle::login_opening(state, ctx, route, now)? {
                let access = access::object_by_id(state, &opening["target"])
                    .ok_or("ACC-005: missing access target")?;
                let access = crate::registration::publication_object(access, ctx)?;
                let (_, _, open) =
                    schemas::operation(&access, &ctx.qualified("open.v1"), &ctx.core_package)?;
                match resolve(state, ctx, &opening, &open, None, &[], now)? {
                    Resolution::Signed(part) => {
                        required.include(part.requirement);
                        parts.push(part.terms);
                    }
                    Resolution::Unsigned => {}
                    rejected @ Resolution::Rejected(_) => return Ok(rejected),
                }
            }
        }
        Some("open.v1") => {
            let path = access::fixed_object(state, &args["conduit"], "Conduit")
                .ok_or("OPS-029: missing grant")?;
            required.include(Requirement::opening(ctx, path, route["caller"] == a.root)?);
            if !access::open(path) {
                constraints["opening"] = path.clone();
                targets.push(reference(path));
                for end in ["consumer", "target"] {
                    let endpoint = access::object_by_id(state, &path[end])
                        .ok_or("ACC-001: missing grant endpoint")?;
                    targets.push(reference(endpoint));
                }
            }
        }
        Some("answer.v1") => {
            if let Some(action) = state
                .pending_actions
                .get(args["action"].as_str().unwrap_or(""))
            {
                constraints["actionRevision"] = json!(fingerprint(&action["action"])?);
                if action["action"]["kind"] == "project" {
                    required = required.with(Effect::Signed)?;
                }
            }
        }
        Some("retire.v1" | "unregister.v1" | "reconcile.v1") => {
            let subject = if core == Some("reconcile.v1") {
                let previous = state.invocations.iter().find(|v| {
                    v["id"] == args["invocation"] && v["operation"] == ctx.qualified("retire.v1")
                });
                if let Some(previous) = previous {
                    constraints["retirement"] = json!({"invocation":previous["id"],"attempt":previous["attempt"],
                        "object":previous["object"],"revision":previous["revision"]});
                    Some(
                        access::object_by_id(state, &previous["object"])
                            .ok_or("OPS-029: retirement subject absent")?,
                    )
                } else {
                    None
                }
            } else {
                Some(
                    access::object(state, &args["object"])
                        .ok_or("OPS-029: retirement subject absent")?,
                )
            };
            if let Some(object) = subject {
                let (part, terms) = retirement(state, object, ctx)?;
                required.include(part);
                targets.push(reference(object));
                parts.push(terms);
            }
        }
        _ => (),
    }
    if !required.signed() {
        return Ok(Resolution::Unsigned);
    }
    if let Some(subject) = args.get("object").and_then(|r| access::object(state, r)) {
        let subject = reference(subject);
        if !targets.contains(&subject) {
            targets.push(subject)
        }
    }
    let mut terms = json!({"installation":a.controller,"interface":route["consumer"],
        "client":route["client"]["id"],"caller":route["caller"],"operation":op,
        "inputs":args,"targets":targets,"constraints":constraints,"parts":parts,
        "conduits":[{"id":grant["id"],"revision":grant["revision"],"terms":grant}],
        "effects":[effect],
        "destroysData":required.destroys_data(),"requiredKeyClass":required.required_class()});
    if let Some(key) = key {
        terms["idempotencyKey"] = json!(key)
    }
    Ok(Resolution::Signed(Resolved {
        terms,
        requirement: required,
    }))
}

pub(crate) fn eligible(state: &State, plan: &Resolved, proof: &Verified) -> bool {
    let Ok(a) = state.trust.active() else {
        return false;
    };
    let Some(client) = plan.terms["client"].as_str() else {
        return false;
    };
    let Some(key) = a.keys.get(&proof.key) else {
        return false;
    };
    let interface = &plan.terms["interface"];
    *interface == plan.terms["caller"]
        && *interface == key.interface
        && a.key_status(key) == "active"
        && (!plan.requirement.hardware() || key.class != Class::Software)
        && a.clients
            .get(client)
            .is_some_and(|c| c.interface == key.interface && a.client_status(c) == "active")
        && a.unfinished
            .get(&proof.id)
            .is_some_and(|u| u.clients.contains(client) && u.key.as_ref() == Some(&proof.key))
        && !a.approvals.contains_key(&proof.id)
}

/// REC-002, CNF-017. Snapshot the verified facts before the act can change
/// the key or its subjects. Never copy arguments, grant terms or proof.
pub fn signed_record(
    state: &State,
    terms: &Value,
    id: &str,
    key_id: &str,
    decision: &str,
    program_check: &str,
) -> Result<Value> {
    let authority = state.trust.active()?;
    let key = authority
        .keys
        .get(key_id)
        .ok_or("CNF-001: missing signing key")?;
    let mut revisions = BTreeMap::new();
    let mut subjects = BTreeSet::new();
    let acts = std::iter::once(terms).chain(terms["parts"].as_array().into_iter().flatten());
    for target in acts
        .clone()
        .flat_map(|act| act["targets"].as_array().into_iter().flatten())
    {
        if let Some(id) = target["id"].as_str() {
            subjects.insert(id);
            revisions.insert(id, &target["revision"]);
        }
    }
    for grant in acts.flat_map(|act| act["conduits"].as_array().into_iter().flatten()) {
        if let Some(id) = grant["id"].as_str() {
            revisions.insert(id, &grant["revision"]);
        }
    }
    let identity = &terms["constraints"]["identity"];
    if identity["subject"].is_string() {
        // The management Resource is the target, not a subject of the change.
        subjects.clear();
        let change = &identity["change"];
        for subject in [
            &identity["subject"],
            &identity["verified"]["id"],
            &change["Remove"]["client"],
            &change["Remove"]["revoke"],
            &change["Freeze"],
            &change["Thaw"],
            &change["Revoke"]["key"],
        ] {
            if let Some(id) = subject.as_str() {
                subjects.insert(id);
            }
        }
    }
    let mut data = json!({
        "interface":terms["interface"], "requester":terms["client"],
        "approvalId":id, "approvalMode":"signature", "approver":key.interface,
        "keyId":key_id, "keyKind":"device-p256", "keyStatus":authority.key_status(key),
        "keyClass":key.class, "subjectIds":subjects, "revisions":revisions,
        "effect":terms["effects"][0], "decision":decision
    });
    if let Some(step) = identity["verified"].get("step") {
        data["verificationStep"] = step.clone();
    }
    if let Some(revision) = terms["constraints"].get("actionRevision") {
        data["actionId"] = terms["inputs"]["action"].clone();
        data["actionRevision"] = revision.clone();
    }
    local_peer(&mut data, program_check);
    Ok(data)
}

/// IFC-061. Only the verified owner and program route can supply client acts.
pub fn local_peer(data: &mut Value, program_check: &str) {
    data["channel"] = json!("local-socket");
    data["peerCheck"] = json!({"owner":true,"program":program_check});
}

/// Copy only the public projection taken at verification, including on
/// completion after a restart. The current client belongs to this request.
pub fn attach_record(data: &mut Value, invocation: &Value) {
    if let Some(fields) = invocation["approvalRecord"].as_object() {
        data.as_object_mut().unwrap().extend(fields.clone());
        data["attempt"] = invocation["attempt"].clone();
    }
}

pub fn spend(
    state: &mut State,
    plan: &Resolved,
    proof: Verified,
    invocation: &Value,
    time: &str,
) -> Result<Value> {
    if !eligible(state, plan, &proof) {
        return Err("CNF-001: approval is no longer current".into());
    }
    let t = &plan.terms;
    let facts = signed_record(
        state,
        t,
        &proof.id,
        &proof.key,
        "approve",
        proof.program_check,
    )?;
    let a = state.trust.active_mut()?;
    let mut grants = BTreeMap::new();
    if let Some(id) = t["constraints"]["opening"]["id"].as_str() {
        grants.insert(id.to_owned(), time.to_owned());
    }
    a.unfinished.remove(&proof.id);
    a.notices
        .push(json!({"operation":t["operation"],"exchange":t["exchange"],
        "interface":t["interface"],"caller":t["caller"],"client":t["client"],
        "grant":t["conduits"][0]["id"],"invocation":invocation,"time":time,
        "mode":"signature","rule":"CNF-017","signer":{"approvalId":proof.id,"keyId":proof.key,
        "class":a.keys[&proof.key].class,"client":t["client"]}}));
    a.approvals.insert(
        proof.id.clone(),
        Approval {
            revision: proof.revision,
            signer: proof.key,
            signed_at: proof.signed_at,
            paused: false,
            founding: false,
            changes: vec![],
            grants,
        },
    );
    Ok(facts)
}
