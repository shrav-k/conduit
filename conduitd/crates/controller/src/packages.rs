//! Resolving an immutable catalog of snapshots and packages installed from archive inputs.
use crate::{
    Decision, Result,
    archives::{ProgramFiles, program_files},
    decision,
    schemas::{Environment, Scope},
};
use fluent_uri::UriRef;
use semver::Version;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use url::Url;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Project {
    pub manifest: Option<Value>,
    pub documents: Vec<Value>,
    /// An absolute directory URL supplied by the boundary; never consulted as a filesystem.
    pub directory: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
    pub source: SnapshotSource,
    pub address: String,
    pub version: String,
    pub digest: String,
    pub project: Project,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SnapshotSource {
    PreinstalledSnapshot,
    InstalledArchive,
}

pub(crate) fn catalog_entries(state: &crate::State, snapshots: Vec<Snapshot>) -> Vec<Snapshot> {
    state
        .installed_packages
        .iter()
        .map(|p| p.package.clone())
        .chain(snapshots)
        .collect()
}

/// Owns copies. Installation publishes a new catalog entry atomically in the state.
#[derive(Clone, Debug)]
pub struct Catalog {
    builtin: Project,
    snapshots: Vec<Snapshot>,
    core_address: String,
    installed_programs: InstalledPrograms,
}

pub struct Resolution {
    pub reply: Value,
    pub decisions: Vec<Decision>,
}

pub fn contract(document: &Value) -> bool {
    ["Schema", "Type", "Operation", "Capability", "Requirement"]
        .iter()
        .any(|k| document["kind"] == *k)
}
/// SUB-008: only contracts and the original manifest; UTF-8 ordering before RFC 8785.
pub fn project_digest(project: &Project) -> Result<String> {
    let mut documents: Vec<_> = project
        .documents
        .iter()
        .filter(|d| contract(d))
        .cloned()
        .collect();
    documents.sort_by(|a, b| {
        (a["kind"].as_str(), a["metadata"]["name"].as_str())
            .cmp(&(b["kind"].as_str(), b["metadata"]["name"].as_str()))
    });
    let bytes = serde_json_canonicalizer::to_vec(
        &json!({"documents":documents,"manifest":project.manifest}),
    )
    .map_err(|e| e.to_string())?;
    Ok(bytes_digest(&bytes))
}
/// The digest of a contract document in the canonical form used by SUB-008.
pub fn document_digest(document: &Value) -> Result<String> {
    let bytes = serde_json_canonicalizer::to_vec(document).map_err(|e| e.to_string())?;
    Ok(bytes_digest(&bytes))
}

pub fn bytes_digest(bytes: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes))
}
pub(crate) fn version_equal(a: &str, b: &str) -> bool {
    match (Version::parse(a), Version::parse(b)) {
        (Ok(a), Ok(b)) => a.cmp_precedence(&b).is_eq(),
        _ => false,
    }
}
fn diag(rule: &str, text: impl Into<String>) -> Value {
    json!({"ruleId":rule,"level":"error","message":{"text":text.into()}})
}

fn display_address(address: &str) -> &str {
    if address.is_empty() {
        "submitted project"
    } else {
        address
    }
}

pub(crate) fn type_label(env: &Environment, ty: &str, show_version: bool) -> String {
    let (scope, name) = ty.split_once('#').expect("a scoped Type name");
    let owner = &env.scopes[scope];
    let address = display_address(&owner.address);
    if show_version && let Some(version) = &owner.version {
        return format!("{address}#{name} ({version})");
    }
    format!("{address}#{name}")
}

const UNUSED_PACKAGE_NOTE: &str = "unused satisfied package ";

/// Use the public wording once registration has accepted the submitted project.
pub(crate) fn format_submission_notes(diagnostics: &mut Value) {
    for diagnostic in diagnostics.as_array_mut().into_iter().flatten() {
        if diagnostic["ruleId"] == "NAM-008"
            && let Some(address) = diagnostic["message"]["text"]
                .as_str()
                .and_then(|text| text.strip_prefix("project: "))
                .and_then(|text| text.strip_prefix(UNUSED_PACKAGE_NOTE))
        {
            diagnostic["message"]["text"] =
                json!(format!("Unused package {address}; submission accepted."));
        }
    }
}

pub(crate) fn object_location(diagnostic: &mut Value, name: &str, pointer: &str) {
    let name = name.replace('~', "~0").replace('/', "~1");
    diagnostic["locations"] =
        json!([{"logicalLocations":[{"fullyQualifiedName":format!("/objects/{name}{pointer}")}]}]);
}

fn document_locations(diagnostics: &mut [Value], document: &Value, pointer: &str) {
    if let Some(name) = document["metadata"]["name"].as_str() {
        for diagnostic in diagnostics {
            if diagnostic.get("locations").is_some() {
                diagnostic["properties"]["document"] = json!(name);
            } else {
                object_location(diagnostic, name, pointer);
            }
        }
    }
}

fn items<'a>(value: &'a Value, key: &str) -> impl Iterator<Item = (&'a String, &'a Value)> {
    value
        .get(key)
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
}
fn strings<'a>(value: &'a Value, key: &str) -> impl Iterator<Item = &'a str> {
    value
        .get(key)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
}
/// CTR-002 and MAN-007. Only the defining package's marked Operation exports
/// are displayed at installation, independently of hints or implementation items.
pub(crate) fn destructive_operations(project: &Project) -> Vec<String> {
    let Some(manifest) = &project.manifest else {
        return vec![];
    };
    let exports: BTreeSet<_> = strings(manifest, "exports").collect();
    let address = manifest["address"].as_str().unwrap_or_default();
    project
        .documents
        .iter()
        .filter(|doc| doc["kind"] == "Operation" && doc["spec"]["destroysData"] == true)
        .filter_map(|doc| doc["metadata"]["name"].as_str())
        .filter(|name| exports.contains(name))
        .map(|name| format!("{address}#{name}"))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}
fn manifest(project: &Project) -> Value {
    project.manifest.clone().unwrap_or(json!({}))
}
pub(crate) fn index(project: &Project) -> BTreeMap<String, Value> {
    project
        .documents
        .iter()
        .filter_map(|d| {
            d["metadata"]["name"]
                .as_str()
                .map(|n| (n.into(), d.clone()))
        })
        .chain(
            items(&manifest(project), "implementations")
                .map(|(n, d)| (n.clone(), json!({"kind":"Implementation","spec":d}))),
        )
        .collect()
}

// Each part retains its reference scope and local-pointer root (SCH-015).
type DefaultParts = Vec<(String, Value, Value)>;

struct DefaultComparison<'a> {
    env: &'a Environment,
    core: &'a str,
    name: &'a str,
    diagnostics: Vec<Value>,
}
impl DefaultComparison<'_> {
    fn value(&mut self, before: Option<&Value>, after: Option<&Value>, at: &str) -> Result<()> {
        let change = match (before, after) {
            (None, Some(_)) => "added",
            (Some(_), None) => "removed",
            (Some(a), Some(b)) => {
                // SCH-007: JSON Schema equality, including nested numeric values.
                if conduit_loader::compile(&json!({"const":a}))
                    .map_err(|e| e.to_string())?
                    .is_valid(b)
                {
                    return Ok(());
                }
                "changed"
            }
            (None, None) => return Ok(()),
        };
        self.diagnostics.push(diag(
            "NAM-024",
            format!("contract {}: {change} default at {at}/default", self.name),
        ));
        Ok(())
    }
    fn resolved(&self, mut todo: DefaultParts) -> Result<DefaultParts> {
        let mut out = vec![];
        let mut seen = BTreeSet::new();
        while let Some((scope, root, mut schema)) = todo.pop() {
            let identity =
                serde_json::to_string(&(&scope, &root, &schema)).map_err(|e| e.to_string())?;
            if !seen.insert(identity) {
                continue;
            }
            if let Some(reference) = schema["$ref"].as_str() {
                let (target, sub) = self
                    .env
                    .schema_reference(&scope, &root, reference, self.core)?;
                let target_root = if reference == "#" || reference.starts_with("#/") {
                    root.clone()
                } else {
                    sub.clone()
                };
                todo.push((target, target_root, sub));
            }
            // Siblings still apply. Ref edges add no token to the use-site pointer;
            // erase the edge itself so equivalent reference spellings converge.
            if let Some(map) = schema.as_object_mut() {
                map.remove("$ref");
                if !map.is_empty() {
                    out.push((scope, root, schema));
                }
            }
        }
        Ok(out)
    }
    fn children(parts: DefaultParts) -> BTreeMap<String, DefaultParts> {
        let mut children: BTreeMap<String, DefaultParts> = BTreeMap::new();
        for (scope, root, schema) in parts {
            let mut add = |path: String, sub: &Value| {
                children
                    .entry(path)
                    .or_default()
                    .push((scope.clone(), root.clone(), sub.clone()));
            };
            // Schema positions only, never object data in const/enum/default.
            for key in [
                "properties",
                "$defs",
                "patternProperties",
                "dependentSchemas",
                "x-conduit-patterns",
            ] {
                for (name, sub) in items(&schema, key) {
                    add(
                        format!("/{key}/{}", name.replace('~', "~0").replace('/', "~1")),
                        sub,
                    );
                }
            }
            for key in [
                "additionalProperties",
                "items",
                "contains",
                "propertyNames",
                "not",
                "if",
                "then",
                "else",
            ] {
                if let Some(sub) = schema.get(key) {
                    add(format!("/{key}"), sub);
                }
            }
            for key in ["allOf", "anyOf", "oneOf", "prefixItems"] {
                if let Some(subs) = schema[key].as_array() {
                    for (i, sub) in subs.iter().enumerate() {
                        add(format!("/{key}/{i}"), sub);
                    }
                }
            }
        }
        children
    }
    fn schemas(
        &mut self,
        before: DefaultParts,
        after: DefaultParts,
        at: &str,
        seen: &BTreeSet<String>,
    ) -> Result<()> {
        let before = self.resolved(before)?;
        let after = self.resolved(after)?;
        let mut seen = seen.clone();
        // Compare pairs of resolved frontiers, not a fixed number of ref expansions.
        // A repeated pair at a deeper position has the same defaults and successors.
        // Keeping this per path still diagnoses distinct properties using one schema.
        let identity = serde_json::to_string(&(&before, &after)).map_err(|e| e.to_string())?;
        if !seen.insert(identity) {
            return Ok(());
        }
        self.value(
            before.iter().find_map(|(_, _, s)| s.get("default")),
            after.iter().find_map(|(_, _, s)| s.get("default")),
            at,
        )?;
        let mut before = Self::children(before);
        let mut after = Self::children(after);
        let paths: BTreeSet<_> = before.keys().chain(after.keys()).cloned().collect();
        for path in paths {
            self.schemas(
                before.remove(&path).unwrap_or_default(),
                after.remove(&path).unwrap_or_default(),
                &format!("{at}{path}"),
                &seen,
            )?;
        }
        Ok(())
    }
}

/// NAM-024/SCH-009: compare published defaults at resolved schema use sites.
/// The environment has already passed admission, including default conflicts.
pub(crate) fn release_default_diagnostics(
    env: &Environment,
    earlier: &str,
    later: &str,
    core: &str,
) -> Result<Vec<Value>> {
    let old = &env.scopes[earlier];
    let new = &env.scopes[later];
    let mut diagnostics = vec![];
    for name in old.exports.iter().flatten() {
        if !new.exports.iter().flatten().any(|n| n == name) {
            continue;
        }
        let (Some(a), Some(b)) = (old.contracts.get(name), new.contracts.get(name)) else {
            continue;
        };
        let mut comparison = DefaultComparison {
            env,
            core,
            name,
            diagnostics: vec![],
        };
        if a["kind"] == "Type" && b["kind"] == "Type" {
            let a = a["spec"]["schema"].clone();
            let b = b["spec"]["schema"].clone();
            comparison.schemas(
                vec![(earlier.into(), a.clone(), a)],
                vec![(later.into(), b.clone(), b)],
                "/spec/schema",
                &BTreeSet::new(),
            )?;
        }
        // NAM-024 also preserves published Requirement input defaults.
        if a["kind"] == "Requirement" && b["kind"] == "Requirement" {
            let inputs: BTreeSet<_> = items(&a["spec"], "inputs")
                .chain(items(&b["spec"], "inputs"))
                .map(|(name, _)| name)
                .collect();
            for input in inputs {
                comparison.value(
                    a["spec"]["inputs"][input].get("default"),
                    b["spec"]["inputs"][input].get("default"),
                    &format!(
                        "/spec/inputs/{}",
                        input.replace('~', "~0").replace('/', "~1")
                    ),
                )?;
            }
        }
        diagnostics.extend(comparison.diagnostics);
    }
    Ok(diagnostics)
}
impl Catalog {
    /// Construct only the name and schema context for a diagnostic that prints an input
    /// document. Duplicate names and bad pins still receive their ordinary verdicts.
    pub(crate) fn diagnostic_context(
        builtin: &Project,
        snapshots: &[Snapshot],
        project: &Project,
    ) -> (Environment, BTreeMap<String, BTreeMap<String, Value>>) {
        let projects = [
            ("core".to_owned(), builtin),
            ("project".to_owned(), project),
        ]
        .into_iter()
        .chain(
            snapshots
                .iter()
                .enumerate()
                .map(|(i, snapshot)| (format!("snapshot-{i}"), &snapshot.project)),
        );
        let mut scopes = BTreeMap::new();
        let mut indexes = BTreeMap::new();
        for (scope, project) in projects {
            let manifest = manifest(project);
            let own = index(project);
            let pins = items(&manifest, "packages")
                .filter_map(|(address, item)| {
                    Some((
                        address.clone(),
                        format!("snapshot-{}", Self::pin(snapshots, address, item).ok()?),
                    ))
                })
                .collect();
            let exports = (scope != "project")
                .then(|| strings(&manifest, "exports").map(str::to_owned).collect());
            scopes.insert(
                scope.clone(),
                Scope {
                    address: manifest["address"].as_str().unwrap_or("").into(),
                    version: manifest["version"].as_str().map(str::to_owned),
                    manifest: pins,
                    contracts: own
                        .iter()
                        .filter(|(_, d)| contract(d))
                        .map(|(name, d)| (name.clone(), d.clone()))
                        .collect(),
                    exports,
                },
            );
            indexes.insert(scope, own);
        }
        (Environment { scopes }, indexes)
    }

