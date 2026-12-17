//! Atomic registration. All allocation and machine evidence is supplied by the boundary.
use crate::packages::{self, Catalog, Project, Snapshot};
use crate::schemas::{Domain, Environment, Hole, Holes, Presence};
use crate::{
    Allocation, Context, Evidence, Request, Result, State, Transition, authorized_path, decision,
    end_request, permits,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

#[path = "registration_values.rs"]
mod installation_values;
use installation_values::{ValueOrigins, ValueTrace};
pub(crate) use installation_values::{placement_references, restricted_submission};

#[path = "registration_grants.rs"]
mod grant;
#[path = "registration_machines.rs"]
mod machines;
pub(crate) use machines::check_documents as check_machine_documents;

type Indexes = BTreeMap<String, BTreeMap<String, Value>>;
#[derive(Clone, Serialize, Deserialize)]
struct Held {
    environment: Environment,
    indexes: Indexes,
    contexts: Value,
    scope: String,
    // Freeze the input schemas governing object destinations, even if the template
    // is later removed. LIF-021 needs these as well as the Type's config schema.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    object_inputs: BTreeMap<String, Value>,
}
#[derive(Debug)]
struct Fault {
    rule: &'static str,
    text: String,
    pointer: Option<FaultPointer>,
    properties: Option<Box<Value>>,
}

#[derive(Debug)]
enum FaultPointer {
    Object(String),
    Configuration(String),
    Authored(DocumentPlace, Vec<String>),
    ValueMachine,
}

impl Fault {
    fn at_spec(mut self, pointer: &str) -> Self {
        self.pointer = Some(FaultPointer::Configuration(pointer.to_owned()));
        self
    }

    fn at_argument(mut self, argument: &str) -> Self {
        self.pointer = Some(FaultPointer::Object(format!(
            "/{}",
            crate::schemas::token(argument)
        )));
        self
    }

    fn at_configuration(mut self, pointer: &str) -> Self {
        self.pointer = Some(FaultPointer::Configuration(format!("/config{pointer}")));
        self
    }
}
type Checked<T> = std::result::Result<T, Fault>;
fn fault(rule: &'static str, text: impl Into<String>) -> Fault {
    Fault {
        rule,
        text: text.into(),
        pointer: None,
        properties: None,
    }
}
fn items(v: &Value, key: &str) -> Vec<(String, Value)> {
    v.get(key)
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}
fn list(v: &Value, key: &str) -> Vec<String> {
    v.get(key)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect()
}
// Keep the deciding rule apart from the public diagnostic (record.v1 / IFC-050).
// Loader faults arrive as public diagnostics; capture their rule on admission, before
// any registration diagnostic is serialized or rewritten.
#[derive(Clone, PartialEq)]
pub(crate) struct ReportedFault {
    pub(crate) rule: String,
    pub(crate) diagnostic: Value,
    pub(crate) prior_sort_key: Option<String>,
}
impl ReportedFault {
    pub(crate) fn received(diagnostic: Value) -> Result<Self> {
        let rule = diagnostic["ruleId"]
            .as_str()
            .ok_or("incoming registration fault lacks its rule")?
            .into();
        Ok(Self {
            rule,
            diagnostic,
            prior_sort_key: None,
        })
    }

    fn catalog(diagnostic: Value) -> Result<Self> {
        let mut fault = Self::received(diagnostic)?;
        let mut prior = fault.diagnostic.clone();
        if prior["properties"]["document"].is_string() {
            let properties = prior["properties"].as_object_mut().unwrap();
            properties.remove("document");
            if properties.is_empty() {
                prior.as_object_mut().unwrap().remove("properties");
            }
        } else if prior
            .pointer("/locations/0/logicalLocations/0/fullyQualifiedName")
            .and_then(Value::as_str)
            .is_some_and(|location| location.starts_with("/objects/"))
        {
            prior.as_object_mut().unwrap().remove("locations");
        }
        fault.prior_sort_key = Some(prior.to_string());
        Ok(fault)
    }
}
impl std::ops::Deref for ReportedFault {
    type Target = Value;
    fn deref(&self) -> &Value {
        &self.diagnostic
    }
}
impl Serialize for ReportedFault {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        self.diagnostic.serialize(serializer)
    }
}
fn diagnostic(rule: &str, name: &str, text: &str, level: &str) -> ReportedFault {
    ReportedFault {
        rule: rule.into(),
        diagnostic: json!({"ruleId":rule,"level":level,"message":{"text":format!("{name}: {text}")},"locations":[{"logicalLocations":[{"fullyQualifiedName":format!("/objects/{}", name.replace('~', "~0").replace('/', "~1"))}]}]}),
        prior_sort_key: None,
    }
}

fn package_item(context: &Value) -> Value {
    let mut item = json!({"address":context["address"]});
    for key in ["version", "digest"] {
        if let Some(value) = context.get(key) {
            item[key] = value.clone();
        }
    }
    item
}

pub fn inspect_project_documents(object: &Value, packages: &mut Value) -> Result<()> {
    let Some(project) = object.pointer("/held/contexts/project") else {
        return Ok(());
    };
    let (Some(address), Some(digest)) = (project["address"].as_str(), project["digest"].as_str())
    else {
        return Ok(());
    };
    let Some(package) = packages.as_array_mut().and_then(|items| {
        items
            .iter_mut()
            .find(|item| item["address"] == address && item["digest"] == digest)
    }) else {
        return Ok(());
    };
    let Some(index) = object
        .pointer("/held/indexes/project")
        .and_then(Value::as_object)
    else {
        return Ok(());
    };
    let mut documents: Vec<_> = index
        .values()
        .filter(|doc| packages::contract(doc))
        .collect();
    documents.sort_by_key(|doc| (doc["kind"].as_str(), doc["metadata"]["name"].as_str()));
    let entries = documents
        .into_iter()
        .map(|doc| {
            Ok(json!({
                "kind": doc["kind"],
                "name": doc["metadata"]["name"],
                "digest": packages::document_digest(doc)?,
            }))
        })
        .collect::<Result<Vec<_>>>()?;
    package["documents"] = Value::Array(entries);
    Ok(())
}

fn inspected_item(item: &Value) -> Value {
    fn mask_input(input: &mut Value) {
        if input["isSecret"] == true {
            for field in ["value", "default"] {
                if let Some(literal) = input.get_mut(field) {
                    *literal = json!("(secret: not shown)");
                }
            }
        }
    }

    fn mask_variables(parent: &mut Value) {
        if let Some(variables) = parent.get_mut("variables").and_then(Value::as_object_mut) {
            variables.values_mut().for_each(mask_input);
        }
    }

    fn mask_input_list(parent: &mut Value, field: &str) {
        if let Some(inputs) = parent.get_mut(field).and_then(Value::as_array_mut) {
            for input in inputs {
                mask_input(input);
                mask_variables(input);
            }
        }
    }

    let mut item = item.clone();
    if let Some(package) = item.get_mut("package") {
        for field in [
            "runtimeArguments",
            "packageArguments",
            "environmentVariables",
        ] {
            mask_input_list(package, field);
        }
        if let Some(transport) = package.get_mut("transport") {
            mask_input_list(transport, "headers");
        }
    }
    item
}

/// TPL-004 and NAM-009: report the item's held scope, not a new resolution.
pub fn inspected_implementations(object: &Value, core: &str) -> Option<Value> {
    if object["kind"] == "Conduit" || object["first_start"] == true {
        return None;
    }
    let contexts = object.pointer("/held/contexts")?.as_object()?;
    let implementations = object.get("resolved_implementations")?.as_object()?;
    let selections = implementations
        .iter()
        .filter_map(|(operation, implementation)| {
            let selected = if implementation["source"] == "controller" {
                json!({
                    "selection": format!("{core}#controller"),
                    "package": package_item(contexts.get("core")?),
                })
            } else {
                let scope = implementation["scope"].as_str()?;
                json!({
                    "selection": implementation["selection"].as_str()?,
                    "package": package_item(contexts.get(scope)?),
                    "item": inspected_item(implementation.get("item")?),
                })
            };
            Some((operation.clone(), selected))
        })
        .collect();
    Some(Value::Object(selections))
}

#[cfg(test)]
#[test]
fn inspection_masks_only_marked_input_literals() {
    let marked = |value: &str, default: &str| json!({"isSecret":true,"value":value,"default":default,"placeholder":"sample"});
    let package = |value: &str, default: &str| {
        let mut argument = marked(value, default);
        argument["type"] = json!("named");
        argument["name"] = json!("--example");
        let mut header = marked(value, default);
        header["name"] = json!("X-Example");
        header["variables"]["nested"] = marked(value, default);
        json!({"implements":["#read.v1"],"package":{
            "registryType":"npm","identifier":"example",
            "transport":{"type":"streamable-http","url":"https://example.org/mcp",
                "headers":[header]},
            "runtimeArguments":[argument],
            "packageArguments":[argument,{"type":"named","name":"--public","isSecret":false,
                "value":"public value","default":"public default"}],
            "environmentVariables":[header,{"name":"WITHOUT_LITERAL","isSecret":true}]
        }})
    };
    let command = json!({"implements":["#command.v1"],"command":["example","public argument"]});
    let object = json!({"kind":"Resource","held":{"contexts":{"project":{"address":"example.org/demo"}}},
    "resolved_implementations":{
        "example.org/demo#read.v1":{"selection":"example.org/demo#reader","scope":"project",
            "item":package("sample value", "sample default")},
        "example.org/demo#command.v1":{"selection":"example.org/demo#command","scope":"project",
            "item":command}
    }});
    let inspection =
        inspected_implementations(&object, "example.org/fixture-controller-package").unwrap();
    let marker = "(secret: not shown)";
    assert!(
        inspection["example.org/demo#read.v1"]["item"] == package(marker, marker),
        "inspection must mask marked Package input literals and preserve the rest of the item"
    );
    assert_eq!(inspection["example.org/demo#command.v1"]["item"], command);
}

impl Held {
    fn select(&self, reference: &str, kind: &str, core: &str) -> Checked<(Self, Value, String)> {
        let own = format!("{}#", self.environment.scopes[&self.scope].address);
        let local = reference.strip_prefix(&own).map(|name| format!("#{name}"));
        let reference = local.as_deref().unwrap_or(reference);
        let (scope, name) = packages::resolve_name(
            &self.environment,
            &self.indexes,
            &self.scope,
            reference,
            kind,
            core,
        )
        .map_err(|(r, t)| fault(r, t))?;
        let doc = self.indexes[&scope][&name].clone();
        let qualified = format!("{}#{name}", self.environment.scopes[&scope].address);
        let mut held = self.clone();
        held.scope = scope;
        Ok((held, doc, qualified))
    }
    fn fill(&self, schema: &Value, value: &Value, core: &str) -> Result<Value> {
        self.environment
            .fill(&self.scope, schema, value, false, core)
    }
    fn package_list(
        &self,
        spec: &Value,
        kind: &str,
        implementations: &Value,
        core: &str,
    ) -> Result<Value> {
        let packages = self
            .package_scopes(spec, kind, implementations, core)?
            .into_keys()
            .map(|scope| package_item(&self.contexts[&scope]))
            .collect::<Vec<_>>();
        Ok(json!(packages))
    }
    fn package_scopes(
        &self,
        spec: &Value,
        kind: &str,
        implementations: &Value,
        core: &str,
    ) -> Result<BTreeMap<String, Option<String>>> {
        let mut selections = vec![];
        packages::selections_document(
            &json!({"kind":kind,"spec":spec}),
            self.scope != "project",
            &mut selections,
        )?;
        // Direct selections take precedence over a project contract that reaches the same scope.
        let mut scopes = BTreeMap::new();
        let mut direct = selections.into_iter();
        let mut project = None;
        let mut project_selections = Vec::new();
        let mut visited = BTreeSet::new();
        while let Some((source, (reference, kind), contract)) = direct
            .next()
            .map(|selection| (self, selection, None))
            .or_else(|| {
                let (selection, contract) = project_selections.pop()?;
                Some((project.as_ref()?, selection, contract))
            })
        {
            let Ok((held, document, qualified)) = source.select(&reference, &kind, core) else {
                continue;
            };
            scopes.entry(held.scope.clone()).or_insert(contract);
            // A release's digest already covers its own pins.
            if held.scope == "project" && packages::contract(&document) && visited.insert(qualified)
            {
                let contract = document["kind"]
                    .as_str()
                    .zip(document["metadata"]["name"].as_str())
                    .map(|(kind, name)| format!("{kind} {name}"));
                let mut selections = Vec::new();
                packages::selections_document(&document, false, &mut selections)?;
                project_selections.extend(
                    selections
                        .into_iter()
                        .map(|selection| (selection, contract.clone())),
                );
                project.get_or_insert(held);
            }
        }
        for implementation in implementations
            .as_object()
            .into_iter()
            .flat_map(|m| m.values())
        {
            if let Some(scope) = implementation["scope"].as_str() {
                scopes.insert(scope.into(), None);
            }
            if implementation["source"] == "controller" {
                scopes.insert("core".into(), None);
            }
        }
        Ok(scopes)
    }
    fn valid_in(&self, root: &Value, schema: &Value, value: &Value, core: &str) -> Result<bool> {
        fn locate(root: &Value, wanted: &Value, at: String) -> Option<String> {
            if root == wanted {
                return Some(at);
            }
            match root {
                Value::Object(map) => map.iter().find_map(|(key, value)| {
                    locate(
                        value,
                        wanted,
                        format!("{at}/{}", key.replace('~', "~0").replace('/', "~1")),
                    )
                }),
                Value::Array(array) => array
                    .iter()
                    .enumerate()
                    .find_map(|(i, value)| locate(value, wanted, format!("{at}/{i}"))),
                _ => None,
            }
        }
        self.environment.valid_at(
            &self.scope,
            root,
            &locate(root, schema, String::new()).ok_or("schema branch absent from root")?,
            value,
            core,
        )
    }
}
fn implicit(spec: &mut Value, kind: &str) {
    if kind != "Conduit" && spec.get("config").is_none() {
        spec["config"] = json!({});
    }
    for key in ["conduits", "requirements"] {
        if let Some(map) = spec.get_mut(key).and_then(Value::as_object_mut) {
            for declaration in map.values_mut() {
                if declaration.get("arguments").is_none() {
                    declaration["arguments"] = json!({});
                }
            }
        }
    }
}
fn tokens(pointer: &str) -> Vec<String> {
    pointer
        .strip_prefix('/')
        .unwrap_or("")
        .split('/')
        .map(|t| t.replace("~1", "/").replace("~0", "~"))
        .collect()
}
fn destination(kind: &str, t: &[String]) -> bool {
    match t {
        [a, ..] if a == "config" => kind != "Conduit",
        [a] if a == "operations" => kind == "Conduit",
        [a, _, b, ..] if a == "conduits" && matches!(kind, "Interface" | "Agent" | "Resource") => {
            b == "arguments" || (b == "target" && t.len() == 3)
        }
        [a, _, b, ..] if a == "requirements" => kind == "Conduit" && b == "arguments",
        _ => false,
    }
}
fn check_destinations(spec: &Value, kind: &str) -> Checked<()> {
    let mut seen: Vec<(String, Vec<String>)> = vec![];
    for (input, value) in items(spec, "inputs") {
        for p in list(&value, "to") {
            let t = tokens(&p);
            if !destination(kind, &t) {
                return Err(fault(
                    "TPL-112",
                    format!("{input}: forbidden destination {p}"),
                ));
            }
            if t.iter().any(|t| t == "-") {
                return Err(fault(
                    "OBJ-016",
                    format!("{input}: invalid destination {p}"),
                ));
            }
            let parent = p.rsplit_once('/').map(|(p, _)| p).unwrap_or("");
            if !spec
                .pointer(parent)
                .is_some_and(|p| p.is_object() || p.is_array())
            {
                return Err(fault("TPL-111", format!("{input}: absent parent of {p}")));
            }
            if let Some(array) = spec.pointer(parent).and_then(Value::as_array)
                && spec.pointer(&p).is_none()
            {
                let repair = if array.is_empty() {
                    "Add the element to the empty literal list first".to_owned()
                } else {
                    format!(
                        "Add the element to the literal list or use a canonical index below {}",
                        array.len()
                    )
                };
                return Err(fault(
                    "TPL-111",
                    format!("{input}: destination {p} must replace an existing element. {repair}"),
                )
                .at_spec(""));
            }
            for (other, previous) in &seen {
                if previous.starts_with(&t) || t.starts_with(previous) {
                    return Err(fault(
                        "TPL-110",
                        format!("{other} and {input}: overlapping destinations {previous:?}, {p}"),
                    ));
                }
            }
            seen.push((input.clone(), t));
        }
    }
    Ok(())
}
fn assign(spec: &mut Value, pointer: &str, value: Value) -> Checked<()> {
    let (parent, leaf) = pointer
        .rsplit_once('/')
        .ok_or_else(|| fault("TPL-111", pointer))?;
    let leaf = leaf.replace("~1", "/").replace("~0", "~");
    let parent = spec
        .pointer_mut(parent)
        .ok_or_else(|| fault("TPL-111", pointer))?;
    if let Some(map) = parent.as_object_mut() {
        map.insert(leaf, value);
        return Ok(());
    }
    if let Some(array) = parent.as_array_mut()
        && let Ok(i) = leaf.parse::<usize>()
        && leaf == i.to_string()
        && let Some(item) = array.get_mut(i)
    {
        *item = value;
        return Ok(());
    }
    Err(fault("TPL-111", pointer))
}

struct Builder<'a> {
    context: &'a Context,
    evidence: &'a Evidence,
    state: crate::State,
    allocation: Allocation<'a>,
    suffix: usize,
    objects: Vec<Value>,
    diagnostics: Vec<ReportedFault>,
    sources: BTreeMap<String, ObjectSource>,
    templates: Vec<Value>,
    reserved_names: BTreeSet<(String, String)>,
    snapshots: Vec<Snapshot>,
    trusted: bool,
    replacement_declaration: Option<DocumentPlace>,
    submitted_resources: BTreeMap<String, installation_values::SubmittedResource>,
    defer_children: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct DocumentPlace {
    name: String,
    pointer: String,
}

impl DocumentPlace {
    fn qualified(&self, suffix: &str) -> String {
        format!(
            "/objects/{}{}{suffix}",
            crate::schemas::token(&self.name),
            self.pointer
        )
    }

    fn locate(&self, mut diagnostic: ReportedFault, suffix: &str) -> ReportedFault {
        // Added locations must not change which existing rule decides the reply.
        diagnostic.prior_sort_key = Some(diagnostic.diagnostic.to_string());
        packages::object_location(
            &mut diagnostic.diagnostic,
            &self.name,
            &format!("{}{suffix}", self.pointer),
        );
        diagnostic
    }
}

fn related_locations(diagnostic: &mut ReportedFault, pointers: impl IntoIterator<Item = String>) {
    if let Some(locations) = diagnostic.diagnostic["locations"].as_array_mut() {
        locations.extend(
            pointers
                .into_iter()
                .map(|pointer| json!({"logicalLocations":[{"fullyQualifiedName":pointer}]})),
        );
    }
}

fn authored_fault(
    label: &str,
    mut failure: Fault,
    template_name: &str,
    declaration: Option<&DocumentPlace>,
    replacement: Option<&DocumentPlace>,
) -> ReportedFault {
    if let Some(FaultPointer::Authored(place, pointers)) = failure.pointer {
        if let Some(holder) = replacement {
            if let Some(receiving) = pointers.iter().find_map(|pointer| {
                if let Some(input) = pointer.strip_prefix("/inputs/") {
                    Some(format!("input {input}"))
                } else if pointer != "/inputs"
                    && pointer != "/machine"
                    && !pointer.starts_with("/objects/")
                {
                    Some(format!("destination {pointer}"))
                } else {
                    None
                }
            }) {
                failure
                    .text
                    .push_str(&format!(" ({receiving} in template {template_name})"));
            }
            failure.text.push_str(&format!(
                "; the replacement takes the value held at registration: replace {template_name} so it accepts it, or register {} again to resolve its values anew",
                holder.name
            ));
        }
        let mut reported = place.locate(
            diagnostic(failure.rule, &place.name, &failure.text, "error"),
            "",
        );
        let definition = DocumentPlace {
            name: template_name.to_owned(),
            pointer: "/spec".into(),
        };
        related_locations(
            &mut reported,
            pointers.into_iter().map(|pointer| {
                if pointer.starts_with("/objects/") {
                    pointer
                } else if pointer == "/machine"
                    || installation_values::below(&pointer, "/arguments").is_some()
                {
                    declaration.map_or_else(
                        || format!("/objects/{}{pointer}", crate::schemas::token(label)),
                        |declaration| declaration.qualified(&pointer),
                    )
                } else {
                    definition.qualified(&pointer)
                }
            }),
        );
        return reported;
    }
    diagnostic(failure.rule, label, &failure.text, "error")
}

struct ObjectSource {
    declaration: Option<DocumentPlace>,
    template: Option<String>,
    template_name: String,
    authored_arguments: BTreeSet<String>,
    input_values: ValueOrigins,
    destinations: ValueOrigins,
    value_machine_written: Option<installation_values::WrittenMachine>,
}

impl ObjectSource {
    fn argument_pointer(&self, object: &Value, pointer: &str) -> Option<String> {
        for (input, spec) in items(object, "_inputs") {
            if self.authored_arguments.contains(&input)
                && let Some(suffix) = list(&spec, "to")
                    .iter()
                    .find_map(|destination| installation_values::below(pointer, destination))
            {
                return Some(format!(
                    "/arguments/{}{suffix}",
                    crate::schemas::token(&input)
                ));
            }
        }
        None
    }
}

