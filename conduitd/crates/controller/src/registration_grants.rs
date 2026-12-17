//! Validate literals and substituted grants with the same operation resolver.
use super::*;
use crate::grants::{self, Protocol};

fn at(mut f: Fault, pointer: impl Into<String>) -> Fault {
    f.pointer = Some(FaultPointer::Configuration(pointer.into()));
    f
}

fn clause(allowed: &[&str], op: &str, value: &Value) -> Checked<()> {
    let bad = |why: &str| {
        fault(
            "PROTO-005",
            format!(
                "operation {op}, when {value}: {why}. Use a valid CEL expression with the variables allowed for this operation"
            ),
        )
    };
    let expr = value
        .as_str()
        .ok_or_else(|| bad("expected a CEL expression"))?;
    let env = cel::Env::stdlib();
    let program = env.compile(expr).map_err(|_| bad("CEL syntax error"))?;
    // Comprehensions bind their iterator only in the loop body. CEL's AST
    // walker also visits the receiver, the accumulator and dead branches.
    if let Some(name) = program
        .references()
        .variables()
        .into_iter()
        .filter(|v| !allowed.contains(v) && env.types().find_type(v).is_none())
        .min()
    {
        return Err(bad(&format!("unknown free variable {name}")));
    }
    Ok(())
}

pub(super) fn provider(h: &Held, op: &str) -> bool {
    [
        "runtime-provider.v1",
        "machine-provider.v1",
        "package-source.v1",
    ]
    .iter()
    .any(|name| {
        list(&h.indexes["core"][*name]["spec"], "operations")
            .iter()
            .any(|member| member == op)
    })
}

pub(super) struct Resolved {
    protocol: Protocol,
    names: Vec<String>,
    limits: Value,
    locations: Vec<String>,
}