    pub fn new(builtin: Project, snapshots: Vec<Snapshot>, core: &str) -> Result<Self> {
        if manifest(&builtin)["address"] != core {
            return Err("built-in catalog address differs from names file".into());
        }
        let mut keys = BTreeSet::new();
        for s in &snapshots {
            if !s.digest.strip_prefix("sha256:").is_some_and(|h| {
                h.len() == 64
                    && h.bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            }) {
                return Err("invalid snapshot digest metadata".into());
            }
            let mut v =
                Version::parse(&s.version).map_err(|e| format!("invalid snapshot version: {e}"))?;
            v.build = semver::BuildMetadata::EMPTY;
            if !keys.insert((s.address.clone(), v)) {
                return Err("ambiguous snapshot release in catalog".into());
            }
        }
        Ok(Self {
            builtin,
            snapshots,
            core_address: core.into(),
            installed_programs: InstalledPrograms::new(),
        })
    }
    fn pin(
        snapshots: &[Snapshot],
        address: &str,
        item: &Value,
    ) -> std::result::Result<usize, (&'static str, String)> {
        let Some((i, s)) = snapshots.iter().enumerate().find(|(_, s)| {
            s.address == address
                && version_equal(&s.version, item["version"].as_str().unwrap_or(""))
        }) else {
            let rule = if snapshots.iter().any(|s| s.address == address) {
                "PKG-003"
            } else {
                "PKG-006"
            };
            return Err((
                rule,
                format!(
                    "{address}: requested version {}, digest {}; no matching installed snapshot",
                    item["version"], item["digest"]
                ),
            ));
        };
        if s.digest != item["digest"] {
            return Err((
                "PKG-021",
                format!(
                    "{address}: requested digest {}; installed {}",
                    item["digest"], s.digest
                ),
            ));
        }
        Ok(i)
    }
    /// Include missing programs, even in older state where they were recorded as single.
    pub(crate) fn with_installed_packages(
        mut self,
        installed: &[crate::archives::InstalledPackage],
    ) -> Self {
        for (i, snapshot) in self.snapshots.iter().enumerate() {
            let Some(package) = installed.iter().find(|p| p.package == *snapshot) else {
                continue;
            };
            let Some(manifest) = &snapshot.project.manifest else {
                continue;
            };
            for (item, implementation) in items(manifest, "implementations") {
                if let Some(path) = implementation["command"][0]
                    .as_str()
                    .filter(|path| relative_program(path))
                {
                    self.installed_programs.insert(
                        (format!("snapshot-{i}"), item.clone()),
                        program_files(&package.files, path),
                    );
                }
            }
        }
        self
    }

    pub fn resolve(&self, project: &Project) -> Result<Resolution> {
        self.resolve_at(project, "project")
    }

    pub(crate) fn resolve_at(&self, project: &Project, location_scope: &str) -> Result<Resolution> {
        let core = self.core_address.as_str();
        let mut diagnostics = vec![];
        let mut decisions = vec![];
        let mut projects = BTreeMap::from([
            ("core".to_owned(), &self.builtin),
            ("project".to_owned(), project),
        ]);
        for (i, s) in self.snapshots.iter().enumerate() {
            let m = manifest(&s.project);
            if s.address == core {
                diagnostics.push(diag(
                    "NAM-021",
                    format!("snapshot cannot replace built-in {core}"),
                ));
            }
            if m["address"] != s.address
                || !version_equal(m["version"].as_str().unwrap_or(""), &s.version)
            {
                diagnostics.push(diag(
                    "PKG-017",
                    format!(
                        "snapshot {}/{} disagrees with its manifest address/version",
                        s.address, s.version
                    ),
                ));
            }
            for d in &s.project.documents {
                if d.get("from").is_some() {
                    diagnostics.push(diag(
                        "MAN-011",
                        format!(
                            "snapshot {} holds object {}",
                            s.address, d["metadata"]["name"]
                        ),
                    ));
                }
            }
            projects.insert(format!("snapshot-{i}"), &s.project);
        }
        let m = manifest(project);
        let has_items = items(&m, "implementations").next().is_some();
        if (project.documents.iter().any(contract) || has_items) && m.get("address").is_none() {
            diagnostics.push(diag(
                "MAN-015",
                "submitted contracts/implementations need a manifest address",
            ));
        }
        if m["address"] == core {
            diagnostics.push(diag(
                "NAM-021",
                format!("submitted project cannot claim {core}"),
            ));
        }
        if self.snapshots.iter().any(|s| m["address"] == s.address) {
            diagnostics.push(diag(
                "MAN-016",
                format!(
                    "project address {} belongs to an installed snapshot",
                    m["address"]
                ),
            ));
        }
        let mut environments = BTreeMap::new();
        let mut expanded = BTreeMap::new();
        let mut indexes = BTreeMap::new();
        for (scope, p) in &projects {
            let m = manifest(p);
            let scope_label = display_address(m["address"].as_str().unwrap_or_default());
            let own = index(p);
            let mut seen = BTreeSet::new();
            for d in &p.documents {
                if let Some(n) = d["metadata"]["name"].as_str()
                    && (!seen.insert(n) || m["implementations"].get(n).is_some())
                {
                    let mut diagnostic = diag(
                        "NAM-027",
                        format!("{scope_label}: duplicate document/implementation name {n}"),
                    );
                    if scope == location_scope {
                        object_location(&mut diagnostic, n, "");
                    }
                    diagnostics.push(diagnostic);
                }
            }
            let mut exports = BTreeSet::new();
            for name in strings(&m, "exports") {
                if !exports.insert(name) {
                    diagnostics.push(diag(
                        "PKG-012",
                        format!("{scope_label}: repeated export {name}"),
                    ));
                }
                if !p.documents.iter().any(|d| d["metadata"]["name"] == name) {
                    diagnostics.push(diag(
                        "MAN-007",
                        format!("{scope_label}: export {name} names no document"),
                    ));
                }
            }
            let mut pins = BTreeMap::new();
            for (address, item) in items(&m, "packages") {
                if address == core {
                    diagnostics.push(diag(
                        "NAM-021",
                        format!("{scope_label}: manifest lists built-in {core}"),
                    ));
                    continue;
                }
                match Self::pin(&self.snapshots, address, item) {
                    Ok(i) => {
                        pins.insert(address.clone(), format!("snapshot-{i}"));
                    }
                    Err((rule, why)) => {
                        diagnostics.push(diag(rule, format!("{scope_label}: {why}")));
                        if rule != "PKG-006" {
                            diagnostics.push(diag(
                                if scope == "project" {
                                    "PKG-006"
                                } else {
                                    "PKG-028"
                                },
                                format!("{scope_label}: unsatisfied package {address}"),
                            ));
                        }
                    }
                }
            }
            let runtime = expand_manifest(p, &mut diagnostics)?;
            expanded.insert(scope.clone(), runtime);
            environments.insert(
                scope.clone(),
                Scope {
                    address: m["address"].as_str().unwrap_or("").into(),
                    version: m["version"].as_str().map(str::to_owned),
                    manifest: pins,
                    contracts: own
                        .iter()
                        .filter(|(_, d)| contract(d))
                        .map(|(k, v)| (k.clone(), v.clone()))
                        .collect(),
                    exports: if scope == "project" {
                        None
                    } else {
                        Some(exports.into_iter().map(str::to_owned).collect())
                    },
                },
            );
            indexes.insert(scope.clone(), own);
        }
        // Pin failures stop before resolving; no fallback, fetching, or partially exposed context.
        if !diagnostics.is_empty() {
            return Ok(rejected(diagnostics));
        }
        let env = Environment {
            scopes: environments,
        };
        let mut references = vec![];
        let mut used = BTreeMap::<String, BTreeSet<String>>::new();
        for (scope, p) in &projects {
            let scope_label = display_address(&env.scopes[scope].address);
            // The built-in package is trusted, supplied separately, and keeps its own provenance.
            if scope == "core" {
                continue;
            }
            let mut selections = vec![];
            for d in &p.documents {
                let mut document_selections = vec![];
                selections_document(d, scope != "project", &mut document_selections)?;
                selections.extend(
                    document_selections
                        .into_iter()
                        .map(|selection| (Some(d), selection)),
                );
            }
            let mut implementation_selections = vec![];
            for (_, item) in items(&manifest(p), "implementations") {
                selections_spec(item, &mut implementation_selections);
            }
            selections.extend(
                implementation_selections
                    .into_iter()
                    .map(|selection| (None, selection)),
            );
            for (document, (reference, kind)) in selections {
                match resolve_name(&env, &indexes, scope, &reference, &kind, core) {
                    Ok((target, name)) => {
                        let address = &env.scopes[&target].address;
                        if target != *scope {
                            used.entry(scope.clone())
                                .or_default()
                                .insert(address.clone());
                        }
                        references.push(json!({"scope":scope,"reference":reference,"target_scope":target,"name":name,"kind":indexes[&target][&name]["kind"]}));
                    }
                    Err((rule, why)) => {
                        let before = diagnostics.len();
                        diagnostics.push(diag(rule, format!("{scope_label}: {why}")));
                        if rule == "PKG-018" {
                            diagnostics.push(diag(
                                "NAM-028",
                                format!("{scope_label}: unresolved export {reference}"),
                            ));
                        }
                        if scope == location_scope
                            && let Some(document) = document
                        {
                            let pointer = if document["from"] == reference {
                                "/from"
                            } else if kind == "Type" && document["spec"]["type"] == reference {
                                "/spec/type"
                            } else if document["kind"] == "Conduit" && kind == "Operation" {
                                "/spec/operations"
                            } else {
                                ""
                            };
                            document_locations(&mut diagnostics[before..], document, pointer);
                        }
                    }
                }
            }
        }
        if !diagnostics.is_empty() {
            return Ok(rejected(diagnostics));
        }
        // Check every schema before a default, binding or grant can use a
        // sibling document's schema, regardless of the order of submission.
        for (scope, project) in &projects {
            if scope == "core" {
                continue;
            }
            for document in &project.documents {
                if let Some(mut fault) = env.cycle_fault(scope, document, core) {
                    if scope == location_scope {
                        document_locations(std::slice::from_mut(&mut fault), document, "");
                    }
                    diagnostics.push(fault);
                }
            }
        }
        if !diagnostics.is_empty() {
            return Ok(rejected(diagnostics));
        }
        check_items(
            &env,
            &indexes,
            &projects,
            core,
            location_scope,
            &mut diagnostics,
        );
        // The cycle pre-pass above covered this same set of documents.
        let mut schemas = env
            .admission(
                projects
                    .iter()
                    .filter(|(scope, _)| scope.as_str() != "core")
                    .flat_map(|(scope, p)| p.documents.iter().map(move |d| (scope.as_str(), d))),
                core,
                true,
            )?
            .into_iter();
        for (scope, p) in &projects {
            let scope_label = display_address(&env.scopes[scope].address);
            if scope == "core" {
                continue;
            }
            let mut grants = crate::registration::package_grants(&env, &indexes, scope, core);
            for d in &p.documents {
                let before = diagnostics.len();
                // FLEET-001: only the core package defines this family's template and Type.
                if (d["kind"] == "Fleet" && d.get("from").is_none())
                    || (d["kind"] == "Type" && d["spec"]["family"] == "Fleet")
                {
                    diagnostics.push(diag(
                        "FLEET-001",
                        format!(
                            "{scope_label}: {} is a non-core Fleet template or Type",
                            d["metadata"]["name"]
                        ),
                    ));
                }
                if d["kind"] == "Operation" {
                    diagnostics.extend(overlapping_changes(scope_label, d));
                }
                if d["kind"] == "Type" {
                    let offers = strings(&d["spec"], "offers")
                        .map(|reference| {
                            resolve_name(&env, &indexes, scope, reference, "Capability", core)
                                .map(|resolved| (reference, resolved))
                                .map_err(|(_, why)| why)
                        })
                        .collect::<Result<Vec<_>>>()?;
                    diagnostics.extend(secret_type_faults(scope_label, d, &offers));
                    diagnostics.extend(guard_type_faults(&env, &indexes, scope, d, core));
                    let package_source = offers
                        .iter()
                        .any(|(_, (scope, name))| scope == "core" && name == "package-source.v1");
                    let name = &d["metadata"]["name"];
                    let sign_in = &d["spec"]["signIn"];
                    let account = sign_in["modelAccount"].as_str();
                    if let Some(account) = account
                        && let Err(cause) = binding_parts(
                            &env,
                            vec![BindingPart {
                                scope: scope.clone(),
                                root: d["spec"]["schema"].clone(),
                                schema: d["spec"]["schema"].clone(),
                                secret: false,
                                resource: false,
                                schema_path: String::new(),
                            }],
                            &pointer_tokens(account),
                            core,
                            true,
                        )
                    {
                        diagnostics.push(diag(
                            "LGN-001",
                            format!("{scope_label}: Type {name} signIn account {account}: {cause}"),
                        ));
                    }
                    for text in sign_in_login_faults(&sign_in["logins"]) {
                        diagnostics.push(diag(
                            "LGN-001",
                            format!("{scope_label}: Type {name} signIn: {text}"),
                        ));
                    }
                    let login = d["spec"]["login"]["place"].as_str();
                    if let Some(place) = login
                        && let Err(cause) = binding_parts_at(
                            &env,
                            vec![BindingPart {
                                scope: scope.clone(),
                                root: d["spec"]["schema"].clone(),
                                schema: d["spec"]["schema"].clone(),
                                secret: false,
                                resource: false,
                                schema_path: String::new(),
                            }],
                            &pointer_tokens(place),
                            core,
                            BindingMode::Login,
                            "",
                        )
                    {
                        diagnostics.push(diag(
                            "LGN-001",
                            format!("{scope_label}: Type {name} login place {place}: {cause}"),
                        ));
                    }
                    for control in strings(&d["spec"], "controls") {
                        let (target, control_name) =
                            resolve_name(&env, &indexes, scope, control, "Operation", core)
                                .map_err(|(_, why)| why)?;
                        let spec = &indexes[&target][&control_name]["spec"];
                        if let Some(cause) = listed_control_faults(spec) {
                            diagnostics.push(diag(
                                "CTR-006",
                                format!(
                                    "{scope_label}: Type {name} lists control {control}: {cause}"
                                ),
                            ));
                        }
                        if package_source && changes_schemes(spec) {
                            diagnostics.push(diag(
                                "PRV-016",
                                format!("{scope_label}: package-source Type {name} lists control {control} that changes /schemes"),
                            ));
                        }
                        if let Some(account) = account
                            && let Some(cause) = login_place_control_fault(control, spec, account)
                        {
                            diagnostics.push(diag(
                                "LGN-001",
                                format!(
                                    "{scope_label}: Type {name} signIn account {account}: {cause}"
                                ),
                            ));
                        }
                        if let Some(place) = login
                            && let Some(cause) = login_place_control_fault(control, spec, place)
                        {
                            diagnostics.push(diag(
                                "LGN-001",
                                format!("{scope_label}: Type {name} login place {place}: {cause}"),
                            ));
                        }
                    }
                }
                if scope != "project"
                    && (d["kind"] == "Conduit" || d["spec"].get("conduits").is_some())
                    && d.get("from").is_none()
                    && let Some((rule, text, pointer)) =
                        grants(d["kind"].as_str().unwrap_or(""), &d["spec"])
                {
                    let name = d["metadata"]["name"].as_str().unwrap_or("");
                    let mut diagnostic = diag(
                        rule,
                        format!(
                            "{scope}: {} {name}: {text}",
                            d["kind"].as_str().unwrap_or("")
                        ),
                    );
                    object_location(&mut diagnostic, name, &pointer);
                    diagnostics.push(diagnostic);
                }
                diagnostics.extend(
                    schemas
                        .next()
                        .expect("one schema check per non-core document"),
                );
                if scope == location_scope {
                    document_locations(&mut diagnostics[before..], d, "");
                }
            }
            for (address, _) in items(&manifest(p), "packages") {
                if !used.get(scope).is_some_and(|u| u.contains(address)) {
                    let mut d = diag(
                        "NAM-008",
                        format!("{scope}: {UNUSED_PACKAGE_NOTE}{address}"),
                    );
                    d["level"] = json!("note");
                    diagnostics.push(d);
                }
            }
        }
        if diagnostics.iter().any(|d| d["level"] == "error") {
            return Ok(rejected(diagnostics));
        }
        let program_platforms = check_type_machines(
            &env,
            &indexes,
            &projects,
            &self.installed_programs,
            core,
            &mut diagnostics,
        );
        if diagnostics.iter().any(|d| d["level"] == "error") {
            return Ok(rejected(diagnostics));
        }
        let digest = project_digest(project)?;
        let mut contexts = BTreeMap::new();
        for (scope, p) in &projects {
            let m = manifest(p);
            let relative_programs: Vec<_> = items(&m, "implementations")
                .filter_map(|(name, item)| {
                    item["command"][0]
                        .as_str()
                        .filter(|s| s.contains('/') && !s.starts_with('/'))
                        .map(|_| name.clone())
                })
                .collect();
            let mut held = json!({"packages":m.get("packages").cloned().unwrap_or(json!({})),"implementations":expanded[scope].get("implementations").cloned().unwrap_or(json!({})),"relative_programs":relative_programs});
            let pairs: BTreeMap<_, _> = program_platforms
                .iter()
                .filter(|((owner, _), _)| owner == scope)
                .map(|((_, name), pairs)| (name, pairs))
                .collect();
            held["program_platforms"] = json!(pairs);
            if scope != "core" {
                held["destructiveOperations"] = json!(destructive_operations(p));
            }
            for key in ["address", "version"] {
                if let Some(v) = m.get(key) {
                    held[key] = v.clone();
                }
            }
            if scope == "project" {
                held["digest"] = json!(digest);
            } else if let Some(i) = scope.strip_prefix("snapshot-") {
                let package = &self.snapshots[i.parse::<usize>().map_err(|e| e.to_string())?];
                held["digest"] = json!(package.digest);
                held["source"] = json!(package.source);
            }
            contexts.insert(scope.clone(), held);
        }
        // Installation and submission use the same held selection as registration.
        for (scope, project) in &projects {
            for doc in &project.documents {
                let spec = &doc["spec"];
                let ty = if doc["kind"] == "Type" {
                    doc
                } else if doc["kind"] == "Resource"
                    && doc.get("from").is_none()
                    && let Some(r) = spec["type"].as_str()
                    && let Ok((s, n)) = resolve_name(&env, &indexes, scope, r, "Type", core)
                {
                    &indexes[&s][&n]
                } else {
                    continue;
                };
                if !strings(&ty["spec"], "offers").any(|cap| cap == format!("{core}#secret.v1")) {
                    continue;
                }
                let defaults =
                    json!({"type":format!("#{}",ty["metadata"]["name"].as_str().unwrap())});
                let selected = if doc["kind"] == "Type" {
                    &defaults
                } else {
                    spec
                };
                if let Some(why) = crate::registration::secret_selection_fault(
                    &env, &indexes, &contexts, scope, selected, core,
                ) {
                    let name = ty["metadata"]["name"].as_str().unwrap();
                    diagnostics.push(diag("SEC-005",format!("{}: secret store Type {name}: {why}. Select a program implementing both secret operations",display_address(&env.scopes[scope].address))));
                }
            }
        }
        if diagnostics.iter().any(|d| d["level"] == "error") {
            return Ok(rejected(diagnostics));
        }
        decisions.push(decision(
            "resolve-snapshot-context",
            &[
                "PKG-006", "PKG-003", "PKG-021", "PKG-017", "PKG-018", "PKG-012", "MAN-011",
                "MAN-007", "MAN-015", "MAN-016", "NAM-007", "NAM-008", "NAM-014", "NAM-018",
                "NAM-020", "NAM-021", "NAM-022", "NAM-027", "NAM-028", "SCH-015", "SUB-010",
            ],
            &[],
            json!({"sources":self.snapshots.iter().map(|s| &s.source).collect::<Vec<_>>()}),
            vec![],
        ));
        decisions.push(decision(
            "digest-submitted-project",
            &["SUB-008"],
            &[],
            json!({"digest":digest}),
            vec![],
        ));
        decisions.push(decision(
            "check-implementation-context",
            &[
                "PKG-019", "PKG-020", "MAN-010", "MAN-013", "MAN-017", "MAN-018", "NAM-022",
                "TPL-004", "SEC-005", "CTR-016", "CTR-017", "CTR-018", "CTR-019", "PKG-033",
            ],
            &[],
            json!({}),
            vec![],
        ));
        Ok(Resolution {
            reply: json!({"accepted":true,"diagnostics":diagnostics,"digest":digest,"environment":env,"references":references,"expanded_manifest":expanded["project"],"contexts":contexts,"source":if self.snapshots.iter().any(|s| s.source == SnapshotSource::InstalledArchive) {"package-catalog"} else {"preinstalled-snapshot"}}),
            decisions,
        })
    }
}
fn rejected(diagnostics: Vec<Value>) -> Resolution {
    let rules: BTreeSet<_> = diagnostics
        .iter()
        .filter_map(|d| d["ruleId"].as_str())
        .collect();
    let d = decision(
        "reject-project-context",
        &rules.into_iter().collect::<Vec<_>>(),
        &[],
        json!({}),
        vec![],
    );
    Resolution {
        reply: json!({"accepted":false,"reason":"invalid","diagnostics":diagnostics}),
        decisions: vec![d],
    }
}
pub(crate) fn relative_program(program: &str) -> bool {
    program.contains('/') && !program.starts_with('/')
}