impl Builder<'_> {
    // A snapshot's nested declaration has no project document of its own.
    // Follow each forwarded argument back to the instance that wrote it.
    fn argument_origin<'a>(
        &'a self,
        mut object: &'a Value,
        mut source: &'a ObjectSource,
        pointer: &str,
    ) -> Option<(&'a DocumentPlace, String)> {
        let mut arg = source.argument_pointer(object, pointer)?;
        while let Some(id) = object["nested"]["parent"].as_str() {
            let parent = self.sources.get(id)?;
            if parent.template.is_some() {
                break;
            }
            let nested = &object["nested"];
            let slot = nested["slot"].as_str()?;
            let name = crate::schemas::token(nested["name"].as_str()?);
            object = self.objects.iter().find(|o| o["id"] == id)?;
            source = parent;
            arg = source.argument_pointer(object, &format!("/{slot}/{name}{arg}"))?;
        }
        Some((source.declaration.as_ref()?, arg))
    }

    fn nested_value_place(&self, parent: &str, slot: &str, name: &str) -> Option<DocumentPlace> {
        Some(DocumentPlace {
            name: self.sources.get(parent)?.template_name.clone(),
            pointer: format!("/spec/{slot}/{}", crate::schemas::token(name)),
        })
    }

    fn declaration_place(
        &self,
        document: &Value,
        parent: Option<(&Value, &str, &str)>,
    ) -> Option<DocumentPlace> {
        if let Some((parent, slot, name)) = parent {
            let Some(source) = self.sources.get(parent["id"].as_str()?) else {
                // A replacement's holder already exists outside this expansion.
                // Its held slot is the declaration, never the refused object.
                return self.replacement_declaration.clone();
            };
            if let Some(template) = &source.template {
                return Some(DocumentPlace {
                    name: template.clone(),
                    pointer: format!("/spec/{slot}/{}", crate::schemas::token(name)),
                });
            }
            return source.declaration.clone();
        }
        Some(DocumentPlace {
            name: document["metadata"]["name"].as_str()?.to_owned(),
            pointer: String::new(),
        })
    }

    fn object_diagnostic(&self, object: &Value, fault: Fault) -> ReportedFault {
        let name = object["name"].as_str().unwrap_or("unnamed");
        let source = object["id"].as_str().and_then(|id| self.sources.get(id));
        if matches!(fault.pointer, Some(FaultPointer::Authored(..))) {
            let nested = &object["nested"];
            let declaration = (|| {
                self.nested_value_place(
                    nested["parent"].as_str()?,
                    nested["slot"].as_str()?,
                    nested["name"].as_str()?,
                )
            })();
            return authored_fault(
                name,
                fault,
                source.map_or(name, |source| source.template_name.as_str()),
                declaration
                    .as_ref()
                    .or_else(|| source.and_then(|source| source.declaration.as_ref())),
                self.replacement_declaration.as_ref(),
            );
        }
        if matches!(fault.pointer, Some(FaultPointer::ValueMachine)) {
            let mut diagnostic = if let Some(machine) =
                source.and_then(|source| source.value_machine_written.as_ref())
            {
                machine
                    .place
                    .locate(diagnostic(fault.rule, name, &fault.text, "error"), "")
            } else {
                self.object_diagnostic(object, fault.at_configuration("/machine"))
            };
            related_locations(&mut diagnostic, ["/config/machine".to_owned()]);
            return diagnostic;
        }
        let label = if fault.rule == "LGN-002" {
            source.map_or(name, |source| {
                let authored = match &fault.pointer {
                    Some(FaultPointer::Configuration(pointer)) => {
                        items(object, "_inputs").iter().any(|(input, spec)| {
                            source.authored_arguments.contains(input)
                                && list(spec, "to").iter().any(|destination| {
                                    pointer.strip_prefix(destination).is_some_and(|suffix| {
                                        suffix.is_empty() || suffix.starts_with('/')
                                    })
                                })
                        })
                    }
                    _ => false,
                };
                if authored {
                    source
                        .declaration
                        .as_ref()
                        .map_or(name, |place| place.name.as_str())
                } else {
                    source.template_name.as_str()
                }
            })
        } else {
            name
        };
        let mut diagnostic = diagnostic(fault.rule, label, &fault.text, "error");
        if let Some(properties) = fault.properties {
            diagnostic.diagnostic["properties"] = *properties;
        }
        let Some(source) = source else {
            return diagnostic;
        };
        match fault.pointer {
            Some(FaultPointer::Configuration(pointer)) => {
                if let Some((declaration, argument)) =
                    self.argument_origin(object, source, &pointer)
                {
                    return declaration.locate(diagnostic, &argument);
                }
                if let Some(template) = &source.template {
                    return DocumentPlace {
                        name: template.clone(),
                        pointer: "/spec".into(),
                    }
                    .locate(diagnostic, &pointer);
                }
            }
            Some(FaultPointer::Object(pointer)) => {
                if let Some(declaration) = &source.declaration {
                    return declaration.locate(diagnostic, &pointer);
                }
            }
            _ => {}
        }
        if let Some(declaration) = &source.declaration
            && !declaration.pointer.is_empty()
        {
            return declaration.locate(diagnostic, "");
        }
        diagnostic
    }

    fn template(
        &self,
        from: &Value,
        kind: &str,
        held: &Held,
        instantiating: bool,
    ) -> Checked<(Value, Held, Value)> {
        if let Some(id) = from.get("id") {
            if !self.trusted {
                return Err(fault("TPL-102", "authored template ID"));
            }
            let template = self
                .state
                .objects
                .iter()
                .find(|o| o["id"] == *id && o["kind"] == kind && o.get("spec").is_some())
                .ok_or_else(|| fault("TPL-102", "stored template no longer exists"))?;
            return self.template(
                &json!({"kind":kind,"name":template["name"]}),
                kind,
                held,
                instantiating,
            );
        }
        let spelling = from
            .as_str()
            .or_else(|| from["name"].as_str())
            .ok_or_else(|| fault("TPL-102", "invalid from"))?;
        if let Some(explicit) = from.get("kind")
            && explicit != kind
        {
            return Err(fault("TPL-102", "from has another family"));
        }
        if spelling.contains('#') && (!spelling.starts_with('#') || held.scope != "project") {
            let (h, doc, q) = held.select(
                spelling,
                &format!("Template:{kind}"),
                &self.context.core_package,
            )?;
            if self.trusted && instantiating && h.scope != "project" && h.scope != "core" {
                let package = &h.contexts[&h.scope];
                if !self.snapshots.iter().any(|s| {
                    package["address"] == s.address
                        && package["digest"] == s.digest
                        && package["version"]
                            .as_str()
                            .is_some_and(|v| packages::version_equal(v, &s.version))
                }) {
                    return Err(fault(
                        "PKG-007",
                        "the stored template package is no longer installed",
                    ));
                }
            }
            return Ok((doc, h, json!(q)));
        }
        let name = spelling.strip_prefix('#').unwrap_or(spelling);
        let doc = self
            .templates
            .iter()
            .chain(self.state.objects.iter())
            .find(|d| d["kind"] == kind && d["name"] == name)
            .ok_or_else(|| fault("TPL-102", format!("no {kind} template {name}")))?;
        if doc.get("spec").is_none() {
            return Err(fault("TPL-102", format!("{name} is an object")));
        }
        let held = serde_json::from_value::<Held>(doc["held"].clone());
        // The definition's resolution context stays frozen, but a later catalog
        // must still contain the exact package identities that definition uses.
        for package in doc["packages"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|_| instantiating)
        {
            if package["address"] == self.context.core_package || package.get("version").is_none() {
                continue;
            }
            if !self.snapshots.iter().any(|s| {
                package["address"] == s.address
                    && packages::version_equal(
                        package["version"].as_str().unwrap_or(""),
                        &s.version,
                    )
                    && package["digest"] == s.digest
            }) {
                let mut message = format!(
                    "required package {} version {} ({}) is not installed",
                    package["address"].as_str().unwrap_or(""),
                    package["version"].as_str().unwrap_or(""),
                    package["digest"].as_str().unwrap_or("")
                );
                let contract = held.as_ref().ok().and_then(|h| {
                    h.package_scopes(
                        &doc["spec"],
                        kind,
                        &doc["resolved_implementations"],
                        &self.context.core_package,
                    )
                    .ok()?
                    .into_iter()
                    .find(|(scope, _)| package_item(&h.contexts[scope]) == *package)
                    .and_then(|(_, contract)| contract)
                });
                if let Some(contract) = contract {
                    message.push_str(&format!(
                        "; template {name} reaches it through its project's {contract}"
                    ));
                }
                return Err(fault("PKG-007", message));
            }
        }
        let h = held.map_err(|_| fault("TPL-102", "template context missing"))?;
        Ok((
            json!({"kind":kind,"metadata":{"name":name},"spec":doc["spec"]}),
            h,
            json!({"kind":kind,"id":doc["id"]}),
        ))
    }
    fn allocate(&mut self) -> Result<(String, String)> {
        let revision = self
            .evidence
            .revisions
            .get(self.objects.len() + self.templates.len())
            .filter(|r| !r.is_empty())
            .ok_or("exhausted revisions")?
            .clone();
        Ok((self.allocation.next(&mut self.state)?, revision))
    }
    fn name(&mut self, kind: &str, template: &str) -> Result<String> {
        loop {
            let suffix = self
                .evidence
                .suffixes
                .get(self.suffix)
                .ok_or("exhausted generated suffixes")?;
            self.suffix += 1;
            if suffix.len() != 5
                || !suffix
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
            {
                return Err("invalid DL15 suffix".into());
            }
            let name = format!("{}-{suffix}", &template[..template.len().min(57)]);
            // FLEET-006: reserve the shared Pool/Fleet namespace even for a named
            // object that canonical traversal has not expanded yet.
            if !self
                .reserved_names
                .iter()
                .any(|(reserved_kind, reserved_name)| {
                    reserved_name == &name
                        && (reserved_kind == kind
                            || (["Pool", "Fleet"].contains(&kind)
                                && ["Pool", "Fleet"].contains(&reserved_kind.as_str())))
                })
                && !self
                    .state
                    .objects
                    .iter()
                    .chain(&self.objects)
                    .chain(&self.templates)
                    .any(|o| {
                        o["name"] == name
                            && (o["kind"] == kind
                                || (["Pool", "Fleet"].contains(&kind)
                                    && o.get("spec").is_none()
                                    && ["Pool", "Fleet"].iter().any(|k| o["kind"] == *k)))
                    })
            {
                return Ok(name);
            }
        }
    }
    fn expand(
        &mut self,
        document: &Value,
        held: &Held,
        parent: Option<(&Value, &str, &str)>,
        depth: usize,
    ) -> Result<()> {
        let declaration = self.declaration_place(document, parent);
        let expanded_fault = |rule, name, text, suffix: &str| {
            let diagnostic = diagnostic(rule, name, text, "error");
            if parent.is_some()
                && let Some(declaration) = &declaration
            {
                return declaration.locate(diagnostic, suffix);
            }
            diagnostic
        };
        if depth > 128 {
            self.diagnostics.push(expanded_fault(
                "SUB-011",
                "nested instantiation",
                "DL10 nesting 128 exceeded",
                "",
            ));
            return Ok(());
        }
        let kind = document["kind"].as_str().ok_or("object has no family")?;
        let label = document["metadata"]["name"].as_str().unwrap_or("unnamed");
        // FLEET-001: no alternative template or standard/custom arguments exist.
        if kind == "Fleet"
            && (document["from"] != self.context.qualified("fleet")
                || document.as_object().is_none_or(|m| {
                    m.keys()
                        .any(|k| !["apiVersion", "kind", "metadata", "from"].contains(&k.as_str()))
                }))
        {
            self.diagnostics.push(expanded_fault(
                "FLEET-001",
                label,
                "Fleet must instantiate core#fleet with no arguments",
                "",
            ));
            return Ok(());
        }

        let (template, h, from) = match self.template(&document["from"], kind, held, true) {
            Ok(t) => t,
            Err(f) => {
                self.diagnostics
                    .push(expanded_fault(f.rule, label, &f.text, "/from"));
                return Ok(());
            }
        };
        let mut spec = template["spec"].clone();
        implicit(&mut spec, kind);
        let protected = crate::PROTECTED_TEMPLATES;
        if from.as_str().is_some_and(|s| {
            protected
                .iter()
                .any(|n| s == format!("{}#{n}", self.context.core_package))
        }) {
            self.diagnostics.push(expanded_fault(
                "FST-006",
                label,
                &format!(
                    "protected core template {}; remove this document or make the object from another template",
                    from.as_str().unwrap()
                ),
                "/from",
            ));
            return Ok(());
        }
        let fallback = DocumentPlace {
            name: label.to_owned(),
            pointer: String::new(),
        };
        let template_name = template["metadata"]["name"].as_str().unwrap_or(label);
        let definition = DocumentPlace {
            name: template_name.to_owned(),
            pointer: "/spec".into(),
        };
        let nested = parent.and_then(|(owner, slot, name)| {
            self.nested_value_place(owner["id"].as_str()?, slot, name)
        });
        let value_declaration = nested.as_ref().or(declaration.as_ref());
        let applied = match self.apply_inputs(
            document,
            &mut spec,
            &h,
            value_declaration.unwrap_or(&fallback),
            &definition,
            parent,
        ) {
            Ok(applied) => applied,
            Err(f) => {
                let reported = if matches!(f.pointer, Some(FaultPointer::Authored(..))) {
                    authored_fault(
                        label,
                        f,
                        template_name,
                        value_declaration,
                        self.replacement_declaration.as_ref(),
                    )
                } else {
                    let label = if f.rule == "TPL-104" {
                        parent.map_or(label, |(_, _, name)| name)
                    } else {
                        label
                    };
                    expanded_fault(f.rule, label, &f.text, "")
                };
                self.diagnostics.push(reported);
                return Ok(());
            }
        };
        let argument_values = applied.arguments;
        let name = if let Some(name) = document["metadata"]["name"].as_str() {
            name.to_owned()
        } else {
            self.name(
                kind,
                template["metadata"]["name"]
                    .as_str()
                    .ok_or("template has no name")?,
            )?
        };
        let (id, revision) = self.allocate()?;
        let submitted_template = self.templates.iter().find(|candidate| {
            if let Some(id) = from["id"].as_str() {
                candidate["id"] == id
            } else {
                h.scope == "project"
                    && candidate["kind"] == kind
                    && candidate["name"] == template["metadata"]["name"]
            }
        });
        self.sources.insert(
            id.clone(),
            ObjectSource {
                declaration,
                template: submitted_template
                    .and_then(|t| t["name"].as_str())
                    .map(str::to_owned),
                template_name: template_name.to_owned(),
                authored_arguments: document["arguments"]
                    .as_object()
                    .into_iter()
                    .flat_map(|arguments| arguments.keys().cloned())
                    .collect(),
                input_values: applied.values,
                destinations: applied.destinations,
                value_machine_written: applied.machine_written,
            },
        );
        let inputs = spec.get("inputs").cloned().unwrap_or(json!({}));
        let mut object = spec;
        object
            .as_object_mut()
            .ok_or("template spec is not a map")?
            .remove("inputs");
        object["kind"] = json!(kind);
        object["id"] = json!(id);
        object["revision"] = json!(revision);
        object["name"] = json!(name);
        object["from"] = from;
        object["state"] = json!("registered");
        object["metadata"] = document.get("metadata").cloned().unwrap_or(json!({}));
        object["metadata"]["name"] = json!(name);
        let mut object_held = h.clone();
        object_held.object_inputs =
            serde_json::from_value(inputs.clone()).map_err(|e| e.to_string())?;
        object_held
            .object_inputs
            .retain(|name, _| argument_values.get(name).is_some());
        object["held"] = serde_json::to_value(&object_held).map_err(|e| e.to_string())?;
        object["_inputs"] = inputs;
        object["_argument_values"] = argument_values;
        for key in [
            "owner",
            "machine",
            "runtime",
            "consumer",
            "target",
            "host",
            "platform",
            "lease",
            "exclusive",
            "assignment",
        ] {
            if let Some(v) = document.get(key) {
                object[key] = v.clone();
            }
        }
        if kind == "Conduit" {
            object["open"] = json!(false);
            // OBJ-013 / IFC-012: a standalone Conduit's alias is local to its consumer.
            object["local_name"] = document.get("as").cloned().unwrap_or(json!(name));
        }
        if let Some((owner, slot, local)) = parent {
            object["consumer"] = json!({"kind":owner["kind"],"id":owner["id"]});
            object["nested"] = json!({"parent":owner["id"],"slot":slot,"name":local});
            object["local_name"] = json!(local); // IFC-012
        }
        let position = self.objects.len();
        self.objects.push(object.clone());
        if !self.defer_children {
            self.expand_children(&object, &h, position, depth)?;
        }
        Ok(())
    }

    fn expand_children(
        &mut self,
        object: &Value,
        held: &Held,
        position: usize,
        depth: usize,
    ) -> Result<()> {
        let (slot, family) = ("conduits", "Conduit");
        for (local, mut nested) in items(object, slot) {
            // Optional declarations are still instantiated; the mark changes setup failure only.
            nested["kind"] = json!(family);
            let before = self.objects.len();
            self.expand(&nested, held, Some((object, slot, &local)), depth + 1)?;
            if let Some(child) = self.objects.get(before) {
                self.objects[position]["slots"][slot][&local] =
                    json!({"kind":family,"id":child["id"]});
            }
        }
        Ok(())
    }
}

fn fixed_kind(name: &str) -> Option<&'static str> {
    match name {
        "machine-reference.v1" => Some("Machine"),
        "pool-reference.v1" => Some("Pool"),
        "fleet-reference.v1" => Some("Fleet"),
        "resource-reference.v1" | "secret-reference.v1" => Some("Resource"),
        "agent-reference.v1" => Some("Agent"),
        "interface-reference.v1" => Some("Interface"),
        "conduit-reference.v1" => Some("Conduit"),
        _ => None,
    }
}
fn expand_bare(
    h: &Held,
    root: &Value,
    schema: &Value,
    value: Value,
    core: &str,
    depth: usize,
) -> Checked<Value> {
    if depth > 128 {
        return Err(fault("SUB-011", "schema reference nesting 128"));
    }
    if let Some(r) = schema["$ref"].as_str() {
        if let Some(name) = r.strip_prefix(&format!("{core}#"))
            && let Some(kind) = fixed_kind(name)
            && name != "secret-reference.v1"
            && value.is_string()
        {
            return Ok(json!({"kind":kind,"name":value}));
        }
        let (scope, s) = h
            .environment
            .schema_reference(&h.scope, root, r, core)
            .map_err(|e| fault("SCH-015", e))?;
        let mut h = h.clone();
        h.scope = scope;
        return expand_bare(
            &h,
            if r.starts_with("#/") || r == "#" {
                root
            } else {
                &s
            },
            &s,
            value,
            core,
            depth + 1,
        );
    }
    Ok(value)
}

struct References<'a> {
    objects: &'a [Value],
    core: &'a str,
    unresolved: Option<&'a RefCell<Vec<Fault>>>,
    collected: Option<&'a RefCell<BTreeSet<String>>>,
}
// Schemas may govern one value through several applicable branches. Apply only
// the reference rewrites each branch made to the original value; never treat a
// rewrite by another branch as an authored ID or undo it with an unchanged value.
fn overlay(current: &mut Value, original: &Value, resolved: Value) {
    if original == &resolved {
        return;
    }
    match (current, original, resolved) {
        (Value::Object(current), Value::Object(original), Value::Object(resolved))
            if original.keys().eq(resolved.keys()) =>
        {
            for (key, value) in resolved {
                if let Some(current) = current.get_mut(&key) {
                    overlay(current, &original[&key], value);
                }
            }
        }
        (Value::Array(current), Value::Array(original), Value::Array(resolved))
            if current.len() == original.len() && original.len() == resolved.len() =>
        {
            for ((current, original), resolved) in current.iter_mut().zip(original).zip(resolved) {
                overlay(current, original, resolved);
            }
        }
        (current, _, resolved) => *current = resolved,
    }
}
/// LIF-031 follows the same applicable branches as OBJ-021. Ordinary maps,
/// including those whose keys happen to be kind and id, remain user data.
pub(crate) fn request_has_id(
    env: &Environment,
    scope: &str,
    schema: &Value,
    supplied: &Value,
    filled: &Value,
    core: &str,
) -> Result<bool> {
    fn candidate(v: &Value) -> bool {
        match v {
            Value::Object(m) => {
                m.contains_key("id") && m.contains_key("kind") || m.values().any(candidate)
            }
            Value::Array(a) => a.iter().any(candidate),
            _ => false,
        }
    }
    if !candidate(filled) {
        return Ok(false);
    }
    let held = Held {
        environment: env.clone(),
        scope: scope.into(),
        indexes: BTreeMap::new(),
        contexts: json!({}),
        object_inputs: BTreeMap::new(),
    };
    let references = References {
        objects: &[],
        core,
        unresolved: None,
        collected: None,
    };
    match references.schema_with_trace(
        &held,
        schema,
        schema,
        filled,
        false,
        0,
        ValueTrace::Request(Some(supplied)),
    ) {
        Ok(_) => Ok(false),
        Err(f) if f.rule == "LIF-031" => Ok(true),
        Err(f) => Err(f.text),
    }
}

