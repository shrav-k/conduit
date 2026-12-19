// The malformed-shape table for MCP content blocks, generated from the members of the MCP
// schema's ContentBlock definitions at the baseline revision 2026-07-28 (IFC-002), as the
// pinned rmcp 3.9.0 model reads them. Both provider readers consume it: inspection.rs through each reader's
// transport, and runner.rs's reading tests directly. Members are in the SDK's field order, the
// order serde reads a struct from an array in.
use serde_json::{Value, json};

#[derive(Clone, Copy)]
enum Member {
    Text,
    Tag(&'static str),
    Size,
    Priority,
    // A string from a fixed set; the sample is one of them.
    OneOf(&'static str),
    // `_meta`: an object with any members.
    Meta,
    Object(&'static Definition),
    // One of these definitions; the sample is the first.
    Either(&'static [Definition]),
    List(&'static Member),
}
struct Definition {
    name: &'static str,
    // Name, required, type.
    members: &'static [(&'static str, bool, Member)],
}
const ANNOTATIONS: Definition = Definition {
    name: "Annotations",
    members: &[
        ("audience", false, Member::List(&Member::OneOf("user"))),
        ("priority", false, Member::Priority),
        ("lastModified", false, Member::Text),
    ],
};
const ICON: Definition = Definition {
    name: "Icon",
    members: &[
        ("src", true, Member::Text),
        ("mimeType", false, Member::Text),
        ("sizes", false, Member::List(&Member::Text)),
        ("theme", false, Member::OneOf("dark")),
    ],
};
const BLOCKS: [Definition; 5] = [
    Definition {
        name: "TextContent",
        members: &[
            ("type", true, Member::Tag("text")),
            ("text", true, Member::Text),
            ("_meta", false, Member::Meta),
            ("annotations", false, Member::Object(&ANNOTATIONS)),
        ],
    },
    Definition {
        name: "ImageContent",
        members: &[
            ("type", true, Member::Tag("image")),
            ("data", true, Member::Text),
            ("mimeType", true, Member::Text),
            ("_meta", false, Member::Meta),
            ("annotations", false, Member::Object(&ANNOTATIONS)),
        ],
    },
    Definition {
        name: "AudioContent",
        members: &[
            ("type", true, Member::Tag("audio")),
            ("data", true, Member::Text),
            ("mimeType", true, Member::Text),
            ("_meta", false, Member::Meta),
            ("annotations", false, Member::Object(&ANNOTATIONS)),
        ],
    },
    Definition {
        name: "ResourceLink",
        members: &[
            ("type", true, Member::Tag("resource_link")),
            ("uri", true, Member::Text),
            ("name", true, Member::Text),
            ("title", false, Member::Text),
            ("description", false, Member::Text),
            ("mimeType", false, Member::Text),
            ("size", false, Member::Size),
            ("icons", false, Member::List(&Member::Object(&ICON))),
            ("_meta", false, Member::Meta),
            ("annotations", false, Member::Object(&ANNOTATIONS)),
        ],
    },
    Definition {
        name: "EmbeddedResource",
        members: &[
            ("type", true, Member::Tag("resource")),
            (
                "resource",
                true,
                Member::Either(&[
                    Definition {
                        name: "TextResourceContents",
                        members: &[
                            ("uri", true, Member::Text),
                            ("mimeType", false, Member::Text),
                            ("text", true, Member::Text),
                            ("_meta", false, Member::Meta),
                        ],
                    },
                    Definition {
                        name: "BlobResourceContents",
                        members: &[
                            ("uri", true, Member::Text),
                            ("mimeType", false, Member::Text),
                            ("blob", true, Member::Text),
                            ("_meta", false, Member::Meta),
                        ],
                    },
                ]),
            ),
            ("_meta", false, Member::Meta),
            ("annotations", false, Member::Object(&ANNOTATIONS)),
        ],
    },
];

fn sample(member: Member) -> Value {
    match member {
        Member::Text => json!("private child text"),
        Member::Tag(value) | Member::OneOf(value) => json!(value),
        Member::Size => json!(1),
        Member::Priority => json!(0.5),
        Member::Meta => json!({"test/key":"private child text"}),
        Member::Object(definition) => object(definition),
        Member::Either(definitions) => object(&definitions[0]),
        Member::List(item) => json!([sample(*item)]),
    }
}
// Every member present.
fn object(definition: &Definition) -> Value {
    let members = definition.members.iter();
    Value::Object(
        members
            .map(|&(name, _, m)| (name.into(), sample(m)))
            .collect(),
    )
}
// The same members as an array, in the SDK's field order.
fn positional(definition: &Definition) -> Value {
    definition
        .members
        .iter()
        .map(|&(_, _, m)| sample(m))
        .collect()
}
// A value of another JSON type. For a fixed set of strings it is the one-key object serde
// reads as that string.
fn wrong(member: Member) -> Value {
    match member {
        Member::Text | Member::Tag(_) => json!(1),
        Member::Size => json!("1"),
        Member::Priority => json!("0.5"),
        Member::OneOf(value) => json!({value: null}),
        Member::Meta | Member::Object(_) | Member::Either(_) | Member::List(_) => {
            json!("private child text")
        }
    }
}

// Each block with every member present, and each other alternative of an Either member.
pub fn full_blocks() -> Vec<Value> {
    let mut blocks = Vec::new();
    for block in &BLOCKS {
        blocks.push(object(block));
        for &(name, _, member) in block.members {
            if let Member::Either(definitions) = member {
                for definition in &definitions[1..] {
                    let mut other = object(block);
                    other[name] = object(definition);
                    blocks.push(other);
                }
            }
        }
    }
    blocks
}

// Each row changes one member of a block from full_blocks():
// - a wrong type;
// - null;
// - a missing required member;
// - an array in place of an object (its members in order, as serde reads a struct);
// - an extra member where an object is closed: the MCP schema closes none of these, so no rows.
// A definition that several blocks share has its members changed once, where the table
// first meets it.
pub fn malformed_blocks() -> Vec<(String, Value)> {
    let mut rows = Vec::new();
    let mut seen = Vec::new();
    for block in &BLOCKS {
        rows.push((
            format!("{}: wrong type", block.name),
            json!("private child text"),
        ));
        rows.push((format!("{}: null", block.name), Value::Null));
        // The tag first, as serde reads a tagged block from an array.
        rows.push((format!("{}: array", block.name), positional(block)));
        let base = object(block);
        members(block, &base, "", block.name, &mut seen, &mut rows);
    }
    rows
}
fn members(
    definition: &Definition,
    base: &Value,
    at: &str,
    label: &str,
    seen: &mut Vec<&'static str>,
    rows: &mut Vec<(String, Value)>,
) {
    for &(name, required, member) in definition.members {
        let at = format!("{at}/{name}");
        let label = format!("{label}.{name}");
        vary(member, required, base, &at, &label, seen, rows);
    }
}
fn vary(
    member: Member,
    required: bool,
    base: &Value,
    at: &str,
    label: &str,
    seen: &mut Vec<&'static str>,
    rows: &mut Vec<(String, Value)>,
) {
    let with = |value: Value| {
        let mut block = base.clone();
        *block.pointer_mut(at).unwrap() = value;
        block
    };
    rows.push((format!("{label}: wrong type"), with(wrong(member))));
    rows.push((format!("{label}: null"), with(Value::Null)));
    if required {
        let (parent, name) = at.rsplit_once('/').unwrap();
        let mut block = base.clone();
        let parent = if parent.is_empty() {
            &mut block
        } else {
            block.pointer_mut(parent).unwrap()
        };
        parent.as_object_mut().unwrap().remove(name);
        rows.push((format!("{label}: missing"), block));
    }
    match member {
        Member::Meta => rows.push((format!("{label}: array"), with(json!([])))),
        Member::Object(definition) => {
            rows.push((format!("{label}: array"), with(positional(definition))));
            if !seen.contains(&definition.name) {
                seen.push(definition.name);
                members(definition, base, at, label, seen, rows);
            }
        }
        Member::Either(definitions) => {
            for definition in definitions {
                let label = format!("{label}({})", definition.name);
                rows.push((format!("{label}: array"), with(positional(definition))));
                if !seen.contains(&definition.name) {
                    seen.push(definition.name);
                    let base = with(object(definition));
                    members(definition, &base, at, &label, seen, rows);
                }
            }
        }
        Member::List(item) => {
            let (at, label) = (format!("{at}/0"), format!("{label}[0]"));
            vary(*item, false, base, &at, &label, seen, rows);
        }
        _ => {}
    }
}
