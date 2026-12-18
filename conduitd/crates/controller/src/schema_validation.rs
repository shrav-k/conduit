//! Prepared offline resources for a fixed set of schema entry points.
//! Resolve the held graph once. Its bounded postorder drives both the provider
//! checks and branch selection for expansion without revisiting child values.
use super::*;
use diagnostics::{Layout, Source};
use std::sync::Arc;

type Names = BTreeMap<*const Value, BTreeSet<String>>;

// Propagate actual instances through consuming edges. Visiting all conditional
// branches is conservative. Do not assign the names of an unrelated object
// to each pattern (or to a definition that was never reached).
fn matching_names<'a>(
    targets: &BTreeMap<Id, SchemaPosition<'a>>,
    entries: impl IntoIterator<Item = (SchemaPosition<'a>, &'a Value)>,
    patterns: &formats::Patterns,
) -> Result<Names> {
    let mut names = Names::new();
    let mut pending: Vec<_> = entries.into_iter().collect();
    let mut seen = BTreeSet::new();
    while let Some((pos, v)) = pending.pop() {
        crate::work::step();
        if !(v.is_object() || v.is_array())
            || !seen.insert((std::ptr::from_ref(pos.schema), std::ptr::from_ref(v)))
        {
            continue;
        }
        let s = pos.schema;
        if let Some(&target) = targets.get(&id(s)) {
            pending.push((target, v));
        }
        for key in ["anyOf", "oneOf", "allOf"] {
            pending.extend(
                s[key]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|b| (pos.at(b), v)),
            );
        }
        for key in ["not", "if", "then", "else"] {
            if let Some(sub) = s.get(key) {
                pending.push((pos.at(sub), v));
            }
        }
        if let Some(m) = v.as_object() {
            for (name, sub) in s["dependentSchemas"].as_object().into_iter().flatten() {
                if m.contains_key(name) {
                    pending.push((pos.at(sub), v));
                }
            }
            let mut re = vec![];
            for (pattern, sub) in s["patternProperties"].as_object().into_iter().flatten() {
                re.push((
                    patterns
                        .get(pattern)
                        .map_err(|e| format!("{}: {e}", e.rule()))?,
                    sub,
                ));
            }
            if re.is_empty() && s.get("additionalProperties").is_none() {
                for (key, sub) in s["properties"].as_object().into_iter().flatten() {
                    if let Some(child) = m.get(key) {
                        pending.push((pos.at(sub), child));
                    }
                }
                continue;
            }
            for (key, child) in m {
                let mut matched = false;
                if let Some(sub) = s["properties"].get(key) {
                    pending.push((pos.at(sub), child));
                    matched = true;
                }
                for (re, sub) in &re {
                    if re.is_match(key) {
                        names
                            .entry(std::ptr::from_ref(*sub))
                            .or_default()
                            .insert(key.clone());
                        pending.push((pos.at(sub), child));
                        matched = true;
                    }
                }
                if !matched && let Some(sub) = s.get("additionalProperties") {
                    pending.push((pos.at(sub), child));
                }
            }
        } else if let Some(a) = v.as_array() {
            let prefix = s["prefixItems"].as_array();
            for (i, child) in a.iter().enumerate() {
                if let Some(sub) = prefix.and_then(|p| p.get(i)).or_else(|| s.get("items")) {
                    pending.push((pos.at(sub), child));
                }
                if let Some(sub) = s.get("contains") {
                    pending.push((pos.at(sub), child));
                }
            }
        }
    }
    Ok(names)
}

#[derive(Default)]
struct EntryPoint {
    uri: String,
    // Paths are in the authored resource, before inserting any wrappers.
    classes: BTreeSet<String>,
    conditions: BTreeSet<String>,
}

impl EntryPoint {
    fn pointer(&self, pointer: &str) -> String {
        if self.classes.is_empty() && self.conditions.is_empty() {
            return pointer.to_owned();
        }
        let mut result = String::new();
        let mut length = 0;
        for k in pointer.split('/').skip(1) {
            length += 1 + k.len();
            let prefix = &pointer[..length];
            result.push('/');
            result.push_str(if self.classes.contains(prefix) {
                "x-conduit-patterns"
            } else {
                k
            });
            if self.conditions.contains(prefix) {
                result.push_str("/if");
            }
        }
        result
    }

    fn reference(&self, pointer: &str) -> Value {
        json!({"$ref":format!("{}#{}",self.uri,fragment(&self.pointer(pointer)))})
    }
}

/// DL10's limit on the schema positions that checking one value enters one inside another:
/// each subschema applied, each reference followed and each member, item or name descended
/// into counts one. The provider checks a value by recursion, one call or more for each such
/// position, on a 2 MiB stack; past the limit a check is refused under SUB-011 before the
/// provider descends into any position, so no schema and value can exhaust that stack.
pub(crate) const NESTING_LIMIT: usize = 2_048;