const RUNNING_KINDS: [&str; 4] = ["computer", "container-host", "vm", "sandbox"];
const MACHINE_KINDS: [&str; 6] = [
    "computer",
    "container-host",
    "vm",
    "sandbox",
    "printer",
    "cloud",
];

fn unique_list(value: &Value, accepts: impl Fn(&str) -> bool) -> bool {
    let Some(values) = value.as_array().filter(|v| !v.is_empty()) else {
        return false;
    };
    let mut seen = BTreeSet::new();
    values
        .iter()
        .all(|v| v.as_str().is_some_and(|s| accepts(s) && seen.insert(s)))
}

fn machine_shape_fault(spec: &Value) -> Option<(&'static str, &str, &'static str)> {
    let family = spec["family"].as_str().unwrap_or("");
    if family == "Machine" {
        let kind = spec["kind"].as_str().unwrap_or("");
        if !MACHINE_KINDS.contains(&kind) {
            return Some((
                "CTR-019",
                "kind",
                "unrecognized Machine kind; use computer, container-host, vm, sandbox, printer or cloud",
            ));
        }
        if let Some(key) = spec.as_object().and_then(|m| {
            m.keys().find(|k| {
                !["family", "kind", "platforms", "isolation", "schema"].contains(&k.as_str())
            })
        }) {
            return Some((
                "CTR-019",
                key,
                "this key is not allowed on a Machine Type; remove it",
            ));
        }
        if RUNNING_KINDS.contains(&kind) {
            if !unique_list(&spec["platforms"], recognized_platform) {
                return Some((
                    "CTR-019",
                    "platforms",
                    "a running Machine kind needs a non-empty list of distinct recognized os/arch pairs; supply platforms in that form",
                ));
            }
            let isolation = spec["isolation"].as_str();
            if kind == "computer" {
                if isolation != Some("none") {
                    return Some((
                        "CTR-019",
                        "isolation",
                        "a computer requires isolation: none",
                    ));
                }
            } else if !matches!(isolation, Some("container" | "vm")) {
                return Some(("CTR-019", "isolation", "set isolation to container or vm"));
            }
        } else if spec.get("platforms").is_some() || spec.get("isolation").is_some() {
            return Some((
                "CTR-019",
                if spec.get("platforms").is_some() {
                    "platforms"
                } else {
                    "isolation"
                },
                "printer and cloud Types state neither platforms nor isolation; remove the key",
            ));
        }
    } else {
        if ["Agent", "Resource"].contains(&family) {
            let machine = &spec["machine"];
            if machine != "none" {
                if machine.as_object().is_none_or(|m| {
                    m.keys()
                        .any(|k| !["kinds", "platforms"].contains(&k.as_str()))
                }) || !unique_list(&machine["kinds"], |s| MACHINE_KINDS.contains(&s))
                {
                    return Some((
                        "CTR-017",
                        "machine",
                        "machine must be none or a map with a non-empty list of distinct Machine kinds and optional platforms; state machine in that form",
                    ));
                }
                if machine.get("platforms").is_some()
                    && (!unique_list(&machine["platforms"], recognized_platform)
                        || !strings(machine, "kinds").any(|s| RUNNING_KINDS.contains(&s)))
                {
                    return Some((
                        "CTR-017",
                        "machine.platforms",
                        "platforms must be a non-empty list of distinct recognized os/arch pairs and require a kind that runs Instances; supply those pairs or remove platforms",
                    ));
                }
            }
        } else if spec.get("machine").is_some() {
            return Some((
                "CTR-017",
                "machine",
                "only Agent and Resource Types state machine; remove the key",
            ));
        }
        if let Some(key) = ["kind", "platforms", "isolation"]
            .into_iter()
            .find(|k| spec.get(k).is_some())
        {
            return Some((
                "CTR-019",
                key,
                "this key belongs only to a Machine Type; remove it",
            ));
        }
    }
    if let Some(protocols) = spec.get("protocols")
        && (family != "Resource"
            || protocols.as_object().is_none_or(|m| {
                m.is_empty()
                    || m.iter().any(|(k, v)| {
                        !["mcp", "filesystem", "git", "http"].contains(&k.as_str())
                            || v.as_object().is_none_or(|facts| !facts.is_empty())
                    })
            }))
    {
        return Some((
            "CTR-018",
            "protocols",
            "only a Resource Type may state protocols, as a non-empty map of mcp, filesystem, git or http to empty fact objects; use that form or remove the key",
        ));
    }
    None
}

// Retain absence separately from the listed pairs, and keep the selecting Type's name.
type ProgramPlatforms = BTreeMap<(String, String), BTreeMap<String, Option<BTreeSet<String>>>>;
type InstalledPrograms = BTreeMap<(String, String), ProgramFiles>;

fn check_type_machines(
    env: &Environment,
    indexes: &BTreeMap<String, BTreeMap<String, Value>>,
    projects: &BTreeMap<String, &Project>,
    installed_programs: &InstalledPrograms,
    core: &str,
    diagnostics: &mut Vec<Value>,
) -> ProgramPlatforms {
    let mut program_platforms = ProgramPlatforms::new();
    for (scope, project) in projects {
        for ty in project.documents.iter().filter(|d| d["kind"] == "Type") {
            let spec = &ty["spec"];
            let name = ty["metadata"]["name"].as_str().unwrap_or("unknown");
            let address = display_address(&env.scopes[scope].address);
            let mut refuse = |rule, key: &str, why: String| {
                let mut d = diag(
                    rule,
                    format!("{address}: Type {name} {key}: {why} ({rule})"),
                );
                let pointer = if let Some(member) = key.strip_prefix("machine.") {
                    format!("machine/{}", member.replace('.', "/"))
                } else {
                    key.replace('~', "~0").replace('/', "~1")
                };
                object_location(&mut d, name, &format!("/spec/{pointer}"));
                diagnostics.push(d);
            };
            if let Some((rule, key, why)) = machine_shape_fault(spec) {
                let value = match key {
                    "machine.platforms" => spec["machine"]["platforms"].clone(),
                    _ => spec.get(key).cloned().unwrap_or(Value::Null),
                };
                let detail = if spec["family"] == "Machine" {
                    let kind = spec["kind"].as_str().unwrap_or("unspecified");
                    let supplied = spec
                        .get(key)
                        .map_or_else(|| "missing".into(), Value::to_string);
                    format!("{supplied} for kind {kind}: {why}")
                } else {
                    format!("{value}: {why}")
                };
                refuse(rule, key, detail);
                continue;
            }
            let offers: Vec<_> = strings(spec, "offers")
                .filter_map(|r| resolve_name(env, indexes, scope, r, "Capability", core).ok())
                .collect();
            let provider = |(s, n): &(String, String)| {
                s == "core"
                    && [
                        "runtime-provider.v1",
                        "machine-provider.v1",
                        "package-source.v1",
                        "secret.v1",
                    ]
                    .contains(&n.as_str())
            };
            let providers = offers.iter().filter(|p| provider(p)).count();
            let has = |name: &str| offers.iter().any(|(s, n)| s == "core" && n == name);
            let v2 = strings(spec, "requires").any(|s| s == format!("{core}#run.v2"));
            if providers > 1 {
                refuse(
                    "CTR-016",
                    "offers",
                    "more than one provider capability; offer exactly one".into(),
                );
            }
            if providers > 0 && spec["family"] != "Resource" {
                refuse(
                    "CTR-016",
                    "family",
                    "a provider capability needs family Resource; declare the Type a Resource"
                        .into(),
                );
            }
            if v2 && !has("runtime-provider.v1") {
                refuse(
                    "CTR-016",
                    "requires",
                    "run.v2 without runtime-provider.v1; require run.v2 only beside runtime-provider.v1".into(),
                );
            }
            if has("package-source.v1") {
                let schema = &spec["schema"];
                let schemes = &schema["properties"]["schemes"];
                if !strings(schema, "required").any(|s| s == "schemes")
                    || schemes["type"] != "array"
                    || schemes["minItems"].as_u64().unwrap_or_default() < 1
                    || schemes["items"]["type"] != "string"
                {
                    refuse(
                        "PRV-016",
                        "schema",
                        "require schemes as a nonempty list of URI schemes".into(),
                    );
                }
            }
            if providers > 0 && spec.get("protocols").is_some() {
                refuse(
                    "CTR-016",
                    "protocols",
                    "a provider Type states no protocols".into(),
                );
            } else if providers == 0
                && spec["family"] == "Resource"
                && !offers.is_empty()
                && spec["protocols"].get("mcp").is_none()
            {
                refuse(
                    "CTR-018",
                    "protocols",
                    "a Resource offering a non-provider capability must state protocols including mcp".into(),
                );
            }
            let mut variants = vec![None];
            for (ts, p) in projects {
                for template in &p.documents {
                    if template.get("from").is_none()
                        && !contract(template)
                        && template["spec"]["type"].as_str().is_some_and(|r| {
                            resolve_name(env, indexes, ts, r, "Type", core)
                                .is_ok_and(|(s, n)| s == *scope && n == name)
                        })
                    {
                        variants.push(Some((ts.as_str(), &template["spec"])));
                    }
                }
            }
            for template in variants {
                let mut selections = BTreeMap::new();
                for (source, value) in std::iter::once((scope.as_str(), spec)).chain(template) {
                    for (operation, item) in items(value, "implementation") {
                        if let Ok(operation) =
                            resolve_name(env, indexes, source, operation, "Operation", core)
                        {
                            selections.insert(operation, (source, item));
                        }
                    }
                }
                for ((s, n), (source, selection)) in &selections {
                    if s != "core" || !provider_operation(n) {
                        continue;
                    }
                    let valid = selection
                        .as_str()
                        .and_then(|r| {
                            resolve_name(env, indexes, source, r, "Implementation", core).ok()
                        })
                        .is_some_and(|(is, iname)| {
                            let item = &indexes[&is][&iname]["spec"];
                            strings(item, "implements").any(|op| op == format!("{core}#{n}"))
                                && item["plain"] != true
                        });
                    if !valid || (n == "run.v2" && !v2) {
                        refuse(
                            "CTR-016",
                            "implementation",
                            format!("select an item implementing {n} under its provider contract"),
                        );
                    }
                }
                let programs: BTreeMap<_, _> = selections
                    .values()
                    .filter_map(|(source, item)| {
                        let (s, n) = resolve_name(
                            env,
                            indexes,
                            source,
                            item.as_str()?,
                            "Implementation",
                            core,
                        )
                        .ok()?;
                        let item = &indexes[&s][&n]["spec"];
                        (item.get("command").is_some() || item.get("package").is_some())
                            .then_some(((s, n), item))
                    })
                    .collect();
                // A host list is transport evidence, never a scalar process input.
                for ((s, n), item) in &programs {
                    for (protocol, key) in [
                        ("filesystem", "path"),
                        ("git", "repository"),
                        ("http", "hostnames"),
                    ] {
                        let pointer = format!("/{key}");
                        let supplied = if protocol == "http" {
                            item["protocols"]["http"]["hostnames"] == pointer
                        } else {
                            ["environment", "packageArguments"]
                                .iter()
                                .any(|map| items(item, map).any(|(_, v)| v == &pointer))
                        };
                        if spec["protocols"].get(protocol).is_some() && !supplied {
                            let binding = if protocol == "http" {
                                "protocols.http.hostnames"
                            } else {
                                "environment or packageArguments"
                            };
                            refuse(
                                "CTR-018",
                                "protocols",
                                format!(
                                    "{}#{n} does not bind {pointer} for {protocol}. Bind {pointer} in {binding}",
                                    display_address(&env.scopes[s].address)
                                ),
                            );
                        }
                    }
                }
                if programs.is_empty() {
                    continue;
                }
                let selected = programs
                    .keys()
                    .map(|(s, n)| format!("{}#{n}", display_address(&env.scopes[s].address)))
                    .collect::<Vec<_>>()
                    .join(", ");
                if spec["machine"] == "none" {
                    refuse(
                        "CTR-017",
                        "machine",
                        format!(
                            "states `machine: none` but selects programs {selected}; state `machine` as a map, or select no program (TPL-019)"
                        ),
                    );
                    continue;
                }
                let linux = strings(&spec["machine"], "platforms").any(|p| p.starts_with("linux/"));
                for kind in strings(&spec["machine"], "kinds").filter(|k| RUNNING_KINDS.contains(k))
                {
                    let served = programs.values().any(|item| {
                        let oci = item["package"]["registryType"] == "oci";
                        match kind {
                            "computer" => !oci,
                            "container-host" | "vm" => oci || linux,
                            _ => false,
                        }
                    });
                    if !served {
                        let remedy = match kind {
                            "computer" => {
                                "select a `command` item or a non-`oci` `package` item, or drop the kind"
                            }
                            "container-host" | "vm" => {
                                "list a `linux` pair, select an `oci` item, or drop the kind"
                            }
                            _ => "no item serves this kind in this version; drop the kind",
                        };
                        refuse(
                            "PKG-033",
                            "machine.kinds",
                            format!("kind {kind} is served by none of items {selected}; {remedy}"),
                        );
                    }
                }
                for (key, implementation) in programs {
                    let platforms = spec["machine"].get("platforms");
                    if let Some(form) = installed_programs.get(&key) {
                        let item =
                            format!("{}#{}", display_address(&env.scopes[&key.0].address), key.1);
                        let path = implementation["command"][0]
                            .as_str()
                            .expect("relative command");
                        match form {
                            ProgramFiles::Missing if platforms.is_some() => refuse(
                                "MAN-013",
                                "machine.platforms",
                                format!(
                                    "item {item} has no regular file at {path} and no per-platform program; select another item, or install a release of its package that supplies one program or a program for each Type platform"
                                ),
                            ),
                            ProgramFiles::PerPlatform { .. } if platforms.is_none() => {
                                refuse(
                                    "MAN-013",
                                    "machine.platforms",
                                    format!(
                                        "per-platform item {item} requires listed platforms; list machine.platforms or select an item with one program at {path}"
                                    ),
                                );
                            }
                            ProgramFiles::PerPlatform { executable } => {
                                for pair in strings(&spec["machine"], "platforms") {
                                    if !executable.contains(pair) {
                                        refuse(
                                            "MAN-013",
                                            "machine.platforms",
                                            format!(
                                                "item {item}, Type platform {pair}: platforms/{pair}/{path} is missing or not executable by its owner; select a supported pair or supply a regular file at that path that its owner can execute"
                                            ),
                                        );
                                    }
                                }
                            }
                            ProgramFiles::Missing | ProgramFiles::Single => {}
                        }
                    }
                    // Scope identifies the release. Different releases may declare the same Type.
                    program_platforms.entry(key).or_default().insert(
                        format!("{scope}#{name}"),
                        platforms.map(|_| {
                            strings(&spec["machine"], "platforms")
                                .map(str::to_owned)
                                .collect()
                        }),
                    );
                }
            }
        }
    }
    for ((scope, item), types) in &program_platforms {
        if types.values().any(Option::is_some) && types.values().any(Option::is_none) {
            diagnostics.push(diag("MAN-010", format!(
                "{}: item {item} is selected by Types {} that differ in whether they list machine.platforms; make their platform declarations consistent (MAN-010)",
                display_address(&env.scopes[scope].address), types.keys().map(|ty| type_label(env, ty, true)).collect::<Vec<_>>().join(", ")
            )));
        }
    }
    program_platforms
}

