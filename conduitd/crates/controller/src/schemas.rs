//! Authored schemas (SCH-001/009/015/016/019) and standalone tools (IFC-033).
//! All package snapshots are supplied values. No I/O or ambient resolver is used.
use crate::{Context, Decision, Result, decision};
use conduit_loader::formats;
#[path = "schema_validation.rs"]
mod compile;
#[path = "schema_defaults.rs"]
mod defaults;
#[path = "schema_diagnostics.rs"]
mod diagnostics;
#[path = "schema_references.rs"]
mod references;
use compile::{Adapted, Compiled};
pub(crate) use references::Purpose;
#[path = "schemas_partial.rs"]
mod partial;
pub(crate) use partial::{Domain, Hole, Holes, Presence};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Scope {
    pub address: String,
    pub version: Option<String>,
    /// Address -> exact supplied scope, including the selected release (NAM-014).
    pub manifest: BTreeMap<String, String>,
    pub contracts: BTreeMap<String, Value>,
    /// Present on catalog-derived package scopes; old standalone schema fixtures omit it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exports: Option<Vec<String>>,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Environment {
    pub scopes: BTreeMap<String, Scope>,
}
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Contract(String, String);

pub(crate) fn token(s: &str) -> String {
    s.replace('~', "~0").replace('/', "~1")
}
fn fragment(s: &str) -> String {
    s.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-._~!$&'()*+,;=:@/?".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}
pub(crate) use conduit_loader::decode_fragment as unfragment;
/// Visit schema positions only, never annotation or object data.
pub(crate) fn walk<F>(schema: &mut Value, at: &str, visit: &mut F) -> Result<()>
where
    F: FnMut(&mut Map<String, Value>, &str) -> Result<()> + ?Sized,
{
    let Some(map) = schema.as_object_mut() else {
        return Ok(());
    };
    crate::work::step();
    visit(map, at)?;
    for key in [
        "properties",
        "$defs",
        "patternProperties",
        "dependentSchemas",
        "x-conduit-patterns",
    ] {
        if let Some(children) = map.get_mut(key).and_then(Value::as_object_mut) {
            for (name, sub) in children {
                walk(sub, &format!("{at}/{key}/{}", token(name)), visit)?;
            }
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
        if let Some(sub) = map.get_mut(key) {
            walk(sub, &format!("{at}/{key}"), visit)?;
        }
    }
    for key in ["allOf", "anyOf", "oneOf", "prefixItems"] {
        if let Some(children) = map.get_mut(key).and_then(Value::as_array_mut) {
            for (i, sub) in children.iter_mut().enumerate() {
                walk(sub, &format!("{at}/{key}/{i}"), visit)?;
            }
        }
    }
    Ok(())
}
/// Visit schema positions only, never annotation or object data.
pub(crate) fn inspect<'a, F>(schema: &'a Value, at: &str, visit: &mut F) -> Result<()>
where
    F: FnMut(&'a Value, &str) -> Result<()> + ?Sized,
{
    let Some(map) = schema.as_object() else {
        return Ok(());
    };
    crate::work::step();
    visit(schema, at)?;
    for key in [
        "properties",
        "$defs",
        "patternProperties",
        "dependentSchemas",
        "x-conduit-patterns",
    ] {
        if let Some(children) = map.get(key).and_then(Value::as_object) {
            for (name, sub) in children {
                inspect(sub, &format!("{at}/{key}/{}", token(name)), visit)?;
            }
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
        if let Some(sub) = map.get(key) {
            inspect(sub, &format!("{at}/{key}"), visit)?;
        }
    }
    for key in ["allOf", "anyOf", "oneOf", "prefixItems"] {
        if let Some(children) = map.get(key).and_then(Value::as_array) {
            for (i, sub) in children.iter().enumerate() {
                inspect(sub, &format!("{at}/{key}/{i}"), visit)?;
            }
        }
    }
    Ok(())
}
impl Environment {
    pub(crate) fn schema_reference(
        &self,
        scope: &str,
        root: &Value,
        reference: &str,
        core: &str,
    ) -> Result<(String, Value)> {
        if reference == "#" || reference.starts_with("#/") {
            return Ok((
                scope.into(),
                root.pointer(&unfragment(&reference[1..])?)
                    .ok_or("missing local schema pointer")?
                    .clone(),
            ));
        }
        let c = self.resolve(scope, reference, core)?;
        Ok((c.0.clone(), self.schema(&c)?.clone()))
    }
    fn scope(&self, scope: &str) -> Result<&Scope> {
        self.scopes
            .get(scope)
            .ok_or_else(|| format!("unknown scope {scope}"))
    }
    fn resolve(&self, scope: &str, reference: &str, core: &str) -> Result<Contract> {
        let (address, name) = reference
            .split_once('#')
            .ok_or("SCH-015: malformed contract reference")?;
        let own = self.scope(scope)?;
        let target = if address.is_empty() || address == own.address {
            scope.to_owned()
        } else if address == core {
            self.scopes
                .iter()
                .find(|(_, s)| s.address == core)
                .map(|(k, _)| k.clone())
                .ok_or("NAM-020: missing core snapshot")?
        } else {
            own.manifest
                .get(address)
                .cloned()
                .ok_or_else(|| format!("NAM-014: no pin for {address} in {scope}"))?
        };
        let held = self.scope(&target)?;
        if target != scope
            && held
                .exports
                .as_ref()
                .is_some_and(|e| !e.iter().any(|e| e == name))
        {
            return Err(format!("PKG-018: {reference} is not exported"));
        }
        if !address.is_empty() && held.address != address {
            return Err("NAM-014: pin address differs".into());
        }
        if !held.contracts.contains_key(name) {
            return Err(format!("SCH-015: unresolved {reference}"));
        }
        Ok(Contract(target, name.into()))
    }
    fn schema(&self, c: &Contract) -> Result<&Value> {
        let doc = &self.scope(&c.0)?.contracts[&c.1];
        if doc["kind"] != "Schema" {
            return Err(format!("SCH-015: {} is not a Schema", c.1));
        }
        doc.get("spec").ok_or("Schema has no spec".into())
    }
    fn key(&self, c: &Contract) -> Result<String> {
        let s = self.scope(&c.0)?;
        Ok(format!(
            "{}{}#{}",
            s.address,
            s.version
                .as_ref()
                .map(|v| format!("@{v}"))
                .unwrap_or_default(),
            c.1
        ))
    }
    fn uri(&self, c: &Contract) -> Result<String> {
        let index = self
            .scopes
            .keys()
            .position(|s| s == &c.0)
            .ok_or("missing scope")?;
        Ok(format!("urn:conduit:s{index}:{}", c.1))
    }
    pub fn publish_schema(&self, scope: &str, schema: &Value, core: &str) -> Result<Value> {
        let mut root = schema.clone();
        // Booleans cannot hold $defs. The wrapper preserves their meaning.
        if !root.is_object() {
            root = json!({"allOf":[root]});
        }
        let mut todo = BTreeSet::new();
        self.rewrite(&mut root, scope, "", core, &mut todo)?;
        self.finish_bundle(root, todo, core)
    }
    fn finish_bundle(
        &self,
        mut root: Value,
        mut todo: BTreeSet<Contract>,
        core: &str,
    ) -> Result<Value> {
        let mut copies = BTreeMap::new();
        while let Some(c) = todo.pop_first() {
            crate::work::step();
            let key = self.key(&c)?;
            if copies.contains_key(&key) {
                continue;
            }
            let mut copy = self.schema(&c)?.clone();
            copies.insert(key.clone(), Value::Null); // mark before following recursion
            self.rewrite(
                &mut copy,
                &c.0,
                &format!("/$defs/{}", token(&key)),
                core,
                &mut todo,
            )?;
            copies.insert(key, copy);
        }
        if !copies.is_empty() {
            let defs = root
                .as_object_mut()
                .ok_or("schema root")?
                .entry("$defs")
                .or_insert(json!({}))
                .as_object_mut()
                .ok_or("invalid $defs")?;
            for (key, copy) in copies {
                if defs.insert(key, copy).is_some() {
                    return Err("IFC-033: reserved root $defs key".into());
                }
            }
        }
        Ok(root)
    }
    fn rewrite(
        &self,
        schema: &mut Value,
        scope: &str,
        prefix: &str,
        core: &str,
        todo: &mut BTreeSet<Contract>,
    ) -> Result<()> {
        walk(schema, "", &mut |map, _| {
            if let Some(reference) = map.get("$ref").and_then(Value::as_str) {
                let pointer = if reference == "#" || reference.starts_with("#/") {
                    format!("{prefix}{}", unfragment(&reference[1..])?)
                } else {
                    let c = self.resolve(scope, reference, core)?;
                    self.schema(&c)?;
                    let pointer = format!("/$defs/{}", token(&self.key(&c)?));
                    todo.insert(c);
                    pointer
                };
                map.insert("$ref".into(), json!(format!("#{}", fragment(&pointer))));
            }
            Ok(())
        })
    }
}

/// Standalone validation has no package resolver. First check every schema-position $ref
/// is a local fragment and resolves in the supplied definition, then compile with the loader.
pub fn standalone_valid(schema: &Value, value: &Value) -> Result<bool> {
    standalone_validator(schema, value)?.is_valid(value)
}

pub(crate) fn standalone_validator(schema: &Value, value: &Value) -> Result<Compiled> {
    compile::standalone(schema, value)
}

pub(crate) struct SchemaFailure {
    pub(crate) instance_pointer: String,
    pub(crate) keyword: String,
    message: String,
}

impl std::fmt::Display for SchemaFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl Environment {
    /// Report only schema-defined coordinates. Validator messages and dynamic
    /// object keys may contain data from a malformed report.
    pub(crate) fn first_core_failure(
        &self,
        core: &str,
        name: &str,
        value: &Value,
    ) -> Result<Option<(String, String)>> {
        let (scope, _) = self
            .scopes
            .iter()
            .find(|(_, scope)| scope.address == core)
            .ok_or("missing core schema scope")?;
        let contract = self.resolve(scope, &format!("#{name}"), core)?;
        let schema = self.schema(&contract)?;
        let published = self.publish_schema(scope, schema, core)?;
        let validator = standalone_validator(&published, value)?;
        let Some(failure) = validator
            .iter_errors(value)?
            .min_by(|a, b| a.instance_path().as_str().cmp(b.instance_path().as_str()))
        else {
            return Ok(None);
        };

        let mut fixed = String::new();
        let mut node = schema;
        for token in failure.instance_path().as_str().split('/').skip(1) {
            let child = node["properties"]
                .pointer(&format!("/{token}"))
                .or_else(|| {
                    if node["type"] == "array" && token.parse::<usize>().is_ok() {
                        node.get("items")
                    } else {
                        None
                    }
                });
            let Some(child) = child else {
                break;
            };
            fixed.push('/');
            fixed.push_str(token);
            node = child;
        }
        Ok(Some((fixed, failure.evaluation_path().into())))
    }

    pub(crate) fn failure_at(
        &self,
        scope: &str,
        root: &Value,
        pointer: &str,
        value: &Value,
        core: &str,
    ) -> Result<Option<SchemaFailure>> {
        if let Some(site) = self.schema_cycle(scope, root, core) {
            return Err(format!(
                "SUB-005 at {site}: {}",
                conduit_loader::CYCLE_REPAIR
            ));
        }
        let prepared = self.prepare(scope, root, core, &[(pointer, value)])?;
        self.prepared_failure(
            &prepared.validator(root, pointer)?,
            scope,
            root,
            pointer,
            value,
            core,
        )
    }

    fn prepared_failure(
        &self,
        validator: &Compiled,
        scope: &str,
        root: &Value,
        pointer: &str,
        value: &Value,
        core: &str,
    ) -> Result<Option<SchemaFailure>> {
        let failure = validator.first(value)?;
        Ok(failure.map(|error| {
            let at = error.instance_pointer();
            let (instance_pointer, withhold) =
                self.protect_failure(scope, root, pointer, value, core, &at);
            let message = if withhold {
                conduit_loader::secret::WITHHELD_VALUE.into()
            } else {
                format!("{error}; failing schema keyword {}", error.schema_path())
            };
            SchemaFailure {
                instance_pointer,
                keyword: error.schema_path().to_string(),
                message,
            }
        }))
    }
    fn protect_failure(
        &self,
        scope: &str,
        root: &Value,
        pointer: &str,
        value: &Value,
        core: &str,
        at: &str,
    ) -> (String, bool) {
        let protected = root.pointer(pointer).map_or_else(
            || BTreeSet::from([String::new()]),
            |schema| self.secret_paths(scope, root, schema, value, core),
        );
        let mut instance_pointer = at;
        let mut withhold = false;
        for path in &protected {
            if at == path || below_pointer(at, path) {
                withhold = true;
                // A property or index inside a protected value can itself
                // disclose part of that value. Name the protected field.
                if path.len() < instance_pointer.len() {
                    instance_pointer = path;
                }
            } else if below_pointer(path, at) {
                // An error at the containing value can print its children.
                withhold = true;
            }
        }
        (instance_pointer.to_owned(), withhold)
    }

    pub(crate) fn valid_at(
        &self,
        scope: &str,
        root: &Value,
        pointer: &str,
        value: &Value,
        core: &str,
    ) -> Result<bool> {
        if let Some(site) = self.schema_cycle(scope, root, core) {
            return Err(format!(
                "SUB-005 at {site}: {}",
                conduit_loader::CYCLE_REPAIR
            ));
        }
        self.prepare(scope, root, core, &[(pointer, value)])?
            .validator(root, pointer)?
            .is_valid(value)
    }
    pub fn check_profile(&self, scope: &str, schema: &Value, core: &str) -> Result<()> {
        let contract = self.resolve(scope, &format!("{core}#schema.v1"), core)?;
        if let Some(why) =
            self.failure_at(&contract.0, self.schema(&contract)?, "", schema, core)?
        {
            return Err(format!(
                "SUB-005: authored schema is outside the profile: {why}"
            ));
        }
        if let Some(site) = self.schema_cycle(scope, schema, core) {
            return Err(format!(
                "SUB-005 at {site}: {}",
                conduit_loader::CYCLE_REPAIR
            ));
        }
        Ok(())
    }
    pub fn valid(&self, scope: &str, schema: &Value, value: &Value, core: &str) -> Result<bool> {
        self.valid_at(scope, schema, "", value, core)
    }
    pub fn fill(
        &self,
        scope: &str,
        schema: &Value,
        value: &Value,
        operation_inputs: bool,
        core: &str,
    ) -> Result<Value> {
        if operation_inputs {
            let Some(object) = value.as_object() else {
                return Ok(value.clone());
            };
            let mut value = object.clone();
            if let Some(properties) = schema["properties"].as_object() {
                for (name, sub) in properties {
                    if !value.contains_key(name)
                        && let Some(default) = sub.get("default")
                    {
                        value.insert(name.clone(), default.clone());
                    }
                    if let Some(held) = value.get_mut(name) {
                        *held = self.filled(scope, schema, sub, held, core, 0)?;
                    }
                }
            }
            Ok(Value::Object(value))
        } else {
            self.filled(scope, schema, schema, value, core, 0)
        }
    }

    pub(crate) fn fill_control_inputs(
        &self,
        scope: &str,
        schema: &Value,
        value: &Value,
        core: &str,
    ) -> Result<Value> {
        let Some(object) = value.as_object() else {
            return Ok(value.clone());
        };
        let mut supplied = object.clone();
        // CTR-012 limits the root to named properties and additionalProperties.
        for (name, held) in &mut supplied {
            if let Some(sub) = schema["properties"]
                .get(name)
                .or_else(|| schema.get("additionalProperties"))
            {
                *held = self.filled(scope, schema, sub, held, core, 1)?;
            }
        }
        Ok(Value::Object(supplied))
    }
}

/// Schema roots held by actual authored documents; paths also locate admission diagnostics.
pub(crate) fn roots(document: &Value) -> Vec<(String, &Value)> {
    let mut roots = vec![];
    let kind = document["kind"].as_str().unwrap_or("");
    match kind {
        "Schema" => roots.push(("/spec".into(), &document["spec"])),
        "Type" => {
            if let Some(s) = document["spec"].get("schema") {
                roots.push(("/spec/schema".into(), s))
            }
        }
        "Operation" => {
            for key in ["inputSchema", "outputSchema"] {
                if let Some(s) = document["spec"].get(key) {
                    roots.push((format!("/spec/{key}"), s));
                }
            }
        }
        _ => {}
    }
    if kind == "Requirement"
        || (["Agent", "Resource", "Pool", "Fleet", "Interface", "Conduit"].contains(&kind)
            && document.get("from").is_none())
    {
        if let Some(inputs) = document["spec"]["inputs"].as_object() {
            for (name, input) in inputs {
                roots.push((
                    format!("/spec/inputs/{}/schema", token(name)),
                    &input["schema"],
                ));
            }
        }
        if let Some(controls) = document["spec"]["controls"].as_object() {
            for (name, control) in controls {
                if let Some(inputs) = control["inputs"].as_object() {
                    for (input, v) in inputs {
                        roots.push((
                            format!(
                                "/spec/controls/{}/inputs/{}/schema",
                                token(name),
                                token(input)
                            ),
                            &v["schema"],
                        ));
                    }
                }
            }
        }
    }
    roots
}
fn diagnostic(rule: &str, pointer: &str, message: &str) -> Value {
    json!({"ruleId":rule,"level":"error","message":{"text":message},"locations":[{"logicalLocations":[{"fullyQualifiedName":pointer}]}]})
}

#[derive(Clone, Copy)]
struct SchemaPosition<'a> {
    scope: &'a str,
    root: &'a Value,
    schema: &'a Value,
}

fn below_pointer(pointer: &str, parent: &str) -> bool {
    pointer
        .strip_prefix(parent)
        .is_some_and(|rest| rest.starts_with('/'))
}

impl<'a> SchemaPosition<'a> {
    fn at(self, schema: &'a Value) -> Self {
        Self { schema, ..self }
    }
}

type SecretPositions<'a> = BTreeSet<(&'a str, *const Value, *const Value, bool)>;

impl Environment {
    pub fn secret_paths(
        &self,
        scope: &str,
        root: &Value,
        schema: &Value,
        value: &Value,
        core: &str,
    ) -> BTreeSet<String> {
        // The value tree and schema graph are finite independently. An alias in
        // $defs consumes no object depth, so a depth limit cannot show safety.
        let mut pending = vec![(
            SchemaPosition {
                scope,
                root,
                schema,
            },
            value,
            String::new(),
        )];
        let mut seen = BTreeSet::new();
        let mut protected = BTreeSet::new();
        let compiled = formats::Patterns::default();
        'next: while let Some((position, value, at)) = pending.pop() {
            crate::work::step();
            if protected.contains(&at)
                || !seen.insert((
                    position.scope,
                    position.root as *const Value,
                    position.schema as *const Value,
                    value as *const Value,
                    at.clone(),
                ))
            {
                continue;
            }
            let schema = position.schema;
            if schema.is_boolean() {
                continue;
            }
            // These keywords can change the active dialect, reference scope or
            // applicable subschemas. They are outside Conduit's schema profile.
            if !schema.is_object()
                || [
                    "$id",
                    "$schema",
                    "$anchor",
                    "$dynamicAnchor",
                    "$dynamicRef",
                    "$recursiveAnchor",
                    "$recursiveRef",
                    "dependencies",
                    "additionalItems",
                    "unevaluatedItems",
                    "unevaluatedProperties",
                ]
                .iter()
                .any(|key| schema.get(key).is_some())
            {
                protected.insert(at);
                continue;
            }
            if let Some(reference) = schema.get("$ref") {
                if let Some(reference) = reference.as_str()
                    && !self.references_secret(position.scope, reference, core)
                    && let Some(target) = self.referenced_position(position, reference, core)
                {
                    pending.push((target, value, at.clone()));
                } else {
                    // A known secret reference and a reference we cannot classify
                    // both withhold the object at this position.
                    protected.insert(at);
                    continue;
                }
            }
            for key in ["allOf", "anyOf", "oneOf"] {
                for sub in schema[key].as_array().into_iter().flatten() {
                    pending.push((position.at(sub), value, at.clone()));
                }
            }
            for key in ["not", "if", "then", "else"] {
                if let Some(sub) = schema.get(key) {
                    pending.push((position.at(sub), value, at.clone()));
                }
            }
            if let Some(members) = value.as_object() {
                for (name, sub) in schema["dependentSchemas"].as_object().into_iter().flatten() {
                    if members.contains_key(name) {
                        pending.push((position.at(sub), value, at.clone()));
                    }
                }
                if let Some(sub) = schema.get("propertyNames") {
                    // A key belongs to the parent object. Withhold that object
                    // if a key schema leads to a protected or unknown reference.
                    pending.push((position.at(sub), &Value::Null, at.clone()));
                }
                let mut patterns = Vec::new();
                for (pattern, sub) in schema["patternProperties"]
                    .as_object()
                    .into_iter()
                    .flatten()
                {
                    let Ok(pattern) = compiled.get(pattern) else {
                        protected.insert(at);
                        continue 'next;
                    };
                    patterns.push((pattern, sub));
                }
                for (name, child) in members {
                    let child_at = format!("{at}/{}", token(name));
                    let mut matched = false;
                    if let Some(sub) = schema["properties"].get(name) {
                        matched = true;
                        pending.push((position.at(sub), child, child_at.clone()));
                    }
                    for (pattern, sub) in &patterns {
                        if pattern.is_match(name) {
                            matched = true;
                            pending.push((position.at(sub), child, child_at.clone()));
                        }
                    }
                    if !matched && let Some(sub) = schema.get("additionalProperties") {
                        pending.push((position.at(sub), child, child_at));
                    }
                }
            }
            if let Some(values) = value.as_array() {
                let prefix = schema["prefixItems"].as_array();
                for (index, child) in values.iter().enumerate() {
                    let child_at = format!("{at}/{index}");
                    if let Some(sub) = prefix
                        .and_then(|items| items.get(index))
                        .or_else(|| schema.get("items"))
                    {
                        pending.push((position.at(sub), child, child_at.clone()));
                    }
                    if let Some(sub) = schema.get("contains") {
                        pending.push((position.at(sub), child, child_at));
                    }
                }
            }
        }
        protected
    }

    pub(crate) fn withhold_values(
        &self,
        scope: &str,
        root: &Value,
        schema: &Value,
        value: &mut Value,
        core: &str,
    ) {
        for path in self.secret_paths(scope, root, schema, value, core) {
            if let Some(val) = value.pointer_mut(&path) {
                *val = json!(conduit_loader::secret::WITHHELD_VALUE);
            }
        }
    }

    pub(crate) fn withhold_defaults(&self, scope: &str, document: &mut Value, core: &str) {
        let copies: Vec<_> = roots(document)
            .into_iter()
            .map(|(at, s)| (at, s.clone()))
            .collect();
        for (at, mut schema) in copies {
            if let Some(input) = at.strip_suffix("/schema")
                && let Some(value) = document.pointer_mut(&format!("{input}/default"))
            {
                self.withhold_values(scope, &schema, &schema, value, core);
            }
            let original = schema.clone();
            walk(&mut schema, "", &mut |_, pointer| {
                if let Some(value) = document.pointer_mut(&format!("{at}{pointer}/default"))
                    && let Some(sub) = original.pointer(pointer)
                {
                    self.withhold_values(scope, &original, sub, value, core);
                }
                Ok(())
            })
            .expect("redacting defaults performs no fallible schema checks");
        }
    }

    pub(crate) fn references_secret(&self, scope: &str, reference: &str, core: &str) -> bool {
        self.resolve(scope, reference, core)
            .is_ok_and(|contract| contract.0 == "core" && contract.1 == "secret-reference.v1")
    }

    fn referenced_position<'a>(
        &'a self,
        position: SchemaPosition<'a>,
        reference: &str,
        core: &str,
    ) -> Option<SchemaPosition<'a>> {
        self.target(position, reference, core).ok()
    }

    fn null_branch<'a>(
        &'a self,
        mut pos: SchemaPosition<'a>,
        core: &str,
        known: &mut BTreeMap<*const Value, bool>,
    ) -> bool {
        let mut path = BTreeSet::new();
        let null = loop {
            let id = std::ptr::from_ref(pos.schema);
            if let Some(null) = known.get(&id) {
                break *null;
            }
            if !path.insert(id) {
                break false;
            }
            let Some(fields) = pos.schema.as_object().filter(|m| m.len() == 1) else {
                break false;
            };
            if fields.get("type").is_some_and(|ty| ty == "null") {
                break true;
            }
            let Some(target) = fields
                .get("$ref")
                .and_then(Value::as_str)
                .and_then(|r| self.referenced_position(pos, r, core))
            else {
                break false;
            };
            pos = target;
        };
        known.extend(path.into_iter().map(|id| (id, null)));
        null
    }

    fn invalid_secret_position<'a>(
        &'a self,
        position: SchemaPosition<'a>,
        path: &str,
        permitted: bool,
        core: &str,
        seen: &mut SecretPositions<'a>,
    ) -> Option<String> {
        // A fault reached through a reference is reported at the first use site.
        // Keep that pointer fixed across aliases, including across held scopes.
        let mut pending = vec![(position, path.to_owned(), permitted, false)];
        let mut nulls = BTreeMap::new();
        while let Some((pos, path, permitted, indirect)) = pending.pop() {
            crate::work::step();
            if !seen.insert((pos.scope, pos.root, pos.schema, permitted)) {
                continue;
            }
            let Some(fields) = pos.schema.as_object() else {
                continue;
            };
            let site = |suffix: &str| {
                if indirect {
                    path.clone()
                } else {
                    format!("{path}/{suffix}")
                }
            };
            // Reverse push order preserves the first fault in authored map order,
            // with the reference evaluated before its siblings.
            for (key, children) in fields.iter().rev() {
                match key.as_str() {
                    "$defs" | "properties" | "patternProperties" | "dependentSchemas" => {
                        let allowed = key == "$defs" || (key == "properties" && permitted);
                        for (name, child) in children.as_object().into_iter().flatten().rev() {
                            pending.push((
                                pos.at(child),
                                site(&format!("{key}/{}", token(name))),
                                allowed,
                                indirect,
                            ));
                        }
                    }
                    "anyOf" | "oneOf" | "allOf" | "prefixItems" => {
                        let Some(choices) = children.as_array() else {
                            continue;
                        };
                        let nullable = permitted && matches!(key.as_str(), "anyOf" | "oneOf");
                        let non_null = if nullable {
                            choices
                                .iter()
                                .filter(|s| !self.null_branch(pos.at(s), core, &mut nulls))
                                .take(2)
                                .count()
                        } else {
                            2
                        };
                        for (i, child) in choices.iter().enumerate().rev() {
                            let allowed = non_null == 0
                                || (non_null == 1
                                    && !self.null_branch(pos.at(child), core, &mut nulls));
                            pending.push((
                                pos.at(child),
                                site(&format!("{key}/{i}")),
                                allowed,
                                indirect,
                            ));
                        }
                    }
                    "items"
                    | "additionalProperties"
                    | "contains"
                    | "propertyNames"
                    | "not"
                    | "if"
                    | "then"
                    | "else" => {
                        pending.push((
                            pos.at(children),
                            site(key),
                            key == "items" && permitted,
                            indirect,
                        ));
                    }
                    _ => {}
                }
            }
            if let Some(reference) = fields.get("$ref").and_then(Value::as_str) {
                if self.references_secret(pos.scope, reference, core) {
                    if !permitted {
                        return Some(site("$ref"));
                    }
                } else if let Some(target) = self.referenced_position(pos, reference, core) {
                    pending.push((target, site("$ref"), permitted, true));
                }
            }
        }
        None
    }

    fn schema_cycle(&self, scope: &str, root: &Value, core: &str) -> Option<String> {
        conduit_loader::schema_cycle(scope, root, |scope, reference| {
            let contract = self.resolve(scope, reference, core).ok()?;
            let name = self.scopes.get_key_value(&contract.0)?.0;
            Some((name, self.schema(&contract).ok()?))
        })
    }

    pub(crate) fn cycle_fault(&self, scope: &str, document: &Value, core: &str) -> Option<Value> {
        roots(document).into_iter().find_map(|(at, root)| {
            let site = self.schema_cycle(scope, root, core)?;
            Some(diagnostic(
                "SUB-005",
                &format!("{at}{site}"),
                conduit_loader::CYCLE_REPAIR,
            ))
        })
    }

    /// Admission checks after the strict document loader.
    pub fn check_document(&self, scope: &str, document: &Value, core: &str) -> Result<Vec<Value>> {
        self.check_documents(scope, std::slice::from_ref(document), core)
    }
    pub(crate) fn check_documents(
        &self,
        scope: &str,
        documents: &[Value],
        core: &str,
    ) -> Result<Vec<Value>> {
        Ok(self
            .admission(documents.iter().map(|d| (scope, d)), core, false)?
            .into_iter()
            .flatten()
            .collect())
    }

    /// Keep each default's slot among the faults for its own document. One
    /// registry serves every input, control and held scope in the submission.
    pub(crate) fn admission<'a>(
        &self,
        documents: impl IntoIterator<Item = (&'a str, &'a Value)>,
        core: &str,
        cycles_checked: bool,
    ) -> Result<Vec<Vec<Value>>> {
        let patterns = formats::Patterns::default();
        let mut defaults = Vec::new();
        let mut checks = Vec::new();
        let mut grammars = BTreeMap::new();
        let mut accepts = |contract: &Contract, text: &str| -> Result<bool> {
            let schema = self.schema(contract)?;
            let validator = match grammars.entry(contract.clone()) {
                std::collections::btree_map::Entry::Occupied(e) => e.into_mut(),
                std::collections::btree_map::Entry::Vacant(e) => {
                    let prepared = self.adapted(&contract.0, schema, &Value::Null, core)?;
                    e.insert(prepared.validator(schema, "")?)
                }
            };
            validator.is_valid(&json!(text))
        };
        for (scope, document) in documents {
            if !cycles_checked && let Some(fault) = self.cycle_fault(scope, document, core) {
                checks.push(vec![fault]);
                continue;
            }
            let mut diagnostics = vec![];
            let qualified = self.resolve(scope, &format!("{core}#qualified-reference.v1"), core)?;
            self.schema(&qualified)?;
            let mut conflicts = defaults::Report::default();
            for (at, root) in roots(document) {
                if let Some(defs) = root["$defs"].as_object() {
                    for key in defs.keys() {
                        // Copy keys may carry an @version; remove it before checking the qualified form.
                        let (address, name) = key.split_once('#').unwrap_or(("", ""));
                        let (address, version) = address
                            .split_once('@')
                            .map_or((address, None), |(a, v)| (a, Some(v)));
                        let version_ok = if let Some(version) = version {
                            let c = self.resolve(scope, &format!("{core}#version.v1"), core)?;
                            accepts(&c, version)?
                        } else {
                            true
                        };
                        if version_ok
                            && !name.is_empty()
                            && accepts(&qualified, &format!("{address}#{name}"))?
                        {
                            diagnostics.push(diagnostic(
                                "IFC-033",
                                &format!("{at}/$defs/{}", token(key)),
                                &format!("reserved contract-copy key `{key}` in root $defs"),
                            ));
                        }
                    }
                }
                let mut named = false;
                let mut positions = vec![];
                let before = diagnostics.len();
                inspect(root, "", &mut |schema, pointer| {
                    if let Some(reference) = schema.get("$ref").and_then(Value::as_str) {
                        let failure = if reference == "#" || reference.starts_with("#/") {
                            if root.pointer(&unfragment(&reference[1..])?).is_none() {
                                Some(format!("unresolved local schema pointer {reference}"))
                            } else {
                                None
                            }
                        } else {
                            named = true;
                            self.resolve(scope, reference, core)
                                .and_then(|c| self.schema(&c).map(|_| ()))
                                .err()
                        };
                        if let Some(why) = failure {
                            diagnostics.push(diagnostic(
                                "SCH-015",
                                &format!("{at}{pointer}/$ref"),
                                &why,
                            ));
                        }
                    }
                    positions.push((schema, pointer.to_owned()));
                    Ok(())
                })?;
                if diagnostics.len() != before {
                    continue;
                }
                let pos = SchemaPosition {
                    scope,
                    root,
                    schema: root,
                };
                // Local references alone cannot introduce a secret or a default.
                if named
                    && let Some(site) = self.invalid_secret_position(
                        pos,
                        &at,
                        true,
                        core,
                        &mut SecretPositions::new(),
                    )
                {
                    diagnostics.push(diagnostic(
                    "SEC-001",
                    &site,
                    &format!("secret-reference.v1 at {site} must govern the place directly, as items, or with only null alternatives"),
                ));
                    continue;
                }
                if named || positions.iter().any(|(s, _)| s.get("default").is_some()) {
                    let mut graph = defaults::Conflicts::default();
                    for (schema, pointer) in &positions {
                        graph.start(pos.at(schema), format!("{at}{pointer}"));
                    }
                    graph.report(self, core, &mut conflicts, &mut diagnostics)?;
                }
                for (schema, pointer) in positions {
                    if let Some(default) = schema.get("default") {
                        let filled = match self.filled(scope, root, schema, default, core, 0) {
                            Ok(value) => value,
                            Err(why) if why.starts_with("SUB-011") => {
                                diagnostics.push(diagnostic(
                                    "SUB-011",
                                    &format!("{at}{pointer}/default"),
                                    &why,
                                ));
                                continue;
                            }
                            Err(why) => return Err(why),
                        };
                        defaults.push((
                            checks.len(),
                            scope,
                            diagnostics.len(),
                            format!("{at}{pointer}"),
                            "default",
                            root,
                            pointer.clone(),
                            filled,
                        ));
                        diagnostics.push(Value::Null);
                    }
                    // SCH-016 for syntax, SUB-011 for DL10's pattern limit. The text of a
                    // pattern over the limit is left out: the location finds it.
                    let fault = |site: String, pattern: &str, why: formats::PatternFault| {
                        let text = match &why {
                            formats::PatternFault::Syntax(_) => format!("{pattern}: {why}"),
                            formats::PatternFault::TooLarge => why.to_string(),
                        };
                        diagnostic(why.rule(), &site, &text)
                    };
                    if let Some(pattern) = schema.get("pattern").and_then(Value::as_str)
                        && let Err(why) = patterns.get(pattern)
                    {
                        diagnostics.push(fault(format!("{at}{pointer}/pattern"), pattern, why));
                    }
                    for pattern in schema["patternProperties"]
                        .as_object()
                        .into_iter()
                        .flat_map(|m| m.keys())
                    {
                        if let Err(why) = patterns.get(pattern) {
                            diagnostics.push(fault(
                                format!("{at}{pointer}/patternProperties/{}", token(pattern)),
                                pattern,
                                why,
                            ));
                        }
                    }
                }
                // Template/Requirement input defaults live beside their schema.
                if let Some(place) = at.strip_suffix("/schema")
                    && let Some(default) = document.pointer(place).and_then(|i| i.get("default"))
                {
                    let filled = match self.fill(scope, root, default, false, core) {
                        Ok(value) => value,
                        Err(why) if why.starts_with("SUB-011") => {
                            diagnostics.push(diagnostic(
                                "SUB-011",
                                &format!("{place}/default"),
                                &why,
                            ));
                            continue;
                        }
                        Err(why) => return Err(why),
                    };
                    defaults.push((
                        checks.len(),
                        scope,
                        diagnostics.len(),
                        place.to_owned(),
                        "input default",
                        root,
                        String::new(),
                        filled,
                    ));
                    diagnostics.push(Value::Null);
                }
            }
            conflicts.finish(&mut diagnostics);
            checks.push(diagnostics);
        }
        if !defaults.is_empty() {
            let entries = defaults
                .iter()
                .map(|(_, scope, _, _, _, root, p, v)| (*scope, *root, p.as_str(), v))
                .collect::<Vec<_>>();
            let validators = self.compile_defaults(core, &entries, patterns)?;
            for ((doc, scope, i, site, what, root, pointer, filled), validator) in
                defaults.into_iter().zip(validators)
            {
                let at = format!("{site}/default");
                checks[doc][i] =
                    match self.prepared_failure(&validator, scope, root, &pointer, &filled, core) {
                        Ok(None) => continue,
                        Ok(Some(why)) => diagnostic(
                            "SCH-019",
                            &at,
                            &format!("{what} does not satisfy its schema: {why}"),
                        ),
                        Err(why) if why.starts_with("SUB-011") => diagnostic("SUB-011", &at, &why),
                        Err(why) => return Err(why),
                    };
            }
            for diagnostics in &mut checks {
                diagnostics.retain(|d| !d.is_null());
            }
        }
        Ok(checks)
    }
}