impl References<'_> {
    fn resolve(&self, value: &Value, kind: Option<&str>, authored: bool) -> Checked<Value> {
        if value.get("id").is_some() {
            if authored {
                return Err(fault("OBJ-009", "authored resolved reference"));
            }
            return Ok(value.clone());
        }
        let kind = value["kind"].as_str().or(kind);
        if value
            .as_object()
            .is_some_and(|fields| fields.len() != 2 || !fields.contains_key("kind"))
        {
            return Err(fault("OBJ-006", "a reference needs only kind and name"));
        }
        let name = value
            .as_str()
            .or_else(|| value["name"].as_str())
            .ok_or_else(|| fault("OBJ-006", "reference needs kind and name"))?;
        let kind = kind.ok_or_else(|| fault("OBJ-006", "reference needs kind"))?;
        let found = self
            .objects
            .iter()
            .find(|o| o["kind"] == kind && o["name"] == name)
            .ok_or_else(|| fault("OBJ-009", format!("unresolved reference {value}")))?;
        if found.get("spec").is_some() {
            return Err(fault(
                "OBJ-007",
                format!("reference {value} names a template"),
            ));
        }
        Ok(json!({"kind":found["kind"],"id":found["id"]}))
    }
    fn schema(
        &self,
        h: &Held,
        root: &Value,
        schema: &Value,
        value: &Value,
        authored: bool,
        depth: usize,
    ) -> Checked<Value> {
        self.schema_with_trace(
            h,
            root,
            schema,
            value,
            authored,
            depth,
            ValueTrace::default(),
        )
    }

    fn guard_schema(
        &self,
        held: &Held,
        schema: &Value,
        value: &Value,
        origins: &ValueOrigins,
        at: &str,
    ) -> Checked<()> {
        if origins.is_empty() {
            return Ok(());
        }
        self.schema_with_trace(
            held,
            schema,
            schema,
            value,
            false,
            0,
            ValueTrace::Installation(origins, at.into()),
        )
        .map(|_| ())
        .map_err(|failure| {
            if matches!(failure.pointer, Some(FaultPointer::Authored(..))) {
                return failure;
            }
            installation_values::affected(origins, at)
                .map(|origin| {
                    origin.failure(
                        failure.rule,
                        "the receiving schema could not be checked",
                        Some(at),
                    )
                })
                .unwrap_or(failure)
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn schema_with_trace(
        &self,
        h: &Held,
        root: &Value,
        schema: &Value,
        value: &Value,
        authored: bool,
        depth: usize,
        trace: ValueTrace<'_>,
    ) -> Checked<Value> {
        if trace.skip_branch() {
            return Ok(value.clone());
        }
        if depth > 128 {
            return Err(fault("SUB-011", "schema reference nesting 128"));
        }
        let mut result = value.clone();
        if let Some(r) = schema["$ref"].as_str() {
            if let Some(name) = r.strip_prefix(&format!("{}#", self.core))
                && name.ends_with("reference.v1")
                && !["qualified-reference.v1", "template-reference.v1"].contains(&name)
            {
                if trace.check_reference()? {
                    return Ok(result);
                }
                let resolution =
                    self.resolve(value, fixed_kind(name), authored)
                        .map_err(|mut fault| {
                            if name == "secret-reference.v1" {
                                let withheld = conduit_loader::secret::WITHHELD_VALUE;
                                if fault.text.starts_with("unresolved reference ") {
                                    // The unresolved-reference note keeps its existing classification.
                                    fault.text = format!("unresolved reference: {withheld}");
                                } else if fault.text.starts_with("reference ") {
                                    fault.text = withheld.into();
                                }
                            }
                            fault
                        });
                let resolved = match resolution {
                    Err(f)
                        if f.rule == "OBJ-009"
                            && f.text.contains("unresolved reference")
                            && self.unresolved.is_some() =>
                    {
                        self.unresolved.unwrap().borrow_mut().push(f);
                        Ok(value.clone())
                    }
                    result => result,
                }?;
                if let Some(collected) = self.collected
                    && ["Agent", "Resource"].contains(&resolved["kind"].as_str().unwrap_or(""))
                    && let Some(id) = resolved["id"].as_str()
                {
                    collected.borrow_mut().insert(id.to_owned());
                }
                return Ok(resolved);
            }
            let (scope, s) = h
                .environment
                .schema_reference(&h.scope, root, r, self.core)
                .map_err(|e| fault("SCH-015", e))?;
            let mut h = h.clone();
            h.scope = scope;
            result = self.schema_with_trace(
                &h,
                if r == "#" || r.starts_with("#/") {
                    root
                } else {
                    &s
                },
                &s,
                value,
                authored,
                depth + 1,
                trace.clone(),
            )?;
        }
        // SCH-001 / OBJ-021: follow the applicators at this instance location.
        // allOf applies every branch; disjunctions apply only matching branches.
        for key in ["allOf", "anyOf", "oneOf"] {
            for branch in schema[key].as_array().into_iter().flatten() {
                if key == "allOf"
                    || h.valid_in(root, branch, value, self.core)
                        .map_err(|e| fault("SCH-015", e))?
                {
                    let resolved = self.schema_with_trace(
                        h,
                        root,
                        branch,
                        value,
                        authored,
                        depth + 1,
                        trace.clone(),
                    )?;
                    overlay(&mut result, value, resolved);
                }
            }
        }
        if let Some(condition) = schema.get("if") {
            let matches = h
                .valid_in(root, condition, value, self.core)
                .map_err(|e| fault("SCH-015", e))?;
            if matches {
                let resolved = self.schema_with_trace(
                    h,
                    root,
                    condition,
                    value,
                    authored,
                    depth + 1,
                    trace.clone(),
                )?;
                overlay(&mut result, value, resolved);
            }
            if let Some(branch) = schema.get(if matches { "then" } else { "else" }) {
                let resolved = self.schema_with_trace(
                    h,
                    root,
                    branch,
                    value,
                    authored,
                    depth + 1,
                    trace.clone(),
                )?;
                overlay(&mut result, value, resolved);
            }
        }
        for (key, branch) in items(schema, "dependentSchemas") {
            if value.as_object().is_some_and(|map| map.contains_key(&key)) {
                let resolved = self.schema_with_trace(
                    h,
                    root,
                    &branch,
                    value,
                    authored,
                    depth + 1,
                    trace.clone(),
                )?;
                overlay(&mut result, value, resolved);
            }
        }
        if let Some(map) = result.as_object_mut() {
            for (key, sub) in items(schema, "properties") {
                if let Some(v) = value.get(&key) {
                    let resolved = self
                        .schema_with_trace(h, root, &sub, v, authored, depth + 1, trace.child(&key))
                        .map_err(|mut f| {
                            if !matches!(f.pointer, Some(FaultPointer::Authored(..))) {
                                f.text = format!("/{key}: {}", f.text);
                            }
                            f
                        })?;
                    if let Some(current) = map.get_mut(&key) {
                        overlay(current, v, resolved);
                    }
                }
            }
            let mut matched = BTreeSet::new();
            for (pattern, sub) in items(schema, "patternProperties") {
                let pattern = conduit_loader::formats::ecma_regex(&pattern)
                    .map_err(|e| fault("SCH-016", e))?;
                for (key, current) in map.iter_mut() {
                    if pattern.find(key).is_some() {
                        matched.insert(key.clone());
                        if let Some(original) = value.get(key) {
                            let resolved = self.schema_with_trace(
                                h,
                                root,
                                &sub,
                                original,
                                authored,
                                depth + 1,
                                trace.child(key),
                            )?;
                            overlay(current, original, resolved);
                        }
                    }
                }
            }
            if let Some(sub) = schema.get("additionalProperties").filter(|s| s.is_object()) {
                for (key, v) in map.iter_mut() {
                    if schema["properties"].get(key).is_none()
                        && !matched.contains(key)
                        && let Some(original) = value.get(key)
                    {
                        let resolved = self.schema_with_trace(
                            h,
                            root,
                            sub,
                            original,
                            authored,
                            depth + 1,
                            trace.child(key),
                        )?;
                        overlay(v, original, resolved);
                    }
                }
            }
        }
        if let Some(array) = result.as_array_mut()
            && let Some(original) = value.as_array()
        {
            let prefix = schema["prefixItems"].as_array();
            for (index, (current, original)) in array.iter_mut().zip(original).enumerate() {
                // items applies only after prefixItems (JSON Schema 2020-12).
                if let Some(sub) = prefix
                    .and_then(|p| p.get(index))
                    .or_else(|| schema.get("items"))
                {
                    let resolved = self.schema_with_trace(
                        h,
                        root,
                        sub,
                        original,
                        authored,
                        depth + 1,
                        trace.child(index),
                    )?;
                    overlay(current, original, resolved);
                }
                if let Some(sub) = schema.get("contains")
                    && h.valid_in(root, sub, original, self.core)
                        .map_err(|e| fault("SCH-015", e))?
                {
                    let resolved = self.schema_with_trace(
                        h,
                        root,
                        sub,
                        original,
                        authored,
                        depth + 1,
                        trace.child(index),
                    )?;
                    overlay(current, original, resolved);
                }
            }
        }
        Ok(result)
    }
}

// With a pending input at the root there is no known part to correct.
// Keep the validator's withholding decision even when offering a repair.
fn input_failure(failure: &crate::schemas::SchemaFailure, pending: &Holes) -> String {
    let message = failure.to_string();
    if failure.instance_pointer.is_empty()
        && message != conduit_loader::secret::WITHHELD_VALUE
        && let Some(hole) = pending.at("")
    {
        format!(
            "No value of {} satisfies the child input schema. Change the schema or remove the declaration",
            hole.input
        )
    } else {
        message
    }
}

// SCH-009 fills properties of present objects even when another property
// comes from a later input. Keep pointers relative to the supplying document.
fn known_value(
    h: &Held,
    core: &str,
    input: &Value,
    value: &Value,
    source: &str,
    pending: &Holes,
) -> Checked<Value> {
    let invalid = |why| fault("TPL-105", why).at_spec(source);
    let schema = &input["schema"];
    let filled = h.fill(schema, value, core).map_err(invalid)?;
    if let Some(failure) = h
        .environment
        .decided_failure(&h.scope, schema, "", &filled, core, pending)
        .map_err(invalid)?
    {
        return Err(fault(
            "TPL-105",
            format!("input at {source}: {}", input_failure(&failure, pending)),
        )
        .at_spec(&format!("{source}{}", failure.instance_pointer)));
    }
    Ok(filled)
}

fn standard_argument(name: &str) -> bool {
    ["owner", "machine", "runtime", "consumer", "target", "as"].contains(&name)
}

// A declaration is the child's complete supplier. Only the enclosing
// template can still add arguments, and all its definite keys are visible.
fn check_argument_keys(spec: &Value, declaration: &Value, base: &str) -> Checked<()> {
    for field in ["values", "arguments"] {
        for (key, _) in items(declaration, field) {
            let at = format!("{base}/{field}/{}", crate::schemas::token(&key));
            let error = if field == "arguments" && standard_argument(&key) {
                fault(
                    "OBJ-013",
                    format!(
                        "standard argument {key} under arguments. Remove it and use the standard field"
                    ),
                )
            } else if spec["inputs"].get(&key).is_none() {
                fault(
                    "TPL-103",
                    format!(
                        "undeclared input {key} under {field}. Remove it or declare the input on the Conduit"
                    ),
                )
            } else if field == "values" && declaration["arguments"].get(&key).is_some() {
                fault(
                    "TPL-103",
                    format!(
                        "input {key} appears under both values and arguments. Remove one of the two entries"
                    ),
                )
            } else {
                continue;
            };
            return Err(error.at_spec(&at));
        }
    }
    Ok(())
}

// Where the grammar requires an object, every successful assignment must
// contain at least the keys that SCH-009 would add to an empty map. Their
// values can still be overridden. Never assume a late map is closed.
fn required_map_keys(
    h: &Held,
    core: &str,
    input: &Value,
    value: &mut Value,
    late: &Holes,
    source: &str,
) -> Checked<()> {
    if late.0.is_empty() {
        return Ok(());
    }
    let mut maps = value.clone();
    for p in late.0.keys() {
        assign_root(&mut maps, p, json!({}))?;
    }
    let filled = h
        .fill(&input["schema"], &maps, core)
        .map_err(|e| fault("TPL-105", e).at_spec(source))?;
    for p in late.0.keys() {
        if let Some(keys) = filled
            .pointer(p)
            .and_then(Value::as_object)
            .filter(|keys| !keys.is_empty())
        {
            let names = keys.keys().map(|k| (k.clone(), Value::Null)).collect();
            assign_root(value, p, Value::Object(names))?;
        }
    }
    Ok(())
}
fn assign_root(value: &mut Value, p: &str, v: Value) -> Checked<()> {
    if p.is_empty() {
        *value = v;
        Ok(())
    } else {
        assign(value, p, v)
    }
}

// An optional input can supply an absent argument even though it does
// not obscure an existing literal. Keep its destinations apart from the
// values that are already pending.
#[derive(Default)]
struct TemplateInputs {
    pending: Holes,
    declared: BTreeMap<String, String>,
}

fn known_inputs(
    spec: &mut Value,
    declaration: &Value,
    h: &Held,
    core: &str,
    base: &str,
    parent: &TemplateInputs,
) -> Checked<(TemplateInputs, BTreeMap<String, String>)> {
    let unknown = &parent.pending;
    let mut pending = Holes::default();
    let mut declared = BTreeMap::new();
    let mut sources = BTreeMap::new();
    let own = declaration.is_null();
    if !own {
        check_argument_keys(spec, declaration, base)?;
    }
    for (key, input) in items(spec, "inputs") {
        let destinations = list(&input, "to");
        let token = crate::schemas::token(&key);
        let at = format!("{base}/arguments/{token}");
        // An optional child input is a possible supplier only if the
        // declaring template can still write that argument or the whole map.
        let supplier = parent
            .declared
            .get(&at)
            .or_else(|| parent.declared.get(&format!("{base}/arguments")));
        if own || supplier.is_some() {
            for p in &destinations {
                declared.insert(p.clone(), key.clone());
            }
        }
        let supplied = declaration["arguments"].get(&key);
        let resource = declaration["values"].get(&key).is_some();
        let required = input.get("default").is_none() && input["optional"] != true;
        let mut late = unknown.inside(&at);
        let (source, value) = if resource {
            late.0.insert(
                String::new(),
                Hole {
                    input: key.clone(),
                    presence: Presence::Always,
                    domain: Domain::Scalar,
                },
            );
            (format!("{base}/values/{token}"), &Value::Null)
        } else if let Some(hole) = unknown.at(&format!("{base}/arguments")) {
            late.0.insert(String::new(), hole.clone());
            (at, &Value::Null)
        } else if let Some(v) = supplied {
            (at, v)
        } else if let Some(v) = input.get("default") {
            (format!("/inputs/{token}/default"), v)
        } else if required
            && !own
            && let Some(name) = supplier
        {
            // Every successful instance must supply this value. Treat it as
            // present so checks on keys and schema defaults still run.
            late.0.insert(
                String::new(),
                Hole {
                    input: name.clone(),
                    presence: Presence::Always,
                    domain: Domain::Any,
                },
            );
            (at, &Value::Null)
        } else if !required {
            continue;
        } else if own {
            for p in destinations {
                assign(spec, &p, Value::Null)?;
                pending.0.insert(
                    p,
                    Hole {
                        input: key.clone(),
                        presence: Presence::Always,
                        domain: Domain::Any,
                    },
                );
            }
            continue;
        } else {
            return Err(fault(
                "TPL-104",
                format!("missing required input {key}. Supply it under arguments or values"),
            )
            .at_spec(base));
        };
        let maybe = !required && input.get("default").is_none() && supplied.is_none() && !resource;
        let mut value = if maybe {
            Value::Null
        } else {
            let location = if !resource && supplied.is_none() && late.at("").is_some() {
                base
            } else {
                &source
            };
            known_value(h, core, &input, value, location, &late)?
        };
        if !resource && !maybe {
            required_map_keys(h, core, &input, &mut value, &late, &source)?;
        }
        for destination in destinations {
            if maybe && spec.pointer(&destination).is_none() {
                let mut hole = late.at("").unwrap().clone();
                hole.presence = Presence::Maybe;
                pending.0.insert(destination, hole);
                continue;
            }
            assign(spec, &destination, value.clone())?;
            pending.write_under(&destination, &late);
            sources.insert(destination, source.clone());
        }
    }
    Ok((TemplateInputs { pending, declared }, sources))
}

fn remap(mut f: Fault, sources: &BTreeMap<String, String>) -> Fault {
    if let Some(FaultPointer::Configuration(pointer)) = &mut f.pointer {
        for (destination, source) in sources {
            if let Some(suffix) = installation_values::below(pointer, destination) {
                *pointer = format!("{source}{suffix}");
                break;
            }
        }
    }
    f
}

// Registration can reject a duplicate before expansion. Preserve the
// second location a made object would have reported, including a value
// forwarded from its parent's inputs.
fn duplicate_locations(template: &Value, project: &Project, pointer: &str) -> Vec<String> {
    let Some((base, key)) = pointer.rsplit_once("/values/") else {
        return vec![];
    };
    let at = format!("{base}/arguments/{key}");
    let name = template["name"].as_str().unwrap();
    let mut places = vec![];
    for (input, definition) in items(&template["spec"], "inputs") {
        if !list(&definition, "to").contains(&at) {
            continue;
        }
        for doc in &project.documents {
            let from = doc["from"]
                .as_str()
                .or_else(|| doc["from"]["name"].as_str());
            if doc["kind"] == template["kind"]
                && from.is_some_and(|s| s.strip_prefix('#').unwrap_or(s) == name)
                && let Some(owner) = doc["metadata"]["name"].as_str()
            {
                for field in ["values", "arguments"] {
                    if doc[field].get(&input).is_some() {
                        places.push(format!(
                            "/objects/{owner}/{field}/{}",
                            crate::schemas::token(&input)
                        ));
                    }
                }
            }
        }
    }
    if places.is_empty() && template["spec"].pointer(&at).is_some() {
        places.push(format!("/objects/{name}/spec{at}"));
    }
    places
}

fn check_declarations(
    spec: &Value,
    h: &Held,
    core: &str,
    lookup: impl Fn(&Value) -> Option<(Value, Held)>,
) -> Checked<Holes> {
    if spec.get("requirements").is_none() && spec.get("conduits").is_none() {
        return Ok(Holes::default());
    }
    let mut parent = spec.clone();
    let (inputs, sources) = known_inputs(
        &mut parent,
        &Value::Null,
        h,
        core,
        "",
        &TemplateInputs::default(),
    )?;
    check_requirements(
        &mut parent,
        h,
        core,
        None,
        false,
        &ValueOrigins::new(),
        &inputs,
    )
    .map_err(|f| remap(f, &sources))?;
    for (name, declaration) in items(&parent, "conduits") {
        // The ordinary reference pass owns unresolved names (OBJ-008).
        let Some((mut child, ch)) = lookup(&declaration["from"]) else {
            continue;
        };
        implicit(&mut child, "Conduit");
        let base = format!("/conduits/{}", crate::schemas::token(&name));
        let (child_inputs, supplied) =
            known_inputs(&mut child, &declaration, &ch, core, &base, &inputs)
                .map_err(|f| remap(f, &sources))?;
        let map_fault = |mut f: Fault| {
            if let Some(FaultPointer::Configuration(pointer)) = &f.pointer
                && !supplied
                    .keys()
                    .any(|dest| installation_values::below(pointer, dest).is_some())
            {
                f = f.at_spec(&base);
            }
            remap(remap(f, &supplied), &sources)
        };
        if supplied.contains_key("/operations") {
            child["_inputs"] = child["inputs"].clone();
            grant::check(&ch, &child, core, false, &child_inputs.pending).map_err(map_fault)?;
        }
        check_requirements(
            &mut child,
            &ch,
            core,
            None,
            false,
            &ValueOrigins::new(),
            &child_inputs,
        )
        .map_err(map_fault)?;
    }
    Ok(inputs.pending)
}

/// Installed templates need the same checks even when no object selects them.
pub(crate) fn package_grant_fault(
    env: &Environment,
    indexes: &Indexes,
    scope: &str,
    kind: &str,
    spec: &Value,
    core: &str,
) -> Option<(&'static str, String, String)> {
    let h = Held {
        environment: env.clone(),
        indexes: indexes.clone(),
        scope: scope.to_owned(),
        contexts: Value::Null,
        object_inputs: BTreeMap::new(),
    };
    // CON-033 and TPL-111 make an omitted requirement arguments map
    // present and empty on either registration route.
    let mut spec = spec.clone();
    implicit(&mut spec, kind);
    let error = check_destinations(&spec, kind)
        .and_then(|_| {
            if kind == "Conduit" {
                implementations(&h, &spec, kind, core)?;
            }
            check_declarations(&spec, &h, core, |from| {
                let reference = from.as_str().or_else(|| from["name"].as_str())?;
                let (ch, child, _) = h.select(reference, "Template:Conduit", core).ok()?;
                Some((child["spec"].clone(), ch))
            })
        })
        .err()?;
    let suffix = match error.pointer {
        Some(FaultPointer::Configuration(p)) => p,
        _ => String::new(),
    };
    Some((error.rule, error.text, format!("/spec{suffix}")))
}

fn forbid_provider(h: &Held, q: &str, core: &str) -> Checked<()> {
    if grant::provider(h, q)
        || q.strip_prefix(&format!("{core}#"))
            .is_some_and(packages::provider_operation)
    {
        return Err(fault(
            "CON-034",
            format!("Remove {q} from the Conduit. Only the controller calls a provider (CON-034)."),
        ));
    }
    Ok(())
}

pub(crate) fn secret_selection_fault(
    env: &Environment,
    indexes: &Indexes,
    contexts: &BTreeMap<String, Value>,
    scope: &str,
    spec: &Value,
    core: &str,
) -> Option<String> {
    let held = Held {
        environment: env.clone(),
        indexes: indexes.clone(),
        contexts: json!(contexts),
        scope: scope.into(),
        object_inputs: BTreeMap::new(),
    };
    implementations(&held, spec, "Resource", core)
        .err()
        .map(|e| format!("{}: {}", e.rule, e.text))
}

fn implementations(h: &Held, spec: &Value, kind: &str, core: &str) -> Checked<Value> {
    if kind == "Conduit" {
        let bounds: Vec<_> = items(spec, "requirements")
            .into_iter()
            .filter_map(|(name, r)| {
                h.select(r["requirement"].as_str().unwrap_or(""), "Requirement", core)
                    .ok()
                    .filter(|(_, _, q)| q == &format!("{core}#bound.v1"))
                    .map(|_| name)
            })
            .collect();
        if bounds.len() > 1 {
            return Err(fault(
                "CON-028",
                format!(
                    "bound applied more than once: {}. Combine the limits into one bound",
                    bounds.join(", ")
                ),
            ));
        }
        grant::check(h, spec, core, true, &Holes::default())?;
        return Ok(json!({}));
    }
    let (th, ty, _) = h.select(spec["type"].as_str().unwrap_or(""), "Type", core)?;
    if ty["spec"]["family"] != kind {
        return Err(fault("TPL-002", "Type has another family"));
    }
    let controller = h.indexes["core"]["controller"]["spec"].clone();
    // A qualified name is not a pin. All routes to one selected operation
    // must resolve to the same held definition, even across nested imports.
    let mut definitions = BTreeMap::new();
    let mut operation = |scope: &Held, reference: &str| -> Checked<String> {
        let (owner, _, qualified) = scope.select(reference, "Operation", core)?;
        if definitions
            .entry(qualified.clone())
            .or_insert_with(|| owner.scope.clone())
            != &owner.scope
        {
            return Err(fault(
                "CTR-002",
                format!(
                    "Ambiguous definition of {qualified} (CTR-002). Pin one version and digest throughout the selection."
                ),
            ));
        }
        Ok(qualified)
    };
    let mut needed = BTreeSet::new();
    for cap in list(&ty["spec"], "offers") {
        let (ch, cap, _) = th.select(&cap, "Capability", core)?;
        for op in list(&cap["spec"], "operations") {
            needed.insert(operation(&ch, &op)?);
        }
    }
    for op in list(&ty["spec"], "requires")
        .into_iter()
        .chain(list(&ty["spec"], "controls"))
    {
        needed.insert(operation(&th, &op)?);
    }
    let mut selected = BTreeMap::new();
    for (source, scope, s) in [("type", &th, &ty["spec"]), ("template", h, spec)] {
        for (op, item) in items(s, "implementation") {
            let qualified = operation(scope, &op)?;
            if list(&controller, "implements").contains(&qualified) {
                return Err(fault(
                    "TPL-003",
                    format!("controller operation {qualified} cannot be selected"),
                ));
            }
            // An unused Type hook default is not selected (TPL-004).
            if source == "type" && !needed.contains(&qualified) {
                continue;
            }
            selected.insert(qualified, (source, scope.clone(), item));
        }
    }
    needed.extend(selected.keys().cloned());
    let mut result = json!({});
    let mut run_items = BTreeSet::new();
    for op in needed {
        if list(&controller, "implements").contains(&op) {
            let name = op.split_once('#').unwrap().1;
            let destroys = h.indexes["core"][name]["spec"]["destroysData"] == true;
            result[&op] = json!({"source":"controller","selection":format!("{core}#controller"),"item":controller,"destroysData":destroys});
            continue;
        }
        let (source, scope, item) = selected
            .get(&op)
            .ok_or_else(|| fault("TPL-004", format!("no implementation for {op}")))?;
        let (ih, _, q) = scope.select(item.as_str().unwrap_or(""), "Implementation", core)?;
        let name = q.split_once('#').unwrap().1;
        let implementation = ih.contexts[&ih.scope]["implementations"][name].clone();
        let mut definition = None;
        for reference in list(&implementation, "implements") {
            let (_, doc, qualified) = ih.select(&reference, "Operation", core)?;
            if qualified == op {
                operation(&ih, &reference)?;
                let destroys = doc["spec"]["destroysData"] == true;
                if definition.replace(destroys).is_some() {
                    return Err(fault(
                        "CTR-002",
                        format!(
                            "Duplicate implementation reference for {op} (CTR-002). Match its held definition exactly once."
                        ),
                    ));
                }
            }
        }
        let destroys =
            definition.ok_or_else(|| fault("TPL-005", format!("{q} does not implement {op}")))?;
        if (op == format!("{core}#get-secret.v1") || op == format!("{core}#set-secret.v1"))
            && implementation.get("command").is_none()
            && implementation.get("package").is_none()
        {
            return Err(fault(
                "SEC-005",
                format!("{q} selects no store program for {op}"),
            ));
        }
        if implementation.get("command").is_some() || implementation.get("package").is_some() {
            run_items.insert(q.clone());
        }
        result[&op] = json!({"source":source,"selection":q,"item":implementation,"scope":ih.scope,"destroysData":destroys});
    }
    if run_items.len() > 1 || (!run_items.is_empty() && ["Pool", "Interface"].contains(&kind)) {
        return Err(fault("TPL-019", "invalid number of run items"));
    }
    Ok(result)
}

/// LGN-002 checks only the forbidden pair, never the meaning of a report.
pub(crate) fn guard_pair(ty: &Value, config: &Value) -> Option<(String, String)> {
    let place = ty["spec"]["guard"]["levers"].as_str()?;
    let levers = config.pointer(place)?;
    (levers["whenUnknown"] == "allow"
        && matches!(
            levers["paidUsage"].as_str(),
            Some("refuse" | "refuse-if-possible")
        ))
    .then(|| {
        (
            place.into(),
            format!("{place}/whenUnknown allow cannot stand beside a refusing {place}/paidUsage"),
        )
    })
}

// A pair fault does not discard the login. Check every other schema error so its
// Agents can resolve it without hiding an unrelated TPL-114 failure.
fn guard_other_schema_fault(
    held: &Held,
    schema: &Value,
    config: &Value,
    place: &str,
    ty: &str,
    core: &str,
) -> Checked<()> {
    let published = held
        .environment
        .publish_schema(&held.scope, schema, core)
        .map_err(|e| fault("TPL-114", e))?;
    let validator = crate::schemas::standalone_validator(&published, config)
        .map_err(|e| fault("TPL-114", e))?;
    // An independent restriction may mention these same fields and words. Keep
    // its error if it survives any single-lever repair of the pair, including
    // either non-admitting whenUnknown value. Compare schema locations, not words.
    let mut surviving = BTreeSet::new();
    for (lever, value) in [
        ("paidUsage", "allow"),
        ("whenUnknown", "hold"),
        ("whenUnknown", "one-trial"),
    ] {
        let mut repaired = config.clone();
        repaired.pointer_mut(place).expect("forbidden pair exists")[lever] = json!(value);
        surviving.extend(validator.iter_errors(&repaired).map(|error| {
            (
                error.instance_path().to_string(),
                error.schema_path().to_string(),
            )
        }));
    }
    for error in validator.iter_errors(config) {
        let at = error.instance_path().as_str();
        let keyword = error.schema_path().as_str();
        let pair_field = at == format!("{place}/paidUsage") || at == format!("{place}/whenUnknown");
        if pair_field
            && keyword.split('/').any(|part| part == "then")
            && !surviving.contains(&(at.to_owned(), keyword.to_owned()))
        {
            continue;
        }
        return Err(fault(
            "TPL-114",
            format!("configuration fails Type {ty}: failing schema keyword {keyword}"),
        )
        .at_configuration(at));
    }
    Ok(())
}

fn guard_login_fault(agent: &Value, resource: &Value, context: &Context) -> Checked<Option<Fault>> {
    let core = &context.core_package;
    let rh: Held = serde_json::from_value(resource["held"].clone())
        .map_err(|e| fault("LGN-002", e.to_string()))?;
    let (_, login_type, login_name) =
        rh.select(resource["type"].as_str().unwrap_or(""), "Type", core)?;
    if login_type["spec"].get("guard").is_none() {
        return Ok(None);
    }
    let ah: Held = serde_json::from_value(agent["held"].clone())
        .map_err(|e| fault("LGN-002", e.to_string()))?;
    let (ah, agent_type, agent_name) =
        ah.select(agent["type"].as_str().unwrap_or(""), "Type", core)?;
    for selection in list(&agent_type["spec"]["guard"], "loginTypes") {
        if ah.select(&selection, "Type", core)?.2 == login_name {
            return Ok(None);
        }
    }
    let place = agent["login_resource_place"].as_str().unwrap_or("");
    Ok(Some(fault("LGN-002", format!(
        "Agent Type {agent_name} does not list login Type {login_name} under guard.loginTypes"
    )).at_configuration(place)))
}

/// Apply supplied control values to a trial configuration only (REV-006).
pub(crate) fn guard_control_pair(
    target: &Value,
    contract: &Value,
    supplied: &Value,
    filled: &Value,
    context: &Context,
) -> Result<Option<String>> {
    if target["kind"] != "Resource" || contract["spec"].get("changes").is_none() {
        return Ok(None);
    }
    let ty = crate::inventory::object_type(target, context)?;
    if ty["spec"].get("guard").is_none() {
        return Ok(None);
    }
    let mut config = target["config"].clone();
    for (input, pointer) in items(&contract["spec"], "changes") {
        if supplied.get(&input).is_some()
            && let Some(pointer) = pointer.as_str()
        {
            if pointer.is_empty() {
                config = filled[&input].clone();
            } else {
                // Missing parents belong to the general control schema check;
                // the levers place is required by this Type's schema.
                let _ = assign(&mut config, pointer, filled[&input].clone());
            }
        }
    }
    Ok(guard_pair(&ty, &config).map(|(_, text)| {
        format!(
            "Type {}: {text}",
            target["type"].as_str().unwrap_or_default()
        )
    }))
}

// Registration checks every known argument. Only an instance resolves
// object references and keeps the filled, qualified requirement.
fn check_requirements(
    o: &mut Value,
    h: &Held,
    core: &str,
    refs: Option<&References<'_>>,
    trusted: bool,
    destinations: &ValueOrigins,
    inputs: &TemplateInputs,
) -> Checked<()> {
    let pending = &inputs.pending;
    for (name, mut applied) in items(o, "requirements") {
        let (rh, requirement, qualified) = h.select(
            applied["requirement"].as_str().unwrap_or(""),
            "Requirement",
            core,
        )?;
        let mut arguments = json!({});
        let base = format!("/requirements/{}/arguments", crate::schemas::token(&name));
        let whole = pending.at(&base);
        if let Some(hole) = whole {
            if hole.domain == Domain::Scalar {
                return Err(fault(
                    "OBJ-009",
                    "the receiving arguments require an object. Supply a map under arguments instead of a scalar value",
                ).at_spec(&base));
            }
            if !applied["arguments"].is_object() {
                continue;
            }
        }
        // Only an absent map means no arguments (CON-033). A destination
        // can supply any JSON value, including an explicit null (TPL-109).
        if let Some(value) = applied.get("arguments")
            && !value.is_object()
        {
            let why = "applied requirement arguments must be an object";
            if let Some(source) = installation_values::affected(destinations, &base) {
                return Err(source.failure("CON-033", why, Some(&base)));
            }
            return Err(fault("CON-033", format!("requirement {name}: {why}")).at_spec(&base));
        }
        for (key, _) in items(&applied, "arguments") {
            if requirement["spec"]["inputs"].get(&key).is_none() {
                let at = format!("{base}/{}", crate::schemas::token(&key));
                if let Some(source) = installation_values::affected(destinations, &at) {
                    return Err(source.failure(
                        "TPL-103",
                        "the receiving requirement does not declare this input",
                        Some(&at),
                    ));
                }
                let (supplier, repair) = if pending.covers(&at) && pending.at(&at).is_none() {
                    (
                        " from the child input schema's defaults".to_owned(),
                        "Remove the default from the child input schema or declare the input on the requirement",
                    )
                } else {
                    (
                        pending.supplier(&at),
                        "Remove it or supply an input declared by the requirement",
                    )
                };
                return Err(fault(
                    "TPL-103",
                    format!("requirement {name}: undeclared argument {key}{supplier}. {repair}"),
                )
                .at_spec(&at));
            }
        }
        for (key, input) in items(&requirement["spec"], "inputs") {
            let at = format!("{base}/{}", crate::schemas::token(&key));
            if whole.is_some()
                || pending
                    .at(&at)
                    .is_some_and(|h| h.presence == Presence::Maybe)
            {
                continue;
            }
            let value = applied["arguments"]
                .get(&key)
                .or_else(|| input.get("default"));
            let Some(value) = value else {
                if input["optional"] == true
                    || inputs.declared.contains_key(&at)
                    || inputs.declared.contains_key(&base)
                {
                    continue;
                }
                return Err(fault(
                    "TPL-104",
                    format!("requirement {name}: missing input {key}. Supply it under arguments or remove the requirement"),
                )
                .at_spec(&at));
            };
            let provenance = installation_values::affected(destinations, &at);
            let failure_for_requirement = |error: String| {
                provenance.map_or_else(
                    || fault("TPL-105", error).at_spec(&at),
                    |source| {
                        source.failure(
                            "TPL-105",
                            "the value does not satisfy the requirement input schema",
                            Some(&at),
                        )
                    },
                )
            };
            let value = rh
                .fill(&input["schema"], value, core)
                .map_err(failure_for_requirement)?;
            if let Some(refs) = refs {
                refs.guard_schema(&rh, &input["schema"], &value, destinations, &at)?;
            }
            let holes = pending.inside(&at);
            if let Some(failure) = rh
                .environment
                .decided_failure(&rh.scope, &input["schema"], "", &value, core, &holes)
                .map_err(failure_for_requirement)?
            {
                let pointer = format!("{at}{}", failure.instance_pointer);
                if let Some(source) = installation_values::affected(destinations, &pointer) {
                    return Err(source.failure(
                        "TPL-105",
                        &format!("the requirement input schema failed ({})", failure.keyword),
                        Some(&pointer),
                    ));
                }
                if provenance.is_some() {
                    return Err(fault(
                        "TPL-105",
                        format!(
                            "requirement {name}, input {key}: the requirement input schema failed ({}) at {pointer}",
                            failure.keyword
                        ),
                    ));
                }
                let failure = if qualified == format!("{core}#bound.v1")
                    && key == "targets"
                    && failure.keyword.ends_with("/anyOf")
                {
                    "the target does not match an allowed reference. Use a target name with kind Agent, Resource, Pool, Fleet or Machine".to_owned()
                } else {
                    input_failure(&failure, &holes)
                };
                return Err(fault(
                    "TPL-105",
                    format!("requirement {name}, input {key}: {failure}"),
                )
                .at_spec(&pointer));
            }
            if let Some(refs) = refs {
                arguments[&key] =
                    refs.schema(&rh, &input["schema"], &input["schema"], &value, !trusted, 0)?;
            }
        }
        applied["requirement"] = json!(qualified);
        applied["arguments"] = arguments;
        o["requirements"][&name] = applied;
    }
    Ok(())
}

fn resolve_object(
    state: &State,
    object: &Value,
    all: &[Value],
    context: &Context,
    trusted: bool,
    source: Option<&ObjectSource>,
    guard_faults: &mut Vec<Fault>,
) -> Checked<Value> {
    let mut o = object.clone();
    let core = &context.core_package;
    let h: Held =
        serde_json::from_value(o["held"].clone()).map_err(|e| fault("NAM-009", e.to_string()))?;
    let refs = References {
        objects: all,
        core,
        unresolved: None,
        collected: None,
    };
    let kind = o["kind"].as_str().unwrap_or("").to_owned();
    let slot = o["nested"]["slot"].as_str().unwrap_or("").to_owned();
    let supplied_runtime = o.get("runtime").cloned();
    let empty = ValueOrigins::new();
    let destinations = source.map_or(&empty, |source| &source.destinations);
    let input_values = source.map_or(&empty, |source| &source.input_values);
    let machine_provider =
        kind == "Resource" && offered(&o, core)?.contains(&format!("{core}#machine-provider.v1"));
    let placed = if machine_provider {
        if o.get("machine").is_some() || supplied_runtime.is_some() {
            return Err(fault(
                "MCH-019",
                format!(
                    "{} is supervised by the host role. Remove machine and runtime (MCH-019).",
                    o["name"]
                ),
            ));
        }
        None
    } else {
        machines::placed(state, &o, &h, &refs, trusted)?
    };
    for source in input_values.values() {
        source.check_placement(placed.as_ref(), all)?;
    }
    if let Some(placed) = placed {
        o["machine"] = placed;
    }
    machines::declared(&mut o, &h, &refs, trusted)?;
    let mut standards = vec![];
    if kind == "Resource" {
        standards.push(("owner", Some("Pool")));
    }
    // FLEET-002 / OBJ-013: the Agent's fixed owner is a Fleet, never a Pool.
    if kind == "Agent" {
        if o.get("owner").is_none() {
            return Err(
                fault("FLEET-002", "owner is required and must name a Fleet").at_argument("owner"),
            );
        }
        standards.push(("owner", Some("Fleet")));
    }
    if kind == "Conduit" {
        standards.extend([("consumer", None), ("target", None)]);
    }
    for (key, k) in standards {
        let implicit = key == "consumer" && slot == "conduits";
        o[key] = refs
            .resolve(&o[key], k, !implicit && !trusted)
            .map_err(|f| {
                let fault = if kind == "Agent" && key == "owner" {
                    fault("FLEET-002", format!("owner must name a Fleet: {}", f.text))
                } else {
                    f
                };
                fault.at_argument(key)
            })?;
        let target = all
            .iter()
            .find(|v| v["id"] == o[key]["id"])
            .ok_or_else(|| fault("OBJ-009", "missing referenced object").at_argument(key))?;
        if key == "consumer" && target["kind"] == "Fleet" {
            return Err(
                fault("FLEET-004", "a Fleet is never a consumer or caller").at_argument(key)
            );
        }
        if key == "owner" && kind == "Agent" && target["kind"] != "Fleet" {
            return Err(fault("FLEET-002", "owner is not a Fleet").at_argument(key));
        }
        if target["state"] == "retired" {
            return Err(fault(
                if key == "owner" {
                    if kind == "Agent" {
                        "FLEET-003"
                    } else {
                        "POOL-004"
                    }
                } else {
                    "CON-025"
                },
                format!("{key} {} is retired", target["name"]),
            )
            .at_argument(key));
        }
        if key == "owner" && kind == "Resource" && target["kind"] != "Pool" {
            return Err(fault("POOL-001", "owner is not a Pool").at_argument(key));
        }
    }
    let mut config_schema = None;
    let mut type_scope = None;
    let mut guard_place = None;
    if kind != "Conduit" {
        let (th, ty, q) = h.select(o["type"].as_str().unwrap_or(""), "Type", core)?;
        o["type"] = json!(q);
        installation_values::validate_owner(&o, &object["owner"], all, context)?;
        let unconstrained = json!({});
        let schema = ty["spec"].get("schema").unwrap_or(&unconstrained);
        let config = th.fill(schema, &o["config"], core).map_err(|e| {
            installation_values::affected(destinations, "/config").map_or_else(
                || fault("TPL-114", e),
                |source| {
                    source.failure(
                        "TPL-114",
                        "the receiving configuration schema could not be applied",
                        Some("/config"),
                    )
                },
            )
        })?;
        refs.guard_schema(&th, schema, &config, destinations, "/config")?;
        installation_values::validate_machine(
            &o,
            &config,
            &refs,
            !trusted,
            source.and_then(|source| source.value_machine_written.as_ref()),
        )?;
        let pair = (kind == "Resource")
            .then(|| guard_pair(&ty, &config))
            .flatten();
        if let Some((place, text)) = &pair {
            // Attribute the pair to an object argument supplying either of its
            // participating values, even when that input targets just one lever.
            // Otherwise both objects of a faulty template share its one place.
            let authored_lever = ["whenUnknown", "paidUsage"]
                .into_iter()
                .map(|lever| format!("{place}/{lever}"))
                .find(|pointer| {
                    source.is_some_and(|source| {
                        items(object, "_inputs").iter().any(|(input, spec)| {
                            source.authored_arguments.contains(input)
                                && list(spec, "to").iter().any(|destination| {
                                    format!("/config{pointer}")
                                        .strip_prefix(destination)
                                        .is_some_and(|suffix| {
                                            suffix.is_empty() || suffix.starts_with('/')
                                        })
                                })
                        })
                    })
                });
            guard_faults.push(
                fault("LGN-002", format!("Type {q}: {text}"))
                    .at_configuration(authored_lever.as_deref().unwrap_or(place)),
            );
            guard_other_schema_fault(&th, schema, &config, place, &q, core)?;
            guard_place = Some(place.clone());
        }
        if pair.is_none()
            && let Some(failure) = th
                .environment
                .failure_at(&th.scope, schema, "", &config, core)
                .map_err(|e| fault("TPL-114", e))?
        {
            let pointer = format!("/config{}", failure.instance_pointer);
            if let Some(source) = installation_values::affected(destinations, &pointer) {
                return Err(source.failure(
                    "TPL-114",
                    &format!("the receiving Type schema failed ({})", failure.keyword),
                    Some(&pointer),
                ));
            }
            return Err(fault(
                "TPL-114",
                format!("configuration fails Type {q}: {failure}"),
            )
            .at_configuration(&failure.instance_pointer));
        }
        o["config"] = refs.schema(&th, schema, schema, &config, !trusted, 0)?;
        if kind == "Resource" {
            grant::facts(&ty, &o["config"])?;
        }
        if kind == "Agent"
            && let Some(place) = ty["spec"]["login"].get("place")
        {
            o["login_resource_place"] = place.clone();
        }
        if pair.is_none()
            && let Some(failure) = th
                .environment
                .failure_at(&th.scope, schema, "", &o["config"], core)
                .map_err(|e| fault("TPL-114", e))?
        {
            return Err(fault("TPL-114", "stored configuration fails Type")
                .at_configuration(&failure.instance_pointer));
        }
        config_schema = Some(schema.clone());
        type_scope = Some(th);
    }
    check_requirements(
        &mut o,
        &h,
        core,
        Some(&refs),
        trusted,
        destinations,
        &TemplateInputs::default(),
    )?;
    for (name, value) in items(&o, "_argument_values") {
        let input = o["_inputs"][&name].clone();
        // Reject authored IDs using the original schema-governed value. A Type may
        // already have resolved the destination, so the second pass accepts stored IDs.
        refs.schema(&h, &input["schema"], &input["schema"], &value, !trusted, 0)?;
        for pointer in list(&input, "to") {
            if let Some(value) = o.pointer(&pointer) {
                let value = refs.schema(&h, &input["schema"], &input["schema"], value, false, 0)?;
                assign(&mut o, &pointer, value)?;
            }
        }
    }
    if let (Some(schema), Some(th)) = (&config_schema, &type_scope) {
        if let Some(place) = &guard_place {
            guard_other_schema_fault(
                th,
                schema,
                &o["config"],
                place,
                o["type"].as_str().unwrap_or(""),
                core,
            )?;
        } else if let Some(failure) = th
            .environment
            .failure_at(&th.scope, schema, "", &o["config"], core)
            .map_err(|e| fault("TPL-114", e))?
        {
            return Err(fault("TPL-114", "stored configuration fails Type")
                .at_configuration(&failure.instance_pointer));
        }
    }
    if kind == "Resource" && o["state"] != "retired" {
        let source = format!("{core}#package-source.v1");
        let machine = format!("{core}#machine-provider.v1");
        if machine_provider || offered(&o, core)?.contains(&source) {
            if !all
                .iter()
                .any(|v| v["kind"] == "Pool" && v["id"] == o["owner"]["id"] && v["name"] == "core")
            {
                return Err(fault(
                    "PRV-013",
                    format!("Provider {} must be owned by core (PRV-013).", o["name"]),
                )
                .at_argument("owner"));
            }
            let schemes = if machine_provider {
                Vec::new()
            } else {
                list(&o["config"], "schemes")
            };
            for scheme in &schemes {
                if !scheme
                    .as_bytes()
                    .first()
                    .is_some_and(u8::is_ascii_alphabetic)
                    || !scheme
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"+-.".contains(&b))
                {
                    return Err(fault("PRV-016", "Use an RFC 3986 scheme name (PRV-016).")
                        .at_configuration("/schemes"));
                }
            }
            for other in all.iter().filter(|v| {
                v["kind"] == "Resource"
                    && v.get("spec").is_none()
                    && v["id"] != o["id"]
                    && v["state"] != "retired"
            }) {
                if offered(other, core)?.contains(if machine_provider { &machine } else { &source })
                    && (machine_provider
                        || list(&other["config"], "schemes")
                            .iter()
                            .any(|a| schemes.iter().any(|b| a.eq_ignore_ascii_case(b))))
                {
                    return Err(fault(
                        "PRV-013",
                        format!(
                            "Provider {} conflicts with {} (PRV-013). Retire the existing provider first.",
                            o["name"], other["name"]
                        ),
                    ));
                }
            }
        }
    }
    // Resolve the retained nested declarations as well as the instantiated children.
    for (local, mut declaration) in items(&o, "conduits") {
        if let Some(target) = declaration.get("target") {
            declaration["target"] = refs.resolve(target, None, target.get("id").is_none())?;
        }
        o["conduits"][&local] = declaration;
    }
    if ["Agent", "Resource"].contains(&kind.as_str())
        && let Some(runtime) = &supplied_runtime
    {
        let runtime = refs
            .resolve(runtime, Some("Resource"), !trusted)
            .map_err(|fault| fault.at_argument("runtime"))?;
        let provider = all
            .iter()
            .find(|n| n["id"] == runtime["id"])
            .ok_or_else(|| fault("PRV-006", "unknown runtime provider").at_argument("runtime"))?;
        if provider["kind"] != "Resource"
            || provider["state"] == "retired"
            || !offered(provider, core)
                .map_err(|fault| fault.at_argument("runtime"))?
                .contains(&format!("{core}#runtime-provider.v1"))
        {
            return Err(fault(
                "PRV-006",
                format!("runtime {runtime} is not a live runtime provider"),
            )
            .at_argument("runtime"));
        }
        o["runtime"] = runtime;
    }
    if kind == "Conduit" {
        grant::resolve(&mut o, &h, all, core)?;
    }
    o.as_object_mut().unwrap().remove("_inputs");
    o.as_object_mut().unwrap().remove("_argument_values");
    if !destinations.is_empty() {
        o["_value_sources"] = Value::Object(
            destinations
                .iter()
                .map(|(at, source)| (at.clone(), source.reference()))
                .collect(),
        );
    }
    if kind == "Fleet" {
        // FLEET-001: no configuration is exposed on the object.
        o.as_object_mut().unwrap().remove("config");
    }
    Ok(o)
}
/// Check the actual supervising host independently of the guest Machine's admission.
pub fn provider_host(provider: &Value, host: &Value, core: &str) -> Result<()> {
    let missing = "Missing held provider Type (CTR-017). Restore the installed provider.";
    let held: Held = serde_json::from_value(provider["held"].clone()).map_err(|_| missing)?;
    let (_, ty, _) = held
        .select(provider["type"].as_str().unwrap_or_default(), "Type", core)
        .map_err(|_| missing)?;
    machines::supported(provider, host, &ty["spec"]["machine"], core)
        .map_err(|failure|format!("Incompatible provider host (MCH-019, CTR-017, PKG-019). {} Install a provider for this host.",failure.text))
}

/// Check the admitted isolation against the immutable Machine Type. A computer uses its own role.
pub fn provider_guest(machine: &Value, isolation: &str, core: &str) -> bool {
    let Ok(held) = serde_json::from_value::<Held>(machine["held"].clone()) else {
        return false;
    };
    let Ok((_, ty, _)) = held.select(machine["type"].as_str().unwrap_or_default(), "Type", core)
    else {
        return false;
    };
    ty["spec"]["family"] == "Machine"
        && ty["spec"]["kind"] != "computer"
        && ty["spec"]["isolation"] == isolation
}

fn offered(object: &Value, core: &str) -> Checked<BTreeSet<String>> {
    if object["kind"] == "Machine" {
        return Ok(BTreeSet::from([format!("{core}#machine-placement.v1")]));
    }
    if let Some(held) = object.get("held") {
        let h: Held =
            serde_json::from_value(held.clone()).map_err(|e| fault("NAM-009", e.to_string()))?;
        let (th, ty, _) = h.select(object["type"].as_str().unwrap_or(""), "Type", core)?;
        list(&ty["spec"], "offers")
            .iter()
            .map(|cap| th.select(cap, "Capability", core).map(|(_, _, q)| q))
            .collect()
    } else {
        // First-start provenance is already supplied by the trusted core context.
        Ok(BTreeSet::from([
            match object["type"]
                .as_str()
                .and_then(|s| s.strip_prefix(&format!("{core}#")))
            {
                Some("pool.v1") => format!("{core}#pool-management.v1"),
                Some("management.v1") => format!("{core}#object-management.v1"),
                Some("store.v1")
                    if object["kind"] == "Resource"
                        && object["first_start"] == true
                        && object["from"] == format!("{core}#store") =>
                {
                    format!("{core}#store-status.v1")
                }
                Some("access.v1") => format!("{core}#access-control.v1"),
                _ => String::new(),
            },
        ]))
    }
}

fn template_diagnostics(
    builder: &Builder<'_>,
    references: &References<'_>,
    template: &Value,
    h: &Held,
    pending: &Holes,
) -> Vec<ReportedFault> {
    let name = template["name"].as_str().unwrap();
    let core = references.core;
    let mut diagnostics = vec![];
    let mut missing_templates = vec![];
    let mut report = |path: &str, f: Fault| {
        let unresolved = f.rule == "OBJ-009" && f.text.contains("unresolved reference");
        diagnostics.push(diagnostic(
            if unresolved { "OBJ-008" } else { f.rule },
            name,
            &if path.is_empty() {
                f.text
            } else {
                format!("{path}: {}", f.text)
            },
            if unresolved { "note" } else { "error" },
        ));
    };
    // Continue after each unresolved leaf, so a single missing name cannot hide
    // other names in an array, map, or another applicable schema branch.
    let mut inspect = |scope: &Held, schema: &Value, value: &Value, path: &str| {
        let unresolved = RefCell::new(vec![]);
        let refs = References {
            objects: references.objects,
            core,
            unresolved: Some(&unresolved),
            collected: None,
        };
        let trace = if path.starts_with("requirements/") || path.starts_with("conduits/") {
            ValueTrace::Template(pending, format!("/{path}"))
        } else {
            ValueTrace::default()
        };
        if let Err(f) = refs.schema_with_trace(scope, schema, schema, value, true, 0, trace) {
            report(path, f);
        }
        for f in unresolved.into_inner() {
            report(path, f);
        }
    };
    let kind = template["kind"].as_str().unwrap();
    let spec = &template["spec"];
    if kind != "Conduit"
        && let Ok((th, ty, _)) = h.select(spec["type"].as_str().unwrap_or(""), "Type", core)
    {
        let unconstrained = json!({});
        inspect(
            &th,
            ty["spec"].get("schema").unwrap_or(&unconstrained),
            &spec["config"],
            "",
        );
    }
    for (input, declaration) in items(spec, "inputs") {
        if let Some(value) = declaration.get("default") {
            inspect(h, &declaration["schema"], value, &format!("input {input}"));
        }
    }
    for (local, applied) in items(spec, "requirements") {
        if let Ok((rh, requirement, _)) = h.select(
            applied["requirement"].as_str().unwrap_or(""),
            "Requirement",
            core,
        ) {
            for (input, declaration) in items(&requirement["spec"], "inputs") {
                if let Some(value) = applied["arguments"]
                    .get(&input)
                    .or_else(|| declaration.get("default"))
                {
                    inspect(
                        &rh,
                        &declaration["schema"],
                        value,
                        &format!("requirements/{local}/arguments/{input}"),
                    );
                }
            }
        }
    }
    let (slot, family) = ("conduits", "Conduit");
    for (local, declaration) in items(spec, slot) {
        if let Some(value) = declaration.get("target") {
            let schema = json!({"$ref": format!("{core}#target-reference.v1")});
            inspect(h, &schema, value, &format!("conduits/{local}/target"));
        }
        match builder.template(&declaration["from"], family, h, false) {
            Ok((child, ch, _)) => {
                for (input, definition) in items(&child["spec"], "inputs") {
                    if let Some(value) = declaration["arguments"].get(&input) {
                        inspect(
                            &ch,
                            &definition["schema"],
                            value,
                            &format!("{slot}/{local}/arguments/{input}"),
                        );
                    }
                }
            }
            Err(f) => missing_templates.push((
                format!("{slot}/{local}/from"),
                if f.rule == "TPL-102" && f.text.starts_with(&format!("no {family} template ")) {
                    fault(
                        "OBJ-009",
                        format!("unresolved reference {}", declaration["from"]),
                    )
                } else {
                    f
                },
            )),
        }
    }
    for (path, f) in missing_templates {
        report(&path, f);
    }
    diagnostics.sort_by_key(|d| d.diagnostic.to_string());
    diagnostics.dedup();
    diagnostics
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn register(
    t: &mut Transition,
    snapshots: Vec<Snapshot>,
    builtin: Project,
    project: Project,
    evidence: &Evidence,
    request: &Request,
    context: &Context,
) -> Result<()> {
    let permitted = authorized_path(&t.state, request, context)?;
    let management = t
        .state
        .objects
        .iter()
        .find(|o| o["from"] == context.qualified("management"))
        .ok_or("management absent")?;
    if request.operation != context.qualified("register.v1") || management["id"] != request.target {
        return Err("unsupported registration operation/target".into());
    }
    let mut pool_authority = true;
    for doc in &project.documents {
        if (doc["kind"] != "Resource" && doc["kind"] != "Agent") || doc.get("from").is_none() {
            continue;
        }
        let family = if doc["kind"] == "Agent" {
            "Fleet"
        } else {
            "Pool"
        };
        let reference = doc["owner"]
            .as_str()
            .map(|n| json!({"kind":family,"name":n}))
            .unwrap_or_else(|| doc["owner"].clone());
        if let Some(pool) =
            crate::access::object(&t.state, &reference).filter(|p| p["kind"] == family)
            && pool["state"] != "retired"
        {
            pool_authority &= t
                .state
                .objects
                .iter()
                .any(|c| permits(c, &request.sender, &pool["id"], &request.operation));
        }
    }
    let root = t
        .state
        .objects
        .iter()
        .find(|o| o["from"] == context.qualified("root"))
        .ok_or("root absent")?;
    let root_own = root["id"] == request.sender && root["id"] == request.caller;
    let restricted = (!root_own && permitted)
        .then(|| {
            restricted_submission(
                &t.state,
                &project.documents,
                project.manifest.as_ref(),
                &snapshots,
                context,
            )
        })
        .flatten();
    let denied_machine = if permitted && restricted.is_none() && pool_authority {
        early_placements(&project.documents)
            .find_map(|reference| denied_machine(&t.state, reference, request).cloned())
    } else {
        None
    };
    let rule = if crate::access::object_by_id(&t.state, &json!(request.sender))
        .is_some_and(|o| o["state"] == "retired")
    {
        Some("ACC-039")
    } else if !permitted {
        Some("ACC-001")
    } else if restricted.is_some() {
        Some("ACC-057")
    } else if !pool_authority {
        Some("ACC-033")
    } else if denied_machine.is_some() {
        Some("CON-036")
    } else {
        None
    };
    if let Some(rule) = rule {
        t.decisions.push(decision(
            "refuse-unauthorized-registration",
            &[rule, "OPS-023"],
            &[],
            json!({}),
            vec![],
        ));
        let mut route = crate::explain::ids(request, json!({"documents":project.documents}));
        if rule == "CON-036"
            && let Some(machine) = denied_machine
        {
            route["deniedMachine"] = machine["name"].clone();
        }
        end_request(t, evidence, &route, None, "refused", rule, context)?;
        let mut diagnostic =
            crate::explain::diagnostic(&t.state, &route, context, "refused", rule)?;
        if let Some(subject) = restricted.filter(|subject| subject.value_resource) {
            subject.locate(&mut diagnostic, &project.documents);
        }
        t.reply = json!({"accepted":false,"reason":"refused","diagnostics":[diagnostic]});
        return Ok(());
    }
    prepare(t, snapshots, builtin, project, evidence, request, context).map(|_| ())
}

// An Agent's login Pool is knowable only after template resolution.
// Defer every placement in that submission until all those legs are checked.
pub(crate) fn early_placements(documents: &[Value]) -> impl Iterator<Item = &Value> {
    let resolve_login = documents
        .iter()
        .any(|d| d["kind"] == "Agent" && d.get("from").is_some());
    placement_references(documents).filter(move |_| !resolve_login)
}

fn refuse_placement(
    t: &mut Transition,
    evidence: &Evidence,
    request: &Request,
    context: &Context,
    machine: &Value,
    args: Value,
) -> Result<Option<crate::explain::Rejection>> {
    let mut route = crate::explain::ids(request, args);
    route["deniedMachine"] = machine["name"].clone();
    end_request(t, evidence, &route, None, "refused", "CON-036", context)?;
    let diagnostic = crate::explain::diagnostic(&t.state, &route, context, "refused", "CON-036")?;
    t.reply = json!({"accepted":false,"reason":"refused","diagnostics":[diagnostic]});
    let mut rejection = crate::explain::Rejection::new("refused", "CON-036");
    rejection.placement = Some(Box::new(crate::placement::check(
        &t.state,
        &json!(request.sender),
        &json!(request.caller),
        &Value::Null,
        &machine["id"],
        &request.operation,
    )));
    Ok(Some(rejection))
}

fn denied_machine<'a>(state: &'a State, reference: &Value, request: &Request) -> Option<&'a Value> {
    let reference = reference
        .as_str()
        .map(|name| json!({"kind":"Machine","name":name}))
        .unwrap_or_else(|| reference.clone());
    let machine = crate::access::object(state, &reference)?;
    (machine["kind"] == "Machine"
        && machine.get("spec").is_none()
        && machine["state"] != "retired"
        && !state
            .objects
            .iter()
            .any(|path| permits(path, &request.sender, &machine["id"], &request.operation)))
    .then_some(machine)
}

