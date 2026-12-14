use super::*;

pub(super) fn type_reference(core: &str) -> String {
    format!("{core}#value.v1")
}

/// ACC-057 is an authority check. Read template identity without running catalog
/// validation or expanding user data so validity cannot outrank the refusal.
struct TemplateLookup<'a> {
    state: &'a State,
    documents: &'a [Value],
    manifest: Option<&'a Value>,
    snapshots: &'a [Snapshot],
    context: &'a Context,
}

struct Definition<'a> {
    spec: &'a Value,
    package: Option<&'a Project>,
    stored: Option<&'a Value>,
}

impl<'a> TemplateLookup<'a> {
    fn in_project(project: &'a Project, kind: &str, name: &str) -> Option<Definition<'a>> {
        project
            .documents
            .iter()
            .find(|document| document["kind"] == kind && document["metadata"]["name"] == name)
            .and_then(|document| {
                Some(Definition {
                    spec: document.get("spec")?,
                    package: Some(project),
                    stored: None,
                })
            })
    }

    fn definition(
        &self,
        kind: &str,
        from: &Value,
        package: Option<&'a Project>,
        held_by: Option<&Value>,
    ) -> Option<Definition<'a>> {
        if from.get("kind").is_some_and(|family| family != kind) {
            return None;
        }
        if let Some(id) = from.get("id").filter(|_| held_by.is_some()) {
            let object = self
                .state
                .objects
                .iter()
                .find(|object| object["id"] == *id && object["kind"] == kind)?;
            return Some(Definition {
                spec: object.get("spec")?,
                package: None,
                stored: Some(object),
            });
        }
        let spelling = from.as_str().or_else(|| from["name"].as_str())?;
        if let Some((address, name)) = spelling.split_once('#') {
            if address == self.context.core_package {
                return self
                    .context
                    .templates
                    .get(name)
                    .filter(|object| object["kind"] == kind)
                    .and_then(|object| {
                        Some(Definition {
                            spec: object.get("spec")?,
                            package: None,
                            stored: None,
                        })
                    });
            }
            if let Some(package) = package
                && (address.is_empty()
                    || package
                        .manifest
                        .as_ref()
                        .is_some_and(|m| m["address"] == address))
            {
                return Self::in_project(package, kind, name);
            }
            if !address.is_empty()
                && self
                    .manifest
                    .is_none_or(|manifest| manifest["address"] != address)
            {
                let pin = package
                    .and_then(|package| package.manifest.as_ref())
                    .or(self.manifest)
                    .and_then(|manifest| manifest["packages"].get(address));
                let retained = held_by.and_then(|holder| holder["packages"].as_array());
                let pin = pin.or_else(|| {
                    retained?
                        .iter()
                        .find(|package| package["address"] == address)
                })?;
                for snapshot in self
                    .state
                    .installed_packages
                    .iter()
                    .map(|package| &package.package)
                    .chain(self.snapshots)
                {
                    if snapshot.address == address
                        && pin["digest"] == snapshot.digest
                        && pin["version"].as_str().is_some_and(|version| {
                            packages::version_equal(version, &snapshot.version)
                        })
                        && snapshot
                            .project
                            .manifest
                            .as_ref()
                            .and_then(|manifest| manifest["exports"].as_array())
                            .is_some_and(|exports| exports.iter().any(|export| export == name))
                    {
                        return Self::in_project(&snapshot.project, kind, name);
                    }
                }
                return None;
            }
        }
        let name = spelling.rsplit('#').next()?;
        let object = self
            .documents
            .iter()
            .find(|object| {
                object["kind"] == kind
                    && object["metadata"]["name"] == name
                    && object.get("spec").is_some()
            })
            .or_else(|| {
                self.state.objects.iter().find(|object| {
                    object["kind"] == kind && object["name"] == name && object.get("spec").is_some()
                })
            })?;
        Some(Definition {
            spec: object.get("spec")?,
            package: None,
            stored: object.get("held").map(|_| object),
        })
    }

    fn makes_value(
        &self,
        from: &Value,
        package: Option<&'a Project>,
        held_by: Option<&Value>,
    ) -> bool {
        self.definition("Resource", from, package, held_by)
            .is_some_and(|definition| {
                definition.spec["type"] == type_reference(&self.context.core_package)
            })
    }
}

pub(crate) struct RestrictedSubmission {
    pub(crate) index: usize,
    pub(crate) suffix: String,
    pub(crate) value_resource: bool,
}

impl RestrictedSubmission {
    pub(crate) fn wire_location(&self) -> String {
        format!("/documents/{}{}", self.index, self.suffix)
    }

    pub(super) fn locate(&self, diagnostic: &mut Value, documents: &[Value]) {
        if let Some(name) = documents[self.index]["metadata"]["name"].as_str() {
            packages::object_location(diagnostic, name, &self.suffix);
        } else if self.value_resource {
            diagnostic["locations"] =
                json!([{"logicalLocations":[{"fullyQualifiedName":self.wire_location()}]}]);
        }
    }
}

/// ACC-056 group 4 / OPS-023. Read only the placements this submission makes.
/// An unrelated bad argument must not preempt a Machine refusal. A template
/// alone makes no entries, and looking it up must not run input validation.
pub(crate) fn placement_references<'a>(
    state: &'a State,
    documents: &'a [Value],
    manifest: Option<&'a Value>,
    snapshots: &'a [Snapshot],
    context: &'a Context,
) -> Vec<&'a Value> {
    let lookup = TemplateLookup {
        state,
        documents,
        manifest,
        snapshots,
        context,
    };
    let mut references = Vec::new();
    for document in documents {
        let Some(from) = document.get("from") else {
            continue;
        };
        match document["kind"].as_str() {
            Some("Agent" | "Resource") => references.extend(document.get("machine")),
            Some("Pool") => {
                let Some(pool) = lookup.definition("Pool", from, None, None) else {
                    continue;
                };
                let Some(entries) = pool.spec["entries"].as_object() else {
                    continue;
                };
                references.extend(entries.values().filter_map(|entry| entry.get("machine")));
                for (name, input) in items(pool.spec, "inputs") {
                    if let Some(value) = document["arguments"].get(&name)
                        && list(&input, "to").iter().any(|pointer| matches!(
                            tokens(pointer).as_slice(),
                            [slot, entry, field] if slot == "entries" && entries.contains_key(entry) && field == "machine"
                        ))
                    {
                        references.push(value);
                    }
                }
            }
            _ => {}
        }
    }
    references
}

