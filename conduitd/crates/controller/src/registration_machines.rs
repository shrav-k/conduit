//! Document-only Machine checks. Registration neither calls a provider nor admits a Machine.
use super::*;

fn authored_fault(failure: &Fault, written: &Value) -> bool {
    failure.rule == "OBJ-007" || (failure.rule == "OBJ-009" && written.get("id").is_some())
}

fn reference_fault(failure: Fault, key: &str) -> Fault {
    fault(
        failure.rule,
        format!(
            "{}. Set {key} to a Machine object's name or {{kind: Machine, name: <name>}}.",
            failure.text
        ),
    )
    .at_argument(key)
}

pub(super) fn placed(
    state: &State,
    object: &Value,
    held: &Held,
    refs: &References<'_>,
    trusted: bool,
) -> Checked<Option<Value>> {
    if !matches!(object["kind"].as_str(), Some("Agent" | "Resource")) {
        return Ok(None);
    }
    let (_, ty, _) = held.select(object["type"].as_str().unwrap_or(""), "Type", refs.core)?;
    let stated = &ty["spec"]["machine"];
    let written = object.get("machine");
    if (stated == "none" && written.is_some()) || (stated.is_object() && written.is_none()) {
        let detail = match written {
            Some(reference) => format!(
                "It names Machine {}. Remove machine from the object.",
                reference.get("name").unwrap_or(reference)
            ),
            None => "The machine key is missing. Name a Machine of a listed kind.".into(),
        };
        return Err(fault(
            "MCH-001",
            format!(
                "Object {} uses Type {} with machine: {stated}. {detail}",
                object["name"], object["type"]
            ),
        )
        .at_argument("machine"));
    }
    let Some(written) = written else {
        return Ok(None);
    };
    let resolved = refs
        .resolve(written, Some("Machine"), !trusted)
        .map_err(|failure| {
            if authored_fault(&failure, written) {
                return reference_fault(failure, "machine");
            }
            // Confirmed shutdown removes the object. Only consult its tombstone
            // after looking for a current declaration, including this submission.
            if let Some(name) = written.as_str().or_else(|| written["name"].as_str())
                && state.tombstones.values().any(|stone| {
                    stone["object"]["kind"] == "Machine" && stone["object"]["name"] == name
                })
            {
                return fault(
                    "MCH-008",
                    format!("Machine {name} is retired. Name a live Machine."),
                )
                .at_argument("machine");
            }
            fault(
                "MCH-001",
                format!(
                    "{}. Set machine to the name of a registered Machine.",
                    failure.text
                ),
            )
            .at_argument("machine")
        })?;
    let machine = refs
        .objects
        .iter()
        .find(|m| m["id"] == resolved["id"])
        .ok_or_else(|| {
            fault(
                "MCH-001",
                format!("Machine {written} is missing. Name a registered Machine."),
            )
            .at_argument("machine")
        })?;
    if machine["state"] == "retired" {
        return Err(fault(
            "MCH-008",
            format!(
                "Machine {} is retired. Name a live Machine.",
                machine["name"].as_str().unwrap_or_default()
            ),
        )
        .at_argument("machine"));
    }
    supported(object, machine, stated, refs.core)?;
    Ok(Some(resolved))
}

// The same held Type constraint applies when the role supplies a host instead
// of resolving placement from a document.
pub(super) fn supported(
    object: &Value,
    machine: &Value,
    stated: &Value,
    core: &str,
) -> Checked<()> {
    let machine_type = if let Some(held) = machine.get("held") {
        let held: Held =
            serde_json::from_value(held.clone()).map_err(|e| fault("NAM-009", e.to_string()))?;
        held.select(machine["type"].as_str().unwrap_or(""), "Type", core)?
            .1
    } else if machine["type"] == format!("{core}#computer.v1") {
        json!({"spec":{"kind":"computer"}})
    } else {
        return Err(fault(
            "MCH-004",
            format!("Machine {} has no held Type", machine["name"]),
        )
        .at_argument("machine"));
    };
    let kind = &machine_type["spec"]["kind"];
    if !stated["kinds"]
        .as_array()
        .is_some_and(|kinds| kinds.contains(kind))
    {
        return Err(fault(
            "MCH-004",
            format!(
                "object {}: Machine {} is kind {kind}; Type {} lists kinds {}. Choose a Machine of a listed kind.",
                object["name"], machine["name"], object["type"], stated["kinds"]
            ),
        )
        .at_argument("machine"));
    }
    if let Some(platforms) = stated["platforms"].as_array()
        && !platforms.contains(&machine["platform"])
    {
        return Err(fault(
            "MCH-004",
            format!(
                "object {}: Machine {} {}; Type {} lists platforms {}. Choose a Machine with a listed platform.",
                object["name"],
                machine["name"],
                machine.get("platform").map(|p| format!("declares platform {p}")).unwrap_or_else(|| "has no platform key".into()),
                object["type"],
                stated["platforms"]
            ),
        )
        .at_argument("machine"));
    }
    Ok(())
}