/// ACC-054 / OPS-023: inspect the consumer independently of template or target validity.
/// Standalone consumers are standard arguments (OBJ-013), so no expansion is needed.
pub(crate) fn root_consumed(state: &crate::State, document: &Value, root: &Value) -> bool {
    document["kind"] == "Conduit"
        && crate::access::object(state, &document["consumer"])
            .is_some_and(|consumer| consumer["id"] == root["id"])
}

/// ACC-032 / ACC-054: authority is decided before catalog validity or allocation.
/// The scan uses the same held templates and input substitution as instantiation, but
/// publishes no object and consumes no boundary-supplied ID.
pub(crate) struct RegistrationRestriction {
    pub(crate) rule: &'static str,
    place: DocumentPlace,
}

impl RegistrationRestriction {
    pub(crate) fn location(&self) -> String {
        self.place.qualified("")
    }
}

impl Builder<'_> {
    fn reservation_candidates(
        &self,
        document: &Value,
        held: &Held,
        parent: Option<(&Value, &str, &str)>,
        place: DocumentPlace,
        candidates: &mut Vec<(Value, DocumentPlace)>,
        depth: usize,
    ) {
        if depth > 128 || document.get("from").is_none() {
            return;
        }
        let Some(kind) = document["kind"].as_str() else {
            return;
        };
        let Ok((template, h, _)) = self.template(&document["from"], kind, held, false) else {
            return;
        };
        let mut spec = template["spec"].clone();
        if !spec.is_object() {
            return;
        }
        implicit(&mut spec, kind);
        let definition = DocumentPlace {
            name: template["metadata"]["name"].as_str().unwrap_or("").into(),
            pointer: "/spec".into(),
        };
        let mut filled = spec.clone();
        // Invalid inputs cannot hide a restriction written directly in the template.
        // Input-filled operations are inspected only when substitution succeeds.
        if self
            .apply_inputs(document, &mut filled, &h, &place, &definition, parent)
            .is_ok()
        {
            spec = filled;
        }
        spec["kind"] = json!(kind);
        spec["name"] = document["metadata"]["name"].clone();
        spec["held"] = serde_json::to_value(&h).expect("held contexts serialize");
        for key in ["consumer", "target", "owner"] {
            if let Some(value) = document.get(key) {
                spec[key] = value.clone();
            }
        }
        if let Some((parent, _, _)) = parent {
            let reference = if parent["id"].is_string() {
                json!({"kind":parent["kind"],"id":parent["id"]})
            } else {
                json!({"kind":parent["kind"],"name":parent["name"]})
            };
            spec["consumer"] = reference;
        }
        candidates.push((spec.clone(), place));
        let (slot, family) = ("conduits", "Conduit");
        for (local, mut nested) in items(&spec, slot) {
            if !nested.is_object() {
                continue;
            }
            nested["kind"] = json!(family);
            self.reservation_candidates(
                &nested,
                &h,
                Some((&spec, slot, &local)),
                DocumentPlace {
                    name: definition.name.clone(),
                    pointer: format!("/{slot}/{}", crate::schemas::token(&local)),
                },
                candidates,
                depth + 1,
            );
        }
    }
}