pub(crate) fn operation(
    target: &Value,
    operation: &str,
    core: &str,
) -> Result<(Environment, String, Value)> {
    let env: Environment =
        serde_json::from_value(target["schema_environment"].clone()).map_err(|e| e.to_string())?;
    let contract = env.resolve(
        target["contract_scope"]
            .as_str()
            .ok_or("missing contract scope")?,
        operation,
        core,
    )?;
    let doc = env.scope(&contract.0)?.contracts[&contract.1].clone();
    Ok((env, contract.0, doc))
}

pub(crate) fn held_spellings(
    target: &Value,
    name: &str,
    core: &str,
) -> Result<(BTreeSet<String>, BTreeSet<String>)> {
    let mut members = BTreeSet::new();
    let mut packages = BTreeSet::new();
    let Some(ty) = target["type"].as_str() else {
        return Ok((members, packages));
    };
    let (env, scope, doc) = operation(target, ty, core)?;
    for cap in doc["spec"]["offers"].as_array().into_iter().flatten() {
        let Contract(s, n) = env.resolve(&scope, cap.as_str().ok_or("invalid offer")?, core)?;
        let package = env.scope(&s)?;
        if package
            .contracts
            .get(name)
            .is_some_and(|v| v["kind"] == "Operation")
        {
            packages.insert(format!("{}#{name}", package.address));
        }
        for op in package.contracts[&n]["spec"]["operations"]
            .as_array()
            .into_iter()
            .flatten()
        {
            if let Some(reference) = op
                .as_str()
                .filter(|r| r.rsplit_once('#').is_some_and(|(_, n)| n == name))
            {
                let Contract(declared, n) = env.resolve(&s, reference, core)?;
                members.insert(format!("{}#{n}", env.scope(&declared)?.address));
            }
        }
    }
    Ok((members, packages))
}

