//! Generated, bounded controls. A page names fields by number within a Rust-issued form.
//! It cannot add a property or specify an endpoint, route, ID check or metadata.
use crate::{Handle, Local, Read};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeSet;

#[derive(Serialize)]
pub struct Form {
    pub handle: Handle,
    pub read: Read,
    pub root: Field,
}

#[derive(Clone, Serialize)]
pub struct Field {
    pub handle: u16,
    pub name: String,
    pub required: bool,
    pub nullable: bool,
    pub control: Control,
    pub limits: Vec<Limits>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Control {
    Text,
    Integer,
    Number,
    Boolean,
    Null,
    Object(Vec<Field>),
    Array(Box<Field>),
    OneOf(Vec<Field>),
    AnyOf(Vec<Field>),
    // The only operand for inspection is a handle to a listed object.
    Selection,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct Limits {
    pub minimum: Option<f64>,
    pub maximum: Option<f64>,
    pub exclusive_minimum: Option<f64>,
    pub exclusive_maximum: Option<f64>,
    pub min_items: Option<u32>,
    pub max_items: Option<u32>,
    pub unique_items: bool,
    pub min_length: Option<u32>,
    pub max_length: Option<u32>,
    pub pattern: Option<String>,
    pub format: Option<String>,
    #[serde(rename = "enum")]
    pub choices: Option<Vec<String>>,
    pub excluded_pattern: Option<String>,
    pub excluded_set: Option<Vec<String>>,
    pub exclusive_sets: Option<Vec<Vec<String>>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub field: u16,
    pub value: Input,
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Input {
    Text(String),
    Number(String),
    Boolean(bool),
    Null,
    Array(Vec<Input>),
    Object(Vec<Entry>),
    Alternative(Box<Entry>),
    Selection(Handle),
}

const MAX_FIELDS: u16 = 256;
const MAX_DEPTH: usize = 12;

// Compare decimal values without converting the original to a float a second time.
// After JSON syntax validation, equivalent spellings differ only by powers of ten.
fn decimal(text: &str) -> Result<(String, i32), Local> {
    let (mantissa, exponent) = text.split_once(['e', 'E']).unwrap_or((text, "0"));
    let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let digits = format!("{}{fraction}", whole.trim_start_matches('-'));
    let significant = digits.trim_matches('0');
    if significant.is_empty() {
        return Ok(("0".into(), 0));
    }
    let trailing = digits.len() - digits.trim_end_matches('0').len();
    let power = exponent
        .parse::<i32>()
        .ok()
        .and_then(|n| n.checked_add(trailing as i32 - fraction.len() as i32))
        .ok_or(Local::Input)?;
    let sign = if whole.starts_with('-') { "-" } else { "" };
    Ok((format!("{sign}{significant}"), power))
}

struct Builder<'a> {
    root: &'a Value,
    inspect: bool,
    next: u16,
}

impl Field {
    pub(crate) fn generate(schema: &Value, inspect: bool) -> Result<Self, Local> {
        Builder {
            root: schema,
            inspect,
            next: 0,
        }
        .field("", true, schema, 0)
    }

    pub(crate) fn arguments(&self, entries: Vec<Entry>) -> Result<(Value, Option<Handle>), Local> {
        let mut budget = Budget {
            remaining: 1024,
            bytes: 65536,
            selected: None,
        };
        let input = self.encode(Input::Object(entries), &mut budget)?;
        Ok((input, budget.selected))
    }

    fn encode(&self, input: Input, budget: &mut Budget) -> Result<Value, Local> {
        budget.remaining = budget.remaining.checked_sub(1).ok_or(Local::Input)?;
        if self.nullable && matches!(input, Input::Null) {
            return Ok(Value::Null);
        }
        Ok(match (&self.control, input) {
            (Control::Text, Input::Text(text)) => {
                budget.bytes = budget.bytes.checked_sub(text.len()).ok_or(Local::Input)?;
                Value::String(text)
            }
            (Control::Integer | Control::Number, Input::Number(text)) => {
                if text.len() > 64 {
                    return Err(Local::Input);
                }
                let number: serde_json::Number = text.parse().map_err(|_| Local::Input)?;
                let value = number.as_f64().ok_or(Local::Input)?;
                if !value.is_finite()
                    || value.abs() > 9_007_199_254_740_991.0
                    || matches!(self.control, Control::Integer) && number.is_f64()
                    || matches!(self.control, Control::Number)
                        && decimal(&text)? != decimal(&number.to_string())?
                {
                    return Err(Local::Input);
                }
                Value::Number(number)
            }
            (Control::Boolean, Input::Boolean(b)) => json!(b),
            (Control::Null, Input::Null) => Value::Null,
            (Control::Array(child), Input::Array(items)) => {
                if items.len() > budget.remaining {
                    return Err(Local::Input);
                }
                Value::Array(
                    items
                        .into_iter()
                        .map(|v| child.encode(v, budget))
                        .collect::<Result<_, _>>()?,
                )
            }
            (Control::Object(fields), Input::Object(entries)) => {
                let mut map = serde_json::Map::new();
                for entry in entries {
                    let field = fields
                        .iter()
                        .find(|f| f.handle == entry.field)
                        .ok_or(Local::Input)?;
                    if map.contains_key(&field.name) {
                        return Err(Local::Input);
                    }
                    map.insert(field.name.clone(), field.encode(entry.value, budget)?);
                }
                if fields
                    .iter()
                    .any(|f| f.required && !map.contains_key(&f.name))
                    || self
                        .limits
                        .iter()
                        .filter_map(|limit| limit.excluded_set.as_ref())
                        .any(|set| set.iter().all(|name| map.contains_key(name)))
                {
                    return Err(Local::Input);
                }
                Value::Object(map)
            }
            (Control::OneOf(fields) | Control::AnyOf(fields), Input::Alternative(entry)) => fields
                .iter()
                .find(|f| f.handle == entry.field)
                .ok_or(Local::Input)?
                .encode(entry.value, budget)?,
            (Control::Selection, Input::Selection(handle)) if budget.selected.is_none() => {
                budget.selected = Some(handle);
                Value::Null // replaced together with expectedId before validation
            }
            _ => return Err(Local::Input),
        })
    }
}

struct Budget {
    remaining: usize,
    bytes: usize,
    selected: Option<Handle>,
}

fn required_names(
    value: &Value,
    props: &serde_json::Map<String, Value>,
) -> Result<Vec<String>, Local> {
    let set: Vec<String> = serde_json::from_value(value.clone()).map_err(|_| Local::Schema)?;
    if set.is_empty()
        || set.iter().any(|n| !props.contains_key(n))
        || set.iter().collect::<BTreeSet<_>>().len() != set.len()
    {
        return Err(Local::Schema);
    }
    Ok(set)
}

fn exclusion(value: &Value, props: &serde_json::Map<String, Value>) -> Result<Vec<String>, Local> {
    if value.as_object().is_none_or(|m| m.len() != 1) {
        return Err(Local::Schema);
    }
    required_names(&value["required"], props)
}

impl Builder<'_> {
    // Keep all conjuncts. Never let a template replace the contract's bounds.
    fn layers(&self, schema: &Value, layers: &mut Vec<Value>, depth: usize) -> Result<(), Local> {
        if depth > MAX_DEPTH || layers.len() >= 32 {
            return Err(Local::Schema);
        }
        let mut layer = schema.as_object().ok_or(Local::Schema)?.clone();
        if let Some(reference) = layer.remove("$ref") {
            let ptr = reference
                .as_str()
                .and_then(|s| s.strip_prefix('#'))
                .ok_or(Local::Schema)?;
            let ptr = conduit_loader::decode_fragment(ptr).map_err(|_| Local::Schema)?;
            self.layers(
                self.root.pointer(&ptr).ok_or(Local::Schema)?,
                layers,
                depth + 1,
            )?;
        }
        if let Some(all) = layer.remove("allOf") {
            for sub in all.as_array().ok_or(Local::Schema)? {
                self.layers(sub, layers, depth + 1)?;
            }
        }
        for k in ["$defs", "description", "title", "examples"] {
            layer.remove(k);
        }
        if !layer.is_empty() {
            layers.push(Value::Object(layer));
        }
        Ok(())
    }

    fn field(
        &mut self,
        name: &str,
        required: bool,
        schema: &Value,
        depth: usize,
    ) -> Result<Field, Local> {
        if depth > MAX_DEPTH || self.next >= MAX_FIELDS {
            return Err(Local::Schema);
        }
        let handle = self.next;
        self.next += 1;
        let mut layers = Vec::new();
        self.layers(schema, &mut layers, 0)?;
        let mut shape = layers.first().cloned().ok_or(Local::Schema)?;
        let map = shape.as_object_mut().ok_or(Local::Schema)?;
        let mut nullable = false;
        let ty = match map.remove("type") {
            Some(Value::String(s)) => s,
            Some(Value::Array(mut a)) if a.len() == 2 && a.contains(&json!("null")) => {
                nullable = true;
                a.retain(|t| t != "null");
                a.first()
                    .and_then(Value::as_str)
                    .ok_or(Local::Schema)?
                    .to_owned()
            }
            None if map.contains_key("enum") => "string".into(),
            None if map.contains_key("oneOf") || map.contains_key("anyOf") => "alternatives".into(),
            _ => return Err(Local::Schema),
        };
        let bound_inspection = self.inspect && depth == 0;
        let mut properties = None;
        let mut exclusive_sets = None;
        let control = match ty.as_str() {
            "string" => Control::Text,
            "integer" => Control::Integer,
            "number" => Control::Number,
            "boolean" => Control::Boolean,
            "null" => Control::Null,
            "array" => Control::Array(Box::new(self.field(
                "",
                true,
                map.get("items").ok_or(Local::Schema)?,
                depth + 1,
            )?)),
            "object" => {
                let Value::Object(props) = map.remove("properties").unwrap_or_else(|| json!({}))
                else {
                    return Err(Local::Schema);
                };
                let required: BTreeSet<String> =
                    serde_json::from_value(map.remove("required").unwrap_or_else(|| json!([])))
                        .map_err(|_| Local::Schema)?;
                if required.iter().any(|n| !props.contains_key(n))
                    || map
                        .remove("additionalProperties")
                        .is_some_and(|v| v != false)
                {
                    return Err(Local::Schema);
                }
                if let Some(branches) = map.remove("oneOf") {
                    let mut sets = Vec::new();
                    let mut has_exclusion = false;
                    for b in branches.as_array().ok_or(Local::Schema)? {
                        let branch = b.as_object().ok_or(Local::Schema)?;
                        if branch
                            .keys()
                            .any(|k| !matches!(k.as_str(), "required" | "not"))
                        {
                            return Err(Local::Schema);
                        }
                        if let Some(excluded) = branch.get("not") {
                            exclusion(excluded, &props)?;
                            has_exclusion = true;
                        }
                        let set = required_names(&b["required"], &props)?;
                        if sets.contains(&set) {
                            return Err(Local::Schema);
                        }
                        sets.push(set);
                    }
                    // The page can express only positive groups of visible fields.
                    // The descriptor checks the full oneOf after binding.
                    if !has_exclusion && !bound_inspection {
                        exclusive_sets = Some(sets);
                    }
                }
                let mut fields = Vec::new();
                for (key, sub) in &props {
                    // Instance inspection is a separate selector. It has no
                    // page field and must not renumber the bound object form.
                    if bound_inspection && key == "instance" {
                        continue;
                    }
                    let mut field = self.field(key, required.contains(key), sub, depth + 1)?;
                    if bound_inspection {
                        match key.as_str() {
                            "expectedId" => continue,
                            "object" => {
                                field.required = true;
                                field.control = Control::Selection;
                            }
                            _ => return Err(Local::Schema),
                        }
                    }
                    fields.push(field);
                }
                properties = Some(props);
                Control::Object(fields)
            }
            "alternatives" => {
                let exclusive = map.contains_key("oneOf");
                let branches = map
                    .remove(if exclusive { "oneOf" } else { "anyOf" })
                    .ok_or(Local::Schema)?;
                let mut fields = Vec::new();
                let list = branches.as_array().ok_or(Local::Schema)?;
                if list.len() < 2 {
                    return Err(Local::Schema);
                }
                for (i, sub) in list.iter().enumerate() {
                    if list[..i].contains(sub) {
                        return Err(Local::Schema);
                    }
                    fields.push(self.field("", true, sub, depth + 1)?);
                }
                if exclusive {
                    Control::OneOf(fields)
                } else {
                    Control::AnyOf(fields)
                }
            }
            _ => return Err(Local::Schema),
        };
        if ty == "array" {
            map.remove("items");
        }
        layers[0] = shape;
        let mut limits = Vec::new();
        for mut layer in layers {
            let attrs = layer.as_object_mut().ok_or(Local::Schema)?;
            let mut excluded_set = None;
            if let Some(n) = attrs.remove("not") {
                if let (Control::Object(fields), Some(props)) = (&control, &properties) {
                    let set = exclusion(&n, props)?;
                    // Hidden inspection arguments are checked by the descriptor
                    // after the selected object and its ID have been bound.
                    if set
                        .iter()
                        .all(|name| fields.iter().any(|f| f.name == *name))
                    {
                        excluded_set = Some(set);
                    }
                } else if ty == "string"
                    && n.as_object().is_some_and(|m| m.len() == 1)
                    && n["pattern"].is_string()
                {
                    attrs.insert("excludedPattern".into(), n["pattern"].clone());
                } else {
                    return Err(Local::Schema);
                }
            }
            if !attrs.is_empty() || exclusive_sets.is_some() || excluded_set.is_some() {
                let mut constraint: Limits =
                    serde_json::from_value(layer).map_err(|_| Local::Schema)?;
                constraint.excluded_set = excluded_set;
                constraint.exclusive_sets = exclusive_sets.take();
                limits.push(constraint);
            }
        }
        Ok(Field {
            handle,
            name: name.to_owned(),
            required,
            nullable,
            control,
            limits,
        })
    }
}