/// The refusal of a check that would enter more than [`NESTING_LIMIT`] positions one inside
/// another (SUB-011), with its repair.
fn too_nested() -> String {
    format!(
        "SUB-011: checking the value enters more than {NESTING_LIMIT} schema positions one inside \
         another, the limit of schema nesting that this controller states under DL10. Nest the \
         value less deeply, or apply fewer subschemas and references at each level of it"
    )
}

type Id = *const Value;
fn id(v: &Value) -> Id {
    std::ptr::from_ref(v)
}

/// All references in the specialized resources are absolute. Resolve each edge once,
/// before associating any schema position with an instance location.
struct Graph<'s> {
    links: BTreeMap<Id, &'s Value>,
}

#[derive(Clone, Copy)]
enum Edge {
    All,
    Any,
    One,
    Not,
    If,
    Then,
    Else,
    Contains,
}

type Pair<'a> = (&'a Value, &'a Value);

struct Step<'a> {
    pair: Pair<'a>,
    children: Vec<(Edge, Pair<'a>)>,
}

impl<'s> Graph<'s> {
    fn new(resources: &'s BTreeMap<String, Value>) -> Result<Self> {
        let mut links = BTreeMap::new();
        for resource in resources.values() {
            inspect(resource, "", &mut |s, _| {
                if let Some(r) = s.get("$ref").and_then(Value::as_str) {
                    let (uri, pointer) = r.split_once('#').unwrap_or((r, ""));
                    let target = resources
                        .get(uri)
                        .and_then(|r| r.pointer(&unfragment(pointer).ok()?))
                        .ok_or("SCH-015: unresolved schema reference")?;
                    links.insert(id(s), target);
                }
                Ok(())
            })?;
        }
        Ok(Self { links })
    }

    /// DL10 preflight and postorder. One heap frame per open pair. A completed
    /// suffix contributes its full height on every incoming path.
    fn bounded<'a>(
        &'a self,
        schema: &'a Value,
        value: &'a Value,
        names: &'a BTreeMap<String, Value>,
    ) -> Result<Vec<Step<'a>>> {
        let open = |schema, value| {
            crate::work::step();
            let step = Step {
                pair: (schema, value),
                children: self.applied(schema, value, names),
            };
            (step, 0, 0)
        };
        let mut heights = BTreeMap::new();
        let mut order = vec![];
        let mut path = BTreeSet::from([(id(schema), id(value))]);
        let mut stack = vec![open(schema, value)];
        while !stack.is_empty() {
            // Include the reference through which the check enters its root.
            let depth = stack.len() + 1;
            if depth > NESTING_LIMIT {
                return Err(too_nested());
            }
            let (step, index, deepest) = stack.last_mut().unwrap();
            if let Some(&(_, (sub, v))) = step.children.get(*index) {
                *index += 1;
                let key = (id(sub), id(v));
                if let Some(&height) = heights.get(&key) {
                    if depth + height > NESTING_LIMIT {
                        return Err(too_nested());
                    }
                    *deepest = (*deepest).max(height);
                } else if path.insert(key) {
                    stack.push(open(sub, v));
                }
                continue;
            }
            let (step, _, deepest) = stack.pop().unwrap();
            let key = (id(step.pair.0), id(step.pair.1));
            let height = 1 + deepest;
            path.remove(&key);
            heights.insert(key, height);
            order.push(step);
            if let Some((_, _, parent)) = stack.last_mut() {
                *parent = (*parent).max(height);
            }
        }
        Ok(order)
    }

    // Pattern matches have already become explicit properties. Include every
    // possible alternative, even one the provider could short circuit.
    fn applied<'a>(
        &'a self,
        s: &'a Value,
        v: &'a Value,
        names: &'a BTreeMap<String, Value>,
    ) -> Vec<(Edge, Pair<'a>)> {
        let mut out = vec![];
        let Some(map) = s.as_object() else { return out };
        if let Some(target) = self.links.get(&id(s)) {
            out.push((Edge::All, (*target, v)));
        }
        for (key, edge) in [
            ("allOf", Edge::All),
            ("anyOf", Edge::Any),
            ("oneOf", Edge::One),
        ] {
            for sub in map.get(key).and_then(Value::as_array).into_iter().flatten() {
                out.push((edge, (sub, v)));
            }
        }
        for (key, edge) in [
            ("not", Edge::Not),
            ("if", Edge::If),
            ("then", Edge::Then),
            ("else", Edge::Else),
        ] {
            if let Some(sub) = map.get(key) {
                out.push((edge, (sub, v)));
            }
        }
        if let Some(members) = v.as_object() {
            for (key, sub) in s["dependentSchemas"].as_object().into_iter().flatten() {
                if members.contains_key(key) {
                    out.push((Edge::All, (sub, v)));
                }
            }
            for (key, child) in members {
                if let Some(sub) = s["properties"]
                    .get(key)
                    .or_else(|| map.get("additionalProperties"))
                {
                    out.push((Edge::All, (sub, child)));
                }
                if let Some(sub) = map.get("propertyNames") {
                    out.push((Edge::All, (sub, &names[key])));
                }
            }
        }
        if let Some(items) = v.as_array() {
            for (i, child) in items.iter().enumerate() {
                if let Some(sub) = s["prefixItems"].get(i).or_else(|| map.get("items")) {
                    out.push((Edge::All, (sub, child)));
                }
                if let Some(sub) = map.get("contains") {
                    out.push((Edge::Contains, (sub, child)));
                }
            }
        }
        out
    }
}

