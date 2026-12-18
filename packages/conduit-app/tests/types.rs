//! Parse a deliberately small Serde dialect from the display types and IPC inputs.
//! Refuse every unknown shape.
use std::collections::BTreeMap;
use syn::{Attribute, Fields, GenericArgument, Item, LitStr, PathArguments, Type};

const SOURCES: &[(&str, &[&str])] = &[
    (
        include_str!("../src/snapshot.rs"),
        &["Snapshot", "Instance"],
    ),
    (include_str!("../src/identity.rs"), &["Identity", "Handle"]),
    (include_str!("../src/catalog.rs"), &["Read"]),
    (
        include_str!("../src/forms.rs"),
        &["Form", "Field", "Control", "Limits", "Entry", "Input"],
    ),
    (
        include_str!("../src/views.rs"),
        &[
            "View",
            "Action",
            "ObjectRow",
            "Delay",
            "Fact",
            "Relation",
            "Issue",
            "ClientRow",
            "Record",
            "Gap",
        ],
    ),
    (
        include_str!("../src/results.rs"),
        &["Report", "Outcome", "Diagnostic"],
    ),
    (
        include_str!("../src/binding.rs"),
        &[
            "Page",
            "Missing",
            "Submission",
            "Selection",
            "EntryRef",
            "Open",
            "Next",
        ],
    ),
];

#[derive(Default)]
struct Mapping {
    rename: Option<String>,
    case: Option<String>,
    tag: Option<String>,
    content: Option<String>,
    transparent: bool,
}

fn attrs(attrs: &[Attribute]) -> Mapping {
    let mut m = Mapping::default();
    for attr in attrs {
        if attr.path().is_ident("doc") || attr.path().is_ident("derive") {
            continue;
        }
        assert!(attr.path().is_ident("serde"), "unreviewed attribute");
        attr.parse_nested_meta(|item| {
            let value = || Ok::<_, syn::Error>(item.value()?.parse::<LitStr>()?.value());
            match item.path.require_ident()?.to_string().as_str() {
                "rename" => m.rename = Some(value()?),
                "rename_all" => m.case = Some(value()?),
                "tag" => m.tag = Some(value()?),
                "content" => m.content = Some(value()?),
                "transparent" => m.transparent = true,
                "default" | "deny_unknown_fields" => (),
                _ => return Err(item.error("unsupported Serde mapping")),
            }
            Ok(())
        })
        .expect("unsupported Serde mapping");
    }
    m
}

fn rename(name: &str, case: Option<&str>) -> String {
    match case {
        None => name.to_owned(),
        Some("camelCase") => {
            let mut words = name.split('_');
            let mut s = words.next().unwrap().to_owned();
            for word in words {
                s.push_str(&word[..1].to_ascii_uppercase());
                s.push_str(&word[1..]);
            }
            s
        }
        Some("kebab-case") => {
            let mut s = String::new();
            for c in name.chars() {
                if c.is_ascii_uppercase() && !s.is_empty() {
                    s.push('-')
                }
                s.push(c.to_ascii_lowercase());
            }
            s
        }
        _ => panic!("unsupported spelling"),
    }
}

fn ty(t: &Type) -> String {
    if let Type::Reference(r) = t {
        return ty(&r.elem);
    }
    let Type::Path(p) = t else {
        panic!("unsupported page type")
    };
    assert_eq!(p.path.segments.len(), 1);
    let s = &p.path.segments[0];
    let name = s.ident.to_string();
    if let PathArguments::AngleBracketed(args) = &s.arguments {
        assert_eq!(args.args.len(), 1);
        let GenericArgument::Type(inner) = &args.args[0] else {
            panic!("unsupported generic")
        };
        let element = ty(inner);
        return match name.as_str() {
            "Option" => format!("{element} | null"),
            "Vec" => format!("Array<{element}>"),
            "Box" => element,
            _ => panic!("unsupported container"),
        };
    }
    match name.as_str() {
        "String" | "str" => "string".into(),
        "bool" => "boolean".into(),
        "u16" | "u32" | "f64" | "usize" | "u64" => "number".into(),
        "Local" => name,
        _ => {
            assert!(
                SOURCES
                    .iter()
                    .any(|(_, names)| names.contains(&name.as_str())),
                "unreviewed type {name}"
            );
            name
        }
    }
}