pub(super) fn check(
    h: &Held,
    spec: &Value,
    core: &str,
    template: bool,
    pending: &Holes,
) -> Checked<Resolved> {
    let protocol = Protocol::of(spec).map_err(|why| {
        let selector = if spec.get("capability").is_some() {
            "/capability"
        } else {
            "/protocol"
        };
        at(fault("CON-016", why), selector)
    })?;
    let mut resolved = Resolved {
        protocol,
        names: vec![],
        limits: json!({}),
        locations: vec![],
    };
    if let Some(v) = spec.get("elicitation")
        && (protocol != Protocol::Mcp || v != "agent")
    {
        return Err(at(
            fault(
                "CON-016",
                "elicitation: agent requires MCP. Use protocol mcp or remove elicitation",
            ),
            "/elicitation",
        ));
    }
    if protocol != Protocol::Mcp
        && let Some((name, _)) = items(spec, "requirements").first()
    {
        return Err(at(
            fault(
                "CON-018",
                format!(
                    "requirement {name} requires MCP. Use protocol mcp or remove the requirement"
                ),
            ),
            format!("/requirements/{name}"),
        ));
    }
    let inputs = items(spec, if template { "inputs" } else { "_inputs" });
    let supplied = inputs
        .iter()
        .find(|(_, v)| list(v, "to").iter().any(|p| p == "/operations"));
    if template && let Some((name, input)) = supplied {
        if let Some(default) = input.get("default") {
            let mut sample = spec.clone();
            let source = format!("/inputs/{}/default", crate::schemas::token(name));
            sample["operations"] =
                known_value(h, core, input, default, &source, &Holes::default())?;
            check(h, &sample, core, false, &Holes::default()).map_err(|mut f| {
                let suffix = match &f.pointer {
                    Some(FaultPointer::Configuration(p)) => {
                        p.strip_prefix("/operations").unwrap_or("")
                    }
                    _ => "",
                };
                f.pointer = Some(FaultPointer::Configuration(format!("{source}{suffix}")));
                f
            })?;
        }
        if spec.get("operations").is_none() {
            return Ok(resolved);
        }
    }
    let invalid = if !template && supplied.is_some() {
        "TPL-123"
    } else {
        "CON-017"
    };
    if let Some(hole) = pending.at("/operations") {
        if hole.domain == Domain::Scalar {
            return Err(at(
                fault(
                    "OBJ-009",
                    "the receiving operations require a list or map. Supply operations under arguments instead of a scalar value",
                ),
                "/operations",
            ));
        }
        return Ok(resolved);
    }
    let entries = grants::known_entries(spec, pending).map_err(|(pointer, why)| {
        at(
            fault(if template { "CON-016" } else { "TPL-123" }, why),
            pointer,
        )
    })?;
    // A list destination replaces an existing element. Its unknown
    // name cannot change the count, even when no names are known yet.
    let list = spec["operations"].as_array();
    if let Some(e) = entries
        .iter()
        .find(|e| e.name == format!("{core}#set-secret.v1"))
    {
        return Err(at(
            fault(
                "SEC-026",
                "A Conduit cannot list set-secret.v1. Use the private secret write route as root.",
            ),
            &e.pointer,
        ));
    }
    let count = list.map_or(entries.len(), Vec::len);
    if protocol == Protocol::Secret && count != 1 {
        return Err(at(
            fault(invalid, "without protocol, list only core get-secret.v1"),
            "/operations",
        ));
    }
    if protocol == Protocol::Http && spec["operations"].is_object() {
        return Err(at(
            fault("CON-017", "whole-host http takes no operation map"),
            "/operations",
        ));
    }
    for e in entries {
        let name = e.name;
        let fail =
            |rule, text: String| at(fault(rule, format!("operation {name}: {text}")), &e.pointer);
        let op = match protocol {
            Protocol::Mcp | Protocol::Secret => {
                if !name.contains('#') {
                    return Err(fail(
                        invalid,
                        "expected a qualified operation. Use its package address and name".into(),
                    ));
                }
                // An operation supplied as an argument or default is still an
                // authored selection. Only internal lookups may re-localize a
                // qualified name in the declaring scope (NAM-022).
                let (scope, local) = packages::resolve_name(
                    &h.environment,
                    &h.indexes,
                    &h.scope,
                    name,
                    "Operation",
                    core,
                )
                .map_err(|(rule, text)| at(fault(rule, text), &e.pointer))?;
                let q = format!("{}#{local}", h.environment.scopes[&scope].address);
                forbid_provider(h, &q, core).map_err(|f| at(f, &e.pointer))?;
                if (q == format!("{core}#get-secret.v1")) != (protocol == Protocol::Secret) {
                    return Err(fail(
                        invalid,
                        "only core get-secret.v1 takes no protocol".into(),
                    ));
                }
                q
            }
            Protocol::Git if matches!(name, "fetch" | "push") => name.to_owned(),
            Protocol::Filesystem if matches!(name, "read" | "write") => name.to_owned(),
            _ => {
                return Err(fail(
                    invalid,
                    match protocol {
                        Protocol::Git => "not permitted over git. Use fetch and push only".into(),
                        Protocol::Filesystem => {
                            "not permitted over filesystem. Use read and write only".into()
                        }
                        _ => "whole-host http lists no operations. Remove the entry".into(),
                    },
                ));
            }
        };
        if resolved.names.contains(&op) {
            return Err(fail(
                "CON-016",
                format!("duplicate effective operation {op}. List it once"),
            ));
        }
        if let Some(limits) = e.limits {
            if let Some(hole) = pending.at(&e.pointer) {
                if hole.domain == Domain::Scalar {
                    return Err(fail(
                        "CON-016",
                        "expected a restriction map. Use an object with when or rate".into(),
                    ));
                }
                if !limits.is_object() {
                    resolved.names.push(op);
                    resolved.locations.push(e.pointer);
                    continue;
                }
            }
            let map = limits.as_object().ok_or_else(|| {
                fail(
                    "CON-016",
                    "expected a restriction map. Use an object with when or rate".into(),
                )
            })?;
            let conditions: Option<&[&str]> = match protocol {
                Protocol::Mcp => Some(&["args", "operation", "consumer", "now"]),
                Protocol::Git if op == "push" => Some(&["repository", "operation", "refs", "now"]),
                Protocol::Git => Some(&["repository", "operation", "now"]),
                _ => None,
            };
            // Preserve the literal diagnostic when a sibling supplied
            // later also introduces an invalid key.
            let mut restrictions = map.iter().collect::<Vec<_>>();
            if !pending.0.is_empty() {
                restrictions
                    .sort_by_key(|(key, _)| pending.covers(&format!("{}/{key}", e.pointer)));
            }
            for (key, v) in restrictions {
                let p = format!("{}/{key}", e.pointer);
                let supplier = if pending.covers(&p) && pending.at(&p).is_none() {
                    " from the child input schema's defaults".to_owned()
                } else {
                    pending.supplier(&p)
                };
                // The operation, protocol and restriction key are known
                // independently of the input supplying the value.
                match key.as_str() {
                    "when" => {
                        let Some(allowed) = conditions else {
                            return Err(at(
                                fault(
                                    "PROTO-005",
                                    format!(
                                        "operation {op}: only MCP and git allow conditions. Remove when{supplier}"
                                    ),
                                ),
                                p,
                            ));
                        };
                        if !pending.covers(&p) {
                            clause(allowed, &op, v).map_err(|f| at(f, p))?
                        }
                    }
                    "rate" if conditions.is_none() => {
                        return Err(at(
                            fault(
                                "PROTO-007",
                                format!(
                                    "operation {op}: only MCP and git allow rate. Remove rate{supplier}"
                                ),
                            ),
                            p,
                        ));
                    }
                    "rate" => {
                        if pending.covers(&p)
                            && !v.is_object()
                            && !pending.at(&p).is_some_and(|h| h.domain == Domain::Scalar)
                        {
                            continue;
                        }
                        if !grants::known_rate(v, |field| pending.covers(&format!("{p}/{field}"))) {
                            let extra = v
                                .as_object()
                                .and_then(|m| {
                                    m.keys().find(|k| !matches!(k.as_str(), "calls" | "per"))
                                })
                                .map(|key| format!(" Remove unknown member {key}."))
                                .unwrap_or_default();
                            return Err(at(
                                fault(
                                    "PROTO-007",
                                    format!(
                                        "{op} requires a positive integer rate over a fixed MCP or git window.{extra} Use positive integer calls and per in seconds, minutes or hours, such as 1s"
                                    ),
                                ),
                                p,
                            ));
                        }
                    }
                    _ => {
                        return Err(fail(
                            "CON-016",
                            format!(
                                "unknown restriction {key}{supplier}. Remove it and use only when or rate"
                            ),
                        ));
                    }
                }
            }
            resolved.limits[&op] = limits.clone();
        }
        resolved.names.push(op);
        resolved.locations.push(e.pointer);
    }
    // Prefer faults in known entries over a count inferred from late names.
    if let Some(list) = list
        && count > resolved.names.len()
    {
        let reason = match protocol {
            Protocol::Http => Some("whole-host http lists no operations. Remove all entries"),
            Protocol::Git if count > 2 => {
                Some("git allows fetch and push only. List each at most once")
            }
            Protocol::Filesystem if count > 2 => {
                Some("filesystem allows read and write only. List each at most once")
            }
            _ => None,
        };
        if let Some(why) = reason {
            let (p, hole) = (0..list.len())
                .find_map(|i| {
                    let p = format!("/operations/{i}");
                    pending.at(&p).map(|h| (p, h))
                })
                .expect("one late list member");
            return Err(at(
                fault(invalid, format!("input {}: {why}", hole.input)),
                p,
            ));
        }
    }
    Ok(resolved)
}