pub(crate) fn restricted_submission(
    state: &State,
    documents: &[Value],
    manifest: Option<&Value>,
    snapshots: &[Snapshot],
    context: &Context,
) -> Option<RestrictedSubmission> {
    let lookup = TemplateLookup {
        state,
        documents,
        manifest,
        snapshots,
        context,
    };
    documents.iter().enumerate().find_map(|(index, document)| {
        let from = document.get("from")?;
        let suffix = match document["kind"].as_str()? {
            "Agent" | "Machine" => {
                return Some(RestrictedSubmission {
                    index,
                    suffix: String::new(),
                    value_resource: false,
                });
            }
            "Resource" if lookup.makes_value(from, None, None) => String::new(),
            "Pool" => {
                let definition = lookup.definition("Pool", from, None, None)?;
                let (name, _) =
                    definition.spec["entries"]
                        .as_object()?
                        .iter()
                        .find(|(_, entry)| {
                            lookup.makes_value(
                                &entry["from"],
                                definition.package,
                                definition.stored,
                            )
                        })?;
                format!("/entries/{}", crate::schemas::token(name))
            }
            _ => return None,
        };
        Some(RestrictedSubmission {
            index,
            suffix,
            value_resource: true,
        })
    })
}

pub(crate) fn restricted_replacement(state: &State, arguments: &Value, context: &Context) -> bool {
    let Some(parent) = crate::access::object(state, &arguments["object"])
        .filter(|parent| parent["kind"] == "Pool")
    else {
        return false;
    };
    let Some(name) = arguments["nested"].as_str() else {
        return false;
    };
    let lookup = TemplateLookup {
        state,
        documents: &[],
        manifest: None,
        snapshots: &state.preinstalled_snapshots,
        context,
    };
    lookup.makes_value(&parent["entries"][name]["from"], None, Some(parent))
}

pub(super) type ValueOrigins = BTreeMap<String, ValueOrigin>;

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct ValueOrigin {
    id: Value,
    machine: Option<Value>,
    place: DocumentPlace,
    name: String,
}

impl ValueOrigin {
    pub(super) fn reference(&self) -> Value {
        json!({"kind":"Resource","id":self.id})
    }

    pub(super) fn failure(
        &self,
        rule: &'static str,
        check: &str,
        receiving: Option<&str>,
    ) -> Fault {
        let mut failure = fault(
            rule,
            format!(
                "{} names {{kind: Resource, name: {}}}: {check}",
                self.place.pointer, self.name
            ),
        );
        failure.pointer = Some(FaultPointer::Authored(
            self.place.clone(),
            receiving.into_iter().map(str::to_owned).collect(),
        ));
        failure
    }

    // expand_project_objects orders each submitted value before its consumers.
    // Use the source's resolved ID, including for origins kept by nested objects.
    // A rejected source already reports its own fault at the authored tie.
    pub(super) fn bind_submitted_machine(&mut self, resolved: &[Value]) {
        if let Some(source) = resolved.iter().find(|object| object["id"] == self.id) {
            self.machine = source["config"].get("machine").cloned();
        }
    }

    pub(super) fn check_placement(
        &self,
        placed_on: Option<&Value>,
        objects: &[Value],
    ) -> Checked<()> {
        if let Some(machine) = &self.machine
            && placed_on != Some(machine)
        {
            fn name<'a>(machine: &'a Value, objects: &'a [Value]) -> &'a str {
                objects
                    .iter()
                    .find(|object| object["id"] == machine["id"])
                    .and_then(|object| object["name"].as_str())
                    .or_else(|| machine["id"].as_str())
                    .unwrap_or("unknown")
            }
            let machine = name(machine, objects);
            let (detail, receiving) = if let Some(placed_on) = placed_on {
                (
                    format!(
                        "the object is placed on Machine {}",
                        name(placed_on, objects)
                    ),
                    Some("/machine"),
                )
            } else {
                (
                    "an object naming no Machine takes no value tied to a Machine".into(),
                    None,
                )
            };
            return Err(self.failure(
                "OBJ-009",
                &format!("the value Resource is tied to Machine {machine}; {detail}"),
                receiving,
            ));
        }
        Ok(())
    }
}

pub(super) fn below<'a>(pointer: &'a str, parent: &str) -> Option<&'a str> {
    pointer
        .strip_prefix(parent)
        .filter(|suffix| suffix.is_empty() || suffix.starts_with('/'))
}

pub(super) fn rebase(origins: &ValueOrigins, from: &str, to: &str) -> ValueOrigins {
    origins
        .iter()
        .filter_map(|(at, origin)| Some((format!("{to}{}", below(at, from)?), origin.clone())))
        .collect()
}

pub(super) fn affected<'a>(origins: &'a ValueOrigins, at: &str) -> Option<&'a ValueOrigin> {
    origins
        .iter()
        .find(|(pointer, _)| below(pointer, at).is_some() || below(at, pointer).is_some())
        .map(|(_, origin)| origin)
}

/// A second walk through the same schema branches before any reference rewrite.
/// The tracked paths are scalar leaves, even when the argument has several members.
#[derive(Clone, Default)]
pub(super) struct ValueTrace<'a>(Option<(&'a ValueOrigins, String)>);

impl<'a> ValueTrace<'a> {
    pub(super) fn at(origins: &'a ValueOrigins, pointer: &str) -> Self {
        Self(Some((origins, pointer.into())))
    }

    pub(super) fn child(&self, key: &str) -> Self {
        Self(self.0.as_ref().map(|(origins, pointer)| {
            (
                *origins,
                format!("{pointer}/{}", crate::schemas::token(key)),
            )
        }))
    }

