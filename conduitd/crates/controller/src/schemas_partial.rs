//! Facts available before a template's inputs have been supplied. A pointer
//! denotes a value, never its key. Thus a required late property is present
//! even when no part of its value is known.
use super::*;
use std::borrow::Cow;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Presence {
    Always,
    Maybe,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Domain {
    Any,
    Scalar,
}
#[derive(Clone)]
pub(crate) struct Hole {
    pub(crate) input: String,
    pub(crate) presence: Presence,
    pub(crate) domain: Domain,
}
#[derive(Default, Clone)]
pub(crate) struct Holes(pub(crate) BTreeMap<String, Hole>);

impl Holes {
    pub(crate) fn at(&self, p: &str) -> Option<&Hole> {
        self.0.get(p)
    }
    pub(crate) fn supplier(&self, p: &str) -> String {
        self.at(p)
            .map(|h| format!(" (written by input {})", h.input))
            .unwrap_or_default()
    }
    pub(crate) fn covers(&self, p: &str) -> bool {
        self.0.keys().any(|k| k == p || below_pointer(p, k))
    }
    pub(crate) fn touches(&self, p: &str) -> bool {
        self.covers(p) || self.0.keys().any(|k| below_pointer(k, p))
    }
    pub(crate) fn inside(&self, p: &str) -> Self {
        Self(
            self.0
                .iter()
                .filter_map(|(k, h)| {
                    if k == p || below_pointer(k, p) {
                        Some((k[p.len()..].into(), h.clone()))
                    } else {
                        None
                    }
                })
                .collect(),
        )
    }
    pub(crate) fn write_under(&mut self, p: &str, relative: &Self) {
        self.0.extend(
            relative
                .0
                .iter()
                .map(|(k, h)| (format!("{p}{k}"), h.clone())),
        );
    }
    fn maybe(&self, p: &str) -> bool {
        self.at(p).is_some_and(|h| h.presence == Presence::Maybe)
    }

    // Registration leaves optional destinations out of the literal. Give
    // object checks and equality the same possible keys without making an
    // absent argument look supplied to the declaration or grant checks.
    fn schema_value<'a>(&self, value: &'a Value) -> Cow<'a, Value> {
        let mut view = Cow::Borrowed(value);
        for (path, hole) in &self.0 {
            if hole.presence == Presence::Maybe
                && let Some((parent, key)) = path.rsplit_once('/')
                && let Some(map) = view
                    .to_mut()
                    .pointer_mut(parent)
                    .and_then(Value::as_object_mut)
            {
                // The hole carries the domain. Null is only a placeholder.
                map.entry(key.replace("~1", "/").replace("~0", "~"))
                    .or_insert(Value::Null);
            }
        }
        view
    }
}

// A proof, not a guess about the value at a destination. In particular, a
// successful evaluation on null is not evidence for a branch of an if.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Decision {
    Pass,
    Unknown,
    Fail(String, String),
}
use self::Decision::*;
impl Decision {
    fn and(self, other: Self) -> Self {
        match (self, other) {
            (Fail(a, k), Fail(b, j)) => {
                let (p, k) = (a, k).min((b, j));
                Fail(p, k)
            }
            (f @ Fail(..), _) | (_, f @ Fail(..)) => f,
            (Unknown, _) | (_, Unknown) => Unknown,
            _ => Pass,
        }
    }
    fn optional(self, maybe: bool) -> Self {
        if maybe && self != Pass { Unknown } else { self }
    }
}

