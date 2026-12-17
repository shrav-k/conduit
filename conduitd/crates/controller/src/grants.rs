//! A resolved grant keeps ordered, qualified names and a map of restrictions by
//! that same identity. Only the document surface uses two different shapes.
use crate::{Result, State, access};
use serde_json::{Value, json};
use std::collections::BTreeSet;

pub const CORE: &str = "github.com/shrav-k/conduit/core";

#[derive(PartialEq, Eq, Debug, Clone, Copy)]
pub(crate) enum Protocol {
    Mcp,
    Filesystem,
    Git,
    Http,
    Secret,
}
impl Protocol {
    pub(crate) fn of(path: &Value) -> std::result::Result<Self, &'static str> {
        if path.get("capability").is_some() {
            return Err(
                "legacy Conduit selector. Remove capability, name the protocol and list its operations",
            );
        }
        match path.get("protocol") {
            None => Ok(Self::Secret),
            Some(v) => match v.as_str() {
                Some("mcp") => Ok(Self::Mcp),
                Some("filesystem") => Ok(Self::Filesystem),
                Some("git") => Ok(Self::Git),
                Some("http") => Ok(Self::Http),
                _ => Err(
                    "unknown protocol. Use mcp, git, filesystem or http, or omit protocol for get-secret.v1",
                ),
            },
        }
    }
}

pub(crate) struct Entry<'a> {
    pub name: &'a str,
    pub limits: Option<&'a Value>,
    pub pointer: String,
}

/// Accept both document shapes here, before references are expanded. A missing
/// list only represents whole-host HTTP. An input is resolved before this call.
pub(crate) fn entries(path: &Value) -> Result<Vec<Entry<'_>>> {
    known_entries(path, &crate::schemas::Holes::default())
        .map_err(|(_, why)| format!("CON-016: {why}"))
}

pub(crate) fn known_entries<'a>(
    path: &'a Value,
    pending: &crate::schemas::Holes,
) -> std::result::Result<Vec<Entry<'a>>, (String, &'static str)> {
    let mut result = Vec::new();
    let limits = path.get("operationLimits");
    match path.get("operations") {
        Some(Value::Array(a)) => {
            for (i, v) in a.iter().enumerate() {
                let pointer = format!("/operations/{i}");
                if pending.at(&pointer).is_some() {
                    continue;
                }
                let name = v
                    .as_str()
                    .ok_or_else(|| (pointer.clone(), "expected a string. Use an operation name"))?;
                result.push(Entry {
                    name,
                    limits: limits.and_then(|m| m.get(name)),
                    pointer,
                });
            }
            if let Some(m) = limits
                && m.as_object()
                    .is_none_or(|m| m.keys().any(|k| !a.contains(&json!(k))))
            {
                return Err((
                    "/operationLimits".into(),
                    "restrictions without a listed operation. List the operation or remove its restrictions",
                ));
            }
        }
        Some(Value::Object(m)) if limits.is_none() => {
            for (name, v) in m {
                result.push(Entry {
                    name,
                    limits: Some(v),
                    pointer: format!("/operations/{}", crate::schemas::token(name)),
                });
            }
        }
        None if path["protocol"] == "http"
            && limits.is_none_or(|v| v.as_object().is_some_and(|m| m.is_empty())) => {}
        _ => {
            return Err((
                "/operations".into(),
                "expected an operation list or map. List operation names or map them to restrictions",
            ));
        }
    }
    Ok(result)
}

pub(crate) fn valid_per(per: &str) -> bool {
    let Some((unit, amount)) = per.as_bytes().split_last() else {
        return false;
    };
    let factor = match unit {
        b's' => 1,
        b'm' => 60,
        b'h' => 3600,
        _ => return false,
    };
    !amount.starts_with(b"0")
        && amount.iter().all(u8::is_ascii_digit)
        && per[..amount.len()]
            .parse::<u64>()
            .ok()
            .and_then(|n| n.checked_mul(factor))
            .is_some_and(|n| n > 0)
}
pub(crate) fn valid_rate(rate: &Value) -> bool {
    known_rate(rate, |_| false)
}

