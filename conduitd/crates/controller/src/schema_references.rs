//! Reference use sites shared by OBJ-021, LIF-031 and record redaction.
//! A walk borrows a fixed instance. Only a consuming edge changes its depth.
use super::*;

#[derive(PartialEq, Eq, Clone, Copy)]
pub(crate) enum Purpose {
    Resolve,
    Record,
}

pub(crate) struct Reference<'a> {
    pub name: &'a str,
    pub value: &'a Value,
    pub at: String,
    pub prefix: String,
}

#[derive(Clone)]
struct Visit<'a> {
    pos: SchemaPosition<'a>,
    value: &'a Value,
    at: String,
    prefix: String,
}
impl<'a> Visit<'a> {
    fn branch(&self, sub: &'a Value) -> Self {
        Self {
            pos: self.pos.at(sub),
            ..self.clone()
        }
    }
    fn child(&self, sub: &'a Value, value: &'a Value, key: &str) -> Self {
        Self {
            value,
            at: format!("{}/{}", self.at, token(key)),
            ..self.branch(sub)
        }
    }
}

// A document with no references cannot enter more positions than its
// document nesting permits. Local references still need the DL10 preflight.
fn references_in(root: &Value) -> Result<(bool, bool)> {
    let (mut any, mut named) = (false, false);
    inspect(root, "", &mut |s, _| {
        if let Some(r) = s.get("$ref").and_then(Value::as_str) {
            any = true;
            named |= r != "#" && !r.starts_with("#/");
        }
        Ok(())
    })?;
    Ok((any, named))
}

fn reference_name<'a>(r: &'a str, core: &str) -> Option<&'a str> {
    r.strip_prefix(core)
        .and_then(|s| s.strip_prefix('#'))
        .filter(|n| n.ends_with("reference.v1"))
}