impl Environment {
    pub(crate) fn decided_failure(
        &self,
        scope: &str,
        root: &Value,
        pointer: &str,
        value: &Value,
        core: &str,
        holes: &Holes,
    ) -> Result<Option<SchemaFailure>> {
        if holes.0.is_empty() {
            return self.failure_at(scope, root, pointer, value, core);
        }
        let Fail(at, keyword) = self.decision(scope, root, pointer, value, core, holes)? else {
            return Ok(None);
        };
        let (instance_pointer, withhold) =
            self.protect_failure(scope, root, pointer, value, core, &at);
        let message = if withhold {
            conduit_loader::secret::WITHHELD_VALUE.into()
        } else {
            let inputs = holes
                .0
                .iter()
                .filter(|(p, _)| **p == at || below_pointer(p, &at) || below_pointer(&at, p))
                .map(|(_, h)| h.input.as_str())
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect::<Vec<_>>()
                .join(", ");
            let location = if at.is_empty() { "the input" } else { &at };
            let scope = if inputs.is_empty() {
                String::new()
            } else {
                format!(" for every value of {inputs}")
            };
            format!(
                "schema keyword {keyword} fails at {location}{scope}. Change the known part of this input to satisfy the schema"
            )
        };
        Ok(Some(SchemaFailure {
            instance_pointer,
            keyword,
            message,
        }))
    }
    pub(super) fn decision(
        &self,
        scope: &str,
        root: &Value,
        pointer: &str,
        value: &Value,
        core: &str,
        holes: &Holes,
    ) -> Result<Decision> {
        // Direct callers can bypass document checks. No sibling verdict is
        // defined for a same-location cycle, including one hidden by a hole.
        if self.schema_cycle(scope, root, core).is_some() {
            return Ok(Unknown);
        }
        let pos = SchemaPosition {
            scope,
            root,
            schema: root.pointer(pointer).ok_or("SCH-015: absent schema")?,
        };
        let view = holes.schema_value(value);
        Check::new(self, core, holes, pos, &view, pointer).at(pos, pointer, &view, "", 0)
    }
}

// Schema references borrow stable nodes in this environment. Within one
// decision, the instance pointer also fixes the value and its holes.
type Visit = (*const Value, String);

struct Check<'a> {
    env: &'a Environment,
    core: &'a str,
    holes: &'a Holes,
    origin: SchemaPosition<'a>,
    value: &'a Value,
    pointer: &'a str,
    patterns: formats::Patterns,
    adapted: Option<Adapted>,
    validators: BTreeMap<*const Value, Compiled>,
    active: BTreeSet<Visit>,
    finished: BTreeMap<Visit, Decision>,
    #[cfg(test)]
    remaining: usize,
}
fn scalar(v: &Value) -> bool {
    v.is_boolean() || v.is_string() || v.is_number()
}
fn accepts_scalar(t: &Value) -> bool {
    t.as_str()
        .is_some_and(|s| matches!(s, "string" | "integer" | "number" | "boolean"))
        || t.as_array().is_some_and(|a| a.iter().any(accepts_scalar))
}
fn matches_type(t: &Value, ty: &str) -> bool {
    t == ty || t.as_array().is_some_and(|a| a.iter().any(|t| t == ty))
}

// Compare two partial values, or a partial value and a concrete schema
// constant. Use the validator for numeric equality, including 1 and 1.0.
fn could_equal(left: (&Value, &Holes, &str), right: (&Value, &Holes, &str)) -> Result<bool> {
    let (a, h, p) = left;
    let (b, g, q) = right;
    if let Some(hole) = h.at(p) {
        return Ok(g.at(q).is_some() || hole.domain == Domain::Any || scalar(b));
    }
    if let Some(hole) = g.at(q) {
        return Ok(hole.domain == Domain::Any || scalar(a));
    }
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            for (name, v) in x {
                let k = token(name);
                let at = format!("{p}/{k}");
                if let Some(w) = y.get(name) {
                    if !(h.maybe(&at) && g.maybe(&format!("{q}/{k}"))
                        || could_equal((v, h, &at), (w, g, &format!("{q}/{k}")))?)
                    {
                        return Ok(false);
                    }
                } else if !h.maybe(&at) {
                    return Ok(false);
                }
            }
            Ok(y.keys()
                .all(|k| x.contains_key(k) || g.maybe(&format!("{q}/{}", token(k)))))
        }
        (Value::Array(x), Value::Array(y)) => {
            if x.len() != y.len() {
                return Ok(false);
            }
            for (i, (v, w)) in x.iter().zip(y).enumerate() {
                if !could_equal((v, h, &format!("{p}/{i}")), (w, g, &format!("{q}/{i}")))? {
                    return Ok(false);
                }
            }
            Ok(true)
        }
        (Value::Number(_), Value::Number(_)) if a != b => standalone_valid(&json!({"const":a}), b),
        _ => Ok(a == b),
    }
}