pub(crate) fn recognized_platform(pair: &str) -> bool {
    let Some((os, arch)) = pair.split_once('/') else {
        return false;
    };
    // CTR-017, CTR-019 and MCH-021 use the component values from Go's platform list
    // (`go tool dist list`). Membership of each component is independent.
    matches!(
        os,
        "aix"
            | "android"
            | "darwin"
            | "dragonfly"
            | "freebsd"
            | "illumos"
            | "ios"
            | "js"
            | "linux"
            | "netbsd"
            | "openbsd"
            | "plan9"
            | "solaris"
            | "wasip1"
            | "windows"
    ) && matches!(
        arch,
        "386"
            | "amd64"
            | "arm"
            | "arm64"
            | "loong64"
            | "mips"
            | "mips64"
            | "mips64le"
            | "mipsle"
            | "ppc64"
            | "ppc64le"
            | "riscv64"
            | "s390x"
            | "wasm"
    )
}

fn expand_manifest(p: &Project, diagnostics: &mut Vec<Value>) -> Result<Value> {
    let mut m = manifest(p);
    let base = p
        .directory
        .as_ref()
        .map(|s| UriRef::parse(s.as_str()).map_err(|e| e.to_string()))
        .transpose()?;
    if let Some(base) = &base
        && (base.scheme().is_none_or(|s| s.as_str() != "file")
            || !base.path().as_str().ends_with('/')
            || !base.path().as_str().starts_with('/')
            || base.query().is_some()
            || base.fragment().is_some())
    {
        return Err("directory must be an absolute file URL ending in /".into());
    }
    if let Some(packages) = m["packages"].as_object_mut() {
        for (address, item) in packages {
            if let Some(fetch) = item["fetch"].as_str()
                && UriRef::parse(fetch)
                    .map_err(|e| e.to_string())?
                    .scheme()
                    .is_none()
            {
                if let Some(base) = &base {
                    item["fetch"] = json!(file_reference(base, fetch)?);
                } else {
                    diagnostics.push(diag(
                        "MAN-006",
                        format!("{address}: relative fetch {fetch} has no directory"),
                    ));
                }
            }
        }
    }
    if let Some(implementations) = m["implementations"].as_object_mut() {
        for (name, item) in implementations {
            let Some(program) = item["command"][0].as_str() else {
                continue;
            };
            if relative_program(program) {
                if let Some(base) = &base {
                    let directory = percent_encoding::percent_decode_str(base.path().as_str())
                        .decode_utf8()
                        .map_err(|e| e.to_string())?;
                    // MAN-010/SUB-010: anchor to the manifest directory, keeping
                    // `..` for filesystem lookup, which may traverse symlinks.
                    let path: PathBuf = PathBuf::from(directory.as_ref())
                        .join(program)
                        .components()
                        .collect();
                    item["command"][0] = json!(path.to_str().ok_or("non-UTF8 program")?);
                } else {
                    diagnostics.push(diag(
                        "MAN-010",
                        format!("{name}: relative program {program} has no directory"),
                    ));
                }
            }
        }
    }
    Ok(m)
}
pub(crate) fn resolve_name(
    env: &Environment,
    indexes: &BTreeMap<String, BTreeMap<String, Value>>,
    scope: &str,
    reference: &str,
    kind: &str,
    core: &str,
) -> std::result::Result<(String, String), (&'static str, String)> {
    let Some((address, name)) = reference.split_once('#') else {
        return Err((
            "NAM-018",
            format!("selection {reference} is not qualified or #local"),
        ));
    };
    let own = &env.scopes[scope];
    let target = if address.is_empty() {
        scope.to_owned()
    } else if address == core {
        "core".into()
    } else {
        own.manifest
            .get(address)
            .cloned()
            .ok_or(("NAM-007", format!("no manifest pin for {reference}")))?
    };
    let Some(doc) = indexes[&target].get(name) else {
        return Err(("NAM-028", format!("unresolved {reference}")));
    };
    if target != scope
        && doc["kind"] != "Implementation"
        && !env.scopes[&target]
            .exports
            .as_ref()
            .is_some_and(|e| e.iter().any(|e| e == name))
    {
        return Err(("PKG-018", format!("{reference} is not exported (NAM-028)")));
    }
    if let Some(family) = kind.strip_prefix("Template:") {
        if contract(doc) || doc["kind"] == "Implementation" || doc.get("from").is_some() {
            return Err(("TPL-102", format!("{reference} is not a template")));
        }
        if doc["kind"] != family {
            return Err(("TPL-102", format!("{reference} is not a {family} template")));
        }
    } else if doc["kind"] != kind {
        return Err((
            if kind == "Schema" {
                "SCH-015"
            } else {
                "NAM-018"
            },
            format!("{reference} selects {}, expected {kind}", doc["kind"]),
        ));
    }
    Ok((target, name.into()))
}
fn add(v: &Value, kind: &str, out: &mut Vec<(String, String)>) {
    if let Some(s) = v.as_str() {
        out.push((s.into(), kind.into()));
    }
}
fn selections_spec(spec: &Value, out: &mut Vec<(String, String)>) {
    for (key, kind) in [("type", "Type"), ("requirement", "Requirement")] {
        add(&spec[key], kind, out);
    }
    for (key, kind) in [
        ("offers", "Capability"),
        ("requires", "Operation"),
        ("implements", "Operation"),
        ("supports", "Requirement"),
    ] {
        for r in strings(spec, key) {
            out.push((r.into(), kind.into()));
        }
    }
    if !matches!(
        spec["protocol"].as_str(),
        Some("git" | "http" | "filesystem")
    ) && let Ok(entries) = crate::grants::entries(spec)
    {
        for op in entries {
            out.push((op.name.to_owned(), "Operation".into()));
        }
    }
    for r in strings(spec, "controls") {
        out.push((r.into(), "Operation".into()));
    }
    for (key, kind) in [
        ("implementation", "Implementation"),
        ("controls", "Control"),
        ("tools", "Tool"),
    ] {
        for (name, v) in items(spec, key) {
            out.push((name.clone(), "Operation".into()));
            if kind == "Implementation" {
                add(v, "Implementation", out);
            }
        }
    }
    for (_, r) in items(spec, "requirements") {
        add(&r["requirement"], "Requirement", out);
    }
}
pub fn selections_document(
    d: &Value,
    packaged: bool,
    out: &mut Vec<(String, String)>,
) -> Result<()> {
    if let Some(from) = d["from"].as_str()
        && (from.contains('#') && (!from.starts_with('#') || packaged))
    {
        out.push((
            from.into(),
            format!("Template:{}", d["kind"].as_str().unwrap_or("Conduit")),
        ));
    }
    if d["kind"] != "Schema" {
        selections_spec(&d["spec"], out);
    }
    for (_, root) in crate::schemas::roots(d) {
        crate::schemas::inspect(root, "", &mut |map, _| {
            if let Some(r) = map.get("$ref").and_then(Value::as_str)
                && r != "#"
                && !r.starts_with("#/")
            {
                out.push((r.into(), "Schema".into()));
            }
            Ok(())
        })?;
    }
    for (_, nested) in items(&d["spec"], "conduits") {
        let mut nested = nested.clone();
        nested["kind"] = json!("Conduit");
        selections_document(&nested, packaged, out)?;
    }
    Ok(())
}

