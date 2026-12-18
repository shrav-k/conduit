//! Preserve the public diagnostics of the previously pinned validator. Only
//! examine values for display after the caller has checked withholding.
use super::*;

#[derive(Default)]
pub(super) struct Layout {
    // The old fused object validator emitted a single required after the
    // property and additional-property failures of that same object.
    late: BTreeSet<String>,
    bare: BTreeSet<String>,
    empty: BTreeSet<String>,
    conditions: BTreeSet<String>,
    negations: BTreeMap<String, Value>,
}

impl Layout {
    // The provider prints the schema under not. Hide temporary condition
    // wrappers and per-batch resource names even in a nested not failure.
    pub(super) fn keep_negations(&mut self, schema: &Value, uri: &str) -> Result<()> {
        inspect(schema, "", &mut |s, at| {
            if let Some(sub) = s.get("not") {
                let mut original = sub.clone();
                if uri != "urn:conduit:root"
                    && (uri.starts_with("urn:conduit:root") || uri == compile::STANDALONE)
                {
                    walk(&mut original, "", &mut |m, _| {
                        if let Some(rest) = m
                            .get("$ref")
                            .and_then(Value::as_str)
                            .and_then(|r| r.strip_prefix(uri))
                            .filter(|r| r.starts_with('#'))
                        {
                            m.insert(
                                "$ref".into(),
                                json!(if uri == compile::STANDALONE {
                                    rest.to_owned()
                                } else {
                                    format!("urn:conduit:root{rest}")
                                }),
                            );
                        }
                        Ok(())
                    })?;
                }
                self.negations.insert(format!("{at}/not"), original);
            }
            Ok(())
        })
    }
    pub(super) fn observe(
        &mut self,
        schema: &mut Value,
        conditions: BTreeSet<String>,
    ) -> Result<()> {
        self.conditions = conditions;
        walk(schema, "", &mut |map, at| {
            if map.get("additionalProperties") == Some(&Value::Bool(false)) {
                if !map.contains_key("properties") {
                    self.bare.insert(format!("{at}/additionalProperties"));
                } else if map
                    .get("required")
                    .and_then(Value::as_array)
                    .is_some_and(|a| a.len() == 1)
                {
                    self.late.insert(format!("{at}/required"));
                }
            }
            if map
                .get("enum")
                .and_then(Value::as_array)
                .is_some_and(Vec::is_empty)
            {
                self.empty.insert(format!("{at}/enum"));
            }
            Ok(())
        })
    }
    fn keyword(&self, path: &str) -> String {
        if self.conditions.is_empty() {
            return path.to_owned();
        }
        let mut result = String::new();
        let mut tokens = path.split('/').skip(1).peekable();
        while let Some(token) = tokens.next() {
            result.push('/');
            result.push_str(token);
            if self.conditions.contains(&result) && tokens.peek() == Some(&"if") {
                tokens.next();
            }
        }
        result
    }
}

/// All bounded entry points and their diagnostic checks share one compile.
pub(crate) struct Source {
    pub(super) inner: jsonschema::Validator,
    pub(super) resources: BTreeMap<String, Value>,
    pub(super) layouts: BTreeMap<String, Layout>,
    pub(super) settler: Settler,
}

/// The checks that order a closed object's own failures as the previous pin did, for every
/// reached object with `additionalProperties: false`, compiled together as the
/// properties of one schema. A check reaches the object's declared properties through
/// references, so the provider compiles each schema position they reach once, however many
/// levels of a value are settled.
pub(super) struct Settler {
    /// Each closed object's number, by its resource and its pointer there. Its checks are the
    /// properties `m` (its declared properties, each through a reference), `n` (its declared
    /// names, with `additionalProperties: false`), `r` (its `dependentRequired`) and `q` (its
    /// `required`), followed by the number.
    sites: BTreeMap<(String, String), usize>,
}