impl<'a> Check<'a> {
    fn new(
        env: &'a Environment,
        core: &'a str,
        holes: &'a Holes,
        origin: SchemaPosition<'a>,
        value: &'a Value,
        pointer: &'a str,
    ) -> Self {
        Self {
            env,
            core,
            holes,
            origin,
            value,
            pointer,
            patterns: formats::Patterns::default(),
            adapted: None,
            validators: BTreeMap::new(),
            active: BTreeSet::new(),
            finished: BTreeMap::new(),
            #[cfg(test)]
            remaining: usize::MAX,
        }
    }

    // Specialize once with the keys of the whole instance. Every concrete
    // sibling has a subset of those keys. The same schema also checks all
    // additional properties or all property names without recompiling.
    fn validator(&mut self, pos: SchemaPosition<'_>, pointer: &str) -> Result<&Compiled> {
        use std::collections::btree_map::Entry;
        Ok(
            match self.validators.entry(std::ptr::from_ref(pos.schema)) {
                Entry::Occupied(entry) => entry.into_mut(),
                Entry::Vacant(entry) => {
                    let resources = match &self.adapted {
                        Some(resources) => resources,
                        None => self.adapted.insert(self.env.prepare_partial(
                            self.origin.scope,
                            self.origin.root,
                            self.core,
                            &[(self.pointer, self.value)],
                        )?),
                    };
                    entry.insert(resources.validator(pos.root, pointer)?)
                }
            },
        )
    }

    fn at(
        &mut self,
        pos: SchemaPosition<'_>,
        pointer: &str,
        value: &Value,
        at: &str,
        depth: usize,
    ) -> Result<Decision> {
        crate::work::step();
        #[cfg(test)]
        {
            self.remaining = self
                .remaining
                .checked_sub(1)
                .expect("partial schema visit bound");
        }
        if depth > conduit_loader::MAX_DEPTH {
            return Ok(Unknown);
        }
        let visit = (pos.schema as *const Value, at.to_owned());
        if let Some(d) = self.finished.get(&visit) {
            return Ok(d.clone());
        }
        if !self.active.insert(visit.clone()) {
            return Ok(Unknown);
        }
        let result = self.evaluate(pos, pointer, value, at, depth);
        self.active.remove(&visit);
        if let Ok(d) = &result {
            self.finished.insert(visit, d.clone());
        }
        result
    }