pub fn provider_operation(name: &str) -> bool {
    matches!(
        name,
        "run.v1"
            | "run.v2"
            | "inspect-run.v1"
            | "stop.v1"
            | "start-instance.v1"
            | "inspect-instance.v1"
            | "stop-instance.v1"
            | "list-machines.v1"
            | "fetch-package.v1"
    )
}
fn check_items(
    env: &Environment,
    indexes: &BTreeMap<String, BTreeMap<String, Value>>,
    projects: &BTreeMap<String, &Project>,
    core: &str,
    location_scope: &str,
    diagnostics: &mut Vec<Value>,
) {
    let provider_ops: BTreeSet<_> = [
        "runtime-provider.v1",
        "machine-provider.v1",
        "package-source.v1",
    ]
    .iter()
    .flat_map(|n| strings(&indexes["core"][*n]["spec"], "operations"))
    .map(str::to_owned)
    .chain([format!("{core}#run.v2")])
    .collect();
    for (scope, p) in projects {
        let scope_label = display_address(&env.scopes[scope].address);
        if scope == "core" {
            continue;
        }
        for (name, item) in items(&manifest(p), "implementations") {
            if item["plain"] == true {
                for op in strings(item, "implements") {
                    if item["tools"].get(op).is_none() || provider_ops.contains(op) {
                        diagnostics.push(diag("PKG-020",format!("{scope_label}#{name}: plain implementation has no tool mapping for {op}, or implements a provider operation")));
                    }
                }
                for selection in strings(item, "keyed") {
                    if !strings(item, "implements").any(|op| op == selection)
                        || item["tools"].get(selection).is_none()
                    {
                        diagnostics.push(diag("PKG-020", format!("{scope_label}#{name}: keyed lists {selection}, which is not a selection in implements and a key of tools")));
                    } else if ![
                        "setup-hook.v1",
                        "retire-hook.v1",
                        "sign-in-hook.v1",
                        "model-account-hook.v1",
                        "sign-out-hook.v1",
                    ]
                    .iter()
                    .any(|hook| selection == format!("{core}#{hook}"))
                    {
                        diagnostics.push(diag("PKG-020", format!("{scope_label}#{name}: keyed lists {selection}, which is not one of the core hooks setup-hook.v1, retire-hook.v1, sign-in-hook.v1, model-account-hook.v1 and sign-out-hook.v1; keyed lists only hooks whose calls carry Conduit's keys")));
                    }
                }
            }
            for (bindings, source, declared) in [
                ("packageArguments", "package", "packageArguments"),
                ("environment", "package", "environmentVariables"),
            ] {
                if item.get(source).is_none() {
                    continue;
                }
                for (binding, _) in items(item, bindings) {
                    let count = item[source][declared]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter(|a| {
                            let key = if declared == "packageArguments" && a["type"] == "positional"
                            {
                                &a["valueHint"]
                            } else {
                                &a["name"]
                            };
                            key == binding
                        })
                        .collect::<Vec<_>>();
                    if count.len() != 1
                        || (bindings == "packageArguments" && count[0].get("value").is_some())
                    {
                        diagnostics.push(diag("MAN-010",format!("{scope_label}#{name}: binding {binding} is not one configurable declared {declared} input")));
                    }
                }
            }
        }
        for d in &p.documents {
            if d.get("from").is_some() || contract(d) || d["spec"].get("type").is_none() {
                continue;
            }
            let Some(r) = d["spec"]["type"].as_str() else {
                continue;
            };
            let Ok((ts, tn)) = resolve_name(env, indexes, scope, r, "Type", core) else {
                continue;
            };
            let t = &indexes[&ts][&tn];
            if t["spec"]["family"] != d["kind"] {
                let mut diagnostic = diag(
                    "TPL-002",
                    format!(
                        "template {} selects Type {r} of another family",
                        d["metadata"]["name"]
                    ),
                );
                if scope == location_scope {
                    document_locations(std::slice::from_mut(&mut diagnostic), d, "/spec/type");
                }
                diagnostics.push(diagnostic);
            }
            let before = diagnostics.len();
            // TPL-004: only required, offered or control operations use Type defaults.
            let mut needed = BTreeSet::new();
            for op in strings(&t["spec"], "requires").chain(strings(&t["spec"], "controls")) {
                if let Ok(operation) = resolve_name(env, indexes, &ts, op, "Operation", core) {
                    needed.insert(operation);
                }
            }
            for cap in strings(&t["spec"], "offers") {
                if let Ok((cs, cn)) = resolve_name(env, indexes, &ts, cap, "Capability", core) {
                    for op in strings(&indexes[&cs][&cn]["spec"], "operations") {
                        if let Ok(operation) =
                            resolve_name(env, indexes, &cs, op, "Operation", core)
                        {
                            needed.insert(operation);
                        }
                    }
                }
            }
            let mut selected = BTreeMap::new();
            // NAM-022/TPL-004: compare the operations selected by each key in
            // its own scope, retaining that scope for the implementation value.
            for (is_default, selection_scope, spec) in [
                (true, ts.as_str(), &t["spec"]),
                (false, scope.as_str(), &d["spec"]),
            ] {
                for (op, item) in items(spec, "implementation") {
                    if let Ok(operation) =
                        resolve_name(env, indexes, selection_scope, op, "Operation", core)
                    {
                        selected.insert(operation, (selection_scope, item, is_default));
                    }
                }
            }
            for (operation, (selection_scope, item, is_default)) in selected {
                let Some(r) = item.as_str() else {
                    continue;
                };
                let Ok((is, iname)) =
                    resolve_name(env, indexes, selection_scope, r, "Implementation", core)
                else {
                    continue;
                };
                let implementation = &indexes[&is][&iname]["spec"];
                // MAN-018/TPL-004: only effective selections reserve variables.
                // Secret-reference bindings use this same environment map;
                // run materialization later moves their values under secrets.
                let effective = !is_default || needed.contains(&operation);
                if effective {
                    for (name, pointer) in items(implementation, "environment") {
                        if crate::run_variables()
                            .values()
                            .any(|reserved| name.eq_ignore_ascii_case(reserved))
                        {
                            diagnostics.push(diag(
                                "MAN-018",
                                format!(
                                    "template {} selects {r}: reserved variable {name} -> {pointer}",
                                    d["metadata"]["name"]
                                ),
                            ));
                        }
                    }
                }
                for (bindings, source, declared) in [
                    ("packageArguments", "package", "packageArguments"),
                    ("environment", "package", "environmentVariables"),
                ] {
                    for (name, pointer) in items(implementation, bindings) {
                        let Some(pointer) = pointer.as_str() else {
                            continue;
                        };
                        let tokens = pointer_tokens(pointer);
                        let required_input = implementation[source][declared]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .any(|a| {
                                a["isRequired"] == true
                                    && (a["name"] == *name || a["valueHint"] == *name)
                            });
                        let login = t["spec"]["login"]["place"] == pointer;
                        let place = if login {
                            (bindings == "environment").then(Binding::default)
                        } else {
                            binding(env, &ts, &t["spec"]["schema"], &tokens, core)
                        };
                        let ok = place
                            .as_ref()
                            .is_some_and(|place| !required_input || !place.nullable);
                        if !ok {
                            diagnostics.push(diag("MAN-017",format!("template {} selects {r}: {name} -> {pointer} is not a required scalar place, or required input admits null",d["metadata"]["name"])));
                        }
                    }
                }
            }
            if scope == location_scope {
                document_locations(&mut diagnostics[before..], d, "");
            }
        }
    }
}
#[derive(Clone)]
struct BindingPart {
    scope: String,
    root: Value,
    schema: Value,
    secret: bool,
    resource: bool,
    schema_path: String,
}

fn pointer_tokens(pointer: &str) -> Vec<String> {
    pointer
        .strip_prefix('/')
        .map(|p| {
            p.split('/')
                .map(|s| s.replace("~1", "/").replace("~0", "~"))
                .collect()
        })
        .unwrap_or_default()
}

fn pointers_reach(a: &str, b: &str) -> bool {
    let a = pointer_tokens(a);
    let b = pointer_tokens(b);
    pointers_overlap(&a, &b)
}

fn pointers_overlap(a: &[String], b: &[String]) -> bool {
    a.starts_with(b) || b.starts_with(a)
}

fn overlapping_changes(scope: &str, operation: &Value) -> Vec<Value> {
    let changes: Vec<_> = items(&operation["spec"], "changes")
        .filter_map(|(input, pointer)| {
            let pointer = pointer.as_str()?;
            Some((input, pointer, pointer_tokens(pointer)))
        })
        .collect();
    let name = &operation["metadata"]["name"];
    let mut faults = Vec::new();
    for (i, (input, pointer, tokens)) in changes.iter().enumerate() {
        for (other, other_pointer, other_tokens) in &changes[..i] {
            if pointers_overlap(tokens, other_tokens) {
                faults.push(diag("CTR-006", format!("{scope}: control {name} sets overlapping places from input {other} ({other_pointer:?}) and input {input} ({pointer:?})")));
            }
        }
    }
    faults
}

fn changes_schemes(control: &Value) -> bool {
    items(control, "changes")
        .filter_map(|(_, pointer)| pointer.as_str())
        .any(|pointer| pointers_reach(pointer, "/schemes"))
}

fn login_place_control_fault(control: &str, spec: &Value, pointer: &str) -> Option<String> {
    let place = pointer_tokens(pointer);
    let clauses: Vec<_> = items(spec, "changes")
        .filter_map(|(input, p)| {
            let p = p.as_str()?;
            if !pointers_reach(p, pointer) {
                return None;
            }
            let tokens = pointer_tokens(p);
            let relation = if tokens == place {
                "equals"
            } else if place.starts_with(&tokens) {
                "lies over"
            } else {
                "lies inside"
            };
            let input = serde_json::to_string(input).expect("a string serializes");
            let p = serde_json::to_string(p).expect("a string serializes");
            Some(format!(
                "input {input} sets {p}, which {relation} the place"
            ))
        })
        .collect();
    (!clauses.is_empty()).then(|| {
        format!(
            "rule (c): control {control} reaches the place: {}",
            clauses.join("; ")
        )
    })
}

struct SignInLogin<'a> {
    index: usize,
    name: &'a str,
    return_kind: &'a str,
    authorization: &'a str,
    value: &'a Value,
}

fn secret_type_faults(scope: &str, doc: &Value, offers: &[(&str, (String, String))]) -> Vec<Value> {
    let is_secret =
        |(_, (scope, name)): &(&str, (String, String))| scope == "core" && name == "secret.v1";
    if !offers.iter().any(is_secret) {
        return Vec::new();
    }
    let name = doc["metadata"]["name"].as_str().unwrap_or("?");
    let mut faults: Vec<_> = strings(&doc["spec"], "controls")
        .map(|control| {
            diag(
                "SEC-005",
                format!("{scope}: secret store Type {name} lists control {control}"),
            )
        })
        .collect();
    if doc["spec"]["family"] != "Resource" || !doc["spec"]["machine"].is_object() {
        faults.push(diag("SEC-005", format!("{scope}: secret store Type {name} requires family Resource and a supported Machine declaration")));
    }
    if offers.len() != 1 {
        let capabilities = offers
            .iter()
            .map(|(reference, _)| *reference)
            .collect::<Vec<_>>();
        faults.push(diag(
            "SEC-005",
            format!(
                "{scope}: secret store Type {name} offers capabilities {}",
                capabilities.join(", ")
            ),
        ));
    }
    faults
}

fn sign_in_login_faults(logins: &Value) -> Vec<String> {
    let Some(logins) = logins.as_array() else {
        return Vec::new();
    };
    // Schema validation follows resolution. Keep the original indices when skipping
    // malformed logins so diagnostics always name positions in the Type's list.
    let logins: Vec<_> = logins
        .iter()
        .enumerate()
        .filter_map(|(index, value)| {
            Some(SignInLogin {
                index,
                name: value.get("name")?.as_str()?,
                return_kind: value.get("return")?.as_str()?,
                authorization: value.get("authorization")?.as_str()?,
                value,
            })
        })
        .collect();

    let mut faults = Vec::new();
    let mut first_named = BTreeMap::new();
    for login in &logins {
        let first = *first_named.entry(login.name).or_insert(login.index);
        if first != login.index {
            faults.push(format!(
                "logins {first} and {} are both named {}",
                login.index,
                json!(login.name)
            ));
        }
    }
    for (position, a) in logins.iter().enumerate() {
        for b in &logins[position + 1..] {
            if let Some(reason) = sign_in_login_overlap(a, b) {
                // Split so tools/promise_standing.py does not count the interface rule as built:
                // the controller only cites it in this text; LGN-001 makes the decision.
                let url_checks = concat!("IFC-", "049");
                faults.push(format!(
                    "logins {} {} and {} {} could both pass {url_checks}'s checks for one URL: {reason}",
                    a.index,
                    json!(a.name),
                    b.index,
                    json!(b.name)
                ));
            }
        }
    }
    faults
}

fn sign_in_login_overlap(a: &SignInLogin<'_>, b: &SignInLogin<'_>) -> Option<&'static str> {
    let same_authorization = match (Url::parse(a.authorization), Url::parse(b.authorization)) {
        (Ok(a), Ok(b)) => a.origin() == b.origin() && a.path() == b.path(),
        _ => a.authorization == b.authorization,
    };
    if !same_authorization {
        return None;
    }

    let same_string_member = |a: &Value, b: &Value, member: &str| {
        a[member]
            .as_str()
            .is_some_and(|a| Some(a) == b[member].as_str())
    };
    let a_redirect = &a.value["redirect"];
    let b_redirect = &b.value["redirect"];
    match (a.return_kind, b.return_kind) {
        ("device", "device") => {
            Some("both are device logins with the same authorization origin and path")
        }
        ("redirect", "redirect")
            if same_string_member(a.value, b.value, "clientId")
                && same_string_member(a_redirect, b_redirect, "host")
                && same_string_member(a_redirect, b_redirect, "path")
                && sign_in_ports_overlap(&a_redirect["ports"], &b_redirect["ports"]) =>
        {
            Some(
                "both are redirect logins with the same authorization origin and path, client ID, host and path, and ports that overlap",
            )
        }
        ("page" | "service", "page" | "service")
            if same_string_member(a.value, b.value, "clientId") =>
        {
            let a = a.value["page"].as_str()?;
            let b = b.value["page"].as_str()?;
            let same_page = match (Url::parse(a), Url::parse(b)) {
                (Ok(a), Ok(b)) => a == b,
                _ => a == b,
            };
            same_page.then_some("both return to the same page with the same authorization origin and path and client ID")
        }
        _ => None,
    }
}

fn sign_in_ports_overlap(a: &Value, b: &Value) -> bool {
    // JSON Schema also accepts numbers such as 8400.0 as integers. The schema's
    // port range is exactly representable as f64.
    let integer = |port: &Value| port.as_f64().filter(|port| port.fract() == 0.0);
    let valid = |ports: &Value| {
        ports == "any"
            || ports
                .as_array()
                .is_some_and(|ports| ports.iter().all(|port| integer(port).is_some()))
    };
    valid(a)
        && valid(b)
        && (a == "any"
            || b == "any"
            || a.as_array().zip(b.as_array()).is_some_and(|(a, b)| {
                a.iter()
                    .any(|port| b.iter().any(|other| integer(port) == integer(other)))
            }))
}

// LGN-002: these are semantic checks; type-spec.v1 owns guard's shape.
fn guard_type_faults(
    env: &Environment,
    indexes: &BTreeMap<String, BTreeMap<String, Value>>,
    scope: &str,
    document: &Value,
    core: &str,
) -> Vec<Value> {
    let spec = &document["spec"];
    let name = &document["metadata"]["name"];
    let mut causes = vec![];
    if let Some(pointer) = spec["guard"]["levers"].as_str() {
        if let Err(cause) = binding_parts_at(
            env,
            vec![BindingPart {
                scope: scope.into(),
                root: spec["schema"].clone(),
                schema: spec["schema"].clone(),
                secret: false,
                resource: false,
                schema_path: String::new(),
            }],
            &pointer_tokens(pointer),
            core,
            BindingMode::Levers,
            "",
        ) {
            causes.push(format!("levers {pointer}: {cause}"));
        }
        let selection = spec["guard"]["control"].as_str().expect("validated guard");
        match resolve_name(env, indexes, scope, selection, "Operation", core) {
            Err((_, why)) => causes.push(format!("guard control {selection}: {why}")),
            Ok(selected) => {
                let listed: Vec<_> = strings(spec, "controls")
                    .filter_map(|r| resolve_name(env, indexes, scope, r, "Operation", core).ok())
                    .collect();
                if !listed.contains(&selected) {
                    causes.push(format!(
                        "guard control {selection} is not listed under controls"
                    ));
                } else if indexes[&selected.0][&selected.1]["spec"]["changes"]
                    != json!({"levers":pointer})
                {
                    causes.push(format!(
                        "guard control {selection} changes must be exactly {{levers: {pointer}}}"
                    ));
                }
                for other in listed.iter().filter(|other| **other != selected) {
                    if items(&indexes[&other.0][&other.1]["spec"], "changes").any(|(_, p)| {
                        p.as_str().is_some_and(|p| {
                            pointers_overlap(&pointer_tokens(p), &pointer_tokens(pointer))
                        })
                    }) {
                        causes.push(format!("control {} overlaps levers {pointer}", other.1));
                    }
                }
            }
        }
    }
    for selection in strings(&spec["guard"], "loginTypes") {
        match resolve_name(env, indexes, scope, selection, "Type", core) {
            Ok((scope, name))
                if indexes[&scope][&name]["spec"].get("signIn").is_some()
                    && indexes[&scope][&name]["spec"].get("guard").is_some() => {}
            Ok(_) => causes.push(format!(
                "loginTypes Type {selection} must state signIn and guard"
            )),
            Err((_, why)) => causes.push(format!("loginTypes Type {selection}: {why}")),
        }
    }
    causes
        .into_iter()
        .map(|cause| {
            diag(
                "LGN-002",
                format!(
                    "{}: Type {name}: {cause}",
                    display_address(&env.scopes[scope].address)
                ),
            )
        })
        .collect()
}

