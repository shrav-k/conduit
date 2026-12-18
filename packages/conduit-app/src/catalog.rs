//! Reviewed operations for generated read forms. A descriptor supplies validation, never a grant.
use crate::{Local, forms::Field};
use conduit_client::operation::Descriptor;
use conduit_loader::{Syntax, read_text};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, sync::OnceLock};

pub(crate) const CORE: &str = "github.com/shrav-k/conduit/core";
pub(crate) const TRACKER: &str = "example.org/conduit/tracker";
const CONTRACTS: &str = include_str!("../../tracker/contracts.yaml");

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Read {
    List,
    Inspect,
    StoreSize,
    Issues,
    Issue,
}

impl Read {
    pub fn operation(self) -> &'static str {
        match self {
            Self::List => "github.com/shrav-k/conduit/core#list.v1",
            Self::Inspect => "github.com/shrav-k/conduit/core#inspect.v1",
            Self::StoreSize => "github.com/shrav-k/conduit/core#store-size.v1",
            Self::Issues => "example.org/conduit/tracker#list-issues.v1",
            Self::Issue => "example.org/conduit/tracker#read-issue.v1",
        }
    }

    pub fn from_operation(operation: &str) -> Result<Self, Local> {
        READS
            .into_iter()
            .find(|read| read.operation() == operation)
            .ok_or(Local::Withheld)
    }
}
const READS: [Read; 5] = [
    Read::List,
    Read::Inspect,
    Read::StoreSize,
    Read::Issues,
    Read::Issue,
];

pub(crate) struct Definition {
    pub descriptor: Descriptor,
    pub fields: Field,
    pub output: jsonschema::Validator,
}

pub(crate) struct Catalog {
    pub reads: BTreeMap<Read, Definition>,
    pub effects: BTreeMap<String, String>,
    pub management: Vec<String>,
    pub tracker_digest: String,
}

fn documents(source: &str) -> Result<Vec<Value>, Local> {
    Ok(read_text(Syntax::Yaml, source)
        .map_err(|_| Local::Schema)?
        .into_iter()
        .map(|doc| doc.to_json())
        .collect())
}

fn string(v: &Value) -> Result<&str, Local> {
    v.as_str().ok_or(Local::Schema)
}

pub(crate) fn ordinary(spec: &Value) -> bool {
    spec.is_object()
        && spec.get("changes").is_none()
        && spec.get("effect").is_none()
        && ["startsModelWork", "destroysData", "reservedToRoot"]
            .iter()
            .all(|key| spec.get(key).is_none_or(|v| v == false))
}

impl Catalog {
    pub fn pinned() -> Result<&'static Self, Local> {
        static CATALOG: OnceLock<Result<Catalog, Local>> = OnceLock::new();
        CATALOG.get_or_init(Self::load).as_ref().map_err(|e| *e)
    }

    pub(crate) fn load() -> Result<Self, Local> {
        let mut documents_by_id = BTreeMap::new();
        let mut index = Schemas::default();
        for (owner, manifest, files) in [
            (
                CORE,
                include_str!("../../../spec/core/conduit.yaml"),
                &[
                    include_str!("../../../spec/core/operations.yaml"),
                    include_str!("../../../spec/core/templates.yaml"),
                    include_str!("../../../spec/core/results.yaml"),
                    include_str!("../../../spec/core/references.yaml"),
                    include_str!("../../../spec/schemas/contracts.yaml"),
                    include_str!("../../../spec/schemas/document.yaml"),
                    include_str!("../../../spec/schemas/envelope.yaml"),
                    include_str!("../../../spec/schemas/manifest.yaml"),
                    include_str!("../../../spec/schemas/objects.yaml"),
                    include_str!("../../../spec/schemas/schema.yaml"),
                    include_str!("../../../spec/schemas/sectioned.yaml"),
                    include_str!("../../../spec/schemas/templates.yaml"),
                    include_str!("../../../spec/schemas/values.yaml"),
                ][..],
            ),
            (
                TRACKER,
                include_str!("../../tracker/conduit.yaml"),
                &[CONTRACTS][..],
            ),
        ] {
            let manifest = documents(manifest)?.pop().ok_or(Local::Schema)?;
            if manifest["address"] != owner {
                return Err(Local::Schema);
            }
            let exports = manifest["exports"].as_array().ok_or(Local::Schema)?;
            for file in files {
                for doc in documents(file)? {
                    let name = &doc["metadata"]["name"];
                    if !exports.contains(name) {
                        continue;
                    }
                    let key = format!("{owner}#{}", string(name)?);
                    if doc["kind"] == "Schema" {
                        index.0.insert(key.clone(), doc["spec"].clone());
                    }
                    if documents_by_id.insert(key, doc).is_some() {
                        return Err(Local::Schema);
                    }
                }
            }
        }
        let mut reads = BTreeMap::new();
        for read in READS {
            let key = read.operation();
            let doc = documents_by_id.get(key).ok_or(Local::Schema)?;
            let spec = &doc["spec"];
            if doc["kind"] != "Operation" || !ordinary(spec) {
                return Err(Local::Withheld);
            }
            let (owner, _) = key.split_once('#').ok_or(Local::Schema)?;
            // TPL-010 only narrows controls. The page cannot supply control arguments.
            let input = index.input(owner, &spec["inputSchema"], None)?;
            let output = index.bundle(owner, &spec["outputSchema"])?;
            let descriptor = Descriptor::new(key, &input, &output).map_err(|_| Local::Schema)?;
            reads.insert(
                read,
                Definition {
                    descriptor,
                    fields: Field::generate(&input, read == Read::Inspect)?,
                    output: conduit_loader::compile(&output).map_err(|_| Local::Schema)?,
                },
            );
        }
        let management = &documents_by_id
            .get(&format!("{CORE}#root"))
            .ok_or(Local::Schema)?["spec"]["conduits"]["management"];
        if management["target"] != json!({"kind":"Resource","name":"management"})
            || management["from"] != format!("{CORE}#root-management")
        {
            return Err(Local::Schema);
        }
        let template = documents_by_id
            .get(string(&management["from"])?)
            .ok_or(Local::Schema)?;
        Ok(Self {
            reads,
            effects: documents_by_id
                .iter()
                .filter(|(_, doc)| doc["kind"] == "Operation")
                .filter_map(|(key, doc)| {
                    Some((key.clone(), doc["spec"]["effect"].as_str()?.to_owned()))
                })
                .collect(),
            management: serde_json::from_value(template["spec"]["operations"].clone())
                .map_err(|_| Local::Schema)?,
            tracker_digest: format!("sha256:{:x}", Sha256::digest(CONTRACTS)),
        })
    }
}