fn property_names(value: &Value) -> BTreeMap<String, Value> {
    let mut names = BTreeMap::new();
    let mut todo = vec![value];
    while let Some(v) = todo.pop() {
        match v {
            Value::Object(m) => {
                for (k, v) in m {
                    names
                        .entry(k.clone())
                        .or_insert_with(|| Value::String(k.clone()));
                    todo.push(v);
                }
            }
            Value::Array(items) => todo.extend(items),
            _ => {}
        }
    }
    names
}
type Site = (String, String);

struct Resources<'a> {
    targets: BTreeMap<Id, SchemaPosition<'a>>,
    originals: BTreeMap<Id, &'a Value>,
    layouts: BTreeMap<String, Layout>,
    entries: BTreeMap<Id, EntryPoint>,
    indexed: BTreeMap<String, Value>,
    patterns: formats::Patterns,
}

pub(super) struct Adapted {
    entries: BTreeMap<Id, EntryPoint>,
    keys: BTreeMap<Site, String>,
    refusals: BTreeMap<usize, String>,
    source: Option<Arc<Source>>,
}

/// A handle to one entry in a single provider build. There is no constructor
/// outside this module. A refused entry has no access to a provider at all.
pub(crate) struct Compiled<T = Result<(Arc<Source>, String)>>(T);

impl Compiled {
    pub(super) fn entry(&self) -> Result<(&Source, &str)> {
        self.0
            .as_ref()
            .map(|(s, k)| (s.as_ref(), k.as_str()))
            .map_err(Clone::clone)
    }
}

impl Adapted {
    pub(super) fn validator(&self, root: &Value, pointer: &str) -> Result<Compiled> {
        self.at_input(0, root, pointer)
    }

    fn at_input(&self, index: usize, root: &Value, pointer: &str) -> Result<Compiled> {
        // Depth belongs to an input, even if another value at this very
        // schema position fits. Never give a refused input the other's key.
        if let Some(why) = self.refusals.get(&index) {
            return Ok(Compiled(Err(why.clone())));
        }
        let entry = self
            .entries
            .get(&id(root))
            .ok_or("missing schema resource")?;
        let site = (entry.uri.clone(), entry.pointer(pointer));
        let key = self
            .keys
            .get(&site)
            .ok_or_else(|| format!("unprepared schema position {}", site.1))?;
        Ok(Compiled(Ok((
            self.source.clone().ok_or("missing compiled schema")?,
            key.clone(),
        ))))
    }
}

impl Resources<'_> {
    fn finish(mut self, inputs: &[(&str, &Value, &str, &Value)], partial: bool) -> Result<Adapted> {
        let graph = Graph::new(&self.indexed)?;
        let mut reached = BTreeSet::new();
        let mut references = BTreeSet::new();
        let mut sites = BTreeSet::new();
        let mut keys = BTreeMap::new();
        let mut refusals = BTreeMap::new();
        for (index, &(_, root, pointer, value)) in inputs.iter().enumerate() {
            let entry = self
                .entries
                .get(&id(root))
                .ok_or("missing schema resource")?;
            let path = entry.pointer(pointer);
            let schema = self.indexed[&entry.uri]
                .pointer(&path)
                .ok_or("missing schema position")?;
            let names = property_names(value);
            match graph.bounded(schema, value, &names) {
                Ok(order) => {
                    reached.extend(order.iter().map(|step| id(step.pair.0)));
                    references.extend(
                        order
                            .iter()
                            .filter_map(|step| step.pair.0.get("$ref").map(id)),
                    );
                    sites.insert((entry.uri.clone(), path));
                }
                Err(why) if partial => return Err(why),
                Err(why) => {
                    // Keep each refused default in its own diagnostic slot.
                    refusals.insert(index, why);
                }
            }
        }
        let source = if sites.is_empty() {
            None
        } else {
            // The same compile serves all concrete siblings of a partial input.
            // Expose only the positions the bounded walk actually reached.
            if partial {
                for (uri, resource) in &self.indexed {
                    index_reached(resource, uri, &reached, &mut sites);
                }
            }
            let mut checks = Map::new();
            for (uri, path) in sites {
                let key = format!("v{}", keys.len());
                checks.insert(
                    key.clone(),
                    json!({"$ref":format!("{uri}#{}", fragment(&path))}),
                );
                keys.insert((uri, path), key);
            }
            let settler = diagnostics::Settler::add(&self.indexed, &reached, &mut checks)?;
            // A reference in an absent property cannot apply. Do not make the
            // provider compile an arbitrarily long chain through that property.
            for resource in self.indexed.values_mut() {
                walk(resource, "", &mut |m, _| {
                    if let Some(r) = m.get("$ref")
                        && !references.contains(&id(r))
                    {
                        m.remove("$ref");
                    }
                    Ok(())
                })?;
            }
            let registry = jsonschema::Registry::new()
                .extend(self.indexed.clone())
                .map_err(|e| e.to_string())?
                .prepare()
                .map_err(|e| e.to_string())?;
            let schema = json!({"properties":checks});
            crate::work::compile();
            crate::work::compiled(|| provider_positions(&self.indexed, &schema));
            let inner = self
                .patterns
                .options()
                .with_registry(&registry)
                .offline()
                .build(&schema)
                .map_err(|e| e.to_string())?;
            Some(Arc::new(Source {
                inner,
                layouts: self.layouts,
                resources: self.indexed,
                settler,
            }))
        };
        Ok(Adapted {
            entries: self.entries,
            keys,
            refusals,
            source,
        })
    }
}