pub(super) fn resolve(o: &mut Value, h: &Held, all: &[Value], core: &str) -> Checked<()> {
    let resolved = check(h, o, core, false, &Holes::default())?;
    let endpoint = |key: &str| {
        all.iter()
            .find(|v| v["id"] == *crate::access::id(&o[key]))
            .ok_or_else(|| fault("OBJ-009", format!("{key} absent")))
    };
    let target = endpoint("target")?;
    let consumer = endpoint("consumer")?;
    if o.get("assignment").is_some()
        && !crate::assignment::resolved(consumer, target, &resolved.names)
    {
        return Err(fault(
            "CON-039",
            "an assignment requires one Interface, one worker Agent and turn.v1 alone",
        )
        .at_argument("assignment"));
    }
    let ty = target["type"].as_str().unwrap_or("Machine");
    let wrong = |what: &str, pointer: &str| {
        at(
            fault(
                "CON-021",
                format!(
                    "target {} of Type {ty} does not offer {what}. Select a target that offers the requested operation or protocol",
                    target["name"]
                ),
            ),
            pointer,
        )
    };
    if consumer["kind"] == "Machine" {
        return Err(fault(
            "CON-027",
            "a Machine consumer is not supported. Choose a supported consumer such as an Interface",
        )
        .at_argument("consumer"));
    }
    if target["kind"] == "Interface" {
        return Err(wrong("an Interface target", "/protocol"));
    }
    let held = target
        .get("held")
        .map(|v| serde_json::from_value::<Held>(v.clone()))
        .transpose()
        .map_err(|e| fault("NAM-009", e.to_string()))?;
    let th = held.as_ref().unwrap_or(h);
    let mut allowed = BTreeSet::new();
    if target["kind"] == "Machine" {
        if resolved.protocol != Protocol::Mcp {
            return Err(wrong("the requested protocol", "/protocol"));
        }
        allowed.extend(
            ["register.v1", "set-up.v1", "inspect.v1", "list.v1"]
                .map(|name| format!("{core}#{name}")),
        );
    } else {
        let (scope, contract, _) = th.select(ty, "Type", core)?;
        let spec = &contract["spec"];
        let mut provider = false;
        let mut secret = false;
        for reference in list(spec, "offers") {
            let (ch, cap, q) = scope.select(&reference, "Capability", core)?;
            if q == format!("{core}#secret.v1") {
                secret = true;
                continue;
            }
            if [
                "runtime-provider.v1",
                "machine-provider.v1",
                "package-source.v1",
            ]
            .iter()
            .any(|n| q == format!("{core}#{n}"))
            {
                provider = true;
                continue;
            }
            // NAM-026 distinguishes an operation added to an offered
            // Capability in the declaring scope from a never-offered name.
            if let Ok((declaring, other, _)) = h.select(&q, "Capability", core)
                && declaring.environment.scopes[&declaring.scope].version
                    != ch.environment.scopes[&ch.scope].version
            {
                for member in list(&other["spec"], "operations") {
                    allowed.insert(declaring.select(&member, "Operation", core)?.2);
                }
            }
            for member in list(&cap["spec"], "operations") {
                allowed.insert(ch.select(&member, "Operation", core)?.2);
            }
        }
        if resolved.protocol == Protocol::Secret {
            if target["kind"] != "Resource" || !secret {
                return Err(wrong(
                    "get-secret.v1 through secret.v1",
                    &resolved.locations[0],
                ));
            }
            if consumer["kind"] != "Resource" {
                return Err(fault(
                    "SEC-009",
                    format!(
                        "consumer {} is not a Resource for get-secret.v1",
                        consumer["name"]
                    ),
                )
                .at_argument("consumer"));
            }
        } else {
            let protocol = o["protocol"].as_str().unwrap();
            if target["kind"] == "Resource" {
                if spec["protocols"].get(protocol).is_none() && !(provider && protocol == "mcp") {
                    return Err(wrong(protocol, "/protocol"));
                }
            } else if protocol != "mcp" {
                return Err(wrong(protocol, "/protocol"));
            }
        }
    }
    if resolved.protocol == Protocol::Mcp {
        for (op, p) in resolved.names.iter().zip(&resolved.locations) {
            if !allowed.contains(op) {
                return Err(wrong(op, p));
            }
        }
    }
    grants::store_operations(o, resolved.names, resolved.limits);
    Ok(())
}