    pub(super) fn skip_branch(&self) -> bool {
        self.0.as_ref().is_some_and(|(origins, at)| {
            !origins.keys().any(|pointer| below(pointer, at).is_some())
        })
    }

    pub(super) fn check_reference(&self) -> Checked<bool> {
        let Some((origins, at)) = &self.0 else {
            return Ok(false);
        };
        if let Some(origin) = affected(origins, at) {
            return Err(origin.failure(
                "OBJ-009",
                "a reference schema governs this place",
                Some(at),
            ));
        }
        Ok(true)
    }
}

#[derive(Default)]
pub(super) struct AppliedInputs {
    pub(super) values: ValueOrigins,
    pub(super) destinations: ValueOrigins,
    pub(super) arguments: Value,
    pub(super) machine_written: Option<WrittenMachine>,
}

pub(super) struct WrittenMachine {
    reference: Value,
    pub(super) place: DocumentPlace,
}

pub(super) enum SubmittedResource {
    Other,
    PendingValue,
    AttemptedValue,
}

fn entry_place(declaration: &DocumentPlace, section: &str, name: &str) -> DocumentPlace {
    DocumentPlace {
        name: declaration.name.clone(),
        pointer: format!(
            "{}/{section}/{}",
            declaration.pointer,
            crate::schemas::token(name)
        ),
    }
}

fn at_document(mut failure: Fault, place: DocumentPlace, related: Vec<String>) -> Fault {
    failure.pointer = Some(FaultPointer::Authored(place, related));
    failure
}

fn is_value_resource(object: &Value, core: &str) -> bool {
    object["kind"] == "Resource" && object["type"] == type_reference(core)
}

fn core_pool(objects: &[Value], context: &Context) -> Option<Value> {
    objects.iter().find_map(|object| {
        (object["kind"] == "Pool" && object["from"] == context.qualified("core"))
            .then(|| object["id"].clone())
    })
}

pub(super) fn validate_owner(
    object: &Value,
    written: &Value,
    all: &[Value],
    context: &Context,
) -> Checked<()> {
    if is_value_resource(object, &context.core_package)
        && core_pool(all, context).as_ref() != object["owner"].get("id")
    {
        let name = all.iter().find(|pool| pool["id"] == object["owner"]["id"]);
        let message = if let Some(entry) = object["nested"]["name"].as_str() {
            format!(
                "entry {entry} belongs to Pool {}; a value Resource must be owned by core",
                name.map(|pool| &pool["name"]).unwrap_or(written)
            )
        } else {
            format!("/owner {written}: a value Resource must be owned by core")
        };
        let failure = fault("OBJ-009", message);
        return Err(if object.get("nested").is_some() {
            failure
        } else {
            failure.at_argument("owner")
        });
    }
    Ok(())
}

fn value_machine(
    reference: &Value,
    written: &Value,
    refs: &References<'_>,
    entry_pool: Option<&Value>,
    authored: bool,
) -> Checked<Value> {
    let located = |mut failure: Fault| {
        failure.pointer = Some(FaultPointer::ValueMachine);
        failure
    };
    let resolved = refs
        .resolve(reference, Some("Machine"), entry_pool, authored)
        .map_err(|mut failure| {
            failure.text = match failure.rule {
                "OBJ-007" => format!(
                    "/config/machine: {} is a template. A Machine object is required.",
                    written.get("name").unwrap_or(written)
                ),
                "OBJ-009" if written.get("id").is_some() => format!(
                    "/config/machine {written}: name a Machine object instead of supplying a resolved ID."
                ),
                _ => format!("/config/machine {written}: the reference must resolve to a Machine"),
            };
            located(failure)
        })?;
    if !refs
        .objects
        .iter()
        .any(|object| object["id"] == resolved["id"] && object["kind"] == "Machine")
    {
        return Err(located(fault(
            "OBJ-009",
            format!("/config/machine {written}: the reference must resolve to a Machine"),
        )));
    }
    Ok(resolved)
}

pub(super) fn validate_machine(
    object: &Value,
    config: &Value,
    refs: &References<'_>,
    entry_pool: Option<&Value>,
    authored: bool,
    machine_written: Option<&WrittenMachine>,
) -> Checked<()> {
    if is_value_resource(object, refs.core)
        && let Some(machine) = config.get("machine")
    {
        value_machine(
            machine,
            machine_written.map_or(machine, |written| &written.reference),
            refs,
            entry_pool,
            authored,
        )?;
    }
    Ok(())
}