pub(crate) fn known_rate(rate: &Value, deferred: impl Fn(&str) -> bool) -> bool {
    rate.as_object()
        .is_some_and(|m| m.keys().all(|k| matches!(k.as_str(), "calls" | "per")))
        && (deferred("calls")
            || rate["calls"]
                .as_u64()
                .is_some_and(|v| (1..=9_007_199_254_740_991).contains(&v)))
        && (deferred("per") || rate["per"].as_str().is_some_and(valid_per))
}

pub(crate) fn listed(path: &Value) -> Result<Vec<Entry<'_>>> {
    listed_in(path, CORE)
}

/// Live decisions use the same core identity as the contract resolver.
/// Stored documents have the assigned core address, independent of a caller.
pub(crate) fn listed_in<'a>(path: &'a Value, core: &str) -> Result<Vec<Entry<'a>>> {
    let protocol = Protocol::of(path).map_err(|why| format!("CON-016: {why}"))?;
    if protocol == Protocol::Http && path["operations"].is_object() {
        return Err("CON-017: whole-host HTTP takes no operation map".into());
    }
    let ops = entries(path)?;
    if ops
        .iter()
        .any(|op| op.name == format!("{core}#set-secret.v1"))
    {
        return Err("SEC-026: use the private secret write route as root".into());
    }
    let mut seen = BTreeSet::new();
    if protocol == Protocol::Secret && ops.len() != 1 {
        return Err("SEC-009: missing secret read".into());
    }
    for entry in &ops {
        let op = entry.name;
        let valid = match protocol {
            Protocol::Mcp => op.split_once('#').is_some_and(|(address, name)| {
                !address.is_empty()
                    && !name.is_empty()
                    && !name.contains('#')
                    && !(address == core
                        && matches!(
                            name,
                            "get-secret.v1"
                                | "run.v1"
                                | "run.v2"
                                | "stop.v1"
                                | "inspect-run.v1"
                                | "list-machines.v1"
                                | "fetch-package.v1"
                        ))
            }),
            Protocol::Git => matches!(op, "fetch" | "push"),
            Protocol::Filesystem => matches!(op, "read" | "write"),
            Protocol::Http => false,
            Protocol::Secret => op.split_once('#') == Some((core, "get-secret.v1")),
        };
        if !valid || !seen.insert(op) {
            return Err(format!("CON-017: invalid listed operation {op}"));
        }
        if let Some(limits) = entry.limits
            && !limits.as_object().is_some_and(|m| {
                m.iter().all(|(k, v)| {
                    matches!(protocol, Protocol::Mcp | Protocol::Git)
                        && match k.as_str() {
                            "when" => v.is_string(),
                            "rate" => valid_rate(v),
                            _ => false,
                        }
                })
            })
        {
            return Err(format!("CON-016: malformed restrictions for {op}"));
        }
    }
    Ok(ops)
}

/// All producers, including first-start and generated defaults, store the
/// same ordered names and limits. Built-in selections are already qualified.
pub(crate) fn install(path: &mut Value, spec: &Value) -> Result<()> {
    let entries = listed(spec)?;
    let mut limits = json!({});
    let mut operations = Vec::new();
    for entry in entries {
        operations.push(entry.name);
        if let Some(value) = entry.limits {
            limits[entry.name] = value.clone();
        }
    }
    if let Some(protocol) = spec.get("protocol") {
        path["protocol"] = protocol.clone();
    }
    store_operations(path, operations, limits);
    Ok(())
}

pub(crate) fn store_operations(path: &mut Value, operations: Vec<impl AsRef<str>>, limits: Value) {
    path["operations"] = Value::Array(operations.iter().map(|op| json!(op.as_ref())).collect());
    if !limits.as_object().unwrap().is_empty() {
        path["operationLimits"] = limits;
    }
}