pub(super) fn declared(
    object: &mut Value,
    held: &Held,
    refs: &References<'_>,
    trusted: bool,
) -> Checked<()> {
    if object["kind"] != "Machine" {
        return Ok(());
    }
    let (_, ty, _) = held.select(object["type"].as_str().unwrap_or(""), "Type", refs.core)?;
    let platforms = list(&ty["spec"], "platforms");
    let platform = object.get("platform");
    let allowed = match platform {
        None => platforms.is_empty(),
        Some(value) => value
            .as_str()
            .is_some_and(|p| platforms.iter().any(|listed| listed == p)),
    };
    if !allowed {
        return Err(fault(
            "OBJ-029",
            format!(
                "Machine {}: {}. Type {} lists platforms {}. {}",
                object["name"],
                platform
                    .map(|p| format!("unsupported platform {p}"))
                    .unwrap_or_else(|| "missing platform key".into()),
                object["type"],
                json!(platforms),
                if platforms.is_empty() {
                    "Remove platform."
                } else {
                    "Set platform to one of the listed values."
                }
            ),
        )
        .at_argument("platform"));
    }
    if object.get("lease").is_none() {
        object["lease"] = json!("5m")
    }
    if object.get("exclusive").is_none() {
        object["exclusive"] = json!(false)
    }
    let Some(written) = object.get("host").cloned() else {
        return Ok(());
    };
    let invalid = |detail: String| {
        let mut f = fault("MCH-024", detail).at_argument("host");
        f.properties = Some(Box::new(
            json!({"machine":object["name"],"host":written.as_str().map(Value::from).unwrap_or_else(|| written["name"].clone())}),
        ));
        f
    };
    let host = refs
        .resolve(&written, Some("Machine"), !trusted)
        .map_err(|failure| {
            if authored_fault(&failure, &written) {
                return reference_fault(failure, "host");
            }
            invalid(format!(
                "Machine {} names missing host {written}. Set host to a live Machine or omit it.",
                object["name"]
            ))
        })?;
    let target = refs
        .objects
        .iter()
        .find(|m| m["id"] == host["id"])
        .ok_or_else(|| {
            invalid(format!(
                "Machine {} names missing host {written}. Set host to a live Machine or omit it.",
                object["name"]
            ))
        })?;
    if target["state"] == "retired" {
        return Err(invalid(format!(
            "Machine {} names retired host {}. Set host to a live Machine or omit it.",
            object["name"], target["name"]
        )));
    }
    let mut path = vec![object.clone()];
    let mut current = target;
    loop {
        if let Some(start) = path.iter().position(|m| m["id"] == current["id"]) {
            let mut cycle: Vec<_> = path[start..].iter().map(|m| m["name"].clone()).collect();
            cycle.sort_by_key(Value::to_string);
            let mut f = fault(
                "MCH-024",
                format!(
                    "Machine host cycle: {}. Remove a host link to break the cycle.",
                    json!(cycle)
                ),
            )
            .at_argument("host");
            f.properties = Some(Box::new(json!({"cycle":cycle})));
            return Err(f);
        }
        path.push(current.clone());
        let Some(next) = current.get("host") else {
            break;
        };
        let Ok(resolved) = refs.resolve(next, Some("Machine"), false) else {
            break;
        };
        let Some(next) = refs.objects.iter().find(|m| m["id"] == resolved["id"]) else {
            break;
        };
        current = next;
    }
    object["host"] = host;
    Ok(())
}