/// A check of the settler a value is put under.
#[derive(Clone, Copy)]
enum Check {
    Members,
    Names,
    Dependencies,
    Required,
}

impl Check {
    fn key(self, site: usize) -> String {
        let letter = match self {
            Self::Members => 'm',
            Self::Names => 'n',
            Self::Dependencies => 'r',
            Self::Required => 'q',
        };
        format!("{letter}{site}")
    }
}

impl Settler {
    pub(super) fn add(
        resources: &BTreeMap<String, Value>,
        reached: &BTreeSet<*const Value>,
        checks: &mut Map<String, Value>,
    ) -> Result<Self> {
        let mut sites = BTreeMap::new();
        for (uri, resource) in resources {
            inspect(resource, "", &mut |schema, at| {
                if !reached.contains(&std::ptr::from_ref(schema))
                    || schema.get("additionalProperties") != Some(&Value::Bool(false))
                {
                    return Ok(());
                }
                let site = sites.len();
                sites.insert((uri.clone(), at.to_owned()), site);
                let (mut members, mut names) = (Map::new(), Map::new());
                for name in schema["properties"]
                    .as_object()
                    .into_iter()
                    .flatten()
                    .map(|(n, _)| n)
                {
                    let pointer = format!("{at}/properties/{}", token(name));
                    members.insert(
                        name.clone(),
                        json!({"$ref": format!("{uri}#{}", fragment(&pointer))}),
                    );
                    names.insert(name.clone(), Value::Bool(true));
                }
                checks.insert(Check::Members.key(site), json!({"properties": members}));
                checks.insert(
                    Check::Names.key(site),
                    json!({"properties": names, "additionalProperties": false}),
                );
                if let Some(dependencies) = schema.get("dependentRequired") {
                    checks.insert(
                        Check::Dependencies.key(site),
                        json!({"dependentRequired": dependencies}),
                    );
                }
                if let Some(required) = schema.get("required") {
                    checks.insert(Check::Required.key(site), json!({"required": required}));
                }
                Ok(())
            })?;
        }
        Ok(Self { sites })
    }

    fn site(&self, uri: &str, site: &str) -> Result<usize> {
        self.sites
            .get(&(uri.to_owned(), site.to_owned()))
            .copied()
            .ok_or_else(|| format!("no settling check for {uri}#{site}"))
    }
}

impl Source {
    /// `f`'s result for `object` put under `check`. The object is moved into the checked value
    /// and back, never copied.
    fn with<T>(
        &self,
        check: Check,
        site: usize,
        object: &mut Value,
        f: impl FnOnce(&jsonschema::Validator, &Value, &str) -> T,
    ) -> T {
        let key = check.key(site);
        let checked = Value::Object(Map::from_iter([(key.clone(), std::mem::take(object))]));
        let result = f(&self.inner, &checked, &key);
        if let Value::Object(mut map) = checked {
            *object = map.remove(&key).unwrap_or_default();
        }
        result
    }
}

/// A first error whose report the previous pin ordered after other failures of its object: the
/// object's resource, its pointer there and its location in the checked value.
struct Moved {
    uri: String,
    site: String,
    at: String,
    late: bool,
}

/// An error and the errors of the alternatives it holds, which the provider built for it.
fn size(error: &jsonschema::ValidationError<'_>) -> u64 {
    use jsonschema::error::ValidationErrorKind::{AnyOf, OneOfMultipleValid, OneOfNotValid};
    match error.kind() {
        AnyOf { context } | OneOfNotValid { context } | OneOfMultipleValid { context } => {
            1 + context.iter().flatten().map(size).sum::<u64>()
        }
        _ => 1,
    }
}