fn fields(fields: &Fields, case: Option<&str>) -> String {
    let Fields::Named(f) = fields else {
        panic!("expected properties")
    };
    f.named
        .iter()
        .map(|f| {
            let m = attrs(&f.attrs);
            assert!(m.tag.is_none() && m.content.is_none() && m.case.is_none() && !m.transparent);
            let name = m
                .rename
                .unwrap_or_else(|| rename(&f.ident.as_ref().unwrap().to_string(), case));
            format!("{name}: {}", ty(&f.ty))
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn declaration(item: &Item) -> String {
    match item {
        Item::Struct(s) => {
            let m = attrs(&s.attrs);
            assert!(m.rename.is_none() && m.tag.is_none() && m.content.is_none());
            if m.transparent {
                assert_eq!(s.fields.len(), 1);
                let only = s.fields.iter().next().unwrap();
                assert!(
                    only.attrs.is_empty(),
                    "unsupported transparent field mapping"
                );
                return ty(&only.ty);
            }
            format!("{{ {} }}", fields(&s.fields, m.case.as_deref()))
        }
        Item::Enum(e) => {
            let m = attrs(&e.attrs);
            assert!(!m.transparent && m.rename.is_none());
            e.variants
                .iter()
                .map(|v| {
                    let variant = attrs(&v.attrs);
                    assert!(
                        variant.tag.is_none() && variant.content.is_none() && !variant.transparent
                    );
                    let name = variant
                        .rename
                        .unwrap_or_else(|| rename(&v.ident.to_string(), m.case.as_deref()));
                    let body = match &v.fields {
                        Fields::Unit => {
                            assert!(m.tag.is_none());
                            return format!("{name:?}");
                        }
                        Fields::Unnamed(f) => {
                            assert_eq!(f.unnamed.len(), 1);
                            assert!(
                                f.unnamed[0].attrs.is_empty(),
                                "unsupported newtype field mapping"
                            );
                            ty(&f.unnamed[0].ty)
                        }
                        Fields::Named(_) => {
                            let props = fields(&v.fields, variant.case.as_deref());
                            if let (Some(tag), None) = (&m.tag, &m.content) {
                                return format!("{{ {tag}: {name:?}, {props} }}");
                            }
                            format!("{{ {props} }}")
                        }
                    };
                    match (&m.tag, &m.content) {
                        (Some(t), Some(c)) => format!("{{ {t}: {name:?}, {c}: {body} }}"),
                        (None, None) => format!("{{ {name:?}: {body} }}"),
                        _ => panic!("unsupported tagging"),
                    }
                })
                .collect::<Vec<_>>()
                .join("\n  | ")
        }
        _ => panic!("unsupported declaration"),
    }
}

fn generate() -> String {
    let mut declarations = BTreeMap::new();
    for (src, names) in SOURCES {
        let file = syn::parse_file(src).unwrap();
        for name in *names {
            let item = file
                .items
                .iter()
                .find(|item| match item {
                    Item::Struct(s) => s.ident == *name,
                    Item::Enum(e) => e.ident == *name,
                    _ => false,
                })
                .unwrap();
            assert!(declarations.insert(*name, declaration(item)).is_none());
        }
    }
    // Local has a custom serializer whose private Reason is the actual display type.
    let file = syn::parse_file(include_str!("../src/results.rs")).unwrap();
    for item in &file.items {
        let Item::Impl(block) = item else { continue };
        let Type::Path(path) = block.self_ty.as_ref() else {
            continue;
        };
        if !path.path.is_ident("Local") {
            continue;
        }
        for member in &block.items {
            let syn::ImplItem::Fn(f) = member else {
                continue;
            };
            if f.sig.ident != "serialize" {
                continue;
            }
            for stmt in &f.block.stmts {
                if let syn::Stmt::Item(reason @ Item::Struct(s)) = stmt
                    && s.ident == "Reason"
                {
                    assert!(declarations.insert("Local", declaration(reason)).is_none());
                }
            }
        }
    }
    assert!(
        declarations.contains_key("Local"),
        "unrecognized local serializer"
    );
    let mut out = String::from("// Generated from Rust by the types test. Do not edit.\n");
    for (name, body) in declarations {
        out.push_str(&format!("export type {name} = {body}\n"));
    }
    out
}

// TypeScript also checks actual Rust serialization against the generated declarations.
// The samples belong to the test tree and have no path into either entry point.
fn samples() -> String {
    use conduit_app::*;
    let id = "9007199254740993";
    let actor = Identity {
        installation: "test".into(),
        admission: "reader".into(),
        interface: id.into(),
    };
    let reports = [
        Outcome::Accepted { task_id: id.into() },
        Outcome::Local(Local::Stale),
        Outcome::Succeeded(View::Inspection {
            id: id.into(),
            revision: "r1".into(),
            state: None,
            delays: vec![],
            pending: vec![],
            facts: vec![],
            relations: vec![],
            inventory: false,
            unresolved: Some(vec![]),
        }),
    ]
    .map(|outcome| Report {
        actor: actor.clone(),
        invocation: None,
        outcome,
        needs_checking: 0,
        check: None,
    });
    let values = serde_json::to_string_pretty(&reports).unwrap();
    format!(
        "// Generated by the Rust serialization test.\nimport type {{Report}} from '../display.ts'\nexport const samples = {values} satisfies Report[]\n"
    )
}

#[test]
fn current() {
    assert_eq!(
        std::fs::read_to_string("ui/display.ts").unwrap(),
        generate()
    );
    assert_eq!(
        std::fs::read_to_string("ui/tests/serialized.ts").unwrap(),
        samples()
    );
}
#[test]
#[ignore = "explicit regeneration"]
fn regenerate() {
    std::fs::write("ui/display.ts", generate()).unwrap();
    std::fs::write("ui/tests/serialized.ts", samples()).unwrap();
}
#[test]
#[should_panic(expected = "unsupported Serde mapping")]
fn unknown_mapping_stops_generation() {
    declaration(&syn::parse_quote!(
        struct Unreviewed {
            #[serde(flatten)]
            item: String,
        }
    ));
}

#[test]
fn serialization() {
    use conduit_app::*;
    use serde_json::{json, to_value};
    let id = "9007199254740993";
    let report = Report {
        actor: Identity {
            installation: "test".into(),
            admission: "local".into(),
            interface: id.into(),
        },
        invocation: None,
        outcome: Outcome::Accepted { task_id: id.into() },
        needs_checking: 0,
        check: None,
    };
    assert_eq!(
        to_value(report).unwrap(),
        json!({"actor":{"installation":"test","admission":"local","interface":id},
        "outcome":{"state":"accepted","result":{"taskId":id}},"needsChecking":0,"invocation":null,"check":null})
    );
    assert_eq!(to_value(Control::Null).unwrap(), "null");
    assert_eq!(
        to_value(Control::OneOf(vec![])).unwrap(),
        json!({"one-of":[]})
    );
    assert_eq!(
        to_value(View::Issues(vec![])).unwrap(),
        json!({"view":"issues","data":[]})
    );
    let value = to_value(Local::Stale).unwrap();
    assert_eq!(value.as_object().unwrap().len(), 3);
    assert!(
        ["kind", "rule", "detail"]
            .iter()
            .all(|key| value[key].is_string())
    );
    assert!(serde_json::from_value::<Entry>(json!({"field":1})).is_err());
    assert!(serde_json::from_value::<Entry>(json!({"field":1,"value":"null"})).is_ok());
}