fn reservation_object<'a>(objects: &'a [Value], reference: &Value) -> Option<&'a Value> {
    if reference.is_null() {
        return None;
    }
    if !crate::access::reference_fields(reference) {
        return None;
    }
    objects.iter().find(|object| {
        object.get("spec").is_none()
            && reference
                .get("kind")
                .is_none_or(|kind| object["kind"] == *kind)
            && (reference.get("id").is_some_and(|id| object["id"] == *id)
                || reference
                    .as_str()
                    .is_some_and(|name| object["id"] == name || object["name"] == name)
                || reference
                    .get("name")
                    .is_some_and(|name| object["name"] == *name))
    })
}

fn reserved_conduit(object: &Value, objects: &[Value], context: &Context) -> bool {
    if object["kind"] != "Conduit" {
        return false;
    }
    if reservation_object(objects, &object["consumer"])
        .is_some_and(|consumer| consumer["from"] == context.qualified("root"))
    {
        return false;
    }
    let Some(target) = reservation_object(objects, &object["target"]) else {
        return false;
    };
    // Read the target's contract scope without publishing its other operations:
    // an invalid control or configuration must not hide this refusal (OPS-023).
    let target = if let Some(held) = target.get("held") {
        let Ok(held) = serde_json::from_value::<Held>(held.clone()) else {
            return false;
        };
        let Some(ty) = target["type"].as_str() else {
            return false;
        };
        let Ok((scope, _, _)) = held.select(ty, "Type", &context.core_package) else {
            return false;
        };
        json!({"schema_environment":held.environment,"contract_scope":scope.scope})
    } else if target.get("schema_environment").is_some() {
        target.clone()
    } else {
        json!({"schema_environment":context.core_environment,"contract_scope":"core"})
    };
    let held = object
        .get("held")
        .and_then(|h| serde_json::from_value::<Held>(h.clone()).ok());
    crate::grants::entries(object).is_ok_and(|ops| {
        ops.into_iter().any(|entry| {
            let operation = entry.name;
            let qualified = if let Some(held) = &held {
                let Ok((_, _, qualified)) =
                    held.select(operation, "Operation", &context.core_package)
                else {
                    return false;
                };
                Some(qualified)
            } else {
                None
            };
            crate::schemas::operation(
                &target,
                qualified.as_deref().unwrap_or(operation),
                &context.core_package,
            )
            .is_ok_and(|(_, _, contract)| contract["spec"]["reservedToRoot"] == true)
        })
    })
}