/// Resolve offers in the target's held scope, including each Capability's own pins.
pub(crate) fn offered_operation(target: &Value, operation: &str, core: &str) -> Result<bool> {
    if target["kind"] == "Machine" {
        return Ok(["register.v1", "set-up.v1", "inspect.v1", "list.v1"]
            .iter()
            .any(|n| operation == format!("{core}#{n}")));
    }
    let (env, scope, _) = self::operation(target, operation, core)?;
    let type_scope = target["contract_scope"]
        .as_str()
        .ok_or("missing contract scope")?;
    let desired = env.resolve(type_scope, operation, core)?;
    let ty = target["type"]
        .as_str()
        .map(|ty| env.resolve(type_scope, ty, core))
        .transpose()?;
    let offers = if let Some(Contract(s, n)) = ty {
        let spec = &env.scope(&s)?.contracts[&n]["spec"];
        spec["offers"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|cap| env.resolve(&s, cap.as_str().ok_or("invalid offer")?, core))
            .collect::<Result<Vec<_>>>()?
    } else {
        // A standalone publication fixture can supply a held contract scope directly.
        env.scope(&scope)?
            .contracts
            .iter()
            .filter(|(_, v)| v["kind"] == "Capability")
            .map(|(n, _)| Contract(scope.clone(), n.clone()))
            .collect()
    };
    for Contract(s, n) in offers {
        let cap = &env.scope(&s)?.contracts[&n];
        for op in cap["spec"]["operations"]
            .as_array()
            .ok_or("invalid held Capability")?
        {
            if env.resolve(&s, op.as_str().ok_or("invalid held operation")?, core)? == desired {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

// Keep IFC-012 exclusions identical for publication and IFC-014's would-present check.
pub(crate) fn publication_omission(
    target: &Value,
    operation: &str,
    context: &Context,
) -> Result<Option<(&'static str, &'static str)>> {
    // A stored grant and its held contracts can outlive a built-in export.
    if let Some((address, name)) = operation.split_once('#')
        && address == context.core_package
        && let Some(manifest) = context.builtin.as_ref().and_then(|p| p.manifest.as_ref())
        && !manifest["exports"]
            .as_array()
            .is_some_and(|exports| exports.iter().any(|v| v == name))
    {
        return Ok(Some(("NAM-023", "refused")));
    }
    if operation == context.qualified("set-secret.v1") {
        return Ok(Some(("SEC-026", "refused")));
    }
    if operation == context.qualified("get-secret.v1") {
        return Ok(Some(("SEC-007", "refused")));
    }
    if operation.split_once('#').is_some_and(|(package, export)| {
        package == context.core_package
            && matches!(
                export,
                "freeze-client.v1"
                    | "unfreeze-client.v1"
                    | "freeze-interface.v1"
                    | "list-clients.v1"
                    | "change-steward.v1"
                    | "enroll-confirmer.v1"
                    | "list-confirmers.v1"
                    | "revoke-confirmer.v1"
                    | "renew-codes.v1"
                    | "transfer-root.v1"
                    | "resume-approval.v1"
                    | "invite-client.v1"
            )
    }) {
        return Ok(Some(("IFC-064", "refused")));
    }
    let (_, _, doc) = match self::operation(target, operation, &context.core_package) {
        Ok(c) => c,
        Err(e) if e.starts_with("SCH-015: unresolved") => return Ok(Some(("NAM-023", "refused"))),
        Err(e) => return Err(e),
    };
    if doc["kind"] != "Operation" {
        return Err("tool contract is not an Operation".into());
    }
    if doc["spec"].get("changes").is_some()
        && (!target["type_controls"]
            .as_array()
            .is_some_and(|a| a.contains(&json!(operation)))
            || target
                .get("controls")
                .is_some_and(|m| m.get(operation).is_none()))
    {
        return Ok(Some(("TPL-013", "invalid")));
    }
    Ok(None)
}

pub fn publish(
    view: &crate::access::PublicationView<'_>,
    consumer: &str,
    conduit: &str,
    operation: &str,
    context: &Context,
) -> Result<(Value, Decision)> {
    // IFC-012/IFC-033: one caller-owned view supplies both normalized objects.
    let path = view
        .find(|o| o["id"] == conduit)?
        .ok_or("unknown Conduit")?;
    if path["kind"] != "Conduit"
        || path["consumer"] != consumer
        || path["open"] != true
        || path["state"] != "ready"
        || !crate::grants::includes(path, operation)
    {
        return Ok((
            json!({"tool":null,"reason":"refused"}),
            decision(
                "omit-unavailable-tool",
                &["IFC-012", "ACC-001"],
                &[],
                json!({"conduit":conduit}),
                vec![],
            ),
        ));
    }
    let target = view
        .find(|o| o["id"] == path["target"])?
        .ok_or("missing target")?;
    // Client admission and removal predate the signed service and move
    // exclusively to its socket at founding. Guest decisions require that
    // service from the outset. An unfounded controller cannot offer them.
    if view.admitted_clients
        && (operation == context.qualified("admit-client.v1")
            || operation == context.qualified("remove-client.v1"))
        || !view.admitted_clients && crate::admission::handles(operation, context)
    {
        return Ok((
            json!({"tool":null,"reason":"refused"}),
            decision(
                "omit-unavailable-tool",
                &["IFC-012", "IFC-064"],
                &[],
                json!({"operation":operation}),
                vec![],
            ),
        ));
    }
    publish_normalized(path, target, operation, context)
}

// IFC-033. The operation's explicit data-loss mark takes precedence.
// A presentation hint never feeds the confirmation decision (CNF-010).
fn destructive_hint(spec: &Value) -> Option<&Value> {
    spec.get("destroysData")
        .or_else(|| spec.get("destructiveHint"))
}

// IFC-033: shared with the BASE reference only after lookup.
pub(crate) fn publish_normalized(
    path: &Value,
    target: &Value,
    operation: &str,
    context: &Context,
) -> Result<(Value, Decision)> {
    if let Some((rule, reason)) = publication_omission(target, operation, context)? {
        let (action, rules): (&str, &[&str]) = match rule {
            "SEC-026" => ("omit-secret-tool", &["IFC-012", "SEC-026"]),
            "IFC-064" => ("omit-unavailable-tool", &["IFC-012", "IFC-064"]),
            "SEC-007" => ("omit-secret-tool", &["IFC-012", "SEC-007"]),
            "NAM-023" => ("omit-missing-contract", &["IFC-033", "NAM-023"]),
            _ => ("omit-absent-control", &["IFC-012", "TPL-013"]),
        };
        return Ok((
            json!({"tool":null,"reason":reason}),
            decision(action, rules, &[], json!({"operation":operation}), vec![]),
        ));
    }
    let (env, contract_scope, doc) = self::operation(target, operation, &context.core_package)?;
    let scope = target["contract_scope"]
        .as_str()
        .ok_or("missing target contract scope")?;
    let contract = Contract(
        contract_scope,
        doc["metadata"]["name"]
            .as_str()
            .ok_or("missing operation name")?
            .into(),
    );
    let spec = &doc["spec"];
    let control = crate::revisions::is_control(spec);
    let mut input = spec
        .get("inputSchema")
        .cloned()
        .unwrap_or(json!({"type":"object"}));
    let mut todo = BTreeSet::new();
    env.rewrite(
        &mut input,
        &contract.0,
        "",
        &context.core_package,
        &mut todo,
    )?;
    if control {
        let relocations: BTreeMap<String, String> = target["controls"][operation]["inputs"]
            .as_object()
            .into_iter()
            .flat_map(|m| m.keys())
            .map(|name| {
                let from = format!("/properties/{}", token(name));
                (from.clone(), format!("{from}/allOf/0"))
            })
            .collect();
        walk(&mut input, "", &mut |map, _| {
            if let Some(reference) = map.get("$ref").and_then(Value::as_str) {
                let pointer = unfragment(reference.strip_prefix('#').ok_or("nonlocal reference")?)?;
                for (from, to) in &relocations {
                    if pointer == *from || pointer.starts_with(&format!("{from}/")) {
                        map.insert(
                            "$ref".into(),
                            json!(format!(
                                "#{}",
                                fragment(&format!("{to}{}", &pointer[from.len()..]))
                            )),
                        );
                        break;
                    }
                }
            }
            Ok(())
        })?;
        input["required"] = json!(["revision"]);
        if let Some(inputs) = target["controls"][operation]["inputs"].as_object() {
            for (name, narrowing) in inputs {
                let a = input["properties"][name].clone();
                let template_scope = target["template_scope"].as_str().unwrap_or(scope);
                let mut b = narrowing["schema"].clone();
                env.rewrite(
                    &mut b,
                    template_scope,
                    &format!("/properties/{}/allOf/1", token(name)),
                    &context.core_package,
                    &mut todo,
                )?;
                input["properties"][name] = json!({"allOf":[a,b]});
            }
        }
    }
    let input = env.finish_bundle(input, todo, &context.core_package)?;
    let mut tool = json!({"name":format!("{}.{}",path["local_name"].as_str().ok_or("missing local name")?,contract.1),
        "inputSchema":input,"annotations":{}});
    if let Some(output) = spec.get("outputSchema") {
        tool["outputSchema"] = env.publish_schema(&contract.0, output, &context.core_package)?;
    }
    // IFC-033: the held Operation and Type describe the actual target, in this order.
    let ty = target["type"].as_str().ok_or("missing target Type")?;
    let type_contract = env.resolve(scope, ty, &context.core_package)?;
    let type_doc = &env.scope(&type_contract.0)?.contracts[&type_contract.1];
    let mut descriptions = vec![];
    if let Some(description) = doc["metadata"]["description"].as_str() {
        descriptions.push(description.to_owned());
    }
    descriptions.push(format!(
        "Target: {} {}, of Type {}.",
        target["kind"].as_str().ok_or("missing target kind")?,
        target["name"].as_str().ok_or("missing target name")?,
        ty
    ));
    if let Some(description) = type_doc["metadata"]["description"].as_str() {
        descriptions.push(description.to_owned());
    }
    tool["description"] = json!(descriptions.join("\n\n"));
    if spec.get("effect").is_none() && !control && spec["startsModelWork"] != true {
        tool["annotations"]["readOnlyHint"] = json!(true);
    }
    if let Some(destroys) = destructive_hint(spec) {
        tool["annotations"]["destructiveHint"] = destroys.clone();
    }
    for hint in ["idempotentHint", "openWorldHint"] {
        if let Some(v) = spec.get(hint) {
            tool["annotations"][hint] = v.clone();
        }
    }
    Ok((
        json!({"tool":tool}),
        decision(
            "publish-standalone-tool",
            &["IFC-033", "NAM-023", "SCH-015", "TPL-011"],
            &["DL12"],
            json!({"operation":operation,"scope":contract.0}),
            vec![],
        ),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_data_loss_mark_controls_the_published_hint() {
        assert_eq!(destructive_hint(&json!({})), None);
        for mark in [true, false] {
            assert_eq!(
                destructive_hint(&json!({"destructiveHint":mark})),
                Some(&json!(mark))
            );
            assert_eq!(
                destructive_hint(&json!({"destroysData":mark,"destructiveHint":!mark})),
                Some(&json!(mark))
            );
            assert_eq!(
                destructive_hint(&json!({"destroysData":mark})),
                Some(&json!(mark))
            );
        }
    }

    #[test]
    fn diagnostic_protection_follows_cycles_and_withholds_an_unresolved_target() {
        let schema = json!({
            "$defs": {
                "loop": {
                    "allOf": [
                        {"$ref":"#/$defs/loop"},
                        {"properties":{"unknown":{"$ref":"#/$defs/missing"}}}
                    ]
                }
            },
            "properties":{"cyclic":{"$ref":"#/$defs/loop"}}
        });
        let environment = Environment {
            scopes: BTreeMap::new(),
        };
        let mut value = json!({"cyclic":{"unknown":17,"ordinary":23}});
        environment.withhold_values("project", &schema, &schema, &mut value, "test.core");
        assert_eq!(
            value,
            json!({"cyclic":{"unknown":conduit_loader::secret::WITHHELD_VALUE,"ordinary":23}})
        );
    }

    #[test]
    fn sec_001_follows_local_aliases_and_allows_only_null_siblings() {
        let env = Environment {
            scopes: BTreeMap::from([(
                "core".into(),
                Scope {
                    address: "test.core".into(),
                    version: None,
                    manifest: BTreeMap::new(),
                    contracts: BTreeMap::from([(
                        "secret-reference.v1".into(),
                        json!({"kind":"Schema","spec":{"type":"object"}}),
                    )]),
                    exports: None,
                },
            )]),
        };
        let mut schema = json!({
            "$defs":{"secret":{"$ref":"#secret-reference.v1"},"absent":{"type":"null"}},
            "properties":{
                "value":{"type":"array","items":{"oneOf":[{"$ref":"#/$defs/secret"},{"$ref":"#/$defs/absent"}]}}
            }
        });
        let invalid = |schema: &Value| {
            env.invalid_secret_position(
                SchemaPosition {
                    scope: "core",
                    root: schema,
                    schema,
                },
                "/spec",
                true,
                "test.core",
                &mut SecretPositions::new(),
            )
        };
        assert_eq!(invalid(&schema), None);
        schema["$defs"]["absent"] = json!({"type":"string"});
        assert_eq!(
            invalid(&schema).as_deref(),
            Some("/spec/properties/value/items/oneOf/0/$ref")
        );
        schema["properties"]["value"] = json!({"not":{"$ref":"#/$defs/secret"}});
        assert_eq!(
            invalid(&schema).as_deref(),
            Some("/spec/properties/value/not/$ref")
        );
    }

    #[test]
    fn standalone_validation_refuses_nonlocal_and_dangling_references() {
        for reference in [
            "https://example.org/schema",
            "example.org/p#schema.v1",
            "#/$defs/absent",
        ] {
            assert!(standalone_valid(&json!({"$ref":reference}), &json!({})).is_err());
        }
    }
}

#[cfg(test)]
#[path = "schemas_partial_tests.rs"]
pub(crate) mod partial_tests;

#[cfg(test)]
#[path = "schema_parity_tests.rs"]
mod parity_tests;

/// The schema environments `f` prepares on this thread, with its result.
#[cfg(test)]
pub(crate) fn count_preparations<T>(f: impl FnOnce() -> T) -> (usize, T) {
    let (result, work) = crate::work::counted(f);
    (work.preparations as usize, result)
}