impl Builder<'_> {
    pub(super) fn expand_project_objects(&mut self, project: &Project, held: &Held) -> Result<()> {
        let documents = &project.documents;
        let lookup = TemplateLookup {
            state: &self.state,
            documents,
            manifest: project.manifest.as_ref(),
            snapshots: &self.snapshots,
            context: self.context,
        };
        let mut pending: BTreeSet<usize> = documents
            .iter()
            .enumerate()
            .filter_map(|(i, document)| {
                let from = document.get("from")?;
                if document["kind"] != "Resource" {
                    return None;
                }
                lookup.makes_value(from, None, None).then_some(i)
            })
            .collect();
        let sources = pending.clone();
        let named: BTreeMap<_, _> = pending
            .iter()
            .filter_map(|&i| Some((documents[i]["metadata"]["name"].as_str()?.to_owned(), i)))
            .collect();
        self.submitted_resources = documents
            .iter()
            .enumerate()
            .filter_map(|(i, document)| {
                if document["kind"] != "Resource" || document.get("from").is_none() {
                    return None;
                }
                Some((
                    document["metadata"]["name"].as_str()?.to_owned(),
                    if sources.contains(&i) {
                        SubmittedResource::PendingValue
                    } else {
                        SubmittedResource::Other
                    },
                ))
            })
            .collect();
        let before = self.objects.len();
        self.defer_children = true;
        while let Some(&first) = pending.first() {
            // A scalar may itself be supplied by another value Resource. Do not
            // resolve a sibling's reference from an unfinished configuration.
            let ready = pending.iter().copied().find(|&i| {
                items(&documents[i], "values").iter().all(|(_, reference)| {
                    reference["name"]
                        .as_str()
                        .and_then(|name| named.get(name))
                        .is_none_or(|dependency| !pending.contains(dependency))
                })
            });
            let i = ready.unwrap_or(first);
            pending.remove(&i);
            // If no document is ready, the first attempt sees the pending
            // dependency that blocked it, including a possible self-reference.
            self.expand(&documents[i], held, None, 0)?;
            if let Some(name) = documents[i]["metadata"]["name"].as_str() {
                self.submitted_resources
                    .insert(name.to_owned(), SubmittedResource::AttemptedValue);
            }
        }
        self.defer_children = false;
        for position in before..self.objects.len() {
            let object = self.objects[position].clone();
            let held = serde_json::from_value(object["held"].clone()).map_err(|e| e.to_string())?;
            self.expand_children(&object, &held, position, 0)?;
        }
        for (i, document) in documents.iter().enumerate() {
            if document.get("from").is_some() && !sources.contains(&i) {
                self.expand(document, held, None, 0)?;
            }
        }
        Ok(())
    }

    fn installation_value(
        &self,
        entry: &Value,
        place: DocumentPlace,
    ) -> Checked<(Value, ValueOrigin)> {
        let name = entry["name"].as_str().unwrap_or("");
        let mut origin = ValueOrigin {
            id: Value::Null,
            machine: None,
            place,
            name: name.into(),
        };
        if entry["kind"] != "Resource" || name.is_empty() || entry.get("id").is_some() {
            return Err(origin.failure("OBJ-009", "an entry must name a Resource", None));
        }
        let Some(source) = self
            .state
            .objects
            .iter()
            .chain(&self.objects)
            .find(|object| {
                object["kind"] == "Resource"
                    && object["name"] == name
                    && object.get("spec").is_none()
            })
        else {
            let check = match self.submitted_resources.get(name) {
                Some(SubmittedResource::PendingValue) => {
                    "the value Resource could not be made because a dependency cycle blocks it in this registration"
                }
                Some(SubmittedResource::AttemptedValue) => {
                    "the value Resource was not made because its own document was rejected; see its diagnostic"
                }
                Some(SubmittedResource::Other) => "the Resource must have the core Type value.v1",
                None => "no Resource has this name; register the value Resource as root",
            };
            return Err(origin.failure("OBJ-009", check, None));
        };
        if !is_value_resource(source, &self.context.core_package) {
            return Err(origin.failure(
                "OBJ-009",
                "the Resource must have the core Type value.v1",
                None,
            ));
        }
        if source["state"] == "retired" {
            return Err(origin.failure("OBJ-009", "the value Resource is retired", None));
        }
        let stored = self
            .state
            .objects
            .iter()
            .any(|object| object["id"] == source["id"]);
        // Only the existing first-start Pool may own a value. A submitted
        // Machine, however, may still be waiting for expansion (SUB-002).
        let refs = References {
            objects: &self.state.objects,
            core: &self.context.core_package,
            unresolved: None,
            template_entries: None,
            collected: None,
        };
        let owner = refs
            .resolve(&source["owner"], Some("Pool"), None, !stored)
            .ok();
        if owner.as_ref().and_then(|owner| owner.get("id"))
            != core_pool(&self.state.objects, self.context).as_ref()
        {
            return Err(origin.failure(
                "OBJ-009",
                "the value Resource must be owned by core",
                None,
            ));
        }
        if stored && let Some(machine) = source["config"].get("machine") {
            origin.machine = Some(
                value_machine(machine, machine, &refs, None, false)
                    .map_err(|failure| origin.failure(failure.rule, &failure.text, None))?,
            );
        }
        let scalar = &source["config"]["value"];
        if !(scalar.is_string() || scalar.is_number() || scalar.is_boolean()) {
            return Err(origin.failure(
                "OBJ-009",
                "the Resource must hold an installation scalar",
                None,
            ));
        }
        origin.id = source["id"].clone();
        Ok((scalar.clone(), origin))
    }

    pub(super) fn apply_inputs(
        &self,
        document: &Value,
        spec: &mut Value,
        held: &Held,
        value_declaration: &DocumentPlace,
        definition: &DocumentPlace,
        parent: Option<(&Value, &str, &str)>,
    ) -> Checked<AppliedInputs> {
        let inherited = if let Some((parent, slot, local)) = parent {
            let kept;
            let origins =
                if let Some(source) = parent["id"].as_str().and_then(|id| self.sources.get(id)) {
                    &source.destinations
                } else if self.trusted
                    && let Some(origins) = parent.get("_value_origins")
                {
                    // TPL-113 / OBJ-010: a replacement reads only its holder's origins,
                    // never the Resource or the name that originally supplied a value.
                    kept = serde_json::from_value::<ValueOrigins>(origins.clone())
                        .map_err(|_| fault("TPL-113", "invalid held value origins"))?;
                    &kept
                } else {
                    &ValueOrigins::new()
                };
            rebase(
                origins,
                &format!("/{slot}/{}", crate::schemas::token(local)),
                "",
            )
        } else {
            ValueOrigins::new()
        };
        for (name, _) in items(document, "values") {
            let place = entry_place(value_declaration, "values", &name);
            if spec["inputs"].get(&name).is_none() {
                return Err(at_document(
                    fault("TPL-103", format!("undeclared input {name} under values")),
                    place,
                    vec![],
                ));
            }
            if document["arguments"].get(&name).is_some() {
                let argument = entry_place(value_declaration, "arguments", &name);
                let argument_at = format!("/arguments/{}", crate::schemas::token(&name));
                let argument =
                    affected(&inherited, &argument_at).map_or(&argument, |origin| &origin.place);
                return Err(at_document(
                    fault(
                        "TPL-103",
                        format!("input {name} appears under both values and arguments"),
                    ),
                    place,
                    vec![argument.qualified("")],
                ));
            }
        }
        for (name, _) in items(document, "arguments") {
            if ["owner", "machine", "runtime", "consumer", "target", "as"].contains(&name.as_str())
            {
                return Err(fault(
                    "OBJ-013",
                    format!("standard argument {name} under arguments"),
                ));
            }
            if spec["inputs"].get(&name).is_none() {
                let pointer = format!("/arguments/{}", crate::schemas::token(&name));
                if let Some(origin) = affected(&inherited, &pointer) {
                    if !self.trusted {
                        return Err(origin.failure(
                            "TPL-103",
                            "the receiving argument names no declared input",
                            Some(&pointer),
                        ));
                    }
                    return Err(origin.failure(
                        "TPL-103",
                        &format!(
                            "the current template {} declares no input {name}",
                            definition.name
                        ),
                        Some("/inputs"),
                    ));
                }
                return Err(fault("TPL-103", format!("undeclared argument {name}")));
            }
        }
        let core = &self.context.core_package;
        let value_resource = document["kind"] == "Resource" && spec["type"] == type_reference(core);
        let refs = References {
            objects: &[],
            core,
            unresolved: None,
            template_entries: None,
            collected: None,
        };
        let mut result = AppliedInputs {
            arguments: json!({}),
            machine_written: value_resource
                .then(|| {
                    spec.pointer("/config/machine")
                        .map(|machine| WrittenMachine {
                            reference: machine.clone(),
                            place: DocumentPlace {
                                name: definition.name.clone(),
                                pointer: format!("{}/config/machine", definition.pointer),
                            },
                        })
                })
                .flatten(),
            ..AppliedInputs::default()
        };
        for (name, input) in items(spec, "inputs") {
            let key = crate::schemas::token(&name);
            let input_at = format!("/inputs/{key}");
            let argument_at = format!("/arguments/{key}");
            let mut origins = rebase(&inherited, &argument_at, &input_at);
            let supplied;
            let value = if let Some(entry) = document["values"].get(&name) {
                let (scalar, origin) = self
                    .installation_value(entry, entry_place(value_declaration, "values", &name))?;
                origins.insert(input_at.clone(), origin);
                supplied = scalar;
                Some(&supplied)
            } else {
                document["arguments"]
                    .get(&name)
                    .or_else(|| input.get("default"))
            };
            let Some(value) = value else {
                if input["optional"] == true {
                    continue;
                }
                return Err(fault("TPL-104", format!("missing input {name}")));
            };
            let written = value;
            let schema = &input["schema"];
            let redacted = |rule, check, pointer: &str| {
                affected(&origins, pointer)
                    .or_else(|| origins.values().next())
                    .map(|origin| origin.failure(rule, check, Some(pointer)))
            };
            let value = held.fill(schema, value, core).map_err(|error| {
                redacted(
                    "TPL-105",
                    "the value does not satisfy the input schema",
                    &input_at,
                )
                .unwrap_or_else(|| fault("TPL-105", error))
            })?;
            refs.guard_schema(held, schema, &value, &origins, &input_at)?;
            if let Some(failure) = held
                .environment
                .failure_at(&held.scope, schema, "", &value, core)
                .map_err(|error| {
                    redacted(
                        "TPL-105",
                        "the input schema could not be checked",
                        &input_at,
                    )
                    .unwrap_or_else(|| fault("TPL-105", error))
                })?
            {
                let at = format!("{input_at}{}", failure.instance_pointer);
                return Err(redacted(
                    "TPL-105",
                    &format!(
                        "the value does not satisfy the input schema ({})",
                        failure.keyword
                    ),
                    &at,
                )
                .unwrap_or_else(|| fault("TPL-105", format!("input {name}: {failure}"))));
            }
            let value = if origins.is_empty() {
                expand_bare(held, schema, schema, value, core, 0)?
            } else {
                value
            };
            result.arguments[&name] = value.clone();
            result
                .values
                .extend(rebase(&origins, &input_at, &argument_at));
            for pointer in list(&input, "to") {
                let tokens = tokens(&pointer);
                if let [section, _, field] = tokens.as_slice()
                    && ((section == "entries" && ["machine", "runtime"].contains(&field.as_str()))
                        || (section == "conduits" && field == "target"))
                    && let Some(origin) = origins.values().next()
                {
                    return Err(origin.failure(
                        "OBJ-009",
                        "a reference schema governs this place",
                        Some(&pointer),
                    ));
                }
                if let Some(origin) = origins.values().next() {
                    let mismatch = match tokens.as_slice() {
                        [field] if field == "operations" && !value.is_array() => {
                            Some("the receiving operations require a list")
                        }
                        [section, _, field]
                            if ["conduits", "entries", "requirements"]
                                .contains(&section.as_str())
                                && field == "arguments"
                                && !value.is_object() =>
                        {
                            Some("the receiving arguments require an object")
                        }
                        _ => None,
                    };
                    if let Some(check) = mismatch {
                        return Err(origin.failure("OBJ-009", check, Some(&pointer)));
                    }
                }
                assign(spec, &pointer, value.clone()).map_err(|failure| {
                    origins.values().next().map_or_else(
                        || failure,
                        |origin| {
                            origin.failure(
                                "TPL-111",
                                "the receiving destination cannot be assigned",
                                Some(&pointer),
                            )
                        },
                    )
                })?;
                result
                    .destinations
                    .extend(rebase(&origins, &input_at, &pointer));
                if value_resource {
                    let machine = "/config/machine";
                    let (reference, suffix) = if let Some(suffix) = below(machine, &pointer) {
                        (written.pointer(suffix), suffix)
                    } else if below(&pointer, machine).is_some() {
                        (spec.pointer(machine), "")
                    } else {
                        continue;
                    };
                    result.machine_written = reference.map(|reference| {
                        let place = if document["arguments"].get(&name).is_some() {
                            entry_place(value_declaration, "arguments", &name)
                        } else {
                            DocumentPlace {
                                name: definition.name.clone(),
                                pointer: format!("{}/inputs/{key}/default", definition.pointer),
                            }
                        };
                        WrittenMachine {
                            reference: reference.clone(),
                            place: DocumentPlace {
                                pointer: format!("{}{suffix}", place.pointer),
                                ..place
                            },
                        }
                    });
                }
            }
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MISPLACED: &str =
        include_str!("../tests/fixtures/cases/language/registration/values-misplaced/case.yaml");

    fn case_context() -> (Value, State, Context) {
        let case: Value = serde_json::from_str(MISPLACED).unwrap();
        let c = crate::login_resource_tests::context();
        let run = |state: &State, i: usize| {
            crate::step(
                state,
                serde_json::from_value(case["steps"][i]["input"].clone()).unwrap(),
                &c,
            )
            .unwrap()
        };
        let started = run(&State::default(), 0);
        let seeded = run(&started.state, 1);
        assert_eq!(seeded.reply["isError"], false);
        (case, seeded.state, c)
    }

    fn submit(case: &Value, state: &State, c: &Context, documents: Value) -> Transition {
        let mut input = case["steps"][2]["input"].clone();
        input["request"]["arguments"]["documents"] = documents;
        let mut manifest = case["steps"][1]["input"]["request"]["arguments"]["manifest"].clone();
        manifest["address"] = json!("example.org/conformance/value-regression");
        input["request"]["arguments"]["manifest"] = manifest;
        crate::step(state, serde_json::from_value(input).unwrap(), c).unwrap()
    }

    fn doc(kind: &str, name: &str, body: Value) -> Value {
        let mut document = json!({
            "apiVersion":"github.com/shrav-k/conduit/v0","kind":kind,"metadata":{"name":name}
        });
        document
            .as_object_mut()
            .unwrap()
            .extend(body.as_object().unwrap().clone());
        document
    }

    fn source(name: &str) -> Value {
        json!({"kind":"Resource","name":name})
    }

    fn first_diagnostic(t: &Transition) -> &Value {
        &t.reply["structuredContent"]["diagnostics"][0]
    }

    fn location(diagnostic: &Value, index: usize) -> &Value {
        &diagnostic["locations"][index]["logicalLocations"][0]["fullyQualifiedName"]
    }

    #[test]
    fn values_regression_noncanonical_array_destination() {
        let (case, state, c) = case_context();
        let ty = doc(
            "Type",
            "array-display.v1",
            json!({"spec":{
                "family":"Interface","schema":{"type":"object","properties":{
                    "items":{"type":"array","items":{"$ref":c.qualified("resource-reference.v1")}},
                    "01":{"type":"string"}
                }}
            }}),
        );
        let mut template = doc(
            "Interface",
            "array-display",
            json!({"spec":{
                "type":"#array-display.v1",
                "config":{"items":["management","management"],"01":"previous"},
                "inputs":{"setting":{"schema":{"type":"string"},"to":["/config/items/01"]}}
            }}),
        );
        let object = doc(
            "Interface",
            "indexed",
            json!({"from":"#array-display",
            "values":{"setting":source("looks-like-reference")}}),
        );
        let bad = submit(&case, &state, &c, json!([ty, template, object]));
        assert_eq!(
            first_diagnostic(&bad)["ruleId"],
            "TPL-111",
            "reject noncanonical array index"
        );
        template["spec"]["inputs"]["setting"]["to"] = json!(["/config/01"]);
        let good = submit(&case, &state, &c, json!([ty, template, object]));
        assert_eq!(
            good.reply["isError"], false,
            "preserve numeric-looking object keys"
        );
        let registered = good
            .state
            .objects
            .iter()
            .find(|o| o["name"] == "indexed")
            .unwrap();
        assert_eq!(registered["config"]["01"], "management");
        assert_eq!(
            registered["_value_sources"]["/config/01"]["kind"],
            "Resource"
        );
    }

    #[test]
    fn values_regression_requirement_failure_selects_the_failing_member() {
        let (case, state, c) = case_context();
        let requirement = doc(
            "Requirement",
            "members.v1",
            json!({"spec":{"inputs":{
                "setting":{"schema":{"type":"object","properties":{
                    "first":{"type":"string"},"second":{"type":"number"}
                },"required":["first","second"]}}
            }}}),
        );
        let template = doc(
            "Conduit",
            "members-t",
            json!({"spec":{
                "capability":c.qualified("access-control.v1"),"operations":[],
                "inputs":{
                    "first":{"schema":{"type":"string"},"to":["/requirements/members/arguments/setting/first"]},
                    "second":{"schema":{"type":"string"},"to":["/requirements/members/arguments/setting/second"]}
                },
                "requirements":{"members":{"requirement":"#members.v1",
                               "arguments":{"setting":{}}}}
            }}),
        );
        let object = doc(
            "Conduit",
            "members",
            json!({
                "from":"#members-t","consumer":{"kind":"Interface","name":"root"},"target":source("access"),
                "values":{"first":source("looks-like-reference"),"second":source("bad-scalar")}
            }),
        );
        let result = submit(&case, &state, &c, json!([requirement, template, object]));
        let d = first_diagnostic(&result);
        assert_eq!(d["ruleId"], "TPL-105");
        assert_eq!(
            location(d, 0),
            "/objects/members/values/second",
            "point to the failing value entry"
        );
        assert!(
            location(d, 1)
                .as_str()
                .unwrap()
                .ends_with("/arguments/setting/second")
        );
        assert!(
            d["message"]["text"]
                .as_str()
                .unwrap()
                .contains("name: bad-scalar")
        );
        assert!(!d.to_string().contains("synthetic-nonnumeric-value"));
    }

    #[test]
    fn values_regression_machine_uses_the_authored_configuration_or_default() {
        let (case, state, c) = case_context();
        let mut template = doc(
            "Resource",
            "wrong-machine-t",
            json!({"spec":{
                "type":type_reference(&c.core_package),"config":{"value":"synthetic-fixed","machine":"management"}
            }}),
        );
        let object = doc(
            "Resource",
            "wrong-machine",
            json!({"from":"#wrong-machine-t","owner":"core"}),
        );
        let result = submit(&case, &state, &c, json!([template, object]));
        let d = first_diagnostic(&result);
        assert_eq!(d["ruleId"], "OBJ-009");
        assert_eq!(
            location(d, 0),
            "/objects/wrong-machine-t/spec/config/machine",
            "locate the fixed Machine"
        );
        assert_eq!(location(d, 1), "/config/machine");
        assert!(
            d["message"]["text"]
                .as_str()
                .unwrap()
                .contains(r#""management""#)
        );

        template["spec"]["config"]
            .as_object_mut()
            .unwrap()
            .remove("machine");
        template["spec"]["inputs"] = json!({"on-machine":{
            "schema":{"$ref":c.qualified("machine-reference.v1")},
            "to":["/config/machine"],"default":"management"
        }});
        let result = submit(&case, &state, &c, json!([template, object]));
        let d = first_diagnostic(&result);
        assert_eq!(d["ruleId"], "OBJ-009");
        assert_eq!(
            location(d, 0),
            "/objects/wrong-machine-t/spec/inputs/on-machine/default"
        );
        assert_eq!(location(d, 1), "/config/machine");
    }

    #[test]
    fn value_and_consumer_share_a_submitted_machine_in_either_order() {
        let (case, state, c) = case_context();
        let ty = doc(
            "Type",
            "reader.v1",
            json!({"spec":{
                "family":"Resource","machine":{"kinds":["computer"]},
                "schema":{"type":"object"},"offers":[],"requires":[]
            }}),
        );
        let template = doc(
            "Resource",
            "reader",
            json!({"spec":{
                "type":"#reader.v1",
                "inputs":{"path":{"schema":{"type":"string"},"to":["/config/path"]}}
            }}),
        );
        let machine = doc(
            "Machine",
            "lab-a",
            json!({
                "from":c.qualified("computer"),"platform":"darwin/arm64"
            }),
        );
        let mut value = doc(
            "Resource",
            "path-value",
            json!({
                "from":c.qualified("value"),"owner":"core",
                "arguments":{"value":"/work","on-machine":"lab-a"}
            }),
        );
        let consumer = doc(
            "Resource",
            "on-a",
            json!({
                "from":"#reader","owner":"core","machine":"lab-a",
                "values":{"path":source("path-value")}
            }),
        );
        for tie in [json!("lab-a"), json!({"kind":"Machine","name":"lab-a"})] {
            value["arguments"]["on-machine"] = tie;
            let mut documents = json!([ty, template, machine, value, consumer]);
            for _ in 0..2 {
                let result = submit(&case, &state, &c, documents.clone());
                assert_eq!(result.reply["isError"], false, "{}", result.reply);
                let object = |name: &str| {
                    result
                        .state
                        .objects
                        .iter()
                        .find(|o| o["name"] == name)
                        .unwrap()
                };
                let expected = json!({"kind":"Machine","id":object("lab-a")["id"]});
                assert_eq!(object("on-a")["machine"], expected);
                assert_eq!(object("path-value")["config"]["machine"], expected);
                assert_eq!(object("on-a")["config"]["path"], "/work");
                documents.as_array_mut().unwrap().reverse();
            }
        }
        value["arguments"]["on-machine"] = json!("local");
        let result = submit(
            &case,
            &state,
            &c,
            json!([ty, template, machine, value, consumer]),
        );
        let d = first_diagnostic(&result);
        assert_eq!(d["ruleId"], "OBJ-009", "{d}");
        assert!(
            d["message"]["text"]
                .as_str()
                .unwrap()
                .contains("tied to Machine local")
        );
        assert_eq!(location(d, 0), "/objects/on-a/values/path");
        assert_eq!(location(d, 1), "/objects/on-a/machine");
        assert_eq!(result.state.objects, state.objects);

        let mut local = consumer.clone();
        local["machine"] = json!("local");
        let result = submit(&case, &state, &c, json!([ty, template, value, local]));
        assert_eq!(result.reply["isError"], false, "{}", result.reply);
        value["arguments"]
            .as_object_mut()
            .unwrap()
            .remove("on-machine");
        let result = submit(
            &case,
            &state,
            &c,
            json!([ty, template, consumer, value, machine]),
        );
        assert_eq!(result.reply["isError"], false, "{}", result.reply);
    }

    #[test]
    fn value_machine_keeps_reference_rule_and_both_locations() {
        let (case, state, c) = case_context();
        let template = doc(
            "Machine",
            "lab-t",
            json!({"spec":{"type":c.qualified("computer.v1")}}),
        );
        for (reference, rule) in [
            (json!("lab-t"), "OBJ-007"),
            (
                json!({"kind":"Machine","id":state.objects[1]["id"]}),
                "OBJ-009",
            ),
        ] {
            let value = doc(
                "Resource",
                "path-value",
                json!({
                    "from":c.qualified("value"), "owner":"core",
                    "arguments":{"value":"/work","on-machine":reference}
                }),
            );
            let result = submit(&case, &state, &c, json!([template, value]));
            let d = first_diagnostic(&result);
            assert_eq!(d["ruleId"], rule, "{d}");
            assert_eq!(location(d, 0), "/objects/path-value/arguments/on-machine");
            assert_eq!(location(d, 1), "/config/machine");
            let text = d["message"]["text"].as_str().unwrap();
            if rule == "OBJ-007" {
                assert!(
                    text.contains("lab-t")
                        && text.contains("template")
                        && text.contains("Machine object"),
                    "{text}"
                );
            } else {
                assert!(text.contains("resolved ID"), "{text}");
            }
            assert_eq!(result.state.objects, state.objects);
        }
    }

    #[test]
    fn values_regression_duplicate_points_to_the_forwarded_entry() {
        let (case, state, c) = case_context();
        let template = doc(
            "Pool",
            "duplicate-t",
            json!({"spec":{
                "type":c.qualified("pool.v1"),
                "inputs":{"outer":{"schema":{"type":"string"},"to":["/entries/worker/arguments/setting"]}},
                "entries":{"worker":{"from":"forwarded-t","values":{"setting":source("bad-scalar")}}}
            }}),
        );
        let object = doc(
            "Pool",
            "duplicate",
            json!({
                "from":"#duplicate-t","values":{"outer":source("looks-like-reference")}
            }),
        );
        let result = submit(&case, &state, &c, json!([template, object]));
        let d = first_diagnostic(&result);
        assert_eq!(d["ruleId"], "TPL-103");
        assert_eq!(
            location(d, 0),
            "/objects/duplicate-t/spec/entries/worker/values/setting"
        );
        assert_eq!(
            location(d, 1),
            "/objects/duplicate/values/outer",
            "point to the forwarded value entry"
        );
    }

    #[test]
    fn values_regression_placement_diagnostic_distinguishes_unplaced_objects() {
        let (case, mut state, c) = case_context();
        let input = serde_json::from_value(case["steps"][2]["input"].clone()).unwrap();
        let result = crate::step(&state, input, &c).unwrap();
        let d = first_diagnostic(&result);
        assert_eq!(d["ruleId"], "OBJ-009");
        assert_eq!(
            d["locations"].as_array().unwrap().len(),
            1,
            "no placement location for an Interface"
        );
        assert!(d["message"]["text"].as_str().unwrap().contains(
            "the value Resource is tied to Machine local; an object naming no Machine takes no value tied to a Machine"
        ));

        let mut second = state
            .objects
            .iter()
            .find(|o| o["name"] == "local")
            .unwrap()
            .clone();
        second["name"] = json!("elsewhere");
        second["id"] = json!("00000000-0000-4000-a288-990000000001");
        let mut grant = state
            .objects
            .iter()
            .find(|o| o["from"] == c.qualified("root-machine"))
            .unwrap()
            .clone();
        grant["id"] = json!("00000000-0000-4000-a288-990000000002");
        grant["target"] = second["id"].clone();
        grant["local_name"] = second["name"].clone();
        state.objects.push(grant);
        state.objects.push(second);
        let ty = doc(
            "Type",
            "placed.v1",
            json!({"spec":{"family":"Resource","machine":{"kinds":["computer"]},
                     "schema":{"type":"object","properties":{"setting":{"type":"string"}}}}}),
        );
        let template = doc(
            "Resource",
            "placed-t",
            json!({"spec":{
                "type":"#placed.v1","inputs":{"setting":{"schema":{"type":"string"},"to":["/config/setting"]}}
            }}),
        );
        let object = doc(
            "Resource",
            "placed",
            json!({
                "from":"#placed-t","owner":"core","machine":"elsewhere",
                "values":{"setting":source("local-only")}
            }),
        );
        let result = submit(&case, &state, &c, json!([ty, template, object]));
        let d = first_diagnostic(&result);
        assert_eq!(d["ruleId"], "OBJ-009");
        assert_eq!(location(d, 1), "/objects/placed/machine");
        assert!(d["message"]["text"].as_str().unwrap().contains(
            "the value Resource is tied to Machine local; the object is placed on Machine elsewhere"
        ));
    }

    #[test]
    fn values_regression_names_the_receiving_definition() {
        let (case, state, c) = case_context();
        let input = serde_json::from_value(case["steps"][7]["input"].clone()).unwrap();
        let result = crate::step(&state, input, &c).unwrap();
        let d = first_diagnostic(&result);
        assert_eq!(location(d, 0), "/objects/filtered/values/setting");
        assert_eq!(
            location(d, 1),
            "/objects/filtered-t/spec/requirements/value-filter/arguments/setting",
            "identify the receiving template",
        );
    }

    #[test]
    fn values_regression_distinguishes_cycles_from_rejected_source_documents() {
        let (case, state, c) = case_context();
        let make = |name, dependency| {
            doc(
                "Resource",
                name,
                json!({
                    "from":c.qualified("value"),"owner":"core","values":{"value":source(dependency)}
                }),
            )
        };
        let a = make("cycle-a", "cycle-b");
        let b = make("cycle-b", "cycle-a");
        let result = submit(&case, &state, &c, json!([a, b]));
        let d = first_diagnostic(&result);
        assert_eq!(d["ruleId"], "OBJ-009");
        assert!(
            d["message"]["text"]
                .as_str()
                .unwrap()
                .contains("dependency cycle"),
            "diagnose a dependency cycle"
        );
        assert_eq!(location(d, 0), "/objects/cycle-a/values/value");

        let bad = make("rejected-source", "missing-source");
        let dependant = make("dependant", "rejected-source");
        let result = submit(&case, &state, &c, json!([dependant, bad]));
        let diagnostics = result.reply["structuredContent"]["diagnostics"]
            .as_array()
            .unwrap();
        let d = diagnostics
            .iter()
            .find(|d| location(d, 0) == "/objects/dependant/values/value")
            .unwrap();
        assert!(
            d["message"]["text"]
                .as_str()
                .unwrap()
                .contains("its own document was rejected"),
            "diagnose the rejected source document"
        );
        assert!(
            diagnostics
                .iter()
                .any(|d| location(d, 0) == "/objects/rejected-source/values/value")
        );
    }

    #[test]
    fn acc057_uses_the_type_of_the_selected_template_and_of_a_held_entry() {
        let context = Context {
            builtin: None,
            core_package: "github.com/shrav-k/conduit/core".into(),
            meta_prefix: "io.github.shrav-k.conduit/".into(),
            templates: BTreeMap::new(),
            record_source: "urn:test".into(),
            core_environment: Environment {
                scopes: BTreeMap::new(),
            },
        };
        let core_type = type_reference(&context.core_package);
        let state = State {
            objects: vec![
                json!({"id":"entry-template","name":"entry-t","kind":"Resource","spec":{"type":core_type}}),
                json!({"id":"owner","name":"owner","kind":"Pool","entries":{"entry":{"from":{"kind":"Resource","id":"entry-template"}}}}),
            ],
            ..State::default()
        };
        assert!(restricted_replacement(
            &state,
            &json!({"object":{"kind":"Pool","name":"owner"},"nested":"entry"}),
            &context
        ));
        let definition = json!({"kind":"Pool","metadata":{"name":"owner-t"},"spec":{"entries":{"entry":{"from":"entry-t"}}}});
        assert!(
            restricted_submission(
                &state,
                std::slice::from_ref(&definition),
                None,
                &[],
                &context
            )
            .is_none()
        );
        let documents = [definition, json!({"kind":"Pool","from":"#owner-t"})];
        let restriction = restricted_submission(&state, &documents, None, &[], &context).unwrap();
        assert_eq!(restriction.wire_location(), "/documents/1/entries/entry");
    }
}