fn registration_restriction(
    state: &State,
    project: Project,
    snapshots: Vec<Snapshot>,
    context: &Context,
    root_own: bool,
    replacement: Option<(&Value, &str)>,
) -> Option<RegistrationRestriction> {
    let builtin = context.builtin.as_ref()?;
    let (environment, indexes) = Catalog::diagnostic_context(builtin, &snapshots, &project);
    let h = Held {
        environment,
        indexes,
        contexts: json!({}),
        scope: "project".into(),
        object_inputs: BTreeMap::new(),
    };
    let evidence = Evidence {
        state_bytes: None,
        time: String::new(),
        ids: vec![],
        revisions: vec![],
        suffixes: vec![],
    };
    let b = Builder {
        context, evidence: &evidence, state: state.clone(), allocation: Allocation { evidence: &evidence, cursor: 0 },
        suffix: 0, objects: vec![], diagnostics: vec![], sources: BTreeMap::new(),
        templates: project.documents.iter().filter(|d| !packages::contract(d) && d.get("from").is_none())
            .map(|d| json!({"kind":d["kind"],"name":d["metadata"]["name"],"metadata":d["metadata"],"spec":d["spec"],"held":h})).collect(),
        reserved_names: BTreeSet::new(), snapshots, trusted: true, replacement_declaration: None,
        submitted_resources: BTreeMap::new(), defer_children: false,
    };
    let mut candidates = vec![];
    if let Some((parent, name)) = replacement {
        if parent["kind"] == "Pool" {
            return None;
        }
        let slot = "conduits";
        let mut document = parent[slot][name].clone();
        if !document.is_object() {
            return None;
        }
        document["kind"] = json!("Conduit");
        let held = serde_json::from_value(parent["held"].clone()).ok()?;
        b.reservation_candidates(
            &document,
            &held,
            Some((parent, slot, name)),
            DocumentPlace {
                name: parent["name"].as_str()?.into(),
                pointer: format!("/{slot}/{}", crate::schemas::token(name)),
            },
            &mut candidates,
            0,
        );
    } else {
        for document in &project.documents {
            let Some(name) = document["metadata"]["name"].as_str() else {
                continue;
            };
            b.reservation_candidates(
                document,
                &h,
                None,
                DocumentPlace {
                    name: name.into(),
                    pointer: String::new(),
                },
                &mut candidates,
                0,
            );
        }
    }
    let mut objects = state.objects.clone();
    objects.extend(candidates.iter().map(|(object, _)| object.clone()));
    // ACC-054 precedes ACC-032 even when another declaration would be refused too.
    if !root_own
        && let Some((_, place)) = candidates.iter().find(|(object, _)| {
            object["kind"] == "Conduit"
                && reservation_object(&objects, &object["consumer"])
                    .is_some_and(|consumer| consumer["from"] == context.qualified("root"))
        })
    {
        return Some(RegistrationRestriction {
            rule: "ACC-054",
            place: place.clone(),
        });
    }
    candidates
        .into_iter()
        .find(|(object, _)| reserved_conduit(object, &objects, context))
        .map(|(_, place)| RegistrationRestriction {
            rule: "ACC-032",
            place,
        })
}

pub(crate) fn reserved_submission(
    state: &State,
    documents: &[Value],
    manifest: Option<&Value>,
    snapshots: Vec<Snapshot>,
    context: &Context,
    root_own: bool,
) -> Option<RegistrationRestriction> {
    registration_restriction(
        state,
        Project {
            manifest: manifest.cloned(),
            documents: documents.to_vec(),
            directory: None,
        },
        snapshots,
        context,
        root_own,
        None,
    )
}

pub(crate) fn reserved_replacement(
    state: &State,
    arguments: &Value,
    context: &Context,
    root_own: bool,
) -> Option<RegistrationRestriction> {
    let parent = crate::access::object(state, &arguments["object"])?;
    let name = arguments["nested"].as_str()?;
    registration_restriction(
        state,
        Project {
            manifest: None,
            documents: vec![],
            directory: None,
        },
        packages::catalog_entries(state, state.preinstalled_snapshots.clone()),
        context,
        root_own,
        Some((parent, name)),
    )
}

fn refuse_reserved_registration(
    t: &mut Transition,
    evidence: &Evidence,
    request: &Request,
    documents: &[Value],
    context: &Context,
    restriction: RegistrationRestriction,
) -> Result<Option<crate::explain::Rejection>> {
    let rule = restriction.rule;
    t.decisions.push(decision(
        "refuse-reserved-conduit-registration",
        &[rule, "OPS-023"],
        &[],
        json!({}),
        vec![],
    ));
    let route = crate::explain::ids(request, json!({"documents":documents}));
    end_request(t, evidence, &route, None, "refused", rule, context)?;
    let mut diagnostic = crate::explain::diagnostic(&t.state, &route, context, "refused", rule)?;
    packages::object_location(
        &mut diagnostic,
        &restriction.place.name,
        &restriction.place.pointer,
    );
    t.reply = json!({"accepted":false,"reason":"refused","diagnostics":[diagnostic]});
    Ok(Some(crate::explain::Rejection::new("refused", rule)))
}

fn refuse_root_registration(
    t: &mut Transition,
    evidence: &Evidence,
    request: &Request,
    documents: &[Value],
    context: &Context,
) -> Result<Option<crate::explain::Rejection>> {
    t.decisions.push(decision(
        "refuse-root-consumer-registration",
        &["ACC-054", "OPS-023"],
        &[],
        json!({}),
        vec![],
    ));
    let route = crate::explain::ids(request, json!({"documents":documents}));
    end_request(t, evidence, &route, None, "refused", "ACC-054", context)?;
    let mut diagnostic =
        crate::explain::diagnostic(&t.state, &route, context, "refused", "ACC-054")?;
    if let Some(root) = t
        .state
        .objects
        .iter()
        .find(|o| o["from"] == context.qualified("root"))
        && let Some(name) = documents
            .iter()
            .find(|document| root_consumed(&t.state, document, root))
            .and_then(|document| document["metadata"]["name"].as_str())
    {
        packages::object_location(&mut diagnostic, name, "");
    }
    t.reply = json!({"accepted":false,"reason":"refused","diagnostics":[diagnostic]});
    Ok(Some(crate::explain::Rejection::new("refused", "ACC-054")))
}

fn diagnostic_documents(
    project: &Project,
    builtin: &Project,
    snapshots: &[Snapshot],
    state: &State,
    core: &str,
) -> Vec<Value> {
    let (environment, indexes) = Catalog::diagnostic_context(builtin, snapshots, project);
    let withhold_arguments = |object: &mut Value| {
        if let Some(arguments) = object.get_mut("arguments") {
            *arguments = json!(conduit_loader::secret::WITHHELD_VALUE);
        }
    };
    let redact_arguments = |object: &mut Value, kind: &str| {
        let Some(from) = object
            .get("from")
            .filter(|from| from.get("kind").is_none_or(|explicit| explicit == kind))
            .and_then(|from| from.as_str().or_else(|| from["name"].as_str()))
        else {
            withhold_arguments(object);
            return;
        };
        let local = from.strip_prefix('#').unwrap_or(from);
        let redact = |object: &mut Value,
                      template: &Value,
                      environment: &crate::schemas::Environment,
                      scope: &str| {
            for (name, input) in items(&template["spec"], "inputs") {
                if let Some(value) = object
                    .get_mut("arguments")
                    .and_then(|args| args.get_mut(&name))
                {
                    environment.withhold_values(
                        scope,
                        &input["schema"],
                        &input["schema"],
                        value,
                        core,
                    );
                }
            }
        };
        if from.contains('#') && !from.starts_with('#') {
            if let Ok((scope, name)) = packages::resolve_name(
                &environment,
                &indexes,
                "project",
                from,
                &format!("Template:{kind}"),
                core,
            ) {
                redact(object, &indexes[&scope][&name], &environment, &scope);
                return;
            }
        } else if let Some(template) = project.documents.iter().find(|template| {
            template["kind"] == kind
                && template["metadata"]["name"] == local
                && template.get("spec").is_some()
        }) {
            redact(object, template, &environment, "project");
            return;
        } else if let Some(template) = state.objects.iter().find(|template| {
            template["kind"] == kind && template["name"] == local && template.get("spec").is_some()
        }) && let Ok(held) = serde_json::from_value::<Held>(template["held"].clone())
        {
            redact(object, template, &held.environment, &held.scope);
            return;
        }
        withhold_arguments(object);
    };
    let mut documents = project.documents.clone();
    for document in &mut documents {
        environment.withhold_defaults("project", document, core);
        let kind = document["kind"].as_str().unwrap_or_default().to_owned();
        if document.get("from").is_some() {
            redact_arguments(document, &kind);
            continue;
        }
        let spec = &mut document["spec"];
        let config_type = spec["type"].as_str().and_then(|reference| {
            packages::resolve_name(&environment, &indexes, "project", reference, "Type", core).ok()
        });
        if let Some(config) = spec.get_mut("config") {
            if let Some((scope, name)) = config_type {
                let schema = &indexes[&scope][&name]["spec"]["schema"];
                environment.withhold_values(&scope, schema, schema, config, core);
            } else {
                *config = json!(conduit_loader::secret::WITHHELD_VALUE);
            }
        }
        if let Some(members) = spec.get_mut("conduits").and_then(Value::as_object_mut) {
            for object in members.values_mut() {
                redact_arguments(object, "Conduit");
            }
        }
        if let Some(requirements) = spec.get_mut("requirements").and_then(Value::as_object_mut) {
            for applied in requirements.values_mut() {
                if let Some(reference) = applied["requirement"].as_str()
                    && let Ok((scope, name)) = packages::resolve_name(
                        &environment,
                        &indexes,
                        "project",
                        reference,
                        "Requirement",
                        core,
                    )
                {
                    for (input, definition) in items(&indexes[&scope][&name]["spec"], "inputs") {
                        if let Some(value) = applied
                            .get_mut("arguments")
                            .and_then(|args| args.get_mut(&input))
                        {
                            let schema = &definition["schema"];
                            environment.withhold_values(&scope, schema, schema, value, core);
                        }
                    }
                }
            }
        }
    }
    documents
}