/// Count what the provider can compile independently of the preflight.
/// A definition only contributes when an entry or another schema names it.
fn provider_positions(resources: &BTreeMap<String, Value>, schema: &Value) -> u64 {
    let mut pending = vec![schema];
    let mut seen = BTreeSet::new();
    while let Some(s) = pending.pop() {
        if !seen.insert(id(s)) {
            continue;
        }
        if let Some(r) = s.get("$ref").and_then(Value::as_str) {
            let (uri, p) = r.split_once('#').unwrap_or((r, ""));
            if let Some(sub) = resources
                .get(uri)
                .and_then(|res| res.pointer(&unfragment(p).ok()?))
            {
                pending.push(sub);
            }
        }
        for key in ["properties", "dependentSchemas"] {
            pending.extend(s[key].as_object().into_iter().flatten().map(|(_, s)| s));
        }
        for key in ["anyOf", "oneOf", "allOf", "prefixItems"] {
            pending.extend(s[key].as_array().into_iter().flatten());
        }
        for key in [
            "not",
            "if",
            "then",
            "else",
            "items",
            "contains",
            "propertyNames",
            "additionalProperties",
        ] {
            pending.extend(s.get(key));
        }
    }
    seen.len() as u64
}

fn index_reached(root: &Value, uri: &str, reached: &BTreeSet<Id>, sites: &mut BTreeSet<Site>) {
    let mut pending = vec![(root, String::new())];
    while let Some((v, path)) = pending.pop() {
        if reached.contains(&id(v)) {
            sites.insert((uri.to_owned(), path.clone()));
        }
        match v {
            Value::Object(m) => {
                pending.extend(m.iter().map(|(k, v)| (v, format!("{path}/{}", token(k)))))
            }
            Value::Array(a) => pending.extend(
                a.iter()
                    .enumerate()
                    .map(|(i, v)| (v, format!("{path}/{i}"))),
            ),
            _ => {}
        }
    }
}

impl Environment {
    pub(super) fn adapted(
        &self,
        scope: &str,
        root: &Value,
        value: &Value,
        core: &str,
    ) -> Result<Adapted> {
        self.prepare(scope, root, core, &[("", value)])
    }

    pub(super) fn prepare(
        &self,
        scope: &str,
        root: &Value,
        core: &str,
        inputs: &[(&str, &Value)],
    ) -> Result<Adapted> {
        let inputs = inputs
            .iter()
            .map(|&(p, v)| (scope, root, p, v))
            .collect::<Vec<_>>();
        self.resources(core, &inputs, formats::Patterns::default(), None)?
            .finish(&inputs, false)
    }

    pub(super) fn compile_defaults(
        &self,
        core: &str,
        inputs: &[(&str, &Value, &str, &Value)],
        patterns: formats::Patterns,
    ) -> Result<Vec<Compiled>> {
        let batch = self
            .resources(core, inputs, patterns, None)?
            .finish(inputs, false)?;
        inputs
            .iter()
            .enumerate()
            .map(|(i, &(_, root, pointer, _))| batch.at_input(i, root, pointer))
            .collect()
    }

    pub(super) fn prepare_partial(
        &self,
        scope: &str,
        root: &Value,
        core: &str,
        inputs: &[(&str, &Value)],
    ) -> Result<Adapted> {
        let inputs = inputs
            .iter()
            .map(|&(p, v)| (scope, root, p, v))
            .collect::<Vec<_>>();
        self.resources(core, &inputs, formats::Patterns::default(), None)?
            .finish(&inputs, true)
    }