/// An implicit route can use any independently permitting path. Keep the
/// first restricted match for the denial if no such alternative exists.
pub fn implicit_route<'a>(
    objects: &'a [Value],
    consumer: &Value,
    target: &Value,
    op: &str,
) -> Option<&'a Value> {
    objects
        .iter()
        .filter(|p| {
            access::open(p)
                && access::id(&p["consumer"]) == consumer
                && access::id(&p["target"]) == target
                && includes(p, op)
        })
        .min_by_key(|p| (restriction(p, op).is_some(), p["id"].as_str()))
}

pub fn mcp_operations(path: &Value) -> Result<impl Iterator<Item = &str>> {
    Ok(listed(path)?
        .into_iter()
        .filter(move |_| path["protocol"] == "mcp")
        .map(|e| e.name))
}
pub fn includes(path: &Value, op: &str) -> bool {
    mcp_operations(path).is_ok_and(|mut names| names.any(|name| name == op))
}

/// Internal workspace adapter. Check the held repository Type before accepting a non-null reference.
#[doc(hidden)]
pub fn git_slot(target: &Value, context: &crate::Context) -> Result<bool> {
    let view = crate::registration::publication_object(target, context)?;
    let (env, scope, ty) = crate::schemas::operation(
        &view,
        target["type"]
            .as_str()
            .ok_or("Missing repository Type (SEC-001).")?,
        &context.core_package,
    )?;
    let schema = &ty["spec"]["schema"];
    Ok(env
        .secret_paths(
            &scope,
            schema,
            schema,
            &target["config"],
            &context.core_package,
        )
        .contains("/credential"))
}

/// Internal machine-role adapter. Never search other paths for a less restricted grant.
#[doc(hidden)]
pub fn git_operation(
    path: &Value,
    op: &str,
) -> std::result::Result<(), crate::requests::git::Failure> {
    use crate::requests::git::{Failure, Restriction};
    if !access::open(path) || path["protocol"] != "git" {
        return Err(Failure::Denied);
    }
    listed(path).map_err(|_| Failure::Unknown)?;
    let mut names = match restriction(path, op) {
        Some((_, "ACC-001")) => return Err(Failure::Denied),
        Some((_, "ACC-014")) => operation_restrictions(path, op),
        Some(_) => return Err(Failure::Unknown),
        None => vec![],
    };
    if path["requirements"]
        .as_object()
        .is_some_and(|m| !m.is_empty())
    {
        names.push(Restriction::Requirements);
    }
    if !names.is_empty() {
        return Err(Failure::Restricted(names));
    }
    Ok(())
}

pub(crate) fn describe(path: &Value, output: &mut Value) {
    if let Some(protocol) = path.get("protocol") {
        output["protocol"] = protocol.clone()
    }
    if let Some(limits) = path.get("operationLimits") {
        let mut map = json!({});
        for op in path["operations"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            map[op] = limits.get(op).cloned().unwrap_or(json!({}));
        }
        output["operations"] = map;
    } else {
        output["operations"] = path["operations"].clone();
    }
}

pub(crate) trait RestrictionEnforcer {
    fn check(
        &self,
        path: &Value,
        operation: &str,
        limits: &Value,
    ) -> std::result::Result<(), (&'static str, &'static str)>;
}
struct Missing;
impl RestrictionEnforcer for Missing {
    fn check(
        &self,
        _: &Value,
        _: &str,
        _: &Value,
    ) -> std::result::Result<(), (&'static str, &'static str)> {
        Err(("unavailable", "ACC-014"))
    }
}
fn enforce(
    path: &Value,
    op: &str,
    enforcer: &impl RestrictionEnforcer,
) -> std::result::Result<(), (&'static str, &'static str)> {
    let ops = listed(path).map_err(|_| ("unavailable", "ACC-014"))?;
    let entry = ops
        .iter()
        .find(|e| e.name == op)
        .ok_or(("refused", "ACC-001"))?;
    if let Some(limits) = entry.limits
        && limits.as_object().is_some_and(|m| !m.is_empty())
    {
        enforcer.check(path, op, limits)?;
    }
    Ok(())
}
pub(crate) fn restriction(path: &Value, op: &str) -> Option<(&'static str, &'static str)> {
    enforce(path, op, &Missing).err()
}