    fn evaluate(
        &mut self,
        pos: SchemaPosition<'_>,
        pointer: &str,
        value: &Value,
        at: &str,
        depth: usize,
    ) -> Result<Decision> {
        if !self.holes.touches(at) {
            let (env, core) = (self.env, self.core);
            let validator = self.validator(pos, pointer)?;
            let Some(error) = validator.first(value)? else {
                return Ok(Pass);
            };
            let (location, _) = env.protect_failure(
                pos.scope,
                pos.root,
                pointer,
                value,
                core,
                &error.instance_pointer(),
            );
            return Ok(Fail(
                format!("{at}{location}"),
                error.schema_path().to_string(),
            ));
        }
        let schema = pos.schema;
        let fail = |k: &str| Fail(at.into(), format!("{pointer}/{k}"));
        if let Some(b) = schema.as_bool() {
            return Ok(if b { Pass } else { fail("false") });
        }
        let mut result = Pass;
        let holes = self.holes;
        let hole = holes.at(at);
        let scalar_only = hole.is_some_and(|h| h.domain == Domain::Scalar);
        let branch = |this: &mut Self, key: &str| -> Result<Decision> {
            match schema.get(key) {
                None => Ok(Pass),
                Some(sub) => this.at(
                    pos.at(sub),
                    &format!("{pointer}/{key}"),
                    value,
                    at,
                    depth + 1,
                ),
            }
        };
        for (key, sub) in schema.as_object().ok_or("SCH-015: expected a schema")? {
            let k = key.as_str();
            let path = format!("{pointer}/{key}");
            let verdict = match k {
                "$ref" => {
                    let r = sub.as_str().ok_or("SCH-015: invalid reference")?;
                    let next = self
                        .env
                        .referenced_position(pos, r, self.core)
                        .ok_or("SCH-015: unresolved reference")?;
                    let p = if r == "#" || r.starts_with("#/") {
                        unfragment(&r[1..])?
                    } else {
                        String::new()
                    };
                    self.at(next, &p, value, at, depth + 1)?
                }
                "allOf" | "anyOf" | "oneOf" => {
                    let (mut pass, mut unknown, mut total) = (0, 0, 0);
                    for (i, b) in sub.as_array().into_iter().flatten().enumerate() {
                        total += 1;
                        match self.at(pos.at(b), &format!("{path}/{i}"), value, at, depth + 1)? {
                            Pass => {
                                pass += 1;
                                if k == "anyOf" || k == "oneOf" && pass == 2 {
                                    break;
                                }
                            }
                            Unknown => unknown += 1,
                            Fail(..) if k == "allOf" => break,
                            Fail(..) => {}
                        }
                    }
                    match k {
                        "allOf" if pass + unknown < total => fail(k),
                        "allOf" if pass == total => Pass,
                        "allOf" => Unknown,
                        "oneOf" if pass > 1 => fail(k),
                        "anyOf" if pass > 0 => Pass,
                        _ if unknown > 0 => Unknown,
                        _ if pass == 1 => Pass,
                        _ => fail(k),
                    }
                }
                "not" => match branch(self, k)? {
                    Pass => fail(k),
                    Unknown => Unknown,
                    Fail(..) => Pass,
                },
                "if" => match branch(self, k)? {
                    Pass => branch(self, "then")?,
                    Fail(..) => branch(self, "else")?,
                    Unknown => match (branch(self, "then")?, branch(self, "else")?) {
                        (Fail(..), Fail(..)) => fail(k),
                        (Pass, Pass) => Pass,
                        _ => Unknown,
                    },
                },
                "enum" | "const" => {
                    let mut possible = false;
                    let options = if k == "const" {
                        std::slice::from_ref(sub)
                    } else {
                        sub.as_array().map(Vec::as_slice).unwrap_or_default()
                    };
                    for v in options {
                        if could_equal((value, self.holes, at), (v, &Holes::default(), ""))? {
                            possible = true;
                            break;
                        }
                    }
                    if possible { Unknown } else { fail(k) }
                }
                "type" if scalar_only && !accepts_scalar(sub) => fail(k),
                "type" if hole.is_none() => {
                    if matches_type(sub, if value.is_object() { "object" } else { "array" }) {
                        Pass
                    } else {
                        fail(k)
                    }
                }
                "then" | "else" | "$defs" | "title" | "description" | "examples" | "default"
                | "minContains" | "maxContains" => Pass,
                _ if hole.is_some() => Unknown,
                _ => continue,
            };
            result = result.and(verdict);
        }
        if hole.is_none() {
            if value.is_object() {
                result = result.and(self.object(pos, pointer, value, at, depth)?);
            } else if let Some(items) = value.as_array() {
                result = result.and(self.array(pos, pointer, items, at, depth)?);
            }
        }
        Ok(result)
    }