/// The login grant resolution found valid, kept for the placement pass.
struct LoginEdge {
    agent: String,
    /// The login Conduit as diagnostics name it: its standalone name, or its
    /// local name in the Agent, since a nested child's name is made later.
    conduit: String,
    /// The login Resource document's object ID, keyed like `objects`.
    resource: String,
}

// SCT-007 expands a section into an ordinary Conduit document. Resolve
// visible selections and defaults here. Registration also checks store names.
// None defers the check to registration.
fn login_path(
    project: &Project,
    root: &Held,
    agent: &Value,
    template: &Value,
    h: &Held,
    core: &str,
) -> Option<std::result::Result<LoginEdge, Fault>> {
    let failed = |f: Fault| Some(Err(f));
    let (_, ty, _) = h
        .select(template["spec"]["type"].as_str()?, "Type", core)
        .ok()?;
    let name = ty["spec"]["login"].as_str()?;
    let consumer = agent["metadata"]["name"].as_str()?;
    let local = format!("{consumer}--{name}");
    let mut paths = project.documents.iter().filter(|p| {
        p["kind"] == "Conduit"
            && p["as"] == name
            && p["consumer"]["kind"] == "Agent"
            && p["consumer"]["name"] == consumer
    });
    let child = template["spec"]["conduits"].get(name);
    let (source, declaration, conduit) = match (child, paths.next()) {
        (Some(child), None) => (h, child, format!("{} of Agent {consumer}", json!(name))),
        (None, Some(path)) if path["metadata"]["name"] == local && paths.next().is_none() => {
            (root, path, json!(local).to_string())
        }
        (None, None) => return failed(login_fault(name, "the declared Conduit is missing")),
        _ => {
            return failed(login_fault(
                name,
                "there must be one declaration for this Agent",
            ));
        }
    };
    let from = &declaration["from"];
    let sel = from.as_str().or_else(|| from["name"].as_str())?;
    let reference = if sel.contains('#') {
        sel.to_owned()
    } else {
        format!("#{sel}")
    };
    let (ch, child, _) = source.select(&reference, "Template:Conduit", core).ok()?;
    let mut spec = child["spec"].clone();
    implicit(&mut spec, "Conduit");
    let (inputs, _) = known_inputs(
        &mut spec,
        declaration,
        &ch,
        core,
        "",
        &TemplateInputs::default(),
    )
    .ok()?;
    if inputs.pending.at("/operations").is_none()
        && !crate::login_resource::readable_and_writable(&spec)
    {
        return failed(login_fault(name, "both read and write are required"));
    }
    let target = &declaration["target"];
    let resource = target.as_str().or_else(|| target["name"].as_str())?;
    let (index, doc) = project.documents.iter().enumerate().find(|(_, d)| {
        d["kind"] == "Resource" && d["metadata"]["name"] == resource && d.get("from").is_some()
    })?;
    let selection = doc["from"]
        .as_str()
        .or_else(|| doc["from"]["name"].as_str())?;
    let selection = if selection.contains('#') {
        selection.to_owned()
    } else {
        format!("#{selection}")
    };
    let (rh, template, _) = root.select(&selection, "Template:Resource", core).ok()?;
    let (_, ty, _) = rh
        .select(template["spec"]["type"].as_str()?, "Type", core)
        .ok()?;
    if ty["spec"]["protocols"].get("filesystem").is_none() {
        return failed(fault(
            "CON-021",
            format!(
                "Resource {resource} does not offer filesystem. Select a login Resource that offers it."
            ),
        ));
    }
    let Some(pointer) = ty["spec"]["signIn"]["modelAccount"].as_str() else {
        return failed(login_fault(
            name,
            &format!("Resource {resource} does not state signIn"),
        ));
    };
    let mut resolved = template["spec"].clone();
    let (inputs, _) = known_inputs(
        &mut resolved,
        doc,
        &rh,
        core,
        "",
        &TemplateInputs::default(),
    )
    .ok()?;
    if inputs.pending.at(&format!("/config{pointer}")).is_none()
        && resolved["config"]
            .pointer(pointer)
            .is_some_and(|v| !v.is_string())
    {
        return failed(login_fault(
            name,
            &format!("Resource {resource} needs a string expected model account"),
        ));
    }
    Some(Ok(LoginEdge {
        agent: consumer.to_owned(),
        conduit,
        resource: json!(format!("document-{index}")).to_string(),
    }))
}