/// A restriction is local to its supplying path. Check alternate paths only
/// for an implicit leg, never for a tool that already named its Conduit.
pub(crate) fn blocked<'a>(
    s: &'a State,
    sender: &Value,
    target: &Value,
    op: &str,
) -> Option<&'a Value> {
    let mut blocked = None;
    for p in &s.objects {
        if access::open(p)
            && access::id(&p["consumer"]) == sender
            && access::id(&p["target"]) == target
            && includes(p, op)
        {
            restriction(p, op)?;
            if blocked.is_none_or(|old: &Value| p["id"].as_str() < old["id"].as_str()) {
                blocked = Some(p)
            }
        }
    }
    blocked
}

/// Record the names only. A CEL expression and rate policy stay on the grant.
pub(crate) fn restriction_names(path: &Value, operation: &str) -> Value {
    json!(operation_restrictions(path, operation))
}

fn operation_restrictions(path: &Value, operation: &str) -> Vec<crate::requests::git::Restriction> {
    use crate::requests::git::Restriction;
    let limits = path["operationLimits"]
        .get(operation)
        .or_else(|| path["operations"].get(operation));
    [("when", Restriction::When), ("rate", Restriction::Rate)]
        .into_iter()
        .filter_map(|(key, name)| limits?.get(key).map(|_| name))
        .collect()
}

pub(crate) fn unavailable(path: &Value, op: &str) -> String {
    let name = path["name"]
        .as_str()
        .or_else(|| path["id"].as_str())
        .unwrap_or("unknown");
    format!(
        "ACC-014: Conduit {name} cannot evaluate the restriction on {op}. Nothing was dispatched."
    )
}

fn validate_resolved(path: &Value) -> Result<()> {
    if path.get("spec").is_some() {
        return Err("TPL-101: a resolved Conduit cannot carry a template spec".into());
    }
    // address.v1 and contract-name.v1. Check persisted identities once at
    // restore, without requiring the defining package still to be installed.
    static NAME: std::sync::LazyLock<jsonschema::Validator> = std::sync::LazyLock::new(|| {
        jsonschema::validator_for(&json!({
            "type":"string",
            "pattern":r"^([a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?\.)+[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?(/[a-z0-9][a-z0-9._-]*)*#([a-z][a-z0-9-]*\.)+v[1-9][0-9]*$",
            "not":{"pattern":r"^[^/#]*\.[0-9]+([/#]|$)"}
        })).expect("valid qualified operation pattern")
    });
    for entry in listed(path)? {
        if path["protocol"] == "mcp"
            && (!NAME.is_valid(&json!(entry.name))
                || entry
                    .name
                    .split_once('#')
                    .is_none_or(|(_, name)| name.len() > 63))
        {
            return Err(format!(
                "CON-017: invalid qualified operation {}",
                entry.name
            ));
        }
    }
    Ok(())
}