// SCH-015 and IFC-033. Keep each document's pointer base even inside a narrowed
// argument. A copy under $defs is shared by all references to the same contract.
#[derive(Default)]
pub(crate) struct Schemas(pub BTreeMap<String, Value>);

fn token(name: &str) -> String {
    name.replace('~', "~0")
        .replace('/', "~1")
        .replace('#', "%23")
}

impl Schemas {
    pub fn input(
        &self,
        owner: &str,
        schema: &Value,
        template: Option<(&str, &Value)>,
    ) -> Result<Value, Local> {
        let mut input = schema.clone();
        let mut defs = Map::new();
        let mut narrowed = BTreeMap::new();
        if let Some((source, controls)) = template {
            for (key, rule) in controls.as_object().ok_or(Local::Schema)? {
                if input["properties"].get(key).is_none() {
                    return Err(Local::Schema);
                }
                let mut addition = rule.get("schema").ok_or(Local::Schema)?.clone();
                let pointer = format!("/properties/{}/allOf/1", token(key));
                self.rewrite(&mut addition, source, &pointer, &mut defs, &BTreeMap::new())?;
                narrowed.insert(key.clone(), addition);
            }
        }
        self.rewrite(&mut input, owner, "", &mut defs, &narrowed)?;
        for (key, addition) in narrowed {
            let place = &mut input["properties"][key];
            *place = json!({"allOf":[place,addition]});
        }
        Self::finish(input, defs)
    }

    pub fn bundle(&self, owner: &str, schema: &Value) -> Result<Value, Local> {
        self.input(owner, schema, None)
    }

    fn finish(mut schema: Value, defs: Map<String, Value>) -> Result<Value, Local> {
        if schema["type"] != "object" {
            return Err(Local::Schema);
        }
        if schema.get("$defs").is_some()
            && schema["$defs"]
                .as_object()
                .is_none_or(|m| m.keys().any(|k| k.contains('#')))
        {
            return Err(Local::Schema);
        }
        if !defs.is_empty() {
            let root = schema.as_object_mut().ok_or(Local::Schema)?;
            root.entry("$defs")
                .or_insert_with(|| json!({}))
                .as_object_mut()
                .ok_or(Local::Schema)?
                .extend(defs);
        }
        Ok(schema)
    }

    fn rewrite(
        &self,
        schema: &mut Value,
        owner: &str,
        base: &str,
        defs: &mut Map<String, Value>,
        narrowed: &BTreeMap<String, Value>,
    ) -> Result<(), Local> {
        if schema.is_boolean() {
            return Ok(());
        }
        for (keyword, v) in schema.as_object_mut().ok_or(Local::Schema)? {
            match keyword.as_str() {
                "$ref" => {
                    let reference = string(v)?;
                    let (addr, name) = reference.split_once('#').ok_or(Local::Schema)?;
                    if addr.is_empty() && (name.is_empty() || name.starts_with('/')) {
                        let mut pointer = name.to_owned();
                        for key in narrowed.keys() {
                            let path = format!("/properties/{}", token(key));
                            if pointer == path || pointer.starts_with(&(path.clone() + "/")) {
                                pointer.insert_str(path.len(), "/allOf/0");
                                break;
                            }
                        }
                        *v = json!(format!("#{base}{pointer}"));
                    } else {
                        let package = if addr.is_empty() { owner } else { addr };
                        let key = format!("{package}#{name}");
                        let path = format!("/$defs/{}", token(&key));
                        if !defs.contains_key(&key) {
                            let mut copy = self.0.get(&key).ok_or(Local::Schema)?.clone();
                            // Reserve before descent for recursive references.
                            defs.insert(key.clone(), Value::Null);
                            self.rewrite(&mut copy, package, &path, defs, &BTreeMap::new())?;
                            defs.insert(key, copy);
                        }
                        *v = json!(format!("#{path}"));
                    }
                }
                "$defs" | "properties" | "patternProperties" | "dependentSchemas" => {
                    for sub in v.as_object_mut().ok_or(Local::Schema)?.values_mut() {
                        self.rewrite(sub, owner, base, defs, narrowed)?;
                    }
                }
                "oneOf" | "allOf" | "anyOf" | "prefixItems" => {
                    for sub in v.as_array_mut().ok_or(Local::Schema)? {
                        self.rewrite(sub, owner, base, defs, narrowed)?;
                    }
                }
                "not"
                | "items"
                | "if"
                | "then"
                | "else"
                | "propertyNames"
                | "contains"
                | "additionalProperties" => self.rewrite(v, owner, base, defs, narrowed)?,
                _ => {} // A literal in a const, enum, example or default is data.
            }
        }
        Ok(())
    }
}