pub(super) fn facts(ty: &Value, config: &Value) -> Checked<()> {
    for (protocol, key, rule) in [
        ("filesystem", "path", "PROTO-003"),
        ("git", "repository", "PROTO-002"),
        ("http", "hostnames", "PROTO-004"),
    ] {
        if ty["spec"]["protocols"].get(protocol).is_none() {
            continue;
        }
        let value = &config[key];
        let nonempty = |v: &Value| v.as_str().is_some_and(|s| !s.trim().is_empty());
        if !(if protocol == "http" {
            value
                .as_array()
                .is_some_and(|a| !a.is_empty() && a.iter().all(nonempty))
        } else {
            nonempty(value)
        }) {
            return Err(fault(
                rule,
                format!("{protocol} requires nonempty {key} on the Resource"),
            )
            .at_configuration(&format!("/{key}")));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    mod partial {
        include!("registration_partial_tests.rs");
    }

    use super::*;
    use crate::{
        Input,
        login_resource_tests::{context, project, start},
        step,
    };

    fn register(
        c: &Context,
        state: &State,
        project: Project,
        snapshots: Vec<Snapshot>,
    ) -> Transition {
        let input: Value = serde_json::from_str(include_str!(
            "../../../../conformance/language/contracts/offer-versions/case.yaml"
        ))
        .unwrap();
        let mut register = input["steps"][1]["input"].clone();
        register["request"]["operation"] = json!(c.qualified("register.v1"));
        step(
            state,
            Input::RegisterProject {
                project,
                snapshots,
                builtin: c.builtin.clone().unwrap(),
                request: serde_json::from_value(register["request"].clone()).unwrap(),
                evidence: serde_json::from_value(register["evidence"].clone()).unwrap(),
            },
            c,
        )
        .unwrap()
    }

    fn rejected(state: &State, t: Transition, rule: &str, pointer: &str) {
        let diagnostics = &t.reply["diagnostics"];
        assert_eq!(diagnostics[0]["ruleId"], rule, "{diagnostics}");
        assert_eq!(
            diagnostics[0]["locations"][0]["logicalLocations"][0]["fullyQualifiedName"], pointer,
            "{diagnostics}"
        );
        assert_eq!(state.objects, t.state.objects);
        assert!(t.external_intents.is_empty());
    }

    fn submit(c: &Context, state: &State, documents: Vec<Value>) -> Transition {
        register(
            c,
            state,
            Project {
                manifest: None,
                documents,
                directory: None,
            },
            vec![],
        )
    }

    fn observer(c: &Context, made: bool) -> Vec<Value> {
        let mut docs: Vec<Value> = serde_json::from_str(include_str!(
            "../../../../conformance/language/contracts/grant-forms/grant-documents.json"
        ))
        .unwrap();
        docs.truncate(if made { 3 } else { 2 });
        docs[0]["spec"] =
            json!({"protocol":"mcp","inputs":{"ops":{"schema":{},"to":["/operations"]}}});
        docs[1]["spec"]["type"] = json!(c.qualified("interface.v1"));
        docs
    }

    fn when_schema(op: &str, clause: &str) -> Value {
        json!({"type":"object","properties":{(op):{"type":"object","properties":{
            "when":{"type":"string","default":clause}
        }}}})
    }

    #[test]
    fn partial_restrictions_check_known_fields_and_schema_defaults() {
        let c = context();
        let state = start(&c);
        let op = c.qualified("inspect.v1");
        let at = format!(
            "/conduits/read/arguments/ops/{}",
            crate::schemas::token(&op)
        );
        for made in [true, false] {
            for (known, part, later, clause, error) in [
                (json!({"per":"1s"}), "calls", json!(1), None, None),
                (json!({"per":"1s"}), "calls", json!(1), Some("true"), None),
                (
                    json!({"per":"1d"}),
                    "calls",
                    json!(1),
                    None,
                    Some(("PROTO-007", "rate")),
                ),
                (
                    json!({"calls":0}),
                    "per",
                    json!("1s"),
                    None,
                    Some(("PROTO-007", "rate")),
                ),
                (
                    json!({"per":"1s"}),
                    "calls",
                    json!(1),
                    Some("hidden"),
                    Some(("PROTO-005", "when")),
                ),
            ] {
                let mut docs = observer(&c, made);
                if let Some(clause) = clause {
                    docs[0]["spec"]["inputs"]["ops"]["schema"] = when_schema(&op, clause);
                }
                let parent = &mut docs[1]["spec"];
                parent["inputs"] =
                    json!({"window":{"schema":{},"to":[format!("{at}/rate/{part}")]}});
                parent["conduits"]["read"]["arguments"] = json!({"ops":{(&op):{"rate":known}}});
                if made {
                    docs[2]["arguments"] = json!({"window":later});
                }
                let t = submit(&c, &state, docs);
                if let Some((rule, field)) = error {
                    rejected(
                        &state,
                        t,
                        rule,
                        &format!("/objects/observer-t/spec{at}/{field}"),
                    );
                } else {
                    assert_eq!(t.reply["accepted"], true, "{}", t.reply);
                }
            }
        }
    }

    #[test]
    fn schema_filled_operation_defaults_belong_to_the_declaring_template() {
        let c = context();
        let state = start(&c);
        let op = c.qualified("inspect.v1");
        for count in 1..=3 {
            for clause in ["true", "hidden"] {
                let mut docs = observer(&c, true);
                docs.truncate(count);
                let input = &mut docs[0]["spec"]["inputs"]["ops"];
                input["default"] = json!({(&op):{}});
                input["schema"] = when_schema(&op, clause);
                let t = submit(&c, &state, docs);
                if clause == "true" {
                    assert_eq!(t.reply["accepted"], true, "{}", t.reply);
                } else {
                    rejected(
                        &state,
                        t,
                        "PROTO-005",
                        &format!(
                            "/objects/read/spec/inputs/ops/default/{}/when",
                            crate::schemas::token(&op)
                        ),
                    );
                }
            }
        }
    }

    fn bound(made: bool) -> Vec<Value> {
        let mut docs: Vec<Value> = serde_json::from_str(include_str!(
            "../../../../conformance/language/contracts/target-offers/argument-documents.json"
        ))
        .unwrap();
        if !made {
            docs.pop();
        }
        docs[0]["spec"]["requirements"]["limit"]
            .as_object_mut()
            .unwrap()
            .remove("arguments");
        docs
    }

    #[test]
    fn whole_requirement_arguments_must_be_maps_after_substitution() {
        let c = context();
        let state = start(&c);
        for made in [false, true] {
            for (value, error) in [
                (json!({}), None),
                (json!({"extra":[]}), Some(("TPL-103", "/extra"))),
                (
                    json!({"operations":["not-valid"]}),
                    Some(("TPL-105", "/operations/0")),
                ),
                (json!(false), Some(("CON-033", ""))),
                (json!([]), Some(("CON-033", ""))),
                (Value::Null, Some(("CON-033", ""))),
            ] {
                let mut docs = bound(made);
                docs[0]["spec"]["inputs"] =
                    json!({"policy":{"schema":{},"to":["/requirements/limit/arguments"]}});
                let source = if made {
                    docs[1]["arguments"] = json!({"policy":value});
                    "/objects/route/arguments/policy"
                } else {
                    docs[0]["spec"]["inputs"]["policy"]["default"] = value;
                    "/objects/grant/spec/inputs/policy/default"
                };
                let t = submit(&c, &state, docs);
                if let Some((rule, suffix)) = error {
                    rejected(&state, t, rule, &format!("{source}{suffix}"));
                } else {
                    assert_eq!(t.reply["accepted"], true, "{}", t.reply);
                }
            }
        }
    }

    #[test]
    fn partial_requirement_arrays_validate_each_known_element() {
        let c = context();
        let state = start(&c);
        let base = "/requirements/limit/arguments/operations";
        for made in [true, false] {
            for pending in [1, 0] {
                for valid in [true, false] {
                    let mut docs = bound(made);
                    let mut ops = json!(["later", "later"]);
                    ops[1 - pending] = if valid {
                        json!(c.qualified("inspect.v1"))
                    } else {
                        json!("unqualified")
                    };
                    docs[0]["spec"]["requirements"]["limit"]["arguments"] =
                        json!({"operations":ops});
                    docs[0]["spec"]["inputs"] =
                        json!({"next":{"schema":{},"to":[format!("{base}/{pending}")]}});
                    if made {
                        docs[1]["arguments"] = json!({"next":c.qualified("list.v1")});
                    }
                    let t = submit(&c, &state, docs);
                    if valid {
                        assert_eq!(t.reply["accepted"], true, "{}", t.reply);
                    } else {
                        rejected(
                            &state,
                            t,
                            "TPL-105",
                            &format!("/objects/grant/spec{base}/{}", 1 - pending),
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn fleet_descriptions_distinguish_operation_lists_from_offered_capabilities() {
        let c = context();
        for name in ["fleet-view", "fleet-manage", "fleet-manage-own"] {
            let text = c.templates[name]["metadata"]["description"]
                .as_str()
                .unwrap();
            assert!(text.contains("an offered Capability"), "{name}: {text}");
        }
    }

    #[test]
    fn clauses_distinguish_standard_types_from_unknown_names() {
        assert!(clause(&["args"], "inspect", &json!("type(args.x) == int")).is_ok());
        assert!(
            clause(&["args"], "inspect", &json!("strings == 1"))
                .unwrap_err()
                .text
                .contains("unknown free variable strings")
        );
    }

    #[test]
    fn legacy_selector_names_the_authored_key_and_repair() {
        let c = context();
        let state = start(&c);
        let mut docs = observer(&c, false);
        docs.truncate(1);
        docs[0]["spec"] = json!({"capability":"legacy","operations":[]});
        let t = submit(&c, &state, docs);
        let msg = t.reply["diagnostics"][0]["message"]["text"]
            .as_str()
            .unwrap();
        assert!(
            msg.contains("Remove capability") && !msg.contains("CON-016: "),
            "{msg}"
        );
        rejected(&state, t, "CON-016", "/objects/read/spec/capability");
    }

    #[test]
    fn selections_check_authored_names_before_normalizing() {
        let c = context();
        let state = start(&c);
        let mut p = project(
            include_str!(
                "../../../../conformance/language/contracts/offer-versions/both-manifest.json"
            ),
            include_str!(
                "../../../../conformance/language/contracts/offer-versions/both-documents.json"
            ),
        );
        let own = "example.org/contracts/versions#read.v1";
        for (form, pointer) in [
            ("literal", "/objects/old/spec/operations"),
            ("default", "/objects/old/spec/inputs/selected/default/0"),
            ("list", "/objects/one/arguments/selected/0"),
            (
                "map",
                "/objects/one/arguments/selected/example.org~1contracts~1versions#read.v1",
            ),
            ("local", ""),
        ] {
            let spec = &mut p.documents[7]["spec"];
            *spec =
                json!({"protocol":"mcp","inputs":{"selected":{"schema":{},"to":["/operations"]}}});
            match form {
                "literal" => *spec = json!({"protocol":"mcp","operations":[own]}),
                "default" => spec["inputs"]["selected"]["default"] = json!([own]),
                "list" => p.documents[9]["arguments"] = json!({"selected":[own]}),
                "map" => p.documents[9]["arguments"] = json!({"selected":{(own):{}}}),
                _ => p.documents[9]["arguments"] = json!({"selected":["#read.v1"]}),
            }
            let t = register(&c, &state, p.clone(), vec![]);
            if form == "local" {
                assert_eq!(t.reply["accepted"], true, "{}", t.reply);
                assert!(
                    t.state
                        .objects
                        .iter()
                        .any(|o| o["name"] == "one" && o["operations"] == json!([own]))
                );
            } else {
                rejected(&state, t, "NAM-007", pointer);
            }
        }
    }

    #[test]
    fn known_nested_operations_are_checked_in_project_and_package_templates() {
        let c = context();
        let state = start(&c);
        let address = "example.org/test/grants";
        let api = "github.com/shrav-k/conduit/v0";
        let digest = format!("sha256:{}", "a".repeat(64));
        let op = c.qualified("inspect.v1");
        let child = json!({"apiVersion":api,"kind":"Conduit","metadata":{"name":"read"},
            "spec":{"protocol":"mcp","inputs":{"ops":{"schema":{},"to":["/operations"]}}}});
        let parent = json!({"apiVersion":api,"kind":"Interface","metadata":{"name":"observer-t"},
            "spec":{"type":c.qualified("interface.v1"),"conduits":{"read":{"from":"#read",
            "target":{"kind":"Pool","name":"core"},"arguments":{"ops":{(&op):{"when":"hidden"}}}}}}});
        // A later input supplying one restriction cannot hide an already
        // known clause on the same operation.
        let mut partial = parent.clone();
        let place = format!(
            "/conduits/read/arguments/ops/{}/rate",
            crate::schemas::token(&op)
        );
        partial["spec"]["inputs"] = json!({"window":{"schema":{},"to":[place]}});
        let t = register(
            &c,
            &state,
            Project {
                manifest: None,
                documents: vec![child.clone(), partial],
                directory: None,
            },
            vec![],
        );
        rejected(
            &state,
            t,
            "PROTO-005",
            "/objects/observer-t/spec/conduits/read/arguments/ops/github.com~1shrav-k~1conduit~1core#inspect.v1/when",
        );

        for package in [false, true] {
            for instantiate in [false, true] {
                let mut p = Project {
                    manifest: None,
                    documents: vec![],
                    directory: None,
                };
                let mut snapshots = vec![];
                let docs = vec![child.clone(), parent.clone()];
                let from = if package {
                    snapshots.push(Snapshot{
                        source:packages::SnapshotSource::PreinstalledSnapshot,
                        address:address.into(),version:"1.0.0".into(),digest:digest.clone(),
                        project:Project{manifest:Some(json!({"apiVersion":api,"address":address,"version":"1.0.0","exports":["observer-t"]})),documents:docs,directory:None},
                    });
                    p.manifest = Some(
                        json!({"apiVersion":api,"address":"example.org/test/use","packages":{(address):{"version":"1.0.0","digest":digest}}}),
                    );
                    format!("{address}#observer-t")
                } else {
                    p.documents = docs;
                    "#observer-t".to_owned()
                };
                if instantiate {
                    p.documents.push(json!({"apiVersion":api,"kind":"Interface","metadata":{"name":"observer"},"from":from}));
                }
                let t = register(&c, &state, p, snapshots);
                rejected(
                    &state,
                    t,
                    "PROTO-005",
                    "/objects/observer-t/spec/conduits/read/arguments/ops/github.com~1shrav-k~1conduit~1core#inspect.v1/when",
                );
            }
        }
    }
}