fn guard_no_defaults(
    env: &Environment,
    part: &BindingPart,
    core: &str,
    seen: &mut BTreeSet<String>,
    place: &str,
) -> Result<()> {
    let identity = serde_json::to_string(&json!([part.scope, part.root, part.schema]))
        .map_err(|e| e.to_string())?;
    if !seen.insert(identity) {
        return Ok(());
    }
    crate::schemas::walk(
        &mut part.schema.clone(),
        &part.schema_path,
        &mut |map, at| {
            if map.contains_key("default") {
                return Err(format!(
                    "a default stands at {at}/default, at or under the levers place {place}"
                ));
            }
            if let Some(reference) = map.get("$ref").and_then(Value::as_str) {
                let (scope, schema) =
                    env.schema_reference(&part.scope, &part.root, reference, core)?;
                let root = if reference == "#" || reference.starts_with("#/") {
                    part.root.clone()
                } else {
                    schema.clone()
                };
                guard_no_defaults(
                    env,
                    &BindingPart {
                        scope,
                        root,
                        schema,
                        secret: false,
                        resource: false,
                        schema_path: if reference == "#" || reference.starts_with("#/") {
                            crate::schemas::unfragment(&reference[1..])?
                        } else {
                            reference.into()
                        },
                    },
                    core,
                    seen,
                    place,
                )?;
            }
            Ok(())
        },
    )
}

fn listed_control_faults(spec: &Value) -> Option<String> {
    let mut faults = vec![];
    if spec["inputSchema"]["properties"].get("revision").is_none() {
        faults.push("its inputSchema does not declare the input revision under properties");
    }
    if !strings(&spec["inputSchema"], "required").any(|name| name == "revision") {
        faults.push("its inputSchema does not list revision under required");
    }
    if spec["outputSchema"]["properties"].get("settings").is_some() {
        faults.push("its outputSchema declares the output settings");
    }
    (!faults.is_empty()).then(|| faults.join("; "))
}