    fn resources<'a>(
        &'a self,
        core: &str,
        inputs: &[(&'a str, &'a Value, &str, &Value)],
        patterns: formats::Patterns,
        expansion: Option<Purpose>,
    ) -> Result<Resources<'a>> {
        crate::work::preparation();
        let mut originals = BTreeMap::new();
        let mut targets = BTreeMap::new();
        let mut resources = BTreeMap::new();
        let mut entries = BTreeMap::new();
        let mut pending = Vec::new();
        let mut roots = BTreeSet::new();
        for &(scope, root, _, _) in inputs {
            if roots.insert(std::ptr::from_ref(root)) {
                let uri = if roots.len() == 1 {
                    "urn:conduit:root".into()
                } else {
                    format!("urn:conduit:root{}", roots.len())
                };
                pending.push((scope, root, uri));
            }
        }
        let mut has_patterns = false;
        // An unconditional secret use is a terminal for record redaction.
        // Its name alone requires withholding, even if the held environment
        // lacks its schema. Never infer a branch verdict from a missing contract.
        let mut missing_terminal = None;
        let mut chooses = false;
        // Include exactly the transitive set of held contracts. A local root
        // keeps its own resource boundary even when also held by name.
        while let Some((scope, original, uri)) = pending.pop() {
            crate::work::step();
            if resources.contains_key(&uri) {
                continue;
            }
            originals.insert(id(original), original);
            let mut schema = original.clone();
            walk(&mut schema, "", &mut |m, at| {
                if expansion == Some(Purpose::Record) {
                    chooses |= ["anyOf", "oneOf", "if", "contains"]
                        .iter()
                        .any(|key| m.contains_key(*key));
                }
                if let Some(r) = m.get("$ref").and_then(Value::as_str) {
                    let schema = original.pointer(at).ok_or("missing original position")?;
                    let pos = SchemaPosition {
                        scope,
                        root: original,
                        schema,
                    };
                    let target = if r.starts_with("#/") || r == "#" {
                        self.target(pos, r, core)?
                    } else {
                        let c = match self.resolve(scope, r, core) {
                            Ok(c) => c,
                            Err(why)
                                if expansion == Some(Purpose::Record)
                                    && why.starts_with("SCH-015")
                                    && r.strip_prefix(core) == Some("#secret-reference.v1") =>
                            {
                                missing_terminal = Some(why);
                                m.remove("$ref");
                                return Ok(());
                            }
                            Err(why) => return Err(why),
                        };
                        let target = self.schema(&c)?;
                        let scope = self.scopes.get_key_value(&c.0).ok_or("missing scope")?.0;
                        let to = self.uri(&c)?;
                        pending.push((scope, target, to.clone()));
                        m.insert("$ref".into(), json!(to));
                        SchemaPosition {
                            scope,
                            root: target,
                            schema: target,
                        }
                    };
                    targets.insert(id(schema), target);
                }
                has_patterns |= m.contains_key("patternProperties");
                Ok(())
            })?;
            resources.insert(uri, (original, schema));
        }
        if chooses && let Some(why) = missing_terminal {
            return Err(why);
        }
        let mut values = Names::new();
        if has_patterns {
            let starts = inputs
                .iter()
                .map(|&(scope, root, p, v)| {
                    let schema = root.pointer(p).ok_or("SCH-015: absent schema")?;
                    Ok((
                        SchemaPosition {
                            scope,
                            root,
                            schema,
                        },
                        v,
                    ))
                })
                .collect::<Result<Vec<_>>>()?;
            values = matching_names(&targets, starts, &patterns)?;
        }
        let mut layouts = BTreeMap::new();
        let mut indexed = BTreeMap::new();
        for (uri, (original, mut schema)) in resources {
            let (entry, layout) =
                specialize(&mut schema, original, uri.clone(), &values, &patterns)?;
            layouts.insert(uri.clone(), layout);
            entries.entry(std::ptr::from_ref(original)).or_insert(entry);
            indexed.insert(uri, schema);
        }
        collapse(&mut indexed)?;
        Ok(Resources {
            targets,
            originals,
            layouts,
            entries,
            indexed,
            patterns,
        })
    }
}