/// Resolve and stage a submission, also used for one-template replacement.
#[allow(clippy::too_many_arguments)]
pub(crate) fn prepare(
    t: &mut Transition,
    snapshots: Vec<Snapshot>,
    builtin: Project,
    mut project: Project,
    evidence: &Evidence,
    request: &Request,
    context: &Context,
) -> Result<Option<crate::explain::Rejection>> {
    let root = t
        .state
        .objects
        .iter()
        .find(|o| o["from"] == context.qualified("root"))
        .ok_or("root absent")?;
    let root_own = root["id"] == request.sender && root["id"] == request.caller;
    // ACC-057 / SEC-008: authority precedes validation, including replacement.
    if !root_own
        && let Some(subject) = restricted_submission(
            &t.state,
            &project.documents,
            project.manifest.as_ref(),
            &snapshots,
            context,
        )
    {
        t.decisions.push(decision(
            "refuse-agent-registration",
            &["ACC-057", "OPS-023"],
            &[],
            json!({}),
            vec![],
        ));
        let route = crate::explain::ids(request, json!({"documents":project.documents}));
        end_request(t, evidence, &route, None, "refused", "ACC-057", context)?;
        let mut diagnostic =
            crate::explain::diagnostic(&t.state, &route, context, "refused", "ACC-057")?;
        subject.locate(&mut diagnostic, &project.documents);
        t.reply = json!({"accepted":false,"reason":"refused","diagnostics":[diagnostic]});
        return Ok(Some(crate::explain::Rejection::new("refused", "ACC-057")));
    }
    // ACC-054 precedes every validation or conflict, even if catalog resolution fails.
    if !root_own
        && project
            .documents
            .iter()
            .any(|doc| root_consumed(&t.state, doc, root))
    {
        return refuse_root_registration(t, evidence, request, &project.documents, context);
    }
    if let Some(restriction) = reserved_submission(
        &t.state,
        &project.documents,
        project.manifest.as_ref(),
        snapshots.clone(),
        context,
        root_own,
    ) {
        return refuse_reserved_registration(
            t,
            evidence,
            request,
            &project.documents,
            context,
            restriction,
        );
    }
    // Preserve the submitted order for a refusal, even if other documents
    // cannot be expanded. Trial IDs and sorted positions are not evidence.
    let denied = placement_references(&project.documents)
        .find_map(|reference| denied_machine(&t.state, reference, request))
        .map(|machine| (machine.clone(), json!({"documents":project.documents})));
    let reject_invalid = |t: &mut Transition, diagnostics| {
        if let Some((machine, args)) = &denied {
            return refuse_placement(t, evidence, request, context, machine, args.clone());
        }
        reject(t, diagnostics, evidence, request, context)
    };
    // Canonical traversal fixes allocations, diagnostics and nested names independently of file order.
    project.documents.sort_by_key(|d| {
        (
            d["kind"].to_string(),
            d["metadata"]["name"].to_string(),
            d.to_string(),
        )
    });
    let mut diagnostics = vec![];
    let mut named = BTreeMap::<(String, String), usize>::new();
    let mut clashing_containers = BTreeMap::new();
    let mut display = None;
    for (index, doc) in project.documents.iter().enumerate() {
        if let Some(pointer) = crate::assignment::misplaced(doc) {
            let name = doc["metadata"]["name"].as_str().unwrap_or("Conduit");
            let mut problem = diagnostic(
                "CON-039",
                name,
                "CON-038 requires a standalone turn Conduit from an Interface to one Agent with an assignment name, positive safe integer turns and an absolute deadline",
                "error",
            );
            packages::object_location(&mut problem.diagnostic, name, &pointer);
            diagnostics.push(problem);
        }
        if packages::contract(doc) {
            continue;
        }
        if let (Some(kind), Some(name)) = (doc["kind"].as_str(), doc["metadata"]["name"].as_str()) {
            // FLEET-006: Pools and Fleets reserve these names and share one namespace.
            if ["Pool", "Fleet"].contains(&kind) && doc.get("from").is_some() {
                if ["management", "access", "core"].contains(&name) {
                    diagnostics.push(diagnostic(
                        "FLEET-006",
                        name,
                        "reserved Pool or Fleet object name",
                        "error",
                    ));
                } else if let Some(existing) = t.state.objects.iter().find(|o| {
                    o.get("spec").is_none()
                        && o["name"] == name
                        && ["Pool", "Fleet"].iter().any(|k| o["kind"] == *k)
                }) {
                    clashing_containers.insert((kind, name), &existing["id"]);
                    // The same-kind clash is diagnosed below under OBJ-002.
                    if existing["kind"] != kind {
                        diagnostics.push(diagnostic(
                            "OBJ-025",
                            name,
                            &format!(
                                "{kind}/{name} clashes with {}/{}",
                                existing["kind"], existing["name"]
                            ),
                            "error",
                        ));
                    }
                }
            }

            let key = (kind.to_owned(), name.to_owned());
            if let Some(previous) = named.insert(key, index) {
                let display = display.get_or_insert_with(|| {
                    diagnostic_documents(
                        &project,
                        &builtin,
                        &snapshots,
                        &t.state,
                        &context.core_package,
                    )
                });
                diagnostics.push(diagnostic(
                    "SUB-004",
                    name,
                    &format!(
                        "duplicate documents {} and {}",
                        display[previous], display[index]
                    ),
                    "error",
                ));
            }
            if let Some(existing) = t
                .state
                .objects
                .iter()
                .find(|o| o["kind"] == kind && o["name"] == name)
            {
                let display = display.get_or_insert_with(|| {
                    diagnostic_documents(
                        &project,
                        &builtin,
                        &snapshots,
                        &t.state,
                        &context.core_package,
                    )
                });
                diagnostics.push(diagnostic(
                    "OBJ-002",
                    name,
                    &format!(
                        "submitted object {} clashes with existing {}",
                        display[index], existing["id"]
                    ),
                    "error",
                ));
            }
        }
    }
    if diagnostics.iter().any(|d| d["ruleId"] == "SUB-004") {
        return reject_invalid(t, diagnostics);
    }
    let catalog = Catalog::new(builtin.clone(), snapshots.clone(), &context.core_package)?
        .with_installed_packages(&t.state.installed_packages);
    let resolution = catalog.resolve(&project)?;
    t.decisions.extend(resolution.decisions);
    if resolution.reply["accepted"] != true {
        diagnostics.extend(
            resolution.reply["diagnostics"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .map(ReportedFault::catalog)
                .collect::<Result<Vec<_>>>()?,
        );
        return reject_invalid(t, diagnostics);
    }
    diagnostics.extend(
        resolution.reply["diagnostics"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .map(ReportedFault::catalog)
            .collect::<Result<Vec<_>>>()?,
    );
    let mut indexes = BTreeMap::from([
        ("core".into(), packages::index(&builtin)),
        ("project".into(), packages::index(&project)),
    ]);
    for (i, s) in snapshots.iter().enumerate() {
        indexes.insert(format!("snapshot-{i}"), packages::index(&s.project));
    }
    let h = Held {
        environment: serde_json::from_value(resolution.reply["environment"].clone())
            .map_err(|e| e.to_string())?,
        indexes,
        contexts: resolution.reply["contexts"].clone(),
        scope: "project".into(),
        object_inputs: BTreeMap::new(),
    };
    let mut b = Builder {
        context,
        evidence,
        state: t.state.clone(),
        allocation: Allocation {
            evidence,
            cursor: 0,
        },
        suffix: 0,
        objects: vec![],
        diagnostics,
        sources: BTreeMap::new(),
        templates: vec![],
        reserved_names: named.keys().cloned().collect(),
        snapshots,
        trusted: false,
        replacement_declaration: None,
        submitted_resources: BTreeMap::new(),
        defer_children: false,
    };
    let before = b.diagnostics.len();
    for doc in &project.documents {
        if packages::contract(doc) || doc.get("from").is_some() {
            continue;
        }
        let kind = doc["kind"].as_str().ok_or("template family missing")?;
        let name = doc["metadata"]["name"]
            .as_str()
            .ok_or("template name missing")?;
        let mut spec = doc["spec"].clone();
        implicit(&mut spec, kind);
        let check = check_destinations(&spec, kind)
            .and_then(|()| implementations(&h, &spec, kind, &context.core_package));
        let implementations = match check {
            Ok(i) => i,
            Err(f) => {
                let mut d = diagnostic(f.rule, name, &f.text, "error");
                if let Some(FaultPointer::Configuration(pointer)) = f.pointer {
                    d = DocumentPlace {
                        name: name.into(),
                        pointer: "/spec".into(),
                    }
                    .locate(d, &pointer);
                }
                b.diagnostics.push(d);
                continue;
            }
        };
        let (id, revision) = b.allocate()?;
        let packages = h.package_list(&spec, kind, &implementations, &context.core_package)?;
        b.templates.push(json!({"kind":kind,"name":name,"id":id,"revision":revision,"metadata":doc["metadata"],"spec":spec,"resolved_implementations":implementations,"held":h,"packages":packages}));
    }
    // Do this before expanding objects so an instantiated template and an
    // unused one report the same authored location, once.
    let mut pending = Vec::new();
    for template in &b.templates {
        match check_declarations(&template["spec"], &h, &context.core_package, |from| {
            let (child, ch, _) = b.template(from, "Conduit", &h, false).ok()?;
            Some((child["spec"].clone(), ch))
        }) {
            Ok(holes) => pending.push(holes),
            Err(f) => {
                let name = template["name"].as_str().unwrap();
                let mut d = diagnostic(f.rule, name, &f.text, "error");
                if let Some(FaultPointer::Configuration(pointer)) = f.pointer {
                    d = DocumentPlace {
                        name: name.to_owned(),
                        pointer: "/spec".into(),
                    }
                    .locate(d, &pointer);
                    if f.rule == "TPL-103" {
                        related_locations(
                            &mut d,
                            duplicate_locations(template, &project, &pointer),
                        );
                    }
                }
                b.diagnostics.push(d);
            }
        }
    }
    if b.diagnostics.len() != before {
        return reject_invalid(t, b.diagnostics);
    }
    b.expand_project_objects(&project, &h)?;
    // Inherit the resolved implementation table from the actual selected template.
    for i in 0..b.objects.len() {
        let o = &b.objects[i];
        let held: Held = serde_json::from_value(o["held"].clone()).map_err(|e| e.to_string())?;
        let table = if o["kind"] == "Conduit" {
            Ok(json!({}))
        } else {
            implementations(&held, o, o["kind"].as_str().unwrap(), &context.core_package)
        };
        match table {
            Ok(table) => b.objects[i]["resolved_implementations"] = table,
            Err(f) => b.diagnostics.push(b.object_diagnostic(o, f)),
        }
        b.objects[i]["packages"] = held.package_list(
            &b.objects[i],
            b.objects[i]["kind"].as_str().unwrap(),
            &b.objects[i]["resolved_implementations"],
            &context.core_package,
        )?;
    }
    let all = b
        .state
        .objects
        .iter()
        .chain(&b.templates)
        .chain(&b.objects)
        .cloned()
        .collect::<Vec<_>>();
    // Templates may name future objects. Missing names are notes; an object
    // must resolve every such name when it is actually made (OBJ-008/009).
    let references = References {
        objects: &all,
        core: &context.core_package,
        unresolved: None,
        collected: None,
    };
    for (template, holes) in b.templates.iter().zip(&pending) {
        b.diagnostics
            .extend(template_diagnostics(&b, &references, template, &h, holes));
    }
    let mut resolved = vec![];
    for object in &b.objects {
        let mut source = object["id"].as_str().and_then(|id| b.sources.get_mut(id));
        if let Some(source) = &mut source {
            for origin in source.input_values.values_mut() {
                origin.bind_submitted_machine(&resolved);
            }
        }
        let mut guard_faults = vec![];
        match resolve_object(
            &b.state,
            object,
            &all,
            context,
            false,
            source.as_deref(),
            &mut guard_faults,
        ) {
            Ok(o) => resolved.push(o),
            Err(f) => b.diagnostics.push(b.object_diagnostic(object, f)),
        }
        for failure in guard_faults {
            b.diagnostics.push(b.object_diagnostic(object, failure));
        }
    }
    keep_nested_inputs(&mut b, &mut resolved, &references)?;
    // ACC-054 / OPS-023: expansion must not make authority depend on valid targets.
    if !root_own && b.objects.iter().any(|o| root_consumed(&b.state, o, root)) {
        return refuse_root_registration(t, evidence, request, &project.documents, context);
    }
    let mut all_resolved = b.state.objects.clone();
    all_resolved.extend(resolved.iter().cloned());
    for object in &resolved {
        if reserved_conduit(object, &all_resolved, context) {
            let source = object["id"].as_str().and_then(|id| b.sources.get(id));
            let place = source
                .and_then(|source| source.declaration.clone())
                .unwrap_or(DocumentPlace {
                    name: object["name"].as_str().unwrap_or("").into(),
                    pointer: String::new(),
                });
            return refuse_reserved_registration(
                t,
                evidence,
                request,
                &project.documents,
                context,
                RegistrationRestriction {
                    rule: "ACC-032",
                    place,
                },
            );
        }
    }

    for object in &resolved {
        let Some(place) = object["login_resource_place"].as_str() else {
            continue;
        };
        let Some(resource) = crate::login_resource::id(object)
            .and_then(|id| all_resolved.iter().find(|resource| &resource["id"] == id))
        else {
            b.diagnostics.push(
                b.object_diagnostic(
                    object,
                    fault(
                        "LGN-001",
                        format!("login place {place} does not resolve to a login Resource"),
                    )
                    .at_configuration(place),
                ),
            );
            continue;
        };
        if let Some(pool) = b.state.objects.iter().find(|pool| {
            &pool["id"] == crate::access::id(&resource["owner"])
                && pool["kind"] == "Pool"
                && pool["state"] != "retired"
        }) && !b
            .state
            .objects
            .iter()
            .any(|path| permits(path, &request.sender, &pool["id"], &request.operation))
        {
            let mut route = crate::explain::ids(request, json!({"documents":project.documents}));
            end_request(t, evidence, &route, None, "refused", "ACC-033", context)?;
            route["loginPool"] = pool["id"].clone();
            let diagnostic =
                crate::explain::diagnostic(&t.state, &route, context, "refused", "ACC-033")?;
            t.decisions.push(decision(
                "refuse-login-pool-authorization",
                &["ACC-033", "OPS-023"],
                &[],
                json!({}),
                vec![],
            ));
            t.reply = json!({"accepted":false,"reason":"refused","diagnostics":[diagnostic]});
            return Ok(Some(crate::explain::Rejection::new("refused", "ACC-033")));
        }
        if let Some(failure) =
            guard_login_fault(object, resource, context).map_err(|failure| failure.text)?
        {
            let authored = b
                .objects
                .iter()
                .find(|o| o["id"] == object["id"])
                .unwrap_or(object);
            b.diagnostics.push(b.object_diagnostic(authored, failure));
        }
        let expected = crate::sign_in::expected_account(resource, context)?;
        if resource["state"] == "retired"
            || !matches!(expected, crate::sign_in::ExpectedAccount::Set { .. })
        {
            let why = if resource["state"] == "retired" {
                "is retired"
            } else {
                "does not state signIn with a string expected account"
            };
            let label = crate::login_resource::label(resource);
            b.diagnostics.push(
                b.object_diagnostic(
                    object,
                    fault("LGN-001", format!("login place {place}: {label} {why}"))
                        .at_configuration(place),
                ),
            );
        }
    }
    if let Some((machine, args)) = denied {
        return refuse_placement(t, evidence, request, context, &machine, args);
    }
    if let Some(machine) = resolved
        .iter()
        .filter_map(|o| o.get("machine"))
        .find_map(|m| denied_machine(&t.state, m, request))
        .cloned()
    {
        return refuse_placement(
            t,
            evidence,
            request,
            context,
            &machine,
            json!({"documents":project.documents}),
        );
    }
    if b.diagnostics.iter().any(invalid_registration_fault) {
        return reject(t, b.diagnostics, evidence, request, context);
    }
    // The named management path cannot be swapped. For the implicit owner
    // and Machine legs, another open unrestricted path can supply the grant.
    let sender = json!(request.sender);
    let selected = t.state.objects.iter().find(|path| {
        path["id"] == request.conduit
            && crate::grants::restriction(path, &request.operation).is_some()
    });
    let blocked = selected.or_else(|| {
        resolved
            .iter()
            .filter_map(|o| o.get("owner"))
            .find_map(|reference| {
                let target = crate::access::object(&t.state, reference)?;
                crate::grants::blocked(&t.state, &sender, &target["id"], &request.operation)
            })
    });
    if let Some(path) = blocked {
        let mut route = crate::explain::ids(request, json!({"documents":project.documents}));
        route["conduit"] = path["id"].clone();
        route["restriction"] = crate::grants::restriction_names(path, &request.operation);
        let message = crate::explain::restricted_grant(Some(path), &request.operation);
        t.decisions.push(decision(
            "registration-restriction-unavailable",
            &["ACC-014"],
            &[],
            json!({"conduit":path["id"],"operation":request.operation}),
            vec![],
        ));
        end_request(t, evidence, &route, None, "unavailable", "ACC-014", context)?;
        t.reply = json!({"accepted":false,"reason":"unavailable","diagnostics":[{"ruleId":"ACC-014","level":"error","message":{"text":message}}]});
        return Ok(Some(crate::explain::Rejection::new(
            "unavailable",
            "ACC-014",
        )));
    }
    // FLEET-005 / CON-036 / IFC-014: defaults are open within registration, so a local-name
    // collision rejects the entire submission before publishing anything.
    for target in resolved
        .iter()
        .filter(|o| ["Pool", "Fleet", "Machine"].iter().any(|k| o["kind"] == *k))
    {
        if resolved.iter().any(|other| {
            other["id"] != target["id"]
                && other["name"] == target["name"]
                && matches!(other["kind"].as_str(), Some("Pool" | "Fleet" | "Machine"))
        }) {
            b.diagnostics.push(diagnostic(
                "IFC-014",
                target["name"].as_str().unwrap(),
                "root's default Conduits would share this local name",
                "error",
            ));
        }
        let clashing_container = clashing_containers
            .get(&(
                target["kind"].as_str().unwrap_or_default(),
                target["name"].as_str().unwrap_or_default(),
            ))
            .copied();
        if let Some(other) = all_resolved.iter().find(|o| {
            o["kind"] == "Conduit"
                && crate::access::id(&o["consumer"]) == &root["id"]
                && o["state"] != "closed"
                && o["state"] != "retired"
                && o["local_name"] == target["name"]
                // A conflicting container cannot open a second default.
                && !(o["provenance"]["cause"] == "default"
                    && clashing_container == Some(crate::access::id(&o["target"])))
        }) {
            let visible = b.state.objects.iter().any(|p| {
                permits(
                    p,
                    &request.sender,
                    &json!(request.target),
                    &context.qualified("inspect.v1"),
                )
            });
            let text = if visible || root_own {
                format!(
                    "default local name {} collides with Conduit {}",
                    target["name"], other["name"]
                )
            } else {
                format!("default local name {} is already in use", target["name"])
            };
            b.diagnostics.push(diagnostic(
                "IFC-014",
                target["name"].as_str().unwrap(),
                &text,
                "error",
            ));
        }
    }
    for path in resolved.iter().filter(|o| o["kind"] == "Conduit") {
        if path.get("assignment").is_some()
            && !crate::assignment::register(&mut b.state, path, &evidence.time)
        {
            b.diagnostics.push(b.object_diagnostic(path, fault("CON-039",
                "an assignment must have its own turn grant and cannot replace or refill an earlier assignment").at_argument("assignment")));
        }
        if let Some((rule, text)) = check_conduit(path, &all_resolved, context)? {
            b.diagnostics
                .push(b.object_diagnostic(path, fault(rule, text)));
        }
    }
    if b.diagnostics.iter().any(invalid_registration_fault) {
        return reject(t, b.diagnostics, evidence, request, context);
    }
    let mut matching_state = b.state.clone();
    matching_state.objects.extend(resolved.iter().cloned());
    for object in &resolved {
        if let Some(stone) = crate::inventory::matching(&matching_state, object) {
            let mut diagnostic =
                crate::inventory::diagnostic(&b.state, &json!(request.caller), stone, context);
            if let Some(name) = object["name"].as_str() {
                packages::object_location(&mut diagnostic, name, "");
            }
            b.diagnostics.push(ReportedFault {
                rule: "LIF-041".into(),
                diagnostic,
                prior_sort_key: None,
            });
        }
    }
    // Replace checks the original state after deciding whether the trial changes anything.
    let client_conflicts = if request.operation == context.qualified("replace.v1") {
        Vec::new()
    } else {
        crate::client_ids::submission_diagnostics(
            &b.state,
            &b.snapshots,
            project.manifest.as_ref(),
            &project.documents,
        )
    };
    if !client_conflicts.is_empty() {
        return reject_with_client_conflicts(
            t,
            b.diagnostics,
            client_conflicts,
            evidence,
            request,
            context,
        );
    }
    if b.diagnostics.iter().any(|d| d["level"] == "error") {
        return reject(t, b.diagnostics, evidence, request, context);
    }
    // Nothing has been published before this point. The caller receives only this commit.
    let mut registered = b
        .templates
        .iter()
        .chain(&resolved)
        .map(|o| {
            // object.v1 names the enclosing object, not the core's storage slot
            // (TPL-116). An ordinary object has no nested member.
            let mut result =
                json!({"kind":o["kind"],"name":o["name"],"id":o["id"],"revision":o["revision"]});
            if let Some(nested) = o.get("nested") {
                result["nested"] = json!({"object":nested["parent"],"name":nested["name"]});
            }
            result
        })
        .collect::<Vec<_>>();
    for snapshot in &b.snapshots {
        if snapshot.source == packages::SnapshotSource::PreinstalledSnapshot
            && !b.state.preinstalled_snapshots.contains(snapshot)
        {
            b.state.preinstalled_snapshots.push(snapshot.clone());
        }
    }
    b.state.objects.append(&mut b.templates);
    let placed: Vec<_> = resolved
        .iter()
        .filter_map(|o| {
            Some((
                o["id"].clone(),
                crate::access::id(o.get("machine")?).clone(),
            ))
        })
        .collect();
    for object in &mut resolved {
        crate::lifecycle::initial_run_condition(object, context, &b.allocation.evidence.time)?;
    }
    b.state.objects.extend(resolved);
    crate::access::keep_bound_targets(&mut b.state, context);
    let before_records = t.records.len();
    let before_decisions = t.decisions.len();
    for object in &registered {
        let record=b.allocation.record(&mut b.state,context,"object-change",json!({"target":object["id"],"caller":request.caller,"consumer":request.sender,"conduit":request.conduit,"operation":request.operation,"action":"registered","state":"registered"}))?;
        t.records.push(record);
    }
    // FLEET-005 / CON-036: allocate every default object and its records AFTER all authored
    // objects and records. Generated names use OBJ-003 and DL15, as other objects do.
    let targets = b
        .state
        .objects
        .iter()
        .filter(|o| {
            registered.iter().any(|r| r["id"] == o["id"])
                && ["Pool", "Fleet", "Machine"].iter().any(|k| o["kind"] == *k)
                && o.get("spec").is_none()
        })
        .cloned()
        .collect::<Vec<_>>();
    let authored_count = registered.len();
    for (i, target) in targets.iter().enumerate() {
        if target["kind"] == "Machine" {
            b.state.machine_reports.insert(
                target["id"].as_str().unwrap().into(),
                crate::machines::Report::registered(&evidence.time),
            );
        }
        let template_name = if target["kind"] == "Pool" {
            "root-pool"
        } else if target["kind"] == "Fleet" {
            "root-fleet"
        } else {
            "root-machine"
        };
        let template = context.template(template_name)?;
        let name = b.name("Conduit", template_name)?;
        let id = b.allocation.next(&mut b.state)?;
        let revision = evidence
            .revisions
            .get(authored_count + i)
            .ok_or("exhausted default revisions")?;
        let mut object = json!({"kind":"Conduit","name":name,"id":id,"revision":revision,
            "from":context.qualified(template_name),"state":"ready","config":{},
            "consumer":root["id"],"target":target["id"],"local_name":target["name"],
            "open":true,"provenance":{"cause":"default"}});
        crate::grants::install(&mut object, &template["spec"])?;
        b.state.objects.push(object);
        registered.push(json!({"kind":"Conduit","name":name,"id":id,"revision":revision}));
        for (action, previous, state) in [
            ("registered", Value::Null, "registered"),
            ("lifecycle-changed", json!("registered"), "ready"),
        ] {
            let record = b.allocation.record(&mut b.state, context, "object-change", json!({"target":id,
                "caller":request.caller,"consumer":request.sender,"conduit":request.conduit,"operation":request.operation,
                "cause":"default","action":action,"previous":previous,"state":state}))?;
            t.records.push(record);
        }
        t.decisions.push(decision(
            "open-root-default",
            &[
                if target["kind"] == "Machine" {
                    "CON-036"
                } else {
                    "FLEET-005"
                },
                "OBJ-003",
                "ACC-044",
                "CON-002",
                "REC-001",
                "REC-002",
                "REC-003",
            ],
            &["DL15"],
            json!({"target":target["id"]}),
            vec![id],
        ));
    }
    // The staged Machine and its actual open default now have their final
    // identities. No other transition can see them until every check passes.
    for (object, machine) in placed {
        let check = crate::placement::check(
            &b.state,
            &sender,
            &json!(request.caller),
            &object,
            &machine,
            &request.operation,
        );
        if let Some((reason, rule)) = check.failure {
            let target = crate::access::object_by_id(&b.state, &machine)
                .ok_or("resolved Machine missing")?
                .clone();
            t.records.truncate(before_records);
            t.decisions.truncate(before_decisions);
            let mut route = crate::explain::ids(request, json!({"documents":project.documents}));
            route["conduit"] = check.data["conduit"].clone();
            route["deniedMachine"] = target["name"].clone();
            let diagnostic = crate::explain::diagnostic(&t.state, &route, context, reason, rule)?;
            route.as_object_mut().unwrap().remove("deniedMachine");
            route["conduit"] = json!(request.conduit);
            end_request(t, evidence, &route, None, reason, rule, context)?;
            let mut a = Allocation {
                evidence,
                cursor: t.records.len() - before_records,
            };
            crate::placement::refusal(t, &mut a, context, &route, check.clone())?;
            t.reply = json!({"accepted":false,"reason":reason,"diagnostics":[diagnostic]});
            let mut rejected = crate::explain::Rejection::new(reason, rule);
            rejected.placement = Some(Box::new(check));
            return Ok(Some(rejected));
        }
        crate::placement::record(
            &mut b.state,
            &mut t.records,
            &mut b.allocation,
            context,
            check,
        )?;
    }
    t.state = b.state;
    t.decisions.push(decision(
        "register-project-atomically",
        &[
            "SUB-001",
            "SUB-002",
            "SUB-003",
            "SUB-006",
            "SUB-008",
            "OBJ-002",
            "OBJ-003",
            "OBJ-009",
            "OBJ-010",
            "OBJ-011",
            "OBJ-018",
            "OBJ-021",
            "TPL-102",
            "TPL-103",
            "TPL-104",
            "TPL-105",
            "TPL-106",
            "TPL-107",
            "TPL-108",
            "TPL-109",
            "TPL-110",
            "TPL-111",
            "TPL-112",
            "TPL-113",
            "TPL-114",
            "TPL-116",
            "TPL-117",
            "TPL-118",
            "TPL-119",
            "TPL-120",
            "TPL-123",
            "TPL-124",
            "TPL-125",
            "TPL-002",
            "TPL-003",
            "TPL-004",
            "TPL-005",
            "TPL-019",
            "NAM-009",
            "NAM-010",
            "MCH-001",
            "MCH-004",
            "MCH-023",
            "MCH-024",
            "OBJ-029",
            "POOL-001",
            "CON-002",
            "ACC-033",
            "REC-001",
            "REC-002",
            "REC-003",
            "POOL-004",
            "CON-017",
            "CON-021",
            "OBJ-008",
            "CTR-004",
            "OBJ-013",
            "CON-033",
            "SCH-009",
            "MCH-002",
            "PKG-007",
            "PRV-006",
            "IFC-012",
            "IFC-014",
            "ACC-054",
            "FLEET-001",
            "FLEET-006",
            "FLEET-002",
            "FLEET-003",
            "FLEET-004",
            "FLEET-005",
            "ACC-057",
        ],
        &["DL15"],
        json!({"objects":registered.len(),"generated_suffixes_consumed":b.suffix}),
        registered
            .iter()
            .filter_map(|o| o["id"].as_str().map(str::to_owned))
            .collect(),
    ));
    t.reply = json!({"accepted":true,"objects":registered,"diagnostics":b.diagnostics});
    Ok(None)
}
fn invalid_registration_fault(diagnostic: &ReportedFault) -> bool {
    diagnostic["level"] == "error"
        && !matches!(diagnostic.rule.as_str(), "OBJ-002" | "OBJ-025" | "LIF-041")
}

fn reject(
    t: &mut Transition,
    diagnostics: Vec<ReportedFault>,
    evidence: &Evidence,
    request: &Request,
    context: &Context,
) -> Result<Option<crate::explain::Rejection>> {
    reject_with_client_conflicts(t, diagnostics, Vec::new(), evidence, request, context)
}

fn reject_with_client_conflicts(
    t: &mut Transition,
    mut diagnostics: Vec<ReportedFault>,
    client_conflicts: Vec<Value>,
    evidence: &Evidence,
    request: &Request,
    context: &Context,
) -> Result<Option<crate::explain::Rejection>> {
    diagnostics.sort_by_key(|d| {
        d.prior_sort_key
            .clone()
            .unwrap_or_else(|| d.diagnostic.to_string())
    });
    diagnostics.dedup();
    let invalid = diagnostics.iter().any(invalid_registration_fault);
    if diagnostics.iter().any(|d| d.rule == "SEC-026") {
        let route = crate::explain::ids(request, json!({}));
        end_request(t, evidence, &route, None, "refused", "SEC-026", context)?;
        let diagnostic =
            crate::explain::diagnostic(&t.state, &route, context, "refused", "SEC-026")?;
        t.reply = json!({"accepted":false,"reason":"refused","diagnostics":[diagnostic]});
        return Ok(Some(crate::explain::Rejection::new("refused", "SEC-026")));
    }
    let reason = if invalid { "invalid" } else { "conflict" };
    let mut promises = diagnostics
        .iter()
        .map(|d| d.rule.as_str())
        .collect::<BTreeSet<_>>();
    if !client_conflicts.is_empty() {
        promises.insert("LGN-012");
    }
    promises.extend([
        "SUB-001",
        "SUB-003",
        "OPS-023",
        if invalid { "OBJ-023" } else { "OBJ-025" },
    ]);
    t.decisions.push(decision(
        "reject-registration",
        &promises.into_iter().collect::<Vec<_>>(),
        &[],
        json!({}),
        vec![],
    ));
    let rule = diagnostics
        .iter()
        .find(|d| d["level"] == "error" && (!invalid || invalid_registration_fault(d)))
        .map(|d| d.rule.as_str())
        .or_else(|| (!client_conflicts.is_empty()).then_some("LGN-012"))
        .ok_or("registration rejection lacks a deciding rule")?;
    end_request(
        t,
        evidence,
        &crate::explain::ids(request, json!({})),
        None,
        reason,
        rule,
        context,
    )?;
    let rejection = crate::explain::Rejection::new(reason, rule);
    let mut diagnostics = serde_json::to_value(diagnostics).map_err(|e| e.to_string())?;
    diagnostics.as_array_mut().unwrap().extend(client_conflicts);
    t.reply = json!({"accepted":false,"reason":reason,"diagnostics":diagnostics});
    Ok(Some(rejection))
}

/// OBJ-021: configuration references alone, through the held Type's schema.
pub(crate) fn config_references(
    object: &Value,
    all: &[Value],
    context: &Context,
) -> Result<BTreeSet<String>> {
    let collected = RefCell::new(BTreeSet::new());
    let refs = References {
        objects: all,
        core: &context.core_package,
        unresolved: None,
        collected: Some(&collected),
    };
    let published = publication_object(object, context)?;
    let (environment, scope, ty) = crate::schemas::operation(
        &published,
        object["type"].as_str().ok_or("missing Type")?,
        &context.core_package,
    )?;
    let type_held = Held {
        environment,
        scope,
        indexes: BTreeMap::new(),
        contexts: json!({}),
        object_inputs: BTreeMap::new(),
    };
    refs.schema(
        &type_held,
        &ty["spec"]["schema"],
        &ty["spec"]["schema"],
        &object["config"],
        false,
        0,
    )
    .map_err(|f| f.text)?;
    Ok(collected.into_inner())
}

/// OBJ-009 / LIF-021: collect references through the same governing schemas as resolution.
/// In particular, an author's ordinary kind/id configuration map is not a reference.
pub(crate) fn object_references(
    object: &Value,
    all: &[Value],
    context: &Context,
) -> Result<BTreeSet<String>> {
    let collected = RefCell::new(config_references(object, all, context)?);
    let refs = References {
        objects: all,
        core: &context.core_package,
        unresolved: None,
        collected: Some(&collected),
    };
    let inspect = |h: &Held, schema: &Value, value: &Value| -> Result<()> {
        refs.schema(h, schema, schema, value, false, 0)
            .map(|_| ())
            .map_err(|f| f.text)
    };
    if let Some(held) = object.get("held") {
        let h: Held = serde_json::from_value(held.clone()).map_err(|e| e.to_string())?;
        for input in h.object_inputs.values() {
            for pointer in list(input, "to") {
                if let Some(value) = object.pointer(&pointer) {
                    inspect(&h, &input["schema"], value)?;
                }
            }
        }
        for (_, applied) in items(object, "requirements") {
            let (rh, requirement, _) = h
                .select(
                    applied["requirement"]
                        .as_str()
                        .ok_or("missing Requirement")?,
                    "Requirement",
                    &context.core_package,
                )
                .map_err(|f| f.text)?;
            for (name, input) in items(&requirement["spec"], "inputs") {
                if let Some(value) = applied["arguments"].get(&name) {
                    inspect(&rh, &input["schema"], value)?;
                }
            }
        }
    }
    // These standard fields and nested targets are reference positions by definition,
    // independently of any author-defined configuration schema (OBJ-013, CON-001).
    for value in [object.get("machine"), object.get("runtime")]
        .into_iter()
        .flatten()
        .chain(items(object, "conduits").iter().map(|(_, c)| &c["target"]))
    {
        if let Some(id) = crate::access::id(value).as_str() {
            collected.borrow_mut().insert(id.to_owned());
        }
    }
    Ok(collected.into_inner())
}

/// Adapt frozen registration contexts to the schema publisher's view, without changing
/// the stored object or resolving its names against a newer submission.
pub(crate) fn publication_object(object: &Value, context: &Context) -> Result<Value> {
    let mut view = object.clone();
    if let Some(held) = object.get("held") {
        let h: Held = serde_json::from_value(held.clone()).map_err(|e| e.to_string())?;
        let (th, ty, _) = h
            .select(
                object["type"].as_str().ok_or("missing Type")?,
                "Type",
                &context.core_package,
            )
            .map_err(|f| f.text)?;
        view["schema_environment"] =
            serde_json::to_value(&h.environment).map_err(|e| e.to_string())?;
        view["contract_scope"] = json!(th.scope);
        view["template_scope"] = json!(h.scope);
        view["type_controls"] = json!(
            list(&ty["spec"], "controls")
                .iter()
                .map(|op| th
                    .select(op, "Operation", &context.core_package)
                    .map(|(_, _, q)| q)
                    .map_err(|f| f.text))
                .collect::<Result<Vec<_>>>()?
        );
        if object.get("controls").is_some() {
            let mut controls = json!({});
            for (op, narrowing) in items(object, "controls") {
                let (_, _, q) = h
                    .select(&op, "Operation", &context.core_package)
                    .map_err(|f| f.text)?;
                controls[&q] = narrowing;
            }
            view["controls"] = controls;
        }
    } else if object.get("schema_environment").is_none() {
        view["schema_environment"] =
            serde_json::to_value(&context.core_environment).map_err(|e| e.to_string())?;
        view["contract_scope"] = json!("core");
    }
    if object.get("held").is_none()
        && object["type"]
            .as_str()
            .is_some_and(|ty| ty.starts_with(&format!("{}#", context.core_package)))
    {
        let (_, _, ty) = crate::schemas::operation(
            &view,
            object["type"].as_str().unwrap(),
            &context.core_package,
        )?;
        for op in list(&ty["spec"], "requires") {
            if view["resolved_implementations"].get(&op).is_none() {
                view["resolved_implementations"][&op] = json!({"source":"controller"});
            }
        }
    }
    // MCH-023 / ACC-033. Machine reads are served by the controller, including
    // on the first-start Machine. Registration and setup use their usual targets.
    if object["kind"] == "Machine" && object.get("spec").is_none() {
        for name in ["inspect.v1", "list.v1"] {
            view["resolved_implementations"][context.qualified(name)] =
                json!({"source":"controller"});
        }
    }
    Ok(view)
}

pub(crate) fn requires_operation(
    object: &Value,
    operation: &str,
    context: &Context,
) -> Result<bool> {
    if object["resolved_implementations"].get(operation).is_none() {
        return Ok(false);
    }
    let held: Held = serde_json::from_value(object["held"].clone()).map_err(|e| e.to_string())?;
    let core = &context.core_package;
    let (type_scope, ty, _) = held
        .select(object["type"].as_str().ok_or("missing Type")?, "Type", core)
        .map_err(|fault| fault.text)?;
    Ok(list(&ty["spec"], "requires").iter().any(|reference| {
        type_scope
            .select(reference, "Operation", core)
            .is_ok_and(|(_, _, qualified)| qualified == operation)
    }))
}

fn check_conduit(
    path: &Value,
    all: &[Value],
    context: &Context,
) -> Result<Option<(&'static str, String)>> {
    let core = &context.core_package;
    let target = all
        .iter()
        .find(|o| o["id"] == *crate::access::id(&path["target"]))
        .ok_or("missing target")?;
    if path["protocol"] == "filesystem" {
        let consumer = all
            .iter()
            .find(|o| o["id"] == *crate::access::id(&path["consumer"]))
            .ok_or("missing consumer")?;
        let placement = |o: &Value| {
            all.iter()
                .find(|m| m["kind"] == "Machine" && m["id"] == *crate::access::id(&o["machine"]))
        };
        let (a, b) = (placement(consumer), placement(target));
        if a.is_none() || a.map(|m| &m["id"]) != b.map(|m| &m["id"]) {
            let name = |m: Option<&Value>| {
                m.and_then(|m| m["name"].as_str())
                    .unwrap_or("none")
                    .to_owned()
            };
            return Ok(Some((
                "PROTO-003",
                format!(
                    "Conduit {} requires one Machine for filesystem, consumer on {}, target on {}. Place the consumer and target on the same Machine",
                    path["name"],
                    name(a),
                    name(b)
                ),
            )));
        }
    }
    let bounds: Vec<_> = items(path, "requirements")
        .into_iter()
        .filter(|(_, r)| r["requirement"] == context.qualified("bound.v1"))
        .map(|(name, _)| name)
        .collect();
    if bounds.len() > 1 || !bounds.is_empty() && target["from"] != context.qualified("access") {
        return Ok(Some((
            "CON-028",
            format!(
                "Conduit {} applies bound.v1 in {}. It is permitted once and only to access.",
                path["name"],
                bounds.join(", ")
            ),
        )));
    }
    for (_, restriction) in items(path, "requirements") {
        if restriction["requirement"]
            .as_str()
            .is_some_and(|r| r.starts_with(&format!("{core}#")))
        {
            continue;
        }
        for op in crate::grants::mcp_operations(path)? {
            let supported = supports_filter(target, op, &restriction["requirement"], context)?;
            if !supported {
                return Ok(Some((
                    "CON-022",
                    format!("filter {} unsupported for {op}", restriction["requirement"]),
                )));
            }
        }
    }
    let local = |p: &Value| {
        p["nested"]["name"]
            .as_str()
            .or_else(|| p["local_name"].as_str())
            .or_else(|| p["name"].as_str())
            .unwrap_or("")
            .to_owned()
    };
    let names = |p: &Value| -> Result<Vec<String>> {
        let target = all
            .iter()
            .find(|o| o["id"] == *crate::access::id(&p["target"]))
            .ok_or("missing target")?;
        let target = publication_object(target, context)?;
        let mut names = Vec::new();
        for operation in crate::grants::mcp_operations(p)? {
            if crate::schemas::publication_omission(&target, operation, context)?.is_none()
                && let Some((_, export)) = operation.split_once('#')
            {
                names.push(format!("{}.{export}", local(p)));
            }
        }
        Ok(names)
    };
    let mut presented = BTreeSet::new();
    for name in names(path)? {
        if !presented.insert(name.clone()) {
            return Ok(Some((
                "IFC-014",
                format!(
                    "Conduit {} presents two operations as {name}. Put them on separate Conduits with distinct names",
                    path["name"]
                ),
            )));
        }
    }
    for other in all.iter().filter(|o| {
        o["kind"] == "Conduit"
            && o["state"] != "closed"
            && o["id"] != path["id"]
            && crate::access::id(&o["consumer"]) == crate::access::id(&path["consumer"])
    }) {
        // IFC-014: local names collide even when neither Conduit presents a tool.
        if local(path) == local(other) {
            return Ok(Some((
                "IFC-014",
                format!(
                    "local name {} collides with Conduit {} ({})",
                    local(path),
                    other["name"].as_str().unwrap_or(""),
                    other["id"].as_str().unwrap_or("")
                ),
            )));
        }
        if let Some(name) = names(other)?.into_iter().find(|n| presented.contains(n)) {
            return Ok(Some((
                "IFC-014",
                format!(
                    "tool name {name} collides with Conduit {} ({})",
                    other["name"].as_str().unwrap_or(""),
                    other["id"].as_str().unwrap_or("")
                ),
            )));
        }
    }
    Ok(None)
}

pub(crate) fn supports_filter(
    target: &Value,
    operation: &str,
    requirement: &Value,
    context: &Context,
) -> Result<bool> {
    let implementation = &target["resolved_implementations"][operation];
    if implementation["source"] == "controller" || implementation["item"]["plain"] == true {
        return Ok(false);
    }
    if let Some(held) = target.get("held") {
        let mut h: Held = serde_json::from_value(held.clone()).map_err(|e| e.to_string())?;
        h.scope = implementation["scope"]
            .as_str()
            .unwrap_or(&h.scope)
            .to_owned();
        Ok(list(&implementation["item"], "supports").iter().any(|r| {
            h.select(r, "Requirement", &context.core_package)
                .is_ok_and(|(_, _, q)| *requirement == q)
        }))
    } else {
        Ok(list(&implementation["item"], "supports")
            .iter()
            .any(|r| requirement == r))
    }
}

// Shared by initial registration and replacement: newly made holders also keep
// origins for their own nested objects, outside their declared definition.
fn keep_nested_inputs(
    b: &mut Builder<'_>,
    resolved: &mut [Value],
    references: &References<'_>,
) -> Result<()> {
    // The parent keeps the declaration used for a future nested replacement,
    // including default-filled arguments and references frozen to their IDs.
    for child in &b.objects {
        let Some(nested) = child.get("nested") else {
            continue;
        };
        let resolved_child = resolved.iter().find(|o| o["id"] == child["id"]).cloned();
        let Some(parent) = resolved.iter_mut().find(|o| o["id"] == nested["parent"]) else {
            continue;
        };
        let slot = nested["slot"].as_str().unwrap();
        let local = nested["name"].as_str().unwrap();
        parent[slot][local]
            .as_object_mut()
            .unwrap()
            .remove("values");
        let input_values = child["id"]
            .as_str()
            .and_then(|id| b.sources.get(id))
            .map(|source| &source.input_values);
        if resolved_child.is_none() && input_values.is_some_and(|origins| !origins.is_empty()) {
            continue;
        }
        if let Some(input_values) = input_values {
            let prefix = format!("/{slot}/{}", crate::schemas::token(local));
            for (at, source) in input_values {
                parent["_value_sources"][format!("{prefix}{at}")] = source.reference();
                parent["_value_origins"][format!("{prefix}{at}")] =
                    serde_json::to_value(source).map_err(|e| e.to_string())?;
            }
        }
        let child_held: Held =
            serde_json::from_value(child["held"].clone()).map_err(|e| e.to_string())?;
        for (name, value) in items(child, "_argument_values") {
            let schema = &child["_inputs"][&name]["schema"];
            match references.schema(&child_held, schema, schema, &value, true, 0) {
                Ok(value) => parent[slot][local]["arguments"][&name] = value,
                Err(f) => b.diagnostics.push(b.object_diagnostic(child, f)),
            }
        }
        if let Some(target) = child.get("target")
            && let Ok(value) = references.resolve(target, None, true)
        {
            parent[slot][local]["target"] = value;
        }
    }
    Ok(())
}

/// Reuse the registration resolver for an explicit nested replacement. The resolved
/// declaration is trusted stored data; actor submissions still reject authored IDs.
pub(crate) fn replacement(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    context: &Context,
    parent: &Value,
    name: &Value,
) -> Result<Value> {
    let slot = "conduits";
    let name = name.as_str().ok_or("replacement slot is not a name")?;
    let mut doc = parent[slot][name].clone();
    doc["kind"] = json!("Conduit");
    let held: Held = serde_json::from_value(parent["held"].clone()).map_err(|e| e.to_string())?;
    let mut b = Builder {
        context,
        evidence: a.evidence,
        state: t.state.clone(),
        allocation: Allocation {
            evidence: a.evidence,
            cursor: a.cursor,
        },
        suffix: 0,
        objects: vec![],
        diagnostics: vec![],
        sources: BTreeMap::new(),
        templates: vec![],
        reserved_names: BTreeSet::new(),
        snapshots: packages::catalog_entries(&t.state, t.state.preinstalled_snapshots.clone()),
        trusted: true,
        replacement_declaration: Some(DocumentPlace {
            name: parent["name"]
                .as_str()
                .ok_or("replacement holder has no name")?
                .into(),
            pointer: format!("/{slot}/{}", crate::schemas::token(name)),
        }),
        submitted_resources: BTreeMap::new(),
        defer_children: false,
    };
    b.expand(&doc, &held, Some((parent, slot, name)), 0)?;
    for object in &mut b.objects {
        let h: Held = serde_json::from_value(object["held"].clone()).map_err(|e| e.to_string())?;
        match implementations(
            &h,
            object,
            object["kind"].as_str().unwrap(),
            &context.core_package,
        ) {
            Ok(table) => object["resolved_implementations"] = table,
            Err(f) => return Ok(json!({"rule":f.rule,"message":f.text})),
        }
        object["packages"] = h.package_list(
            object,
            object["kind"].as_str().unwrap(),
            &object["resolved_implementations"],
            &context.core_package,
        )?;
    }
    if let Some(d) = b.diagnostics.first() {
        return Ok(
            json!({"rule":d.rule,"message":d["message"]["text"],"diagnostics":[d.diagnostic]}),
        );
    }
    let all: Vec<_> = b.state.objects.iter().chain(&b.objects).cloned().collect();
    let mut resolved = vec![];
    for object in &b.objects {
        let source = object["id"].as_str().and_then(|id| b.sources.get(id));
        let mut guard_faults = vec![];
        let result = resolve_object(
            &b.state,
            object,
            &all,
            context,
            true,
            source,
            &mut guard_faults,
        );
        for failure in guard_faults {
            b.diagnostics.push(b.object_diagnostic(object, failure));
        }
        match result {
            Ok(o) => resolved.push(o),
            Err(f) => {
                if !matches!(f.pointer, Some(FaultPointer::Authored(..))) {
                    return Ok(json!({"rule":f.rule,"message":f.text}));
                }
                let d = b.object_diagnostic(object, f);
                return Ok(
                    json!({"rule":d.rule,"message":d["message"]["text"],"diagnostics":[d.diagnostic]}),
                );
            }
        }
    }
    let references = References {
        objects: &all,
        core: &context.core_package,
        unresolved: None,
        collected: None,
    };
    keep_nested_inputs(&mut b, &mut resolved, &references)?;
    if let Some(d) = b.diagnostics.first() {
        return Ok(
            json!({"rule":d.rule,"message":d["message"]["text"],"diagnostics":[d.diagnostic]}),
        );
    }
    let all: Vec<_> = b.state.objects.iter().chain(&resolved).cloned().collect();
    for o in resolved.iter().filter(|o| o["kind"] == "Conduit") {
        if let Some((rule, message)) = check_conduit(o, &all, context)? {
            return Ok(json!({"rule":rule,"message":message}));
        }
    }
    let mut matching_state = b.state.clone();
    matching_state.objects.extend(resolved.iter().cloned());
    if let Some(stone) = resolved
        .iter()
        .find_map(|o| crate::inventory::matching(&matching_state, o))
    {
        return Ok(json!({"rule":"LIF-041","tombstone":stone}));
    }
    let object = resolved.first().ok_or("replacement produced no object")?;
    let result = json!({"object":{"kind":object["kind"],"name":object["name"],"id":object["id"],"revision":object["revision"]},"diagnostics":[]});
    let p = b
        .state
        .objects
        .iter_mut()
        .find(|o| o["id"] == parent["id"])
        .unwrap();
    p["slots"][slot][name] = json!({"kind":object["kind"],"id":object["id"]});
    for object in &mut resolved {
        crate::lifecycle::initial_run_condition(object, context, &b.allocation.evidence.time)?;
    }
    b.state.objects.extend(resolved);
    // ACC-053 / ACC-055: replacement bounds must survive removal of their targets.
    crate::access::keep_bound_targets(&mut b.state, context);
    a.cursor = b.allocation.cursor;
    t.state = b.state;
    Ok(result)
}

#[cfg(test)]
mod explanation_record_tests {
    use super::*;
    #[test]
    fn one_conduit_cannot_present_two_operations_under_one_tool_name() {
        let (mut state, c) = crate::explain::tests::fixture();
        let target = state
            .objects
            .iter_mut()
            .find(|o| o["id"] == "management")
            .unwrap();
        let scopes = &mut target["schema_environment"]["scopes"];
        scopes["core"]["manifest"]["example.org/second"] = json!("second");
        scopes["second"] = scopes["core"].clone();
        scopes["second"]["address"] = json!("example.org/second");
        let mut path = state
            .objects
            .iter()
            .find(|o| o["id"] == "root-management")
            .unwrap()
            .clone();
        path["operations"] = json!([c.qualified("list.v1"), "example.org/second#list.v1"]);
        let (rule, message) = check_conduit(&path, &state.objects, &c).unwrap().unwrap();
        assert_eq!(rule, "IFC-014");
        assert!(message.contains("management.list.v1"), "{message}");
        path["requirements"] = json!({"narrow":{"requirement":c.qualified("bound.v1")}});
        let (rule, message) = check_conduit(&path, &state.objects, &c).unwrap().unwrap();
        assert_eq!(rule, "CON-028");
        assert!(
            message.contains("narrow") && message.contains("root-management"),
            "{message}"
        );
    }

    #[test]
    fn registration_record_rule_is_independent_of_serialized_diagnostic() {
        let (state, c) = crate::explain::tests::fixture();
        let mut t = crate::explain::tests::transition(state);
        let mut fault = diagnostic("SCH-001", "submitted", "invalid schema", "error");
        fault.diagnostic.as_object_mut().unwrap().remove("ruleId");
        let request = Request {
            sender: "root".into(),
            caller: "root".into(),
            conduit: "root-management".into(),
            target: "management".into(),
            operation: c.qualified("register.v1"),
        };
        let rejection = reject(
            &mut t,
            vec![
                diagnostic("OBJ-002", "a-conflict", "existing name", "error"),
                fault,
            ],
            &crate::explain::tests::evidence(),
            &request,
            &c,
        )
        .unwrap();
        let rejection = rejection.unwrap();
        assert_eq!(rejection.reason, "invalid");
        assert_eq!(rejection.rule, "SCH-001");
        assert!(t.records.iter().all(|r| r["data"]["ruleId"] == "SCH-001"));
    }
}

#[cfg(test)]
#[path = "registration_value_replacement_tests.rs"]
mod value_replacement_tests;

#[test]
fn pool_inputs_may_only_write_config() {
    for destination in ["/machine", "/entries/one/machine", "/conduits/one/target"] {
        let spec = json!({"inputs":{"where":{"to":[destination],"default":"local"}}});
        assert_eq!(
            check_destinations(&spec, "Pool").unwrap_err().rule,
            "TPL-112"
        );
    }
}