    fn object(
        &mut self,
        pos: SchemaPosition<'_>,
        p: &str,
        value: &Value,
        at: &str,
        depth: usize,
    ) -> Result<Decision> {
        let s = pos.schema;
        let fail = |k: &str| Fail(at.into(), format!("{p}/{k}"));
        let map = value.as_object().expect("checked object");
        let holes = self.holes;
        let maybe = |key: &str| holes.maybe(&format!("{at}/{}", token(key)));
        let minimum = map.keys().filter(|k| !maybe(k)).count() as u64;
        let maximum = map.len() as u64;
        let mut result = Pass;
        if let Some(n) = s["minProperties"].as_u64() {
            result = result.and(if maximum < n {
                fail("minProperties")
            } else if minimum < n {
                Unknown
            } else {
                Pass
            });
        }
        if let Some(n) = s["maxProperties"].as_u64() {
            result = result.and(if minimum > n {
                fail("maxProperties")
            } else if maximum > n {
                Unknown
            } else {
                Pass
            });
        }
        let require = |list: &Value, k: &str| {
            let mut r = Pass;
            for key in list
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
            {
                if !map.contains_key(key) {
                    return fail(k);
                }
                if maybe(key) {
                    r = Unknown;
                }
            }
            r
        };
        result = result.and(require(&s["required"], "required"));
        let patterns = s["patternProperties"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(k, v)| {
                Ok((
                    token(k),
                    self.patterns
                        .get(k)
                        .map_err(|e| format!("{}: {e}", e.rule()))?,
                    v,
                ))
            })
            .collect::<Result<Vec<_>>>()?;
        for (key, v) in map {
            let k = token(key);
            let here = format!("{at}/{k}");
            let mut r = Pass;
            if let Some(names) = s.get("propertyNames")
                && !self
                    .validator(pos.at(names), &format!("{p}/propertyNames"))?
                    .is_valid(&json!(key))?
            {
                r = fail("propertyNames");
            }
            r = r.and(require(&s["dependentRequired"][key], "dependentRequired"));
            if let Some(dep) = s["dependentSchemas"].get(key) {
                r = r.and(self.at(
                    pos.at(dep),
                    &format!("{p}/dependentSchemas/{k}"),
                    value,
                    at,
                    depth + 1,
                )?);
            }
            let mut check = |sub: &Value, path: &str| {
                self.at(pos.at(sub), &format!("{p}/{path}"), v, &here, depth + 1)
            };
            let mut matched = false;
            if let Some(sub) = s["properties"].get(key) {
                matched = true;
                r = r.and(check(sub, &format!("properties/{k}"))?);
            }
            for (pattern, re, sub) in &patterns {
                if re.is_match(key) {
                    matched = true;
                    r = r.and(check(sub, &format!("patternProperties/{pattern}"))?);
                }
            }
            if !matched && let Some(sub) = s.get("additionalProperties") {
                r = r.and(if sub == false {
                    fail("additionalProperties")
                } else {
                    check(sub, "additionalProperties")?
                });
            }
            result = result.and(r.optional(maybe(key)));
        }
        Ok(result)
    }

    fn array(
        &mut self,
        pos: SchemaPosition<'_>,
        p: &str,
        items: &[Value],
        at: &str,
        depth: usize,
    ) -> Result<Decision> {
        let s = pos.schema;
        let fail = |k: &str| Fail(at.into(), format!("{p}/{k}"));
        let mut result = Pass;
        if s["minItems"]
            .as_u64()
            .is_some_and(|n| n > items.len() as u64)
        {
            result = fail("minItems");
        }
        if s["maxItems"]
            .as_u64()
            .is_some_and(|n| n < items.len() as u64)
        {
            result = result.and(fail("maxItems"));
        }
        let (mut pass, mut unknown) = (0, 0);
        for (i, v) in items.iter().enumerate() {
            let here = format!("{at}/{i}");
            if let Some(sub) = s["prefixItems"].get(i) {
                result = result.and(self.at(
                    pos.at(sub),
                    &format!("{p}/prefixItems/{i}"),
                    v,
                    &here,
                    depth + 1,
                )?);
            } else if let Some(sub) = s.get("items") {
                result =
                    result.and(self.at(pos.at(sub), &format!("{p}/items"), v, &here, depth + 1)?);
            }
            if let Some(sub) = s.get("contains") {
                match self.at(pos.at(sub), &format!("{p}/contains"), v, &here, depth + 1)? {
                    Pass => pass += 1,
                    Unknown => unknown += 1,
                    Fail(..) => {}
                }
            }
            if s["uniqueItems"] == true {
                for (j, w) in items[..i].iter().enumerate() {
                    let there = format!("{at}/{j}");
                    if could_equal((v, self.holes, &here), (w, self.holes, &there))? {
                        result = result.and(
                            if self.holes.touches(&here) || self.holes.touches(&there) {
                                Unknown
                            } else {
                                fail("uniqueItems")
                            },
                        );
                    }
                }
            }
        }
        if s.get("contains").is_some() {
            let min = s["minContains"].as_u64().unwrap_or(1);
            let max = s["maxContains"].as_u64().unwrap_or(u64::MAX);
            result = result.and(if pass + unknown < min || pass > max {
                fail("contains")
            } else if pass >= min && pass + unknown <= max {
                Pass
            } else {
                Unknown
            });
        }
        Ok(result)
    }
}