pub(crate) struct Error<'a> {
    error: jsonschema::ValidationError<'a>,
    keyword: String,
    late: bool,
    bare: bool,
    empty: bool,
    negated: Option<&'a Value>,
    /// Authored instance pointer, without the private entry key.
    instance: String,
}
impl<'a> std::ops::Deref for Error<'a> {
    type Target = jsonschema::ValidationError<'a>;
    fn deref(&self) -> &Self::Target {
        &self.error
    }
}
impl Error<'_> {
    pub(crate) fn schema_path(&self) -> &String {
        &self.keyword
    }
    /// The location of the failing value in the checked value.
    pub(crate) fn instance_pointer(&self) -> String {
        self.instance.clone()
    }
    pub(crate) fn instance_path(&self) -> &String {
        &self.instance
    }
    pub(crate) fn evaluation_path(&self) -> &str {
        let path = self.error.evaluation_path().as_str();
        path.strip_prefix("/properties/v")
            .and_then(|rest| rest.split_once("/$ref"))
            .map_or(path, |(_, suffix)| suffix)
    }
    /// Whether the previous pin reported this error after other failures of the same object:
    /// a `required` beside `additionalProperties: false`, or an unexpected name, which the
    /// provider's first error names alone.
    fn moved(&self) -> bool {
        self.late
            || matches!(
                self.kind(),
                jsonschema::error::ValidationErrorKind::AdditionalProperties { .. }
            )
    }
    fn follows(&self, other: &Self) -> bool {
        if !self.late {
            return false;
        }
        let at = self.instance_path().as_str();
        let next = other.instance_path().as_str();
        if next != at && !below_pointer(next, at) {
            return false;
        }
        let Some(parent) = self.evaluation_path().strip_suffix("required") else {
            return false;
        };
        other
            .evaluation_path()
            .strip_prefix(parent)
            .is_some_and(|tail| tail.starts_with("properties/") || tail == "additionalProperties")
    }
}
impl std::fmt::Display for Error<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let value = self.error.instance();
        if let Some(schema) = self.negated
            && matches!(
                self.error.kind(),
                jsonschema::error::ValidationErrorKind::Not { .. }
            )
        {
            return write!(f, "{schema} is not allowed for {value}");
        }
        if self.empty {
            return write!(f, "{value} is not one of ");
        }
        if self.bare
            && let Some(first) = value.as_object().and_then(|m| m.values().next())
        {
            return write!(f, "False schema does not allow {first}");
        }
        if self.keyword.ends_with("/minContains") || self.keyword.ends_with("/maxContains") {
            return write!(f, "None of {value} are valid under the given schema");
        }
        self.error.fmt(f)
    }
}
impl Compiled {
    pub(crate) fn is_valid(&self, value: &Value) -> Result<bool> {
        let (source, key) = self.entry()?;
        Ok(source.inner.is_valid(&Value::Object(Map::from_iter([(
            key.to_owned(),
            value.clone(),
        )]))))
    }

    pub(super) fn first<'a>(&'a self, value: &'a Value) -> Result<Option<Error<'a>>> {
        let (source, key) = self.entry()?;
        let mut checked = Value::Object(Map::from_iter([(key.to_owned(), value.clone())]));
        if source.inner.is_valid(&checked) {
            return Ok(None);
        }
        let error = source.located(
            source
                .inner
                .validate(&checked)
                .err()
                .ok_or("invalid value has no schema error")?
                .to_owned(),
            String::new(),
            key.len() + 1,
        );
        if !error.moved() {
            return Ok(Some(error));
        }
        source.settle(error, &mut checked[key]).map(Some)
    }

    pub(crate) fn iter_errors<'a>(
        &'a self,
        value: &'a Value,
    ) -> Result<impl Iterator<Item = Error<'a>> + use<'a>> {
        let (source, key) = self.entry()?;
        let checked = Value::Object(Map::from_iter([(key.to_owned(), value.clone())]));
        let mut errors = vec![];
        let mut delayed: Vec<Error> = vec![];
        for error in source.inner.iter_errors(&checked) {
            let next = source.located(error.to_owned(), String::new(), key.len() + 1);
            while delayed.last().is_some_and(|e| !e.follows(&next)) {
                errors.push(delayed.pop().unwrap());
            }
            if next.late {
                delayed.push(next);
            } else {
                errors.push(next);
            }
        }
        errors.extend(delayed.into_iter().rev());
        Ok(errors.into_iter())
    }
}