fn branches(
    env: &Environment,
    part: BindingPart,
    core: &str,
    seen: &BTreeSet<String>,
) -> Option<Vec<Vec<BindingPart>>> {
    let mut seen = seen.clone();
    let mut own = part.clone();
    let mut conjunctions = vec![];
    if let Some(reference) = part.schema["$ref"].as_str() {
        if env.references_secret(&part.scope, reference, core) {
            own.secret = true;
        } else if seen
            .insert(serde_json::to_string(&json!([part.scope, part.root, reference])).ok()?)
        {
            let (scope, schema) = env
                .schema_reference(&part.scope, &part.root, reference, core)
                .ok()?;
            own.resource = scope == "core" && reference.ends_with("#resource-reference.v1");
            let root = if reference == "#" || reference.starts_with("#/") {
                part.root.clone()
            } else {
                schema.clone()
            };
            conjunctions.push(BindingPart {
                scope,
                root,
                schema,
                secret: false,
                resource: false,
                schema_path: if reference == "#" || reference.starts_with("#/") {
                    crate::schemas::unfragment(&reference[1..]).ok()?
                } else {
                    reference.into()
                },
            });
        }
    }
    conjunctions.extend(
        part.schema["allOf"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
            .map(|(index, schema)| BindingPart {
                schema: schema.clone(),
                schema_path: format!("{}/allOf/{index}", part.schema_path),
                ..part.clone()
            }),
    );
    if let Some(map) = own.schema.as_object_mut() {
        for key in ["$ref", "allOf", "anyOf", "oneOf"] {
            map.remove(key);
        }
    }
    let mut result = vec![vec![own]];
    for conjunct in conjunctions {
        let other = branches(env, conjunct, core, &seen)?;
        result = result
            .iter()
            .flat_map(|a| other.iter().map(|b| [a.clone(), b.clone()].concat()))
            .collect();
    }
    for key in ["anyOf", "oneOf"] {
        if let Some(choices) = part.schema[key].as_array() {
            let mut other = vec![];
            for (index, choice) in choices.iter().enumerate() {
                other.extend(branches(
                    env,
                    BindingPart {
                        schema: choice.clone(),
                        schema_path: format!("{}/{key}/{index}", part.schema_path),
                        ..part.clone()
                    },
                    core,
                    &seen,
                )?);
            }
            result = result
                .iter()
                .flat_map(|a| other.iter().map(|b| [a.clone(), b.clone()].concat()))
                .collect();
        }
    }
    Some(result)
}
/// Conjunctions keep their separate roots and scopes. Each disjunct must guarantee the
/// required pointer and a scalar leaf; a sibling never overwrites a referenced constraint.
#[derive(Default)]
struct Binding {
    nullable: bool,
    secret: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BindingMode {
    Scalar,
    LoginPlace,
    Login,
    Levers,
    Lever(&'static [&'static str]),
}

fn binding(
    env: &Environment,
    scope: &str,
    schema: &Value,
    tokens: &[String],
    core: &str,
) -> Option<Binding> {
    binding_parts_at(
        env,
        vec![BindingPart {
            scope: scope.into(),
            root: schema.clone(),
            schema: schema.clone(),
            secret: false,
            resource: false,
            schema_path: String::new(),
        }],
        tokens,
        core,
        BindingMode::Scalar,
        "",
    )
    .ok()
}
fn binding_parts(
    env: &Environment,
    parts: Vec<BindingPart>,
    tokens: &[String],
    core: &str,
    login_place: bool,
) -> std::result::Result<bool, String> {
    let mode = if login_place {
        BindingMode::LoginPlace
    } else {
        BindingMode::Scalar
    };
    binding_parts_at(env, parts, tokens, core, mode, "").map(|place| place.nullable)
}

fn binding_parts_at(
    env: &Environment,
    parts: Vec<BindingPart>,
    tokens: &[String],
    core: &str,
    mode: BindingMode,
    path: &str,
) -> std::result::Result<Binding, String> {
    let patterns = conduit_loader::formats::Patterns::default();
    binding_parts_in(env, parts, tokens, core, mode, path, &patterns)
}

/// `binding_parts_at`, compiling each pattern of the walk once.
fn binding_parts_in(
    env: &Environment,
    parts: Vec<BindingPart>,
    tokens: &[String],
    core: &str,
    mode: BindingMode,
    path: &str,
    patterns: &conduit_loader::formats::Patterns,
) -> std::result::Result<Binding, String> {
    if mode == BindingMode::Login && tokens.is_empty() && path.is_empty() {
        return Err("the login place must name a required member of configuration".into());
    }
    let levers = matches!(mode, BindingMode::Levers | BindingMode::Lever(_));
    let unreadable = if levers {
        "the levers schema has a reference or pattern that could not be read"
    } else {
        "rule (a): the walk could not read a reference or a pattern of the schema"
    };
    let mut alternatives = vec![vec![]];
    for part in parts {
        let expanded = branches(env, part, core, &BTreeSet::new()).ok_or(unreadable)?;
        alternatives = alternatives
            .iter()
            .flat_map(|a| expanded.iter().map(|b| [a.clone(), b.clone()].concat()))
            .collect();
    }
    let mut place = Binding::default();
    for parts in alternatives {
        if let Some((head, tail)) = tokens.split_first() {
            // MAN-017: required/properties constrain objects only. Every admitted
            // value here must be an object for the next member to have a value.
            let member = format!("{path}/{}", head.replace('~', "~0").replace('/', "~1"));
            if binding_mask(&parts) & !32 != 0 {
                return Err(if levers {
                    format!("the levers schema must require an object holding {member}")
                } else {
                    format!(
                        "rule (a): in a branch of the schema, the value holding {member} may be other than an object, so {member} may be absent"
                    )
                });
            }
            if !parts
                .iter()
                .any(|p| strings(&p.schema, "required").any(|n| n == head))
            {
                return Err(if levers {
                    format!("the levers schema must require {member}")
                } else {
                    format!(
                        "rule (a): a branch of the schema does not list {member} under required"
                    )
                });
            }
            let mut subs = vec![];
            for p in parts {
                let mut applicable = vec![];
                if let Some(sub) = p.schema["properties"].get(head) {
                    applicable.push((
                        sub.clone(),
                        format!(
                            "{}/properties/{}",
                            p.schema_path,
                            crate::schemas::token(head)
                        ),
                    ));
                }
                for (pattern, sub) in items(&p.schema, "patternProperties") {
                    if patterns
                        .get(pattern)
                        .map_err(|_| unreadable)?
                        .is_match(head)
                    {
                        applicable.push((
                            sub.clone(),
                            format!(
                                "{}/patternProperties/{}",
                                p.schema_path,
                                crate::schemas::token(pattern)
                            ),
                        ));
                    }
                }
                if applicable.is_empty()
                    && let Some(sub) = p.schema.get("additionalProperties")
                {
                    applicable.push((
                        sub.clone(),
                        format!("{}/additionalProperties", p.schema_path),
                    ));
                }
                subs.extend(
                    applicable
                        .into_iter()
                        .map(|(schema, schema_path)| BindingPart {
                            schema,
                            schema_path,
                            ..p.clone()
                        }),
                );
            }
            if subs.is_empty() {
                return Err(if levers {
                    format!(
                        "the levers schema must describe {member} under properties, patternProperties or additionalProperties"
                    )
                } else {
                    format!(
                        "rule (a): a branch of the schema describes {member} under none of properties, patternProperties and additionalProperties"
                    )
                });
            }
            let member = binding_parts_in(env, subs, tail, core, mode, &member, patterns)?;
            place.nullable |= member.nullable;
            place.secret |= member.secret;
        } else {
            if mode == BindingMode::Login {
                if !parts.iter().any(|part| part.resource) {
                    return Err("the place is not governed by resource-reference.v1".into());
                }
                continue;
            }
            if mode == BindingMode::Levers {
                if binding_mask(&parts) & !32 != 0 {
                    return Err("the levers schema must be an object".into());
                }
                for part in &parts {
                    guard_no_defaults(env, part, core, &mut BTreeSet::new(), path)?;
                }
                for (name, words) in [
                    ("billing", &["included", "paid-from-first-token"][..]),
                    ("paidUsage", &["allow", "refuse", "refuse-if-possible"][..]),
                    ("whenUnknown", &["hold", "one-trial", "allow"][..]),
                ] {
                    binding_parts_in(
                        env,
                        parts.clone(),
                        &[name.into()],
                        core,
                        BindingMode::Lever(words),
                        path,
                        patterns,
                    )?;
                }
                continue;
            }
            if let BindingMode::Lever(words) = mode {
                let mut allowed: Option<Vec<Value>> = None;
                for values in parts
                    .iter()
                    .filter_map(|part| part.schema["enum"].as_array())
                {
                    allowed = Some(match allowed {
                        None => values.clone(),
                        Some(previous) => previous
                            .into_iter()
                            .filter(|v| values.contains(v))
                            .collect(),
                    });
                }
                if !allowed.is_some_and(|values| {
                    !values.is_empty()
                        && values
                            .iter()
                            .all(|v| v.as_str().is_some_and(|word| words.contains(&word)))
                }) {
                    return Err(format!(
                        "{path} must be confined by enum to some of: {}",
                        words.join(", ")
                    ));
                }
                continue;
            }
            let login_place = mode == BindingMode::LoginPlace;
            if !login_place && parts.iter().any(|p| p.secret) {
                place.secret = true;
                continue;
            }
            let mask = binding_mask(&parts);
            if mask & if login_place { !9 } else { 48 } != 0 {
                return Err(if login_place {
                    let types: Vec<_> =
                        [(2, "boolean"), (4, "number"), (16, "array"), (32, "object")]
                            .into_iter()
                            .filter_map(|(bit, name)| (mask & bit != 0).then_some(name))
                            .collect();
                    let types = match types.as_slice() {
                        [only] => (*only).to_owned(),
                        [first, last] => format!("{first} and {last}"),
                        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
                        [] => unreachable!("a forbidden type is admitted"),
                    };
                    format!(
                        "rule (b): in a branch of the schema, the place admits {types}, where only string and null are allowed"
                    )
                } else {
                    "the place admits an array or object".into()
                });
            }
            place.nullable |= mask & 1 != 0;
        }
    }
    Ok(place)
}
/// null, boolean, number, string, array, object. Conjuncts only narrow the set.
fn binding_mask(parts: &[BindingPart]) -> u8 {
    let mut mask = 63;
    for p in parts {
        if p.schema == false {
            mask = 0;
            continue;
        }
        if let Some(c) = p.schema.get("const") {
            mask &= value_mask(c);
        }
        if let Some(values) = p.schema["enum"].as_array() {
            mask &= values.iter().fold(0, |m, v| m | value_mask(v));
        }
        let ty = |s: &str| match s {
            "null" => 1,
            "boolean" => 2,
            "number" | "integer" => 4,
            "string" => 8,
            "array" => 16,
            "object" => 32,
            _ => 63,
        };
        if let Some(t) = p.schema["type"].as_str() {
            mask &= ty(t);
        }
        if let Some(types) = p.schema["type"].as_array() {
            mask &= types
                .iter()
                .filter_map(Value::as_str)
                .fold(0, |m, t| m | ty(t));
        }
    }
    mask
}
fn value_mask(v: &Value) -> u8 {
    match v {
        Value::Null => 1,
        Value::Bool(_) => 2,
        Value::Number(_) => 4,
        Value::String(_) => 8,
        Value::Array(_) => 16,
        Value::Object(_) => 32,
    }
}

/// RFC 3986 section 5.2 for a relative reference against an absolute file directory.
/// Percent-encoded dots remain encoded; command paths use filesystem tokens separately.
fn file_reference(base: &UriRef<&str>, reference: &str) -> Result<String> {
    let r = UriRef::parse(reference).map_err(|e| e.to_string())?;
    let authority = r
        .authority()
        .or_else(|| base.authority())
        .map(|a| format!("//{}", a.as_str()))
        .unwrap_or_default();
    let path = r.path().as_str();
    let path = if r.authority().is_some() || path.starts_with('/') {
        path.to_owned()
    } else {
        format!("{}{path}", base.path().as_str())
    };
    let mut input = path.as_str();
    let mut output = String::new();
    while !input.is_empty() {
        if let Some(rest) = input
            .strip_prefix("../")
            .or_else(|| input.strip_prefix("./"))
        {
            input = rest;
        } else if input.starts_with("/./") || input == "/." {
            input = &input[2..];
            if input.is_empty() {
                input = "/";
            }
        } else if input.starts_with("/../") || input == "/.." {
            input = &input[3..];
            if input.is_empty() {
                input = "/";
            }
            output.truncate(output.rfind('/').unwrap_or(0));
        } else if input == "." || input == ".." {
            input = "";
        } else {
            let end = input[usize::from(input.starts_with('/'))..]
                .find('/')
                .map(|i| i + usize::from(input.starts_with('/')))
                .unwrap_or(input.len());
            output.push_str(&input[..end]);
            input = &input[end..];
        }
    }
    let query = r
        .query()
        .map(|q| format!("?{}", q.as_str()))
        .unwrap_or_default();
    let fragment = r
        .fragment()
        .map(|f| format!("#{}", f.as_str()))
        .unwrap_or_default();
    Ok(format!("file:{authority}{output}{query}{fragment}"))
}

#[cfg(test)]
mod tests {
    #[test]
    fn type_machine_and_protocol_shapes_name_the_deciding_rule() {
        for (spec, rule) in [
            (json!({"family":"Agent"}), "CTR-017"),
            (json!({"family":"Resource","machine":{}}), "CTR-017"),
            (
                json!({"family":"Resource","machine":{"kinds":[]}}),
                "CTR-017",
            ),
            (
                json!({"family":"Resource","machine":{"kinds":["unknown"]}}),
                "CTR-017",
            ),
            (
                json!({"family":"Resource","machine":{"kinds":["computer","computer"]}}),
                "CTR-017",
            ),
            (
                json!({"family":"Resource","machine":{"kinds":["printer"],"platforms":["linux/arm64"]}}),
                "CTR-017",
            ),
            (
                json!({"family":"Agent","machine":{"kinds":["computer"],"platforms":["unknown/arm64"]}}),
                "CTR-017",
            ),
            (
                json!({"family":"Agent","machine":{"kinds":["computer"],"platforms":["linux/arm64","linux/arm64"]}}),
                "CTR-017",
            ),
            (json!({"family":"Interface","machine":"none"}), "CTR-017"),
            (
                json!({"family":"Agent","machine":"none","protocols":{"mcp":{}}}),
                "CTR-018",
            ),
            (
                json!({"family":"Resource","machine":"none","protocols":{}}),
                "CTR-018",
            ),
            (
                json!({"family":"Resource","machine":"none","protocols":{"smtp":{}}}),
                "CTR-018",
            ),
            (
                json!({"family":"Resource","machine":"none","protocols":{"mcp":{"future":true}}}),
                "CTR-018",
            ),
            (json!({"family":"Machine","kind":"unknown"}), "CTR-019"),
            (
                json!({"family":"Machine","kind":"printer","isolation":"none"}),
                "CTR-019",
            ),
            (
                json!({"family":"Machine","kind":"cloud","platforms":["linux/arm64"]}),
                "CTR-019",
            ),
            (json!({"family":"Machine","kind":"computer"}), "CTR-019"),
            (
                json!({"family":"Machine","kind":"computer","platforms":["linux/arm64"]}),
                "CTR-019",
            ),
            (
                json!({"family":"Machine","kind":"computer","platforms":["linux/arm64"],"isolation":"unknown"}),
                "CTR-019",
            ),
            (
                json!({"family":"Machine","kind":"printer","machine":"none"}),
                "CTR-019",
            ),
            (
                json!({"family":"Machine","kind":"printer","protocols":{"mcp":{}}}),
                "CTR-019",
            ),
            (
                json!({"family":"Machine","kind":"printer","offers":[]}),
                "CTR-019",
            ),
        ] {
            assert_eq!(
                machine_shape_fault(&spec).map(|(r, _, _)| r),
                Some(rule),
                "{spec}"
            );
        }
        for spec in [
            json!({"family":"Agent","machine":"none"}),
            json!({"family":"Resource","machine":{"kinds":["computer"]}}),
            json!({"family":"Resource","machine":{"kinds":["printer","cloud"]},"protocols":{"http":{}}}),
            json!({"family":"Machine","kind":"printer"}),
            json!({"family":"Machine","kind":"vm","platforms":["linux/arm64"],"isolation":"vm"}),
        ] {
            assert!(machine_shape_fault(&spec).is_none(), "{spec}");
        }
    }

    #[test]
    fn only_computers_are_native_and_every_computer_is_native() {
        for kind in RUNNING_KINDS {
            for isolation in [None, Some("none"), Some("container"), Some("vm")] {
                let mut spec = json!({"family":"Machine","kind":kind,"platforms":["linux/arm64"]});
                if let Some(value) = isolation {
                    spec["isolation"] = json!(value);
                }
                let allowed = if kind == "computer" {
                    isolation == Some("none")
                } else {
                    matches!(isolation, Some("container" | "vm"))
                };
                let fault = machine_shape_fault(&spec);
                if allowed {
                    assert!(fault.is_none(), "{spec}");
                } else {
                    assert_eq!(
                        fault.map(|(r, k, _)| (r, k)),
                        Some(("CTR-019", "isolation")),
                        "{spec}"
                    );
                }
            }
        }
        for kind in ["cloud", "printer"] {
            let spec = json!({"family":"Machine","kind":kind,"isolation":"none"});
            assert_eq!(
                machine_shape_fault(&spec).map(|(r, k, _)| (r, k)),
                Some(("CTR-019", "isolation"))
            );
        }
    }

    #[test]
    fn machine_none_rejects_type_and_template_program_selections() {
        let c = crate::login_resource_tests::context();
        let api = c.builtin.as_ref().unwrap().manifest.as_ref().unwrap()["apiVersion"].clone();
        let catalog = Catalog::new(c.builtin.clone().unwrap(), vec![], &c.core_package).unwrap();
        for template_selects in [false, true] {
            let mut ty = json!({"apiVersion":api,"kind":"Type","metadata":{"name":"service.v1"},
                "spec":{"family":"Resource","machine":"none","requires":["#probe.v1"]}});
            let mut documents = vec![
                json!({"apiVersion":api,"kind":"Operation","metadata":{"name":"probe.v1"},"spec":{}}),
            ];
            if template_selects {
                documents.push(
                    json!({"apiVersion":api,"kind":"Resource","metadata":{"name":"service"},
                    "spec":{"type":"#service.v1","implementation":{"#probe.v1":"#server"}}}),
                );
            } else {
                ty["spec"]["implementation"] = json!({"#probe.v1":"#server"});
            }
            documents.push(ty);
            let reply = catalog
                .resolve(&Project {
                    manifest: Some(json!({"apiVersion":api,"address":"example.org/machines",
                "implementations":{"server":{"implements":["#probe.v1"],"command":["program"]}}})),
                    documents,
                    directory: None,
                })
                .unwrap()
                .reply;
            assert_eq!(reply["accepted"], false);
            assert_eq!(reply["diagnostics"][0]["ruleId"], "CTR-017");
            let text = reply["diagnostics"][0]["message"]["text"].as_str().unwrap();
            for word in ["service.v1", "machine", "server", "TPL-019"] {
                assert!(text.contains(word), "{text}");
            }
        }
    }

    #[test]
    fn installed_effect_survives_external_selection() {
        let c = crate::login_resource_tests::context();
        let api = c.builtin.as_ref().unwrap().manifest.as_ref().unwrap()["apiVersion"].clone();
        let address = "example.org/operations";
        let op = format!("{address}#delete.v1");
        let digest = format!("sha256:{}", "f".repeat(64));
        let definition = Project {
            manifest: Some(
                json!({"apiVersion":api,"address":address,"version":"1.0.0","exports":["delete.v1"]}),
            ),
            documents: vec![
                json!({"apiVersion":api,"kind":"Operation","metadata":{"name":"delete.v1"},"spec":{"effect":"Delete the Resource contents","destroysData":true,"inputSchema":{"type":"object"}}}),
            ],
            directory: None,
        };
        let snapshot = Snapshot {
            source: SnapshotSource::InstalledArchive,
            address: address.into(),
            version: "1.0.0".into(),
            digest: digest.clone(),
            project: definition,
        };
        let catalog =
            Catalog::new(c.builtin.clone().unwrap(), vec![snapshot], &c.core_package).unwrap();
        let mut project = Project {
            manifest: Some(
                json!({"apiVersion":api,"address":"example.org/adapter","packages":{address:{"version":"1.0.0","digest":digest}},"implementations":{"server":{"command":["/fixture/test"],"implements":[op]}}}),
            ),
            documents: vec![],
            directory: None,
        };
        let reply = catalog.resolve(&project).unwrap().reply;
        assert_eq!(reply["accepted"], true, "{reply}");
        let held = &reply["contexts"]["snapshot-0"];
        assert_eq!(held["version"], "1.0.0");
        assert_eq!(held["digest"], digest);
        assert_eq!(held["destructiveOperations"], json!([op]));
        assert_eq!(
            reply["contexts"]["project"]["destructiveOperations"],
            json!([])
        );
        project.manifest.as_mut().unwrap()["packages"][address]["digest"] =
            json!(format!("sha256:{}", "0".repeat(64)));
        assert_eq!(catalog.resolve(&project).unwrap().reply["accepted"], false);
    }

    #[test]
    fn local_declarations_distinguish_temporary_homes_from_resource_data() {
        let c = crate::login_resource_tests::context();
        let core = c.builtin.as_ref().unwrap();
        let api = &core.manifest.as_ref().unwrap()["apiVersion"];
        let catalog = Catalog::new(core.clone(), vec![], &c.core_package).unwrap();
        for (name, expected) in [
            ("retire.v1", false),
            ("unregister.v1", false),
            ("reconcile.v1", false),
            ("purge.v1", true),
        ] {
            let op = core
                .documents
                .iter()
                .find(|d| d["kind"] == "Operation" && d["metadata"]["name"] == name)
                .unwrap();
            assert_eq!(op["spec"]["destroysData"] == true, expected);
        }
        for (what, destroys) in [
            ("Delete only an Agent's temporary home", false),
            ("Erase Resource data", true),
        ] {
            for exported in [true, false] {
                let exports = if exported {
                    json!(["clean.v1"])
                } else {
                    json!([])
                };
                let p = Project {
                    manifest: Some(
                        json!({"apiVersion":api,"address":"example.org/actions","exports":exports}),
                    ),
                    documents: vec![
                        json!({"apiVersion":api,"kind":"Operation","metadata":{"name":"clean.v1"},"spec":{"effect":what,"destroysData":destroys,"destructiveHint":!destroys}}),
                    ],
                    directory: None,
                };
                let reply = catalog.resolve(&p).unwrap().reply;
                assert_eq!(reply["accepted"], true, "{reply}");
                let expected = if destroys && exported {
                    json!(["example.org/actions#clean.v1"])
                } else {
                    json!([])
                };
                assert_eq!(
                    reply["contexts"]["project"]["destructiveOperations"],
                    expected
                );
            }
        }
    }

    #[test]
    fn held_destruction_declarations_cannot_override_core() {
        let c = crate::login_resource_tests::context();
        let api = c.builtin.as_ref().unwrap().manifest.as_ref().unwrap()["apiVersion"].clone();
        let catalog = Catalog::new(c.builtin.clone().unwrap(), vec![], &c.core_package).unwrap();
        let op = c.qualified("start-instance.v1");
        let p = Project {
            manifest: Some(
                json!({"apiVersion":api,"address":"example.org/effects","exports":["hint.v1"],"implementations":{"server":{"implements":[op],"command":["/fixture/provider"]}}}),
            ),
            documents: vec![
                json!({"apiVersion":api,"kind":"Operation","metadata":{"name":"hint.v1"},"spec":{"destructiveHint":true}}),
            ],
            directory: None,
        };
        let r = catalog.resolve(&p).unwrap().reply;
        assert_eq!(r["accepted"], true, "{r}");
        assert_eq!(r["contexts"]["project"]["destructiveOperations"], json!([]));
        assert_eq!(
            r["environment"]["scopes"]["core"]["contracts"]["start-instance.v1"]["spec"]["destroysData"],
            false
        );
        // Even an agreeing implementation map is outside manifest.v1 (SUB-005).
        let env = &c.core_environment;
        let schema = &env.scopes["core"].contracts["manifest.v1"]["spec"];
        let valid = |m: &Value| env.valid("core", schema, m, &c.core_package).unwrap();
        let mut manifest = p.manifest.unwrap();
        assert!(valid(&manifest));
        for map in [
            json!({&op:false}),
            json!({&op:true}),
            json!({}),
            json!({&op:false,"#extra":false}),
        ] {
            manifest["destroysData"] = map;
            assert!(!valid(&manifest));
        }
    }

    #[test]
    fn provider_types_refuse_protocols() {
        let c = crate::login_resource_tests::context();
        let api = c.builtin.as_ref().unwrap().manifest.as_ref().unwrap()["apiVersion"].clone();
        let catalog = Catalog::new(c.builtin.clone().unwrap(), vec![], &c.core_package).unwrap();
        for stated in [false, true] {
            let mut spec = json!({"family":"Resource","machine":"none","offers":[c.qualified("runtime-provider.v1")]});
            if stated {
                spec["protocols"] = json!({"mcp":{}});
            }
            let reply = catalog.resolve(&Project {manifest:Some(json!({"apiVersion":api,"address":"example.org/providers"})),
                documents:vec![json!({"apiVersion":api,"kind":"Type","metadata":{"name":"provider.v1"},"spec":spec})], directory:None}).unwrap().reply;
            assert_eq!(reply["accepted"], !stated, "{reply}");
            if stated {
                assert_eq!(reply["diagnostics"][0]["ruleId"], "CTR-016");
            }
        }
    }

    #[test]
    fn a_nonprovider_capability_requires_mcp_protocol_facts() {
        let c = crate::login_resource_tests::context();
        let api = c.builtin.as_ref().unwrap().manifest.as_ref().unwrap()["apiVersion"].clone();
        let catalog = Catalog::new(c.builtin.clone().unwrap(), vec![], &c.core_package).unwrap();
        for protocols in [json!({"git":{}}), json!({"mcp":{}})] {
            let expected = protocols.get("mcp").is_some();
            let reply = catalog
                .resolve(&Project {
                    manifest: Some(json!({"apiVersion":api,"address":"example.org/protocols"})),
                    documents: vec![
                        json!({"apiVersion":api,"kind":"Type","metadata":{"name":"service.v1"},
                    "spec":{"family":"Resource","machine":"none","protocols":protocols,
                        "offers":[c.qualified("object-management.v1")]}}),
                    ],
                    directory: None,
                })
                .unwrap()
                .reply;
            assert_eq!(reply["accepted"], expected, "{reply}");
            if !expected {
                assert_eq!(reply["diagnostics"][0]["ruleId"], "CTR-018");
            }
        }
    }

    #[test]
    fn ctr_006_reports_decoded_overlaps_and_prv_016_protects_the_whole_schemes_list() {
        let control =
            |changes| json!({"metadata":{"name":"configure.v1"},"spec":{"changes":changes}});
        let faults = super::overlapping_changes(
            "project",
            &control(json!({
                "whole":"/a~1b","part":"/a~1b/~0member","different":"/a"
            })),
        );
        assert_eq!(faults.len(), 1);
        let message = faults[0]["message"]["text"].as_str().unwrap();
        for entry in ["whole", "part", "/a~1b", "/a~1b/~0member"] {
            assert!(message.contains(entry));
        }
        let changes = |pointer| super::changes_schemes(&json!({"changes":{"input":pointer}}));
        for pointer in ["", "/schemes", "/schemes/0"] {
            assert!(changes(pointer));
        }
        for pointer in ["/schemesExtra", "/schemes~1extra"] {
            assert!(!changes(pointer));
        }
    }

    use super::*;
    #[test]
    fn secret_type_faults_name_every_control_and_capability() {
        let doc = json!({"metadata":{"name":"store.v1"},"spec":{"family":"Resource","machine":{},"controls":["#first.v1","#second.v1"]}});
        let offers = [
            ("core#secret.v1", ("core".into(), "secret.v1".into())),
            ("#another.v1", ("project".into(), "another.v1".into())),
        ];
        let faults = secret_type_faults("project", &doc, &offers);
        assert_eq!(
            faults,
            [
                diag(
                    "SEC-005",
                    "project: secret store Type store.v1 lists control #first.v1"
                ),
                diag(
                    "SEC-005",
                    "project: secret store Type store.v1 lists control #second.v1"
                ),
                diag(
                    "SEC-005",
                    "project: secret store Type store.v1 offers capabilities core#secret.v1, #another.v1"
                ),
            ]
        );
        let lookalike = [("#secret.v1", ("project".into(), "secret.v1".into()))];
        assert!(secret_type_faults("project", &doc, &lookalike).is_empty());
    }

    #[test]
    fn sign_in_login_faults_name_duplicates_and_overlaps() {
        let redirect = json!({
            "name": "browser",
            "return": "redirect",
            "authorization": "https://example.org/authorize",
            "clientId": "c1",
            "redirect": {"host": "127.0.0.1", "ports": [8400, 8401], "path": "/callback"},
            "carried": true
        });
        let device = json!({
            "name": "device",
            "return": "device",
            "authorization": "https://example.org/device",
            "clientId": "c1"
        });
        let page = json!({
            "name": "page",
            "return": "page",
            "authorization": "https://example.org/authorize",
            "clientId": "c1",
            "page": "https://example.org/code",
            "carried": false
        });
        let service = json!({
            "name": "service",
            "return": "service",
            "authorization": "https://example.org/authorize",
            "clientId": "c1",
            "page": "https://example.org/code"
        });

        let faults = |first: &Value, second: &Value| sign_in_login_faults(&json!([first, second]));
        assert_eq!(faults(&redirect, &device), Vec::<String>::new());

        let device_text = concat!(
            r#"logins 0 "device" and 1 "device-2" could both pass IFC-"#,
            "049's checks for one URL: both are device logins with the same authorization origin and path"
        );
        let mut other_device = device.clone();
        other_device["name"] = json!("device-2");
        other_device["clientId"] = json!("c2");
        assert_eq!(faults(&device, &other_device), [device_text]);
        other_device["clientId"] = json!("c1");
        other_device["authorization"] = json!("https://EXAMPLE.org:443/device");
        assert_eq!(faults(&device, &other_device), [device_text]);

        let mut other_redirect = redirect.clone();
        other_redirect["name"] = json!("browser-any");
        other_redirect["redirect"]["ports"] = json!("any");
        let redirect_text = concat!(
            r#"logins 0 "browser" and 1 "browser-any" could both pass IFC-"#,
            "049's checks for one URL: both are redirect logins with the same authorization origin and path, client ID, host and path, and ports that overlap"
        );
        assert_eq!(faults(&redirect, &other_redirect), [redirect_text]);
        other_redirect["redirect"]["ports"] = json!([8401.0]);
        assert_eq!(faults(&redirect, &other_redirect), [redirect_text]);
        other_redirect["name"] = json!("browser-2");
        other_redirect["redirect"]["ports"] = json!([8402]);
        assert_eq!(faults(&redirect, &other_redirect), Vec::<String>::new());
        other_redirect["redirect"]["ports"] = json!([8400, 8401]);
        other_redirect["redirect"]["host"] = json!("localhost");
        assert_eq!(faults(&redirect, &other_redirect), Vec::<String>::new());
        other_redirect["redirect"]["host"] = json!("127.0.0.1");
        other_redirect["clientId"] = json!("c2");
        assert_eq!(faults(&redirect, &other_redirect), Vec::<String>::new());

        assert_eq!(
            faults(&page, &service),
            [concat!(
                r#"logins 0 "page" and 1 "service" could both pass IFC-"#,
                "049's checks for one URL: both return to the same page with the same authorization origin and path and client ID"
            )]
        );
        let mut same_name = redirect.clone();
        same_name["redirect"]["ports"] = json!([8402]);
        assert_eq!(
            faults(&redirect, &same_name),
            [r#"logins 0 and 1 are both named "browser""#]
        );
        let mut mixed = redirect.clone();
        mixed["authorization"] = json!("https://example.org/device");
        assert_eq!(faults(&device, &mixed), Vec::<String>::new());
    }

    #[test]
    fn login_place_control_pointers_compare_decoded_reference_tokens() {
        for (a, b) in [
            ("/tools/directory", "/tools/directory"),
            ("/tools/directory/child", "/tools/directory"),
            ("/tools", "/tools/directory"),
            ("", "/tools/directory"),
            ("/a~1b/~0c", "/a~1b"),
            ("/a~01b/child", "/a~01b"),
        ] {
            assert!(pointers_reach(a, b), "{a} must reach {b}");
            assert!(pointers_reach(b, a), "{b} must reach {a}");
        }
        for (a, b) in [
            ("/dir", "/directory"),
            ("/tools/a", "/tools/b"),
            ("/a~1b", "/a"),
            ("/a~01b", "/a~1b"),
        ] {
            assert!(!pointers_reach(a, b), "{a} must not reach {b}");
            assert!(!pointers_reach(b, a), "{b} must not reach {a}");
        }
        assert!(pointer_tokens("").is_empty());
        assert_eq!(pointer_tokens("/"), [""]);
    }
    fn login_place_binding_result(
        schema: Value,
        pointer: &str,
    ) -> std::result::Result<bool, String> {
        let scope = |address: &str, contracts| Scope {
            address: address.into(),
            version: None,
            manifest: BTreeMap::new(),
            contracts,
            exports: None,
        };
        binding_parts(
            &Environment {
                scopes: BTreeMap::from([
                    ("project".into(), scope("project", BTreeMap::new())),
                    (
                        "core".into(),
                        scope(
                            "core",
                            BTreeMap::from([(
                                "secret-reference.v1".into(),
                                json!({"kind":"Schema","spec":{"type":"object"}}),
                            )]),
                        ),
                    ),
                ]),
            },
            vec![BindingPart {
                scope: "project".into(),
                root: schema.clone(),
                schema,
                secret: false,
                resource: false,
                schema_path: String::new(),
            }],
            &pointer_tokens(pointer),
            "core",
            true,
        )
    }
    #[test]
    fn login_place_rule_a_names_the_member_and_the_cause() {
        for (pointer, schema, expected) in [
            (
                "/directory",
                json!({"type":"object","properties":{"directory":{"type":"string"}}}),
                "rule (a): a branch of the schema does not list /directory under required",
            ),
            (
                "/tools/directory",
                json!({"type":"object","properties":{"tools":{"type":"object","properties":{"directory":{"type":"string"}},"required":["directory"]}}}),
                "rule (a): a branch of the schema does not list /tools under required",
            ),
            (
                "/tools/directory",
                json!({"type":"object","properties":{"tools":{"type":["object","null"],"properties":{"directory":{"type":"string"}},"required":["directory"]}},"required":["tools"]}),
                "rule (a): in a branch of the schema, the value holding /tools/directory may be other than an object, so /tools/directory may be absent",
            ),
            (
                "/a~1b",
                json!({"type":"object","required":["a/b"]}),
                "rule (a): a branch of the schema describes /a~1b under none of properties, patternProperties and additionalProperties",
            ),
            (
                "/directory",
                json!({"type":"object","properties":{"directory":{"type":"string"}},"anyOf":[{"required":["directory"]},{}]}),
                "rule (a): a branch of the schema does not list /directory under required",
            ),
        ] {
            assert_eq!(
                login_place_binding_result(schema, pointer),
                Err(expected.into())
            );
        }
    }
    #[test]
    fn login_place_rule_b_names_the_admitted_types() {
        for (leaf, expected) in [
            (json!({"type":["string","null"]}), Ok(true)),
            (json!({"anyOf":[{"type":"string"},{"type":"null"}]}), Ok(true)),
            (json!({"type":["string","number"]}), Err("rule (b): in a branch of the schema, the place admits number, where only string and null are allowed".into())),
            (json!({"type":"integer"}), Err("rule (b): in a branch of the schema, the place admits number, where only string and null are allowed".into())),
            (json!({"type":["boolean","array"]}), Err("rule (b): in a branch of the schema, the place admits boolean and array, where only string and null are allowed".into())),
            (json!({"anyOf":[{"type":"string"},{"type":"object"}]}), Err("rule (b): in a branch of the schema, the place admits object, where only string and null are allowed".into())),
            (json!({}), Err("rule (b): in a branch of the schema, the place admits boolean, number, array and object, where only string and null are allowed".into())),
            (json!({"$ref":"core#secret-reference.v1"}), Err("rule (b): in a branch of the schema, the place admits boolean, number, array and object, where only string and null are allowed".into())),
        ] {
            let schema = json!({"type":"object","properties":{"directory":leaf},"required":["directory"]});
            assert_eq!(login_place_binding_result(schema, "/directory"), expected);
        }
    }
    #[test]
    fn login_place_rule_c_names_each_input_pointer_and_relation() {
        for (changes, expected) in [
            (
                json!({"tools":"/tools"}),
                Some(
                    r#"rule (c): control #set-tools.v1 reaches the place: input "tools" sets "/tools", which lies over the place"#,
                ),
            ),
            (
                json!({"d":"/tools/directory"}),
                Some(
                    r#"rule (c): control #set-tools.v1 reaches the place: input "d" sets "/tools/directory", which equals the place"#,
                ),
            ),
            (
                json!({"a":"/tools/directory/x","b":"/other","c":"/tools/directory/y"}),
                Some(
                    r#"rule (c): control #set-tools.v1 reaches the place: input "a" sets "/tools/directory/x", which lies inside the place; input "c" sets "/tools/directory/y", which lies inside the place"#,
                ),
            ),
            (
                json!({"whole":""}),
                Some(
                    r#"rule (c): control #set-tools.v1 reaches the place: input "whole" sets "", which lies over the place"#,
                ),
            ),
            (
                json!({"say \"hi\"":"/tools/directory"}),
                Some(
                    r#"rule (c): control #set-tools.v1 reaches the place: input "say \"hi\"" sets "/tools/directory", which equals the place"#,
                ),
            ),
            (json!({"x":"/tools/dir","y":"/toolsdirectory"}), None),
        ] {
            assert_eq!(
                login_place_control_fault(
                    "#set-tools.v1",
                    &json!({"changes":changes}),
                    "/tools/directory"
                ),
                expected.map(str::to_owned)
            );
        }
    }
    #[test]
    fn listed_control_faults_name_each_rule_of_ctr_006() {
        let input = json!({"type":"object","properties":{"revision":{"type":"string"},"limit":{"type":"integer"}},"required":["revision"]});
        let mut no_required = input.clone();
        no_required.as_object_mut().unwrap().remove("required");
        let mut no_revision = input.clone();
        no_revision["properties"]
            .as_object_mut()
            .unwrap()
            .remove("revision");
        for (spec, expected) in [
            (
                json!({"inputSchema":input,"outputSchema":{"type":"object","properties":{"revision":{"type":"string"}}},"changes":{"limit":"/limit"}}),
                None,
            ),
            (
                json!({"changes":{"limit":"/limit"}}),
                Some(
                    "its inputSchema does not declare the input revision under properties; its inputSchema does not list revision under required",
                ),
            ),
            (
                json!({"inputSchema":no_required}),
                Some("its inputSchema does not list revision under required"),
            ),
            (
                json!({"inputSchema":no_revision}),
                Some("its inputSchema does not declare the input revision under properties"),
            ),
            (
                json!({"inputSchema":input,"outputSchema":{"type":"object","properties":{"settings":{"type":"object"}}},"changes":{"limit":"/limit"}}),
                Some("its outputSchema declares the output settings"),
            ),
            (
                json!({"outputSchema":{"type":"object","properties":{"settings":{"type":"object"}}},"changes":{"limit":"/limit"}}),
                Some(
                    "its inputSchema does not declare the input revision under properties; its inputSchema does not list revision under required; its outputSchema declares the output settings",
                ),
            ),
        ] {
            assert_eq!(listed_control_faults(&spec), expected.map(str::to_owned));
        }
    }
    fn compare_defaults(earlier: &Project, later: &Project) -> Vec<Value> {
        let scopes = [("old", earlier), ("new", later)]
            .into_iter()
            .map(|(key, p)| {
                (
                    key.into(),
                    Scope {
                        address: "example.org/test".into(),
                        version: None,
                        manifest: BTreeMap::new(),
                        contracts: index(p),
                        exports: Some(
                            strings(&manifest(p), "exports")
                                .map(str::to_owned)
                                .collect(),
                        ),
                    },
                )
            })
            .collect();
        release_default_diagnostics(&Environment { scopes }, "old", "new", "builtin").unwrap()
    }
    #[test]
    fn release_defaults_visit_schema_locations_and_escape_property_pointers() {
        let project = |schema| Project {
            manifest: Some(json!({"exports":["test.v1"]})),
            documents: vec![
                json!({"kind":"Type","metadata":{"name":"test.v1"},"spec":{"schema":schema}}),
            ],
            directory: None,
        };
        let old = project(json!({"type":"object","properties":{"kept":{"default":1}}}));
        let later = project(json!({"type":"object","properties":{
            "kept":{"default":1}, "optional":{"type":"string"},
            "array":{"items":{"properties":{"a/b~c":{"default":false}}}},
            "data":{"const":{"properties":{"fake":{"default":1}}}}
        },"$defs":{"nested":{"properties":{"depth":{"default":null}}}}}));
        let diagnostics = compare_defaults(&old, &later);
        assert_eq!(diagnostics.len(), 2);
        assert!(diagnostics.iter().all(|d| d["ruleId"] == "NAM-024"));
        let messages = diagnostics
            .iter()
            .map(|d| d["message"]["text"].as_str().unwrap())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            messages.contains("/spec/schema/properties/array/items/properties/a~1b~0c/default")
        );
        assert!(messages.contains("/spec/schema/$defs/nested/properties/depth/default"));
        assert!(compare_defaults(&old, &old).is_empty());
    }
    #[test]
    fn release_defaults_follow_pinned_contracts_and_local_roots_with_cycles() {
        let ty = json!({"kind":"Type","spec":{"schema":{"properties":{
            "settings":{"$ref":"example.org/settings#settings.v1"}
        }}}});
        let schema = |value| {
            json!({"kind":"Schema","spec":{
                "$defs":{"node":{"properties":{
                    "a/b~c":{"default":value},
                    "next":{"$ref":"#/$defs/node"}
                }}},
                "$ref":"#/$defs/node"
            }})
        };
        let mut scopes = BTreeMap::new();
        for (scope, dependency, value) in [("old", "old-dep", false), ("new", "new-dep", true)] {
            scopes.insert(
                scope.into(),
                Scope {
                    address: "example.org/types".into(),
                    version: None,
                    manifest: BTreeMap::from([("example.org/settings".into(), dependency.into())]),
                    contracts: BTreeMap::from([("test.v1".into(), ty.clone())]),
                    exports: Some(vec!["test.v1".into()]),
                },
            );
            scopes.insert(
                dependency.into(),
                Scope {
                    address: "example.org/settings".into(),
                    version: None,
                    manifest: BTreeMap::new(),
                    contracts: BTreeMap::from([("settings.v1".into(), schema(value))]),
                    exports: Some(vec!["settings.v1".into()]),
                },
            );
        }
        let env = Environment { scopes };
        let diagnostics = release_default_diagnostics(&env, "old", "new", "builtin").unwrap();
        assert!(diagnostics.iter().any(|d| d["message"]["text"] ==
            "contract test.v1: changed default at /spec/schema/properties/settings/properties/a~1b~0c/default"));
        assert!(diagnostics.iter().all(|d| d["ruleId"] == "NAM-024"));
        assert!(
            release_default_diagnostics(&env, "old", "old", "builtin")
                .unwrap()
                .is_empty()
        );
    }
    #[test]
    fn submitted_digest_uses_jcs_numbers_and_utf16_member_order() {
        let p = Project {
            manifest: Some(json!({"z":-0.0,"a":1e-7,"b":1e21,"😀":1,"\u{e000}":2})),
            documents: vec![],
            directory: None,
        };
        // Independent SHA-256 of the JCS text (UTF-16 orders the astral key before U+E000).
        assert_eq!(
            project_digest(&p).unwrap(),
            "sha256:5a88a814374add54c902454384cdfa8d3f104ac533968bc3f4cf7a54dc8f01c5"
        );
    }
}