/// A current document marker cannot make a legacy or malformed grant usable.
pub fn validate_store(state: &State) -> Result<()> {
    for path in state.objects.iter().filter(|o| o["kind"] == "Conduit") {
        // Generated grants can lack a from reference. Their endpoints and
        // grant fields still distinguish them from uninstantiated templates.
        let resolved = [
            "from",
            "consumer",
            "target",
            "state",
            "open",
            "capability",
            "protocol",
            "operations",
            "operationLimits",
            "requirements",
            "elicitation",
        ]
        .iter()
        .any(|field| path.get(field).is_some());
        if !resolved && let Some(spec) = path.get("spec") {
            if !spec.is_object() {
                return Err("TPL-101: a Conduit template requires an object for spec".into());
            }
            Protocol::of(spec).map_err(|why| format!("CON-016: {why}"))?;
        } else {
            validate_resolved(path)?;
            crate::assignment::validate(state, path)?;
        }
    }
    for stone in state
        .tombstones
        .values()
        .filter(|o| o["object"]["kind"] == "Conduit")
    {
        validate_resolved(stone)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Supplied(&'static str, &'static str);
    impl RestrictionEnforcer for Supplied {
        fn check(
            &self,
            path: &Value,
            operation: &str,
            limits: &Value,
        ) -> std::result::Result<(), (&'static str, &'static str)> {
            assert_eq!(path["id"], "placement");
            assert_eq!(operation, "github.com/shrav-k/conduit/core#set-up.v1");
            assert_eq!(limits["rate"]["per"], "1m");
            Err((self.0, self.1))
        }
    }
    #[test]
    fn placement_limits_preserve_the_supplied_decision() {
        let setup = "github.com/shrav-k/conduit/core#set-up.v1";
        let register = "github.com/shrav-k/conduit/core#register.v1";
        let p = json!({"id":"placement","protocol":"mcp","operations":[setup,register],
            "operationLimits":{(setup):{"when":"false","rate":{"calls":2,"per":"1m"}}}});
        for (reason, rule) in [
            ("refused", "PROTO-006"),
            ("unavailable", "ACC-014"),
            ("unavailable", "PROTO-007"),
        ] {
            assert_eq!(
                enforce(&p, setup, &Supplied(reason, rule)),
                Err((reason, rule))
            );
            assert_eq!(enforce(&p, register, &Supplied(reason, rule)), Ok(()));
        }
        assert_eq!(restriction(&p, setup), Some(("unavailable", "ACC-014")));
    }

    #[test]
    fn generated_grants_keep_qualified_limits_without_copying_a_map_as_a_list() {
        let inspect = format!("{CORE}#inspect.v1");
        let mut path = json!({});
        let spec = json!({"protocol":"mcp","operations":{(&inspect):{"when":"false"}}});
        install(&mut path, &spec).unwrap();
        assert_eq!(path["operations"], json!([inspect]));
        assert_eq!(path["operationLimits"], spec["operations"]);
        assert_eq!(
            restriction(&path, &inspect),
            Some(("unavailable", "ACC-014"))
        );
        assert!(install(&mut path, &json!({"protocol":"mcp","operations":["#"]})).is_err());
    }

    #[test]
    fn malformed_entries_and_windows_never_grant_access() {
        for per in [
            "0s",
            "1d",
            "01s",
            "1M",
            "1.5m",
            "5124095576030432h",
            "18446744073709551616s",
            "",
        ] {
            assert!(!valid_per(per), "{per}");
        }
        for rate in [
            json!({}),
            json!({"calls":1}),
            json!({"calls":0,"per":"1h"}),
            json!({"calls":1.2,"per":"1s"}),
            json!({"calls":-1,"per":"1s"}),
            json!({"calls":9007199254740992u64,"per":"1s"}),
            json!({"calls":1,"per":"1s","extra":true}),
        ] {
            assert!(!valid_rate(&rate), "{rate}");
        }
        assert!(valid_rate(&json!({"calls":9007199254740991u64,"per":"1s"})));
        let op = "example.org/p#inspect.v1";
        for value in [
            json!([op, {}]),
            json!({(op):null}),
            json!({(op):{"never":false}}),
            json!([op, op]),
            json!(false),
        ] {
            let p = json!({"protocol":"mcp","operations":value});
            assert!(listed(&p).is_err());
            assert!(!includes(&p, op));
        }
    }
}