impl Source {
    fn layout(&self, uri: &str) -> Option<&Layout> {
        self.layouts
            .get(uri)
            .or_else(|| self.layouts.first_key_value().map(|(_, l)| l))
    }
    fn located<'a>(
        &'a self,
        error: jsonschema::ValidationError<'a>,
        prefix: String,
        skip: usize,
    ) -> Error<'a> {
        let uri = error
            .absolute_keyword_location()
            .and_then(|u| u.as_str().split('#').next())
            .unwrap_or("")
            .to_owned();
        let path = error.schema_path().as_str().to_owned();
        self.at(error, uri, &path, prefix, skip)
    }
    // The error, reported at `path` in the resource `uri`.
    fn at<'a>(
        &'a self,
        error: jsonschema::ValidationError<'a>,
        uri: String,
        path: &str,
        prefix: String,
        skip: usize,
    ) -> Error<'a> {
        crate::work::error(|| size(&error));
        let layout = self.layout(&uri);
        let keyword = layout.map_or_else(|| path.to_owned(), |l| l.keyword(path));
        Error {
            negated: layout.and_then(|l| l.negations.get(&keyword)),
            keyword,
            late: layout.is_some_and(|l| l.late.contains(path)),
            bare: layout.is_some_and(|l| l.bare.contains(path)),
            empty: layout.is_some_and(|l| l.empty.contains(path)),
            instance: format!(
                "{prefix}{}",
                error
                    .instance_path()
                    .as_str()
                    .get(skip..)
                    .unwrap_or_default()
            ),
            error,
        }
    }

    /// The object of `error` if the previous pin reported it after other failures of that
    /// object: its resource, its pointer there, and whether it is a lone `required`.
    fn moved(
        &self,
        error: &jsonschema::ValidationError<'_>,
    ) -> Result<Option<(String, String, bool)>> {
        let path = error.schema_path().as_str();
        let located = error
            .absolute_keyword_location()
            .and_then(|u| u.as_str().split('#').next());
        let late = self
            .layout(located.unwrap_or(""))
            .is_some_and(|l| l.late.contains(path));
        let extra = matches!(
            error.kind(),
            jsonschema::error::ValidationErrorKind::AdditionalProperties { .. }
        );
        if !(late || extra) || !error.instance().is_object() {
            return Ok(None);
        }
        let site = path
            .strip_suffix("/required")
            .or_else(|| path.strip_suffix("/additionalProperties"))
            .ok_or("a moved error is not at required or additionalProperties")?;
        let uri = located.unwrap_or_default();
        Ok(Some((uri.to_owned(), site.to_owned(), late)))
    }

    /// The first error the previous pin reported, from `error`: the provider's first error, a
    /// `required` beside `additionalProperties: false` or an unexpected name of one object. The
    /// previous pin reported that object's own failures in this order:
    ///
    /// 1. its `dependentRequired`, which the provider also checks before its properties;
    /// 2. its declared properties' failures, in the object's order;
    /// 3. its unexpected names, together;
    /// 4. the lone `required`.
    ///
    /// A property's own first failure is found in the same way. Every check is one of the
    /// source's settling checks, compiled once, so no level of the value compiles anything:
    /// each level checks only its object's properties, each once, reading the provider's first
    /// error, and goes one level deeper into the value. The object is copied once, and each
    /// level below it is moved out of that copy.
    fn settle<'a>(&'a self, error: Error<'a>, value: &mut Value) -> Result<Error<'a>> {
        let Some((uri, site, late)) = self.moved(&error.error)? else {
            return Ok(error);
        };
        let at = error.instance_pointer();
        let Some(object) = value.pointer_mut(&at).filter(|v| v.is_object()) else {
            return Ok(error);
        };

        let mut moved = Moved {
            uri,
            site,
            at,
            late,
        };
        let mut object = object.take();
        // The provider's own error, which is reported as it is while no level below moved.
        let mut top = Some(error);
        loop {
            let site = self.settler.site(&moved.uri, &moved.site)?;
            let schema = self
                .resources
                .get(&moved.uri)
                .and_then(|r| r.pointer(&moved.site))
                .ok_or("missing schema position")?;
            if moved.late
                && schema.get("dependentRequired").is_some()
                && !self.with(Check::Dependencies, site, &mut object, |v, checked, _| {
                    v.is_valid(checked)
                })
            {
                return self.unsettled(top, site, &moved, &mut object);
            }
            let declared = schema["properties"].as_object();
            let is_declared = |name: &String| declared.is_some_and(|d| d.contains_key(name));
            let names = object.as_object().ok_or("not an object")?;
            let (has_declared, has_extra) = (
                names.keys().any(is_declared),
                names.keys().any(|name| !is_declared(name)),
            );
            if has_declared {
                let found = self.with(Check::Members, site, &mut object, |v, checked, key| {
                    let Err(found) = v.validate(checked) else {
                        return Ok(None);
                    };
                    let skip = key.len() + 1;
                    let Some((uri, site, late)) = self.moved(&found)? else {
                        let found = self.located(found.to_owned(), moved.at.clone(), skip);
                        return Ok(Some(Err(found)));
                    };
                    crate::work::error(|| size(&found));
                    let below = found.instance_path().as_str();
                    let below = below.get(skip..).unwrap_or_default().to_owned();
                    Ok::<_, String>(Some(Ok((
                        below,
                        Moved {
                            uri,
                            site,
                            at: String::new(),
                            late,
                        },
                    ))))
                })?;
                match found {
                    None => {}
                    Some(Err(found)) => return Ok(found),
                    Some(Ok((below, next))) => {
                        let part = object
                            .pointer_mut(&below)
                            .ok_or("a moved error is outside its object")?;
                        object = std::mem::take(part);
                        moved = Moved {
                            at: format!("{}{below}", moved.at),
                            ..next
                        };
                        top = None;
                        continue;
                    }
                }
            }
            if has_extra {
                return self.unexpected(site, &moved, &mut object);
            }
            return self.unsettled(top, site, &moved, &mut object);
        }
    }

    /// The unexpected names of the object being settled, reported together.
    fn unexpected<'a>(
        &'a self,
        site: usize,
        moved: &Moved,
        object: &mut Value,
    ) -> Result<Error<'a>> {
        self.with(Check::Names, site, object, |v, checked, key| {
            let extra = v
                .iter_errors(checked)
                .next()
                .ok_or("unexpected names have no schema error")?
                .to_owned();
            let path = format!("{}/additionalProperties", moved.site);
            Ok(self.at(
                extra,
                moved.uri.clone(),
                &path,
                moved.at.clone(),
                key.len() + 1,
            ))
        })
    }

    /// The moved error of the object being settled, when none of its other failures comes
    /// first: the provider's own error at the top, or else the object's lone `required`.
    fn unsettled<'a>(
        &'a self,
        top: Option<Error<'a>>,
        site: usize,
        moved: &Moved,
        object: &mut Value,
    ) -> Result<Error<'a>> {
        if let Some(top) = top {
            return Ok(top);
        }
        if !moved.late {
            return self.unexpected(site, moved, object);
        }
        self.with(Check::Required, site, object, |v, checked, key| {
            let missing = v
                .validate(checked)
                .err()
                .ok_or("a missing required name has no schema error")?
                .to_owned();
            let path = format!("{}/required", moved.site);
            Ok(self.at(
                missing,
                moved.uri.clone(),
                &path,
                moved.at.clone(),
                key.len() + 1,
            ))
        })
    }
}