// This crate cannot read a clock or spawn a watchdog. Bound the work
// deterministically even under cargo test, which has no runner deadline.
#[cfg(test)]
pub(super) fn bounded_decision(
    env: &Environment,
    root: &Value,
    holes: &Holes,
    budget: usize,
) -> Decision {
    let pos = SchemaPosition {
        scope: "core",
        root,
        schema: root,
    };
    let value = json!({"x":null});
    let mut check = Check::new(env, crate::grants::CORE, holes, pos, &value, "");
    check.remaining = budget;
    check.at(pos, "", &value, "", 0).unwrap()
}

// A shared validator must use the resource and local $defs of the held
// contract, and specialize patterns with keys from every literal sibling.
#[test]
fn partial_siblings_share_resources_and_keep_their_own_keys() {
    use crate::grants::CORE;
    let env = Environment {
        scopes: BTreeMap::from([(
            "core".into(),
            Scope {
                address: CORE.into(),
                version: None,
                manifest: BTreeMap::new(),
                exports: None,
                contracts: BTreeMap::from([(
                    "row.v1".into(),
                    json!({"kind":"Schema","spec":{
                        "propertyNames":{"pattern":"^[a-z]+$"},
                        "additionalProperties":{"$ref":"#/$defs/value"},
                        "$defs":{"value":{"patternProperties":{"^k":{"type":"integer"}}}}
                    }}),
                )]),
            },
        )]),
    };
    let holes = Holes(BTreeMap::from([(
        "/late".into(),
        Hole {
            input: "late".into(),
            presence: Presence::Always,
            domain: Domain::Any,
        },
    )]));
    let schema = json!({"$ref":"#row.v1"});
    let value = json!({"a":{"ka":1},"b":{"kb":2},"late":null});
    let check = |v: &Value| {
        env.decided_failure("core", &schema, "", v, CORE, &holes)
            .unwrap()
    };
    assert!(check(&value).is_none());
    let mut bad = value.clone();
    bad["b"]["kb"] = json!(false);
    assert_eq!(check(&bad).unwrap().instance_pointer, "/b/kb");
    assert!(
        check(&json!({"BAD":{},"late":null}))
            .unwrap()
            .keyword
            .ends_with("/propertyNames")
    );
    // A separate decision with different property names gets fresh resources.
    assert_eq!(
        check(&json!({"a":{"key":false},"late":null}))
            .unwrap()
            .instance_pointer,
        "/a/key"
    );
    let (scope, root) = ("core", &schema);
    let pos = SchemaPosition {
        scope,
        root,
        schema: root,
    };
    let mut decision = Check::new(&env, CORE, &holes, pos, &value, "");
    decision.at(pos, "", &value, "", 0).unwrap();
    // The same concrete first failure wins on an untouched sibling even
    // when a required property is also missing.
    let multi = json!({"properties":{"row":{"type":"object",
        "properties":{"name":{"type":"string"},"count":{"type":"integer","minimum":0}},
        "required":["name"],"additionalProperties":false}}});
    let row = json!({"row":{"count":-1},"late":null});
    let failure = env
        .decided_failure("core", &multi, "", &row, CORE, &holes)
        .unwrap()
        .unwrap();
    assert_eq!(failure.instance_pointer, "/row/count");
    assert!(failure.keyword.ends_with("/minimum"));
    assert_eq!(decision.validators.len(), 2); // propertyNames and additionalProperties
}