fn push_fault(faults: &mut Vec<Value>, name: &str, failure: Fault) {
    let pointer = match &failure.pointer {
        Some(FaultPointer::Object(pointer)) => pointer.as_str(),
        _ => "",
    };
    let mut d = diagnostic(failure.rule, name, &failure.text, "error").diagnostic;
    packages::object_location(&mut d, name, pointer);
    if let Some(properties) = failure.properties {
        d["properties"] = *properties;
    }
    faults.push(d);
}

/// Resolve-project checks the declarations it can see without allocating objects. Object
/// references that need the store remain registration's responsibility; host edges are complete.
pub(crate) fn check_documents(
    state: &State,
    builtin: &Project,
    snapshots: &[Snapshot],
    project: &Project,
    resolution: &mut packages::Resolution,
    context: &Context,
) -> Result<()> {
    if resolution.reply["accepted"] != true {
        return Ok(());
    }
    let mut indexes = BTreeMap::from([
        ("core".into(), packages::index(builtin)),
        ("project".into(), packages::index(project)),
    ]);
    for (i, snapshot) in snapshots.iter().enumerate() {
        indexes.insert(format!("snapshot-{i}"), packages::index(&snapshot.project));
    }
    let held = Held {
        environment: serde_json::from_value(resolution.reply["environment"].clone())
            .map_err(|e| e.to_string())?,
        indexes,
        contexts: resolution.reply["contexts"].clone(),
        scope: "project".into(),
        object_inputs: BTreeMap::new(),
    };
    // LGN-013 at a project template's own login declaration, reported once
    // whether or not an object selects it. Registration stops here too.
    let mut template_faults = vec![];
    for doc in &project.documents {
        if doc["kind"] != "Agent" || doc.get("from").is_some() || doc.get("spec").is_none() {
            continue;
        }
        let Some(name) = doc["metadata"]["name"].as_str() else {
            continue;
        };
        let mut spec = doc["spec"].clone();
        implicit(&mut spec, "Agent");
        let lookup = |from: &Value| {
            let selection = from.as_str().or_else(|| from["name"].as_str())?;
            let reference = if selection.contains('#') {
                selection.to_owned()
            } else {
                format!("#{selection}")
            };
            let (ch, child, _) = held
                .select(&reference, "Template:Conduit", &context.core_package)
                .ok()?;
            Some((child["spec"].clone(), ch))
        };
        if let Some(f) = template_login_fault(&spec, &held, &context.core_package, lookup) {
            let mut d = diagnostic(f.rule, name, &f.text, "error");
            if let Some(FaultPointer::Configuration(pointer)) = f.pointer {
                d = DocumentPlace {
                    name: name.into(),
                    pointer: "/spec".into(),
                }
                .locate(d, &pointer);
            }
            template_faults.push(d.diagnostic);
        }
    }
    if !template_faults.is_empty() {
        resolution.decisions.push(decision(
            "check-template-login",
            &["LGN-013"],
            &[],
            json!({}),
            vec![],
        ));
        resolution.reply =
            json!({"accepted":false,"reason":"invalid","diagnostics":template_faults});
        return Ok(());
    }
    let mut login_faults = BTreeMap::new();
    let mut login_edges = BTreeMap::new();
    let mut objects = vec![];
    for (i, doc) in project.documents.iter().enumerate() {
        let Some(kind) = doc["kind"]
            .as_str()
            .filter(|k| ["Machine", "Agent", "Resource"].contains(k))
        else {
            continue;
        };
        let Some(from) = doc.get("from") else {
            continue;
        };
        let Some(reference) = from.as_str().or_else(|| from["name"].as_str()) else {
            continue;
        };
        let reference = if reference.contains('#') {
            reference.to_owned()
        } else {
            format!("#{reference}")
        };
        let Ok((h, template, _)) = held.select(
            &reference,
            &format!("Template:{kind}"),
            &context.core_package,
        ) else {
            continue;
        };
        let mut object = doc.clone();
        object["id"] = json!(format!("document-{i}"));
        object["name"] = doc["metadata"]["name"].clone();
        if kind == "Agent" {
            match login_path(project, &held, doc, &template, &h, &context.core_package) {
                Some(Err(f)) => {
                    login_faults.insert(object["id"].to_string(), f);
                }
                Some(Ok(edge)) => {
                    login_edges.insert(object["id"].to_string(), edge);
                }
                None => {}
            }
        }
        object["type"] = template["spec"]["type"].clone();
        object["held"] = serde_json::to_value(h).map_err(|e| e.to_string())?;
        objects.push(object);
    }
    let mut all: Vec<_> = state.objects.iter().chain(&objects).cloned().collect();
    // A visible Machine template is not an unknown external object (OBJ-007).
    all.extend(
        project
            .documents
            .iter()
            .filter(|doc| doc["kind"] == "Machine" && doc.get("spec").is_some())
            .map(|doc| json!({"kind":"Machine","name":doc["metadata"]["name"],"spec":doc["spec"]})),
    );
    let refs = References {
        objects: &all,
        core: &context.core_package,
        unresolved: None,
        collected: None,
    };
    let mut faults = vec![];
    let mut cycles = BTreeSet::new();
    // Resolved Machine IDs by object, and the objects that already failed.
    let mut placements = BTreeMap::new();
    let mut failed = BTreeSet::new();
    for object in objects {
        let held: Held =
            serde_json::from_value(object["held"].clone()).map_err(|e| e.to_string())?;
        let failure = if object["kind"] == "Machine" {
            declared(&mut object.clone(), &held, &refs, false).err()
        } else {
            let (_, ty, _) =
                match held.select(object["type"].as_str().unwrap_or(""), "Type", refs.core) {
                    Ok(selected) => selected,
                    Err(_) => continue,
                };
            // A Machine outside this submission is registration's to place
            // (OBJ-009). The object's other decidable faults still count.
            let external = ty["spec"]["machine"].is_object()
                && object.get("machine").is_some_and(|written| {
                    refs.resolve(written, Some("Machine"), true)
                        .is_err_and(|f| f.rule == "OBJ-009" && !authored_fault(&f, written))
                });
            let placement = if external {
                Ok(None)
            } else {
                placed(state, &object, &held, &refs, false)
            };
            match placement {
                Ok(machine) => {
                    if let Some(machine) = machine {
                        placements.insert(object["id"].to_string(), machine["id"].clone());
                    }
                    login_faults.remove(&object["id"].to_string())
                }
                Err(failure) => Some(failure),
            }
        };
        let Some(failure) = failure else { continue };
        if let Some(cycle) = failure.properties.as_ref().and_then(|p| p.get("cycle"))
            && !cycles.insert(cycle.to_string())
        {
            continue;
        }
        failed.insert(object["id"].to_string());
        push_fault(
            &mut faults,
            object["name"].as_str().unwrap_or("unnamed"),
            failure,
        );
    }
    // PROTO-003: a login Conduit is filesystem, so both ends share one
    // Machine. Compare only placements this submission resolves.
    for (agent, edge) in &login_edges {
        if failed.contains(agent) || failed.contains(&edge.resource) {
            continue;
        }
        let (Some(consumer), Some(target)) =
            (placements.get(agent), placements.get(&edge.resource))
        else {
            continue;
        };
        let machine = |id: &Value| {
            all.iter()
                .find(|m| m["kind"] == "Machine" && m["id"] == *id)
        };
        if let Some(text) = filesystem_placement(&edge.conduit, machine(consumer), machine(target))
        {
            push_fault(
                &mut faults,
                &edge.agent,
                fault("PROTO-003", text).at_argument("machine"),
            );
        }
    }
    if !faults.is_empty() {
        let rules: BTreeSet<_> = faults.iter().filter_map(|f| f["ruleId"].as_str()).collect();
        resolution.decisions.push(decision(
            "check-machine-documents",
            &rules.iter().copied().collect::<Vec<_>>(),
            &[],
            json!({}),
            vec![],
        ));
        resolution.reply = json!({"accepted":false,"reason":"invalid","diagnostics":faults});
    }
    Ok(())
}