/// Points each reference past every schema on its chain that holds nothing but a reference, at
/// the first schema that holds more: the provider then follows one reference where the chain
/// had many, so a chain of any length costs one position of its stack, and DL10's nesting
/// limit counts it once. A schema that holds only a reference applies exactly its target, so
/// no verdict, keyword location or message changes. References inside a `not`, whose schema
/// the provider prints in its message, keep their text; a cycle of references keeps its own
/// (admission refuses it under SUB-005).
fn collapse(resources: &mut BTreeMap<String, Value>) -> Result<()> {
    let mut sites = vec![];
    for (uri, resource) in resources.iter() {
        inspect(resource, "", &mut |s, at| {
            if let Some(r) = s.get("$ref").and_then(Value::as_str)
                && !at.split('/').any(|t| t == "not")
            {
                sites.push((uri.clone(), at.to_owned(), r.to_owned()));
            }
            Ok(())
        })?;
    }
    let mut ends = BTreeMap::new();
    let mut moved = vec![];
    for (uri, at, r) in sites {
        if let Some(end) = chain_end(resources, &uri, &r, &mut ends) {
            moved.push((uri, at, end));
        }
    }
    for (uri, at, end) in moved {
        if let Some(map) = resources
            .get_mut(&uri)
            .and_then(|r| r.pointer_mut(&at))
            .and_then(Value::as_object_mut)
        {
            map.insert("$ref".into(), Value::String(end));
        }
    }
    Ok(())
}

/// The reference at the end of the chain `r` starts in the resource `uri`, if it is not `r`:
/// each reference on the way, which names a schema that holds nothing but a reference, is
/// recorded in `ends` with that end, so each chain is walked once.
fn chain_end(
    resources: &BTreeMap<String, Value>,
    uri: &str,
    r: &str,
    ends: &mut BTreeMap<String, String>,
) -> Option<String> {
    let mut path = vec![];
    let mut on_path = BTreeSet::new();
    let (mut current, mut base) = (r.to_owned(), uri.to_owned());
    loop {
        crate::work::step();
        if let Some(end) = ends.get(&current) {
            current = end.clone();
            break;
        }
        let (to, pointer) = current.split_once('#').unwrap_or((&current, ""));
        let to = if to.is_empty() { base.as_str() } else { to };
        let Some((to, resource)) = resources.get_key_value(to) else {
            break;
        };
        let Some(next) = unfragment(pointer)
            .ok()
            .and_then(|p| resource.pointer(&p))
            .and_then(Value::as_object)
            .filter(|m| m.len() == 1)
            .and_then(|m| m.get("$ref"))
            .and_then(Value::as_str)
        else {
            break;
        };
        if !on_path.insert(current.clone()) {
            // A cycle of references keeps its own.
            return None;
        }
        path.push(current);
        (current, base) = (next.to_owned(), to.clone());
    }
    // A reference without a URI names a schema in the resource it is written in.
    if current.starts_with('#') && base != uri {
        return None;
    }
    for spelled in path {
        ends.insert(spelled, current.clone());
    }
    (current != r).then_some(current)
}

fn specialize(
    schema: &mut Value,
    original: &Value,
    uri: String,
    names: &Names,
    patterns: &formats::Patterns,
) -> Result<(EntryPoint, Layout)> {
    let mut entry = EntryPoint {
        uri,
        ..EntryPoint::default()
    };
    let mut sites = vec![];
    walk(schema, "", &mut |map, at| {
        if let Some(pattern) = map.get("pattern").and_then(Value::as_str) {
            patterns
                .get(pattern)
                .map_err(|e| format!("{}: {e}", e.rule()))?;
        }
        if let Some(pattern_map) = map.get("patternProperties") {
            for pattern in pattern_map
                .as_object()
                .ok_or("patternProperties is not a map")?
                .keys()
            {
                patterns
                    .get(pattern)
                    .map_err(|e| format!("{}: {e}", e.rule()))?;
            }
            entry.classes.insert(format!("{at}/patternProperties"));
            sites.push(at.to_owned());
        }
        // An alternative that can re-enter another schema through a reference
        // can multiply the provider's discarded error contexts. A conditional
        // checks the same branch once for truth, and fails with a constant-size
        // false schema. No nested failures are requested for the condition.
        for key in ["anyOf", "oneOf"] {
            if let Some(branches) = map.get(key).and_then(Value::as_array) {
                for (i, b) in branches.iter().enumerate() {
                    if b.as_object().is_some_and(|m| {
                        m.keys().any(|k| {
                            matches!(
                                k.as_str(),
                                "$ref"
                                    | "properties"
                                    | "additionalProperties"
                                    | "patternProperties"
                                    | "items"
                                    | "prefixItems"
                                    | "dependentSchemas"
                                    | "allOf"
                                    | "anyOf"
                                    | "oneOf"
                                    | "if"
                                    | "propertyNames"
                            )
                        })
                    }) {
                        entry.conditions.insert(format!("{at}/{key}/{i}"));
                    }
                }
            }
        }
        Ok(())
    })?;
    walk(schema, "", &mut |map, _| {
        if let Some(r) = map
            .get("$ref")
            .and_then(Value::as_str)
            .and_then(|s| s.strip_prefix('#'))
        {
            let pointer = unfragment(r)?;
            map.insert("$ref".into(), entry.reference(&pointer)["$ref"].take());
        }
        Ok(())
    })?;
    for at in sites.into_iter().rev() {
        let m = schema
            .pointer_mut(&at)
            .and_then(Value::as_object_mut)
            .ok_or("missing pattern schema")?;
        let classes = m.remove("patternProperties").ok_or("missing patterns")?;
        let source = &original.pointer(&at).ok_or("missing pattern source")?["patternProperties"];
        for (pattern, sub) in source.as_object().into_iter().flatten() {
            let Some(matches) = names.get(&std::ptr::from_ref(sub)) else {
                continue;
            };
            let props = m
                .entry("properties")
                .or_insert(json!({}))
                .as_object_mut()
                .ok_or("invalid properties")?;
            let target = entry.reference(&format!("{at}/patternProperties/{}", token(pattern)));
            let mut group = Map::new();
            for name in matches {
                props.entry(name.clone()).or_insert(Value::Bool(true));
                group.insert(name.clone(), target.clone());
            }
            m.entry("allOf")
                .or_insert(json!([]))
                .as_array_mut()
                .ok_or("invalid allOf")?
                .push(json!({"properties":group}));
        }
        m.insert("x-conduit-patterns".into(), classes);
    }
    let mut layout = Layout::default();
    layout.keep_negations(schema, &entry.uri)?;
    // Inner branches first. Class locations have already been rewritten.
    let mut hidden = BTreeSet::new();
    for at in entry.conditions.iter().rev() {
        let mut path = String::new();
        let mut n = 0;
        for k in at.split('/').skip(1) {
            n += k.len() + 1;
            path.push('/');
            path.push_str(if entry.classes.contains(&at[..n]) {
                "x-conduit-patterns"
            } else {
                k
            });
        }
        hidden.insert(path.clone());
        let sub = schema.pointer_mut(&path).ok_or("missing alternative")?;
        let mut condition = Map::new();
        condition.insert("if".into(), sub.take());
        condition.insert("else".into(), Value::Bool(false));
        *sub = Value::Object(condition);
    }
    layout.observe(schema, hidden)?;
    Ok((entry, layout))
}