impl Environment {
    /// The schema nodes from which a walk can reach a use of a reference
    /// contract, through any keyword and held scope. An alternative outside
    /// this set cannot change what the walk finds, so its truth is never
    /// used to choose a path.
    fn reaching_references<'a>(
        &'a self,
        compiled: &Compiled<compile::Expansion<'a>>,
        start: SchemaPosition<'a>,
        core: &str,
    ) -> BTreeSet<*const Value> {
        let mut parents: BTreeMap<*const Value, Vec<*const Value>> = BTreeMap::new();
        let mut found = vec![];
        let mut pending = vec![start];
        let mut seen = BTreeSet::new();
        while let Some(pos) = pending.pop() {
            crate::work::step();
            let id = std::ptr::from_ref(pos.schema);
            let Some(map) = pos.schema.as_object() else {
                continue;
            };
            if !seen.insert(id) {
                continue;
            }
            let mut next = vec![];
            if let Some(r) = map.get("$ref").and_then(Value::as_str) {
                match compiled.target(pos.schema) {
                    // An unresolved target fails the walk where it reaches it.
                    None => found.push(id),
                    Some(_) if reference_name(r, core).is_some() => found.push(id),
                    Some(target) => next.push(target),
                }
            }
            for (key, sub) in map {
                match key.as_str() {
                    "properties" | "patternProperties" | "dependentSchemas" | "$defs" => {
                        next.extend(
                            sub.as_object()
                                .into_iter()
                                .flatten()
                                .map(|(_, s)| pos.at(s)),
                        );
                    }
                    "allOf" | "anyOf" | "oneOf" | "prefixItems" => {
                        next.extend(sub.as_array().into_iter().flatten().map(|s| pos.at(s)));
                    }
                    "additionalProperties"
                    | "items"
                    | "contains"
                    | "not"
                    | "if"
                    | "then"
                    | "else"
                    | "propertyNames" => next.push(pos.at(sub)),
                    _ => {}
                }
            }
            for n in next {
                parents
                    .entry(std::ptr::from_ref(n.schema))
                    .or_default()
                    .push(id);
                pending.push(n);
            }
        }
        let mut reaching = BTreeSet::new();
        while let Some(id) = found.pop() {
            crate::work::step();
            if reaching.insert(id) {
                found.extend(parents.remove(&id).into_iter().flatten());
            }
        }
        reaching
    }

    pub(crate) fn bare_kind<'a>(
        &'a self,
        scope: &'a str,
        schema: &'a Value,
        core: &str,
        accepts: impl Fn(&str) -> bool,
    ) -> Result<Option<&'a str>> {
        let mut pos = SchemaPosition {
            scope,
            root: schema,
            schema,
        };
        let mut seen = BTreeSet::new();
        while let Some(r) = pos.schema["$ref"].as_str() {
            crate::work::step();
            if !seen.insert(std::ptr::from_ref(pos.schema)) {
                return Err(format!("SUB-005: {}", conduit_loader::CYCLE_REPAIR));
            }
            if let Some(name) = r.strip_prefix(core).and_then(|s| s.strip_prefix('#'))
                && accepts(name)
            {
                return Ok(Some(name));
            }
            pos = self.target(pos, r, core)?;
        }
        Ok(None)
    }

    pub(crate) fn references<'a>(
        &'a self,
        scope: &'a str,
        root: &'a Value,
        value: &'a Value,
        core: &str,
        purpose: Purpose,
        skip: impl Fn(&str) -> bool,
    ) -> Result<Vec<Reference<'a>>> {
        if skip("") {
            return Ok(vec![]);
        }
        let terminal = |name: &str| match purpose {
            Purpose::Record => name == "secret-reference.v1",
            Purpose::Resolve => !matches!(name, "qualified-reference.v1" | "template-reference.v1"),
        };
        // A single terminal use (for example a conduit's target) has exactly
        // one position to visit. There is no branch to decide or edge to follow.
        // Siblings, including local definitions, still require the bounded walk.
        if root.as_object().is_some_and(|m| m.len() == 1)
            && let Some(name) = root["$ref"].as_str().and_then(|r| reference_name(r, core))
            && terminal(name)
        {
            return Ok(vec![Reference {
                name,
                value,
                at: String::new(),
                prefix: String::new(),
            }]);
        }
        let (any, needed) = references_in(root)?;
        if !any {
            return Ok(vec![]);
        }
        let compiled = self.expansion(scope, root, value, core, needed.then_some(purpose))?;
        if !needed {
            return Ok(vec![]);
        }
        let pos = SchemaPosition {
            scope,
            root,
            schema: root,
        };
        let mut pending = vec![Visit {
            pos,
            value,
            at: String::new(),
            prefix: String::new(),
        }];
        let reaching = self.reaching_references(&compiled, pos, core);
        let relevant = |sub: &Value| reaching.contains(&std::ptr::from_ref(sub));
        let mut seen = BTreeSet::new();
        let mut references = vec![];
        let patterns = compiled.patterns();
        let valid = |branch: &Visit<'a>| compiled.truth(branch.pos.schema, branch.value);
        while let Some(visit) = pending.pop() {
            crate::work::step();
            let Visit { pos, value, .. } = visit;
            if skip(&visit.at)
                || !seen.insert((std::ptr::from_ref(pos.schema), std::ptr::from_ref(value)))
            {
                continue;
            }
            if visit.at.matches('/').count() > conduit_loader::MAX_DEPTH {
                return Err("SUB-011: value nesting exceeds DL10 limit 128".into());
            }
            let s = pos.schema;
            let mut next = vec![];
            if let Some(r) = s["$ref"].as_str() {
                if let Some(name) = reference_name(r, core) {
                    let terminal = terminal(name);
                    if terminal || purpose == Purpose::Record {
                        references.push(Reference {
                            name,
                            value,
                            at: visit.at.clone(),
                            prefix: visit.prefix.clone(),
                        });
                    }
                    if terminal {
                        continue;
                    }
                }
                next.push(Visit {
                    pos: compiled
                        .target(s)
                        .ok_or("SCH-015: missing compiled reference")?,
                    ..visit.clone()
                });
            }
            for key in ["allOf", "anyOf", "oneOf"] {
                for sub in s[key].as_array().into_iter().flatten() {
                    if !relevant(sub) {
                        continue;
                    }
                    let branch = visit.branch(sub);
                    if key == "allOf" || valid(&branch)? {
                        next.push(branch);
                    }
                }
            }
            if let Some(sub) = s.get("if")
                && ["if", "then", "else"]
                    .iter()
                    .any(|k| s.get(*k).is_some_and(relevant))
            {
                let condition = visit.branch(sub);
                let pass = valid(&condition)?;
                if pass && purpose == Purpose::Resolve {
                    next.push(condition);
                }
                let k = if pass { "then" } else { "else" };
                if let Some(sub) = s.get(k) {
                    next.push(visit.branch(sub));
                }
            }
            if let Some(m) = value.as_object() {
                let mut dependencies = vec![];
                for (key, sub) in s["dependentSchemas"].as_object().into_iter().flatten() {
                    if m.contains_key(key) {
                        dependencies.push(visit.branch(sub));
                    }
                }
                if purpose == Purpose::Resolve {
                    next.append(&mut dependencies);
                }
                let mut compiled = vec![];
                for (pattern, sub) in s["patternProperties"].as_object().into_iter().flatten() {
                    compiled.push((
                        patterns
                            .get(pattern)
                            .map_err(|why| format!("{}: {why}", why.rule()))?,
                        sub,
                    ));
                }
                let mut by_pattern = vec![Vec::new(); compiled.len()];
                let mut extras = vec![];
                for (key, v) in m {
                    let mut matched = false;
                    if let Some(sub) = s["properties"].get(key) {
                        let mut child = visit.child(sub, v, key);
                        child.prefix.push_str(&format!("/{key}: "));
                        next.push(child);
                        matched = true;
                    }
                    for (i, (pattern, sub)) in compiled.iter().enumerate() {
                        if pattern.is_match(key) {
                            let child = visit.child(sub, v, key);
                            if purpose == Purpose::Record {
                                next.push(child);
                            } else {
                                by_pattern[i].push(child);
                            }
                            matched = true;
                        }
                    }
                    if !matched && let Some(sub) = s.get("additionalProperties") {
                        let child = visit.child(sub, v, key);
                        if purpose == Purpose::Record {
                            next.push(child);
                        } else {
                            extras.push(child);
                        }
                    }
                }
                next.extend(by_pattern.into_iter().flatten());
                next.append(&mut extras);
                next.append(&mut dependencies);
            }
            if let Some(a) = value.as_array() {
                for (index, v) in a.iter().enumerate() {
                    let key = index.to_string();
                    if let Some(sub) = s["prefixItems"].get(index) {
                        next.push(visit.child(sub, v, &key));
                    } else if let Some(sub) = s.get("items") {
                        next.push(visit.child(sub, v, &key));
                    }
                    if let Some(sub) = s.get("contains").filter(|s| relevant(s)) {
                        let branch = visit.child(sub, v, &key);
                        if valid(&branch)? {
                            next.push(branch);
                        }
                    }
                }
            }
            pending.extend(next.into_iter().rev());
        }
        Ok(references)
    }
}