pub(super) fn standalone(schema: &Value, value: &Value) -> Result<Compiled> {
    let mut targets = BTreeMap::new();
    let patterns = formats::Patterns::default();
    let mut checked = schema.clone();
    let mut has_patterns = false;
    walk(&mut checked, "", &mut |m, at| {
        has_patterns |= m.get("patternProperties").is_some();
        if let Some(r) = m.get("$ref").and_then(Value::as_str) {
            let p = unfragment(
                r.strip_prefix('#')
                    .ok_or("IFC-033: nonlocal published reference")?,
            )?;
            let target = schema
                .pointer(&p)
                .ok_or_else(|| format!("IFC-033: dangling {r}"))?;
            targets.insert(
                id(schema.pointer(at).ok_or("missing schema position")?),
                SchemaPosition {
                    scope: "",
                    root: schema,
                    schema: target,
                },
            );
        }
        Ok(())
    })?;
    if let Some(site) = conduit_loader::schema_cycle("", schema, |_, _| None) {
        return Err(format!(
            "SUB-005 at {site}: {}",
            conduit_loader::CYCLE_REPAIR
        ));
    }
    let names = if has_patterns {
        matching_names(
            &targets,
            [(
                SchemaPosition {
                    scope: "",
                    root: schema,
                    schema,
                },
                value,
            )],
            &patterns,
        )?
    } else {
        Names::new()
    };
    let (entry, layout) = specialize(&mut checked, schema, STANDALONE.into(), &names, &patterns)?;
    let mut indexed = BTreeMap::from([(STANDALONE.into(), checked)]);
    collapse(&mut indexed)?;
    Resources {
        targets,
        originals: BTreeMap::new(),
        patterns,
        entries: BTreeMap::from([(id(schema), entry)]),
        layouts: BTreeMap::from([(STANDALONE.into(), layout)]),
        indexed,
    }
    .finish(&[("", schema, "", value)], false)?
    .validator(schema, "")
}

pub(super) const STANDALONE: &str = "urn:conduit:standalone";

/// Expansion needs the verdict at each applicable alternative, including
/// alternatives nested under a child. Compile just the local assertions once
/// per node. The graph supplies the applicators and reference edges.
struct Assertions {
    local: BTreeMap<Id, jsonschema::Validator>,
}

impl Assertions {
    fn compile(order: &[Step<'_>], patterns: &formats::Patterns) -> Result<Compiled<Self>> {
        let nodes: BTreeMap<_, _> = order
            .iter()
            .map(|step| (id(step.pair.0), step.pair.0))
            .collect();
        crate::work::compiled(|| nodes.len() as u64);
        let mut assertions = BTreeMap::new();
        for (node, s) in nodes {
            let Some(map) = s.as_object() else { continue };
            let local: Map<_, _> = map
                .iter()
                .filter(|(k, _)| {
                    !matches!(
                        k.as_str(),
                        "$ref"
                            | "$defs"
                            | "properties"
                            | "x-conduit-patterns"
                            | "additionalProperties"
                            | "dependentSchemas"
                            | "propertyNames"
                            | "items"
                            | "prefixItems"
                            | "contains"
                            | "minContains"
                            | "maxContains"
                            | "if"
                            | "then"
                            | "else"
                            | "not"
                            | "anyOf"
                            | "oneOf"
                            | "allOf"
                            | "title"
                            | "description"
                            | "examples"
                            | "default"
                    )
                })
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            if !local.is_empty() {
                crate::work::compile();
                let validator = patterns
                    .options()
                    .offline()
                    .build(&Value::Object(local))
                    .map_err(|e| e.to_string())?;
                assertions.insert(node, validator);
            }
        }
        Ok(Compiled(Self { local: assertions }))
    }
}

type Truths = BTreeMap<(Id, Id), bool>;

impl Compiled<Assertions> {
    /// Read each pair exactly once, after its children. No child schema is
    /// present in the provider's local assertion, even through a reference.
    fn decide(&self, order: &[Step<'_>]) -> Result<Truths> {
        let mut known = Truths::new();
        for step in order {
            crate::work::step();
            let (s, v) = step.pair;
            let mut pass = s != false
                && self
                    .0
                    .local
                    .get(&id(s))
                    .is_none_or(|local| local.is_valid(v));
            let (mut any, mut one, mut contains) = (false, 0, 0u64);
            let (mut condition, mut yes, mut no) = (None, true, true);
            for &(edge, (sub, child)) in &step.children {
                let &truth = known
                    .get(&(id(sub), id(child)))
                    .ok_or_else(|| format!("SUB-005: {}", conduit_loader::CYCLE_REPAIR))?;
                match edge {
                    Edge::All => pass &= truth,
                    Edge::Any => any |= truth,
                    Edge::One => one += usize::from(truth),
                    Edge::Not => pass &= !truth,
                    Edge::If => condition = Some(truth),
                    Edge::Then => yes = truth,
                    Edge::Else => no = truth,
                    Edge::Contains => contains += u64::from(truth),
                }
            }
            if let Some(test) = condition {
                pass &= if test { yes } else { no };
            }
            if s.get("anyOf").is_some() {
                pass &= any;
            }
            if s.get("oneOf").is_some() {
                pass &= one == 1;
            }
            if v.is_array() && s.get("contains").is_some() {
                pass &= contains >= s["minContains"].as_u64().unwrap_or(1)
                    && contains <= s["maxContains"].as_u64().unwrap_or(u64::MAX);
            }
            known.insert((id(s), id(v)), pass);
        }
        Ok(known)
    }
}

pub(super) struct Expansion<'a> {
    targets: BTreeMap<Id, SchemaPosition<'a>>,
    truths: Truths,
    patterns: formats::Patterns,
}

impl<'a> Compiled<Expansion<'a>> {
    pub(super) fn target(&self, s: &Value) -> Option<SchemaPosition<'a>> {
        self.0.targets.get(&id(s)).copied()
    }
    pub(super) fn patterns(&self) -> &formats::Patterns {
        &self.0.patterns
    }
    pub(super) fn truth(&self, s: &Value, v: &Value) -> Result<bool> {
        s.as_bool()
            .or_else(|| self.0.truths.get(&(id(s), id(v))).copied())
            .ok_or_else(|| "missing compiled alternative".into())
    }
}

impl Environment {
    pub(super) fn expansion<'a>(
        &'a self,
        scope: &'a str,
        root: &'a Value,
        value: &Value,
        core: &str,
        purpose: Option<Purpose>,
    ) -> Result<Compiled<Expansion<'a>>> {
        let resources = self.resources(
            core,
            &[(scope, root, "", value)],
            formats::Patterns::default(),
            purpose,
        )?;
        let graph = Graph::new(&resources.indexed)?;
        let names = property_names(value);
        let schema = &resources.indexed[&resources.entries[&id(root)].uri];
        let order = graph.bounded(schema, value, &names)?;
        let mut truths = Truths::new();
        if purpose.is_some() {
            let mut original = BTreeMap::new();
            for (&ptr, &root) in &resources.originals {
                let entry = &resources.entries[&ptr];
                let specialized = &resources.indexed[&entry.uri];
                inspect(root, "", &mut |s, path| {
                    let sub = specialized
                        .pointer(&entry.pointer(path))
                        .ok_or("missing specialized schema")?;
                    original.insert(id(sub), id(s));
                    Ok(())
                })?;
            }
            let local = Assertions::compile(&order, &resources.patterns)?;
            for ((s, v), truth) in local.decide(&order)? {
                if let Some(&ptr) = original.get(&s) {
                    truths.insert((ptr, v), truth);
                }
            }
        }
        Ok(Compiled(Expansion {
            targets: resources.targets,
            truths,
            patterns: resources.patterns,
        }))
    }
}
