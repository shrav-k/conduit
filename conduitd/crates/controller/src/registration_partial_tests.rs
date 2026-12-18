use super::*;
use crate::{
    archives::{ArchiveInput, FetchCompletion},
    schemas::token,
};

const API: &str = "github.com/shrav-k/conduit/v0";
const PACKAGE: &str = "example.org/test/grants";
const DECL: &str = "/conduits/read";
const OPS: &str = "/conduits/read/arguments/ops";
const LIMIT: &str = "/requirements/limit/arguments";

struct Row {
    name: String,
    templates: Vec<Value>,
    object: Value,
    expected: Option<(&'static str, String, &'static str)>,
}
impl Row {
    fn parent(&mut self) -> &mut Value {
        &mut self.templates.last_mut().unwrap()["spec"]
    }
    fn late(mut self, path: &str, value: Value) -> Self {
        let key = if self.object.get("arguments").is_none() {
            "late"
        } else {
            "second"
        };
        self.parent()["inputs"][key] = json!({"schema":{},"to":[path]});
        self.object["arguments"][key] = value;
        self
    }
    fn refuse(mut self, rule: &'static str, path: &str, repair: &'static str) -> Self {
        let name = self.templates.last().unwrap()["metadata"]["name"]
            .as_str()
            .unwrap();
        self.expected = Some((rule, format!("/objects/{name}/spec{path}"), repair));
        self
    }
    fn values(mut self, key: &str) -> Self {
        self.parent()["conduits"]["read"]["values"][key] =
            json!({"kind":"Resource","name":"setting"});
        self
    }
}
fn declaration(c: &Context, name: &str, protocol: &str, operations: Value) -> Row {
    let mut docs = observer(c, true);
    let mut object = docs.pop().unwrap();
    if protocol.is_empty() {
        docs[0]["spec"].as_object_mut().unwrap().remove("protocol");
    } else {
        docs[0]["spec"]["protocol"] = json!(protocol);
    }
    docs[1]["spec"]["conduits"]["read"]["arguments"] = json!({"ops":operations});
    if matches!(protocol, "filesystem" | "git" | "") {
        docs[1]["kind"] = json!("Resource");
        docs[1]["spec"]["type"] = json!("#client.v1");
        docs[1]["spec"]["conduits"]["read"]["target"] = json!({"kind":"Resource","name":"server"});
        docs.insert(0,json!({"apiVersion":API,"kind":"Type","metadata":{"name":"client.v1"},
            "spec":{"family":"Resource","machine":{"kinds":["computer"]},"schema":{"type":"object"},"offers":[],"requires":[]}}));
        object["kind"] = json!("Resource");
        object["owner"] = json!("core");
        object["machine"] = json!("lab-host");
    }
    Row {
        name: name.into(),
        templates: docs,
        object,
        expected: None,
    }
}
fn requirement(name: &str, args: Value) -> Row {
    let mut docs = bound(true);
    let object = docs.pop().unwrap();
    docs[0]["spec"]["requirements"]["limit"]["arguments"] = args;
    Row {
        name: name.into(),
        templates: docs,
        object,
        expected: None,
    }
}
fn optional_suppliers(c: &Context) -> Vec<Row> {
    let inspect = c.qualified("inspect.v1");
    let mut rows = vec![];
    for (name, dest, supplied) in [
        ("P1-key", OPS, json!([inspect])),
        (
            "P1-whole",
            "/conduits/read/arguments",
            json!({"ops":[inspect]}),
        ),
        ("P1-over-literal", OPS, json!([inspect])),
    ] {
        let mut row = declaration(c, name, "mcp", json!({}));
        row.parent()["conduits"]["read"]["arguments"] = json!({});
        row.parent()["inputs"] = json!({"opt":{"schema":{},"optional":true,"to":[dest]}});
        row.object["arguments"] = json!({"opt":supplied});
        if name == "P1-over-literal" {
            row.parent()["conduits"]["read"]["arguments"]["ops"] =
                json!({(&inspect):{"when":"hidden"}});
            row = row.refuse(
                "PROTO-005",
                &format!("{OPS}/{}/when", token(&inspect)),
                "hidden",
            );
        }
        rows.push(row);
    }
    rows
}

#[test]
fn partial_optional_child_can_supply_a_nested_requirement_key() {
    let c = context();
    let mut docs = observer(&c, false);
    // A whole argument map is pending. Only the child knows which of
    // its keys are optional and where they would write into the policy.
    docs[1]["spec"]["conduits"]["read"]["from"] = json!("#read");
    docs[1]["spec"]["inputs"] = json!({"args":{"schema":{},"to":["/conduits/read/arguments"]}});
    docs[0]["spec"] = json!({
        "protocol":"mcp", "operations":[c.qualified("inspect.v1")],
        "inputs":{"level":{"schema":{},"optional":true,"to":[format!("{LIMIT}/policy/level")]}},
        "requirements":{"limit":{"requirement":"#rule.v1","arguments":{"policy":{}}}}
    });
    docs.push(
        json!({"apiVersion":API,"kind":"Requirement","metadata":{"name":"rule.v1"},
        "spec":{"inputs":{"policy":{"schema":{"const":{"level":1}}}}}}),
    );
    let mut project = Project {
        manifest: Some(json!({"apiVersion":API,"address":PACKAGE})),
        documents: docs,
        directory: None,
    };
    let check = |project: &Project| {
        let (env, indexes) = Catalog::diagnostic_context(c.builtin.as_ref().unwrap(), &[], project);
        package_grants(&env,&indexes,"project",&c.core_package)("Interface",&project.documents[1]["spec"])
    };
    assert_eq!(check(&project), None);
    // An extra literal key makes equality impossible for every completion.
    project.documents[0]["spec"]["requirements"]["limit"]["arguments"]["policy"]["extra"] =
        json!(2);
    let (rule, message, _) = check(&project).expect("literal extra key cannot be removed");
    assert_eq!(rule, "TPL-105");
    assert!(message.contains("/const"), "{message}");
}

#[test]
fn partial_optional_requirement_suppliers() {
    let c = context();
    let state = start(&c);
    let mut errors = vec![];
    for dest in ["/requirements/limit/arguments/policy", LIMIT] {
        let mut r = requirement("optional-policy", json!({}));
        r.parent()["requirements"]["limit"]["requirement"] = json!("#rule.v1");
        r.parent()["inputs"] = json!({"opt":{"schema":{},"optional":true,"to":[dest]}});
        r.templates.insert(0,json!({"apiVersion":API,"kind":"Requirement","metadata":{"name":"rule.v1"},"spec":{"inputs":{"policy":{"schema":{}}}}}));
        for path in ["project", "snapshot", "install"] {
            let t = r.admit(&c, &state, path);
            if t.reply["accepted"] != true {
                errors.push(format!("{dest} {path}: {}", t.reply["diagnostics"][0]));
            }
        }
    }
    assert!(errors.is_empty(), "{}", errors.join("\n"));
}

#[test]
fn partial_child_suppliers_and_snapshot_locations() {
    let c = context();
    let state = start(&c);
    let inspect = c.qualified("inspect.v1");
    let mut errors = vec![];
    let mut check = |row: Row, path: &str, rule: &str, at: &str, repair: &str| {
        let t = row.admit(&c, &state, path);
        let d = &t.reply["diagnostics"][0];
        if t.reply["accepted"] != rule.is_empty()
            || (!rule.is_empty()
                && (d["ruleId"] != rule
                    || d["locations"][0]["logicalLocations"][0]["fullyQualifiedName"] != at
                    || !d["message"]["text"].as_str().unwrap_or("").contains(repair)))
        {
            errors.push(format!("{} {path} expected {rule} at {at}: {d}", row.name));
        }
    };
    let base = "/objects/observer-t/spec/conduits/read";
    for path in ["project", "snapshot", "install"] {
        for opt in [false, true] {
            let mut r = declaration(&c, "child-opt-req", "mcp", json!({}));
            r.templates[0]["spec"] = json!({"protocol":"mcp","operations":[inspect],
                "requirements":{"limit":{"requirement":"#rule.v1"}},
                "inputs":{"ops":{"optional":true,"schema":{},"to":[format!("{LIMIT}/policy")]}}});
            r.parent()["conduits"]["read"]["arguments"] = json!({});
            if opt {
                r.parent()["inputs"] = json!({"opt":{"schema":{},"optional":true,"to":[OPS]}});
            }
            r.templates.insert(0,json!({"apiVersion":API,"kind":"Requirement","metadata":{"name":"rule.v1"},"spec":{"inputs":{"policy":{"schema":{}}}}}));
            check(
                r,
                path,
                if opt { "" } else { "TPL-104" },
                base,
                "missing input policy",
            );
        }
        let mut r = optional_suppliers(&c).remove(0);
        r.templates[0]["spec"]["inputs"]["ops"]["schema"] = json!(false);
        check(
            r,
            path,
            "TPL-105",
            base,
            "No value of opt satisfies the child input schema",
        );
    }
    let suffix = format!("/{}/when", token(&inspect));
    for (dest, value, tail) in [
        (format!("{OPS}{suffix}"), json!("hidden"), ""),
        (
            OPS.into(),
            json!({(&inspect):{"when":"hidden"}}),
            suffix.as_str(),
        ),
    ] {
        let row = declaration(&c, "forwarded", "mcp", json!({(&inspect):{}})).late(&dest, value);
        check(
            row,
            "snapshot-made",
            "PROTO-005",
            &format!("/objects/observer/arguments/late{tail}"),
            "hidden",
        );
    }
    assert!(errors.is_empty(), "{}", errors.join("\n"));
}

fn rows(c: &Context) -> Vec<Row> {
    let mut rows = vec![];
    let i = c.qualified("inspect.v1");
    let s = c.qualified("get-secret.v1");
    let l = c.qualified("list.v1");
    let rate = json!({"calls":1,"per":"1s"});
    let entry = format!("{OPS}/{}", token(&i));
    rows.push(
        declaration(
            c,
            "first-known-operation",
            "git",
            json!(["clone", "fetch", null]),
        )
        .late(&format!("{OPS}/2"), json!("push"))
        .refuse("TPL-123", &format!("{OPS}/0"), "Use fetch"),
    );
    rows.push(
        declaration(c, "operation-kind", "mcp", json!([{"x":1}])).refuse(
            "TPL-123",
            &format!("{OPS}/0"),
            "Use an operation name",
        ),
    );
    for (label, protocol, op, key, rule, w) in [
        ("G1", "mcp", &*i, "other", "CON-016", json!(true)),
        (
            "G2-fs",
            "filesystem",
            "read",
            "when",
            "PROTO-005",
            json!("true"),
        ),
        ("G2-secret", "", &*s, "when", "PROTO-005", json!("true")),
        (
            "G3-fs",
            "filesystem",
            "read",
            "rate",
            "PROTO-007",
            rate.clone(),
        ),
        ("G3-secret", "", &*s, "rate", "PROTO-007", rate.clone()),
    ] {
        let p = format!("{OPS}/{}", token(op));
        let at = format!("{p}/{key}");
        let fail_at = if key == "other" { &p } else { &at };
        for position in [
            "literal", "at", "created", "below", "sibling", "above", "whole",
        ] {
            let mut ops = json!({(op):{(key):w}});
            let hole = match position {
                "at" => Some((at.clone(), w.clone())),
                "created" => {
                    ops[op] = json!({});
                    Some((at.clone(), w.clone()))
                }
                "below" => {
                    ops[op][key] = json!({});
                    Some((format!("{at}/part"), json!(1)))
                }
                "sibling" => Some((
                    format!("{p}/{}", if key == "rate" { "when" } else { "rate" }),
                    rate.clone(),
                )),
                "above" => Some((p.clone(), json!({}))),
                "whole" => Some((OPS.into(), json!({(op):{}}))),
                _ => None,
            };
            let mut r = declaration(c, &format!("{label}-{position}"), protocol, ops);
            if let Some((path, v)) = hole {
                r = r.late(&path, v);
            }
            if !matches!(position, "above" | "whole") {
                r = r.refuse(
                    rule,
                    fail_at,
                    if matches!(position, "created" | "at") {
                        "written by input late"
                    } else {
                        "Remove"
                    },
                );
            }
            rows.push(r);
        }
    }
    for (name, known, hole, w, rule) in [
        (
            "G4",
            json!({"when":"hidden"}),
            "rate",
            rate.clone(),
            "PROTO-005",
        ),
        (
            "G5-per",
            json!({"rate":{"per":"1d"}}),
            "rate/calls",
            json!(1),
            "PROTO-007",
        ),
        (
            "G5-calls",
            json!({"rate":{"calls":0}}),
            "rate/per",
            json!("1s"),
            "PROTO-007",
        ),
        (
            "G5-key",
            json!({"rate":{"per":"1s","calls":1}}),
            "rate/extra",
            json!(1),
            "PROTO-007",
        ),
    ] {
        let p = format!(
            "{entry}/{}",
            if rule == "PROTO-005" { "when" } else { "rate" }
        );
        rows.push(
            declaration(c, name, "mcp", json!({(&i):known}))
                .late(&format!("{entry}/{hole}"), w)
                .refuse(rule, &p, "Use"),
        );
    }
    rows.push(
        declaration(c, "G5-two", "mcp", json!({(&i):{"rate":{"per":"1s"}}}))
            .late(&format!("{entry}/rate/calls"), json!(1))
            .late(&format!("{entry}/rate/extra"), json!(1))
            .refuse("PROTO-007", &format!("{entry}/rate"), "extra"),
    );
    for (protocol, op, rule) in [
        ("mcp", c.qualified("run.v2"), "CON-034"),
        ("mcp", "inspect".into(), "TPL-123"),
        ("mcp", "example.org/other#inspect.v1".into(), "NAM-007"),
        ("git", "clone".into(), "TPL-123"),
        ("mcp", s.clone(), "TPL-123"),
    ] {
        let p = format!("{OPS}/{}", token(&op));
        for created in [true, false] {
            let mut r = declaration(
                c,
                &format!("G6-{op}-{created}"),
                protocol,
                if created {
                    json!({})
                } else {
                    json!({(&op):{}})
                },
            );
            if created {
                r = r.late(&p, json!({}));
            }
            rows.push(r.refuse(
                rule,
                &p,
                if protocol == "git" {
                    "fetch and push"
                } else {
                    ""
                },
            ));
        }
    }
    for (protocol, ops, k, w, closed) in [
        ("http", json!([null]), 0, json!("x"), true),
        (
            "git",
            json!(["fetch", "push", null]),
            2,
            json!("fetch"),
            true,
        ),
        (
            "filesystem",
            json!(["read", "write", null]),
            2,
            json!("write"),
            true,
        ),
        ("", json!([s, null]), 1, json!(s), true),
        ("", json!([null]), 0, json!(s), false),
        ("mcp", json!([i, null]), 1, json!(l), false),
        ("git", json!(["fetch", null]), 1, json!("push"), false),
    ] {
        let p = format!("{OPS}/{k}");
        let mut r = declaration(c, &format!("G6h-G8-{protocol}-{k}"), protocol, ops).late(&p, w);
        if closed {
            r = r.refuse("TPL-123", if protocol.is_empty() { OPS } else { &p }, "");
        }
        rows.push(r);
    }
    for (key, w) in [("when", json!("true")), ("rate", rate)] {
        rows.push(
            declaration(c, &format!("open-{key}"), "mcp", json!({(&i):{}}))
                .late(&format!("{entry}/{key}"), w),
        );
    }
    rows.push(declaration(c, "open-refs", "git", json!({"push":{}})).late(
        &format!("{OPS}/push/when"),
        json!("refs.all(r, r.name.startsWith(\"refs/heads/topic/\"))"),
    ));
    let known = json!({"required":[&i]});
    let impossible = json!({"required":["other"]});
    let pending = json!({"properties":{(&i):{"properties":{"when":{"const":"true"}}}}});
    for (name, schema, closed) in [
        (
            "anyOf",
            json!({"anyOf":[impossible,{"type":"array"}]}),
            true,
        ),
        (
            "oneOf-none",
            json!({"oneOf":[impossible,{"type":"array"}]}),
            true,
        ),
        (
            "oneOf-many",
            json!({"oneOf":[known,{"type":"object"}]}),
            true,
        ),
        ("not", json!({"not":known}), true),
        ("if-known", json!({"if":known,"then":impossible}), true),
        ("if-late", json!({"if":pending,"then":impossible}), false),
        (
            "if-both",
            json!({"if":pending,"then":impossible,"else":impossible}),
            true,
        ),
        ("const", json!({"const":{}}), true),
        ("enum", json!({"enum":[{},[]]}), true),
        (
            "propertyNames",
            json!({"propertyNames":{"maxLength":1}}),
            true,
        ),
        ("maxProperties", json!({"maxProperties":0}), true),
        (
            "dependentRequired",
            json!({"dependentRequired":{(&i):["other"]}}),
            true,
        ),
        (
            "dependentSchemas",
            json!({"dependentSchemas":{(&i):impossible}}),
            true,
        ),
    ] {
        let mut r = declaration(
            c,
            &format!("I1-{name}"),
            "mcp",
            json!({(&i):{"when":"true"}}),
        )
        .late(&format!("{entry}/when"), json!("false"));
        r.templates[0]["spec"]["inputs"]["ops"]["schema"] = schema;
        if closed {
            r = r.refuse("TPL-105", OPS, "Change the known part");
        }
        rows.push(r);
    }
    for (name, schema, ops, hole, p) in [
        (
            "uniqueItems",
            json!({"uniqueItems":true}),
            json!([i, i, null]),
            "/2".to_owned(),
            OPS.to_owned(),
        ),
        (
            "contains",
            json!({"contains":{"const":"never"},"minContains":2}),
            json!([i, null]),
            "/1".into(),
            OPS.into(),
        ),
        (
            "additionalProperties",
            json!({"additionalProperties":false}),
            json!({}),
            format!("/{}", token(&i)),
            OPS.into(),
        ),
        ("false", json!(false), json!({}), String::new(), OPS.into()),
        (
            "not-true",
            json!({"not":true}),
            json!({}),
            String::new(),
            OPS.into(),
        ),
    ] {
        let mut r = declaration(c, &format!("I1-{name}"), "mcp", ops)
            .late(&format!("{OPS}{hole}"), json!(l));
        r.templates[0]["spec"]["inputs"]["ops"]["schema"] = schema;
        rows.push(r.refuse("TPL-105", &p, ""));
    }
    for (name, args, hole, w, rule, end) in [
        ("R2", json!({}), "/extra", json!([]), "TPL-103", "/extra"),
        (
            "R4-kind",
            json!({"targets":[{"kind":"Interface","name":"root"}]}),
            "/targets/0/name",
            json!("root"),
            "TPL-105",
            "/targets/0",
        ),
        (
            "R4-first",
            json!({"operations":["bad",null]}),
            "/operations/1",
            json!(i),
            "TPL-105",
            "/operations/0",
        ),
        (
            "R4-created",
            json!({"targets":[{"kind":"Pool"}]}),
            "/targets/0/name",
            json!("core"),
            "",
            "",
        ),
        (
            "R4-open",
            json!({"targets":[{"kind":"Pool","name":"core"}]}),
            "/targets/0/name",
            json!("core"),
            "",
            "",
        ),
        (
            "D1",
            json!({"targets":[]}),
            "/targets/0",
            json!({"kind":"Pool","name":"core"}),
            "TPL-111",
            "",
        ),
    ] {
        let mut r = requirement(name, args).late(&format!("{LIMIT}{hole}"), w);
        let position = format!("{LIMIT}{end}");
        if !rule.is_empty() {
            r = r.refuse(
                rule,
                if name == "D1" { "" } else { &position },
                match name {
                    "D1" => "existing element",
                    "R2" => "written by input late",
                    "R4-kind" => "Agent, Resource, Pool, Fleet or Machine",
                    _ => "",
                },
            );
        }
        rows.push(r);
    }
    let mut custom = requirement("R4-if", json!({"policy":{"fixed":true}}))
        .late(&format!("{LIMIT}/policy/flag"), json!(false));
    custom.templates[0]["spec"]["requirements"]["limit"]["requirement"] = json!("#rule.v1");
    custom.templates.insert(0,json!({"apiVersion":API,"kind":"Requirement","metadata":{"name":"rule.v1"},"spec":{"inputs":{"policy":{"schema":{"if":{"required":["fixed"]},"then":{"required":["missing"]}}}}}}));
    rows.push(custom.refuse("TPL-105", &format!("{LIMIT}/policy"), ""));
    for (name, key, rule) in [
        ("bogus", "bogus", "TPL-103"),
        ("standard", "owner", "OBJ-013"),
    ] {
        let p = format!("{DECL}/arguments/{key}");
        for created in [false, true] {
            let mut r = declaration(c, &format!("A1-{name}-{created}"), "mcp", json!([i]));
            if created {
                r = r.late(&p, json!(1));
            } else {
                r.parent()["conduits"]["read"]["arguments"][key] = json!(1);
            }
            rows.push(r.refuse(rule, &p, "Remove"));
        }
    }
    for name in [
        "missing",
        "values",
        "duplicate",
        "scalar-ops",
        "scalar-targets",
        "scalar-map",
        "maybe",
        "always",
    ] {
        let mut r = declaration(c, name, "mcp", json!([i]));
        if !matches!(name, "duplicate" | "values") {
            r.parent()["conduits"]["read"]["arguments"] = json!({});
        }
        if matches!(name, "maybe" | "always" | "scalar-targets" | "scalar-map") {
            let dest = match name {
                "scalar-targets" => format!("{LIMIT}/targets"),
                "scalar-map" => LIMIT.into(),
                _ => format!("{LIMIT}/extra"),
            };
            r.templates[0]["spec"] = json!({"protocol":"mcp","operations":[c.qualified("open.v1")],"requirements":{"limit":{"requirement":c.qualified("bound.v1")}},"inputs":{"ops":{"schema":{},"optional":true,"to":[dest]}}});
            r.parent()["conduits"]["read"]["target"] = json!({"kind":"Resource","name":"access"});
        }
        rows.push(match name {
            "missing" => r.refuse("TPL-104", DECL, "Supply"),
            "values" => {
                r.values("bogus")
                    .refuse("TPL-103", &format!("{DECL}/values/bogus"), "Remove")
            }
            "duplicate" => {
                r.values("ops")
                    .refuse("TPL-103", &format!("{DECL}/values/ops"), "Remove")
            }
            "maybe" => r.late(&format!("{DECL}/arguments"), json!({})),
            _ => r.values("ops").refuse(
                match name {
                    "always" => "TPL-103",
                    "scalar-targets" => "TPL-105",
                    _ => "OBJ-009",
                },
                &format!("{DECL}/values/ops"),
                "",
            ),
        });
    }
    for (name, schema) in [
        ("type", json!({"type":["object","array"]})),
        ("const", json!({"const":[]})),
        ("enum", json!({"enum":[{},[]]})),
    ] {
        let mut r = declaration(c, &format!("C2-{name}"), "mcp", json!({})).values("ops");
        r.parent()["conduits"]["read"]["arguments"] = json!({});
        r.templates[0]["spec"]["inputs"]["ops"]["schema"] = schema;
        rows.push(r.refuse("TPL-105", &format!("{DECL}/values/ops"), ""));
    }
    for typed in [false, true] {
        let mut r = declaration(c, &format!("C3-{typed}"), "filesystem", json!({"read":{}}))
            .late(&format!("{OPS}/read"), json!({}));
        let schema = &mut r.templates[1]["spec"]["inputs"]["ops"]["schema"];
        *schema = json!({"additionalProperties":{"properties":{"when":{"type":"string","default":"true"}}}});
        if typed {
            schema["additionalProperties"]["type"] = json!("object");
        }
        rows.push(r.refuse(
            "PROTO-005",
            &format!("{OPS}/read/when"),
            "schema's defaults",
        ));
    }
    // A supplied map always has the extra key after SCH-009. In the
    // optional case omitting the supplier already fails TPL-104 when made.
    for (name, optional) in [("C3-requirement", false), ("P1-required-key", true)] {
        let mut r = declaration(c, name, "mcp", json!({})).late(OPS, json!({}));
        if optional {
            r.parent()["inputs"]["late"]["optional"] = json!(true);
            r.parent()["conduits"]["read"]["arguments"] = json!({});
        }
        r.templates[0]["spec"] = json!({
            "protocol":"mcp","operations":[c.qualified("open.v1")],
            "requirements":{"limit":{"requirement":c.qualified("bound.v1")}},
            "inputs":{"ops":{"schema":{"properties":{"extra":{"default":1}}},"to":[LIMIT]}}
        });
        rows.push(r.refuse(
            "TPL-103",
            &format!("{OPS}/extra"),
            "from the child input schema's defaults. Remove the default",
        ));
    }
    rows
}

fn install(c: &Context, manifest: Value, templates: Vec<Value>) -> Transition {
    use std::io::Write;
    let mut tar = tar::Builder::new(Vec::new());
    for (path, doc) in [
        ("conduit.json", manifest),
        ("templates.json", json!(templates)),
    ] {
        let bytes = serde_json::to_vec(&doc).unwrap();
        let mut header = tar::Header::new_ustar();
        header.set_mode(0o644);
        header.set_uid(0);
        header.set_gid(0);
        header.set_mtime(0);
        header.set_size(bytes.len() as u64);
        tar.append_data(&mut header, path, bytes.as_slice())
            .unwrap();
    }
    let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    gzip.write_all(&tar.into_inner().unwrap()).unwrap();
    let bytes = gzip.finish().unwrap();
    let archive = ArchiveInput {
        name: "test".into(),
        address: PACKAGE.into(),
        version: "1.0.0".into(),
        digest: packages::bytes_digest(&bytes),
        directory: Some("file:///installed/grants/".into()),
        completion: FetchCompletion::Complete { bytes },
    };
    step(
        &State::default(),
        Input::InstallArchive {
            archive,
            snapshots: vec![],
            builtin: c.builtin.clone().unwrap(),
        },
        c,
    )
    .unwrap()
}
impl Row {
    fn make(&self, c: &Context, p: &mut Project, package: bool) {
        let mut object = self.object.clone();
        if package {
            object["from"] = json!(format!(
                "{PACKAGE}#{}",
                self.object["from"].as_str().unwrap()
            ));
        }
        if self.templates.last().unwrap()["spec"]["conduits"]["read"]
            .get("values")
            .is_some()
        {
            p.documents.push(json!({"apiVersion":API,"kind":"Resource","metadata":{"name":"setting"},"from":c.qualified("value"),"owner":"core","arguments":{"value":"test"}}));
        }
        if object["kind"] == "Resource" {
            let mut docs: Vec<Value> = serde_json::from_str(include_str!(
                "../../../../conformance/language/contracts/protocol-facts/git-documents.json"
            ))
            .unwrap();
            p.documents.push(docs[2].clone());
            let protocol = &self.templates[1]["spec"]["protocol"];
            if protocol.is_null() {
                let targets:Vec<Value>=serde_json::from_str(include_str!("../../../../conformance/language/contracts/target-offers/wrong-consumer-documents.json")).unwrap();
                p.documents
                    .extend([targets[1].clone(), targets[4].clone(), targets[5].clone()]);
                let server = p.documents.last_mut().unwrap();
                server["metadata"]["name"] = json!("server");
                server["machine"] = json!("lab-host");
                let manifest:Value=serde_json::from_str(include_str!("../../../../conformance/language/contracts/target-offers/wrong-consumer-manifest.json")).unwrap();
                p.manifest.get_or_insert(manifest.clone())["implementations"] =
                    manifest["implementations"].clone();
            } else {
                docs[0]["spec"]["protocols"] = json!({(protocol.as_str().unwrap()):{}});
                docs[1]["spec"]["config"] = json!({"path":"/folder","repository":"example"});
                p.documents
                    .extend([docs[0].clone(), docs[1].clone(), docs[5].clone()]);
            }
        }
        p.documents.push(object);
    }
    fn admit(&self, c: &Context, state: &State, path: &str) -> Transition {
        let mut p = Project {
            manifest: None,
            documents: vec![],
            directory: None,
        };
        let mut docs = self.templates.clone();
        let mut snapshots = vec![];
        let package = path.starts_with("snapshot") || path == "install";
        if package {
            let template = docs.last_mut().unwrap();
            if let Some(read) = template["spec"].pointer_mut("/conduits/read") {
                read["from"] = json!("#read");
            }
            let manifest = json!({"apiVersion":API,"address":PACKAGE,"version":"1.0.0","exports":[template["metadata"]["name"]]});
            if path == "install" {
                return install(c, manifest, docs);
            }
            let digest = format!("sha256:{}", "a".repeat(64));
            snapshots.push(Snapshot {
                source: packages::SnapshotSource::PreinstalledSnapshot,
                address: PACKAGE.into(),
                version: "1.0.0".into(),
                digest: digest.clone(),
                project: Project {
                    manifest: Some(manifest),
                    documents: docs,
                    directory: None,
                },
            });
            p.manifest = Some(
                json!({"apiVersion":API,"address":"example.org/test/use","packages":{(PACKAGE):{"version":"1.0.0","digest":digest}}}),
            );
        } else {
            p.manifest = Some(json!({"apiVersion":API,"address":"example.org/test/use"}));
            p.documents = docs;
        }
        if path.ends_with("made") {
            self.make(c, &mut p, package);
        }
        register(c, state, p, snapshots)
    }
}
#[test]
fn partial_admission_matrix() {
    let c = context();
    let state = start(&c);
    let mut errors = vec![];
    let mut cases = rows(&c);
    for mut row in optional_suppliers(&c) {
        if row.expected.is_none() {
            for path in ["project-made", "snapshot-made"] {
                let args = row
                    .object
                    .as_object_mut()
                    .unwrap()
                    .remove("arguments")
                    .unwrap();
                let t = row.admit(&c, &state, path);
                row.object["arguments"] = args;
                let d = &t.reply["diagnostics"][0];
                if t.reply["accepted"] != false
                    || d["ruleId"] != "TPL-104"
                    || d["locations"][0]["logicalLocations"][0]["fullyQualifiedName"]
                        != if path == "project-made" {
                            "/objects/observer-t/spec/conduits/read"
                        } else {
                            "/objects/observer"
                        }
                    || !d["message"]["text"]
                        .as_str()
                        .unwrap_or("")
                        .contains("read: missing input ops. Supply it under arguments or values")
                    || t.state.objects != state.objects
                    || !t.external_intents.is_empty()
                {
                    errors.push(format!("{} {path} omitted opt: {d}", row.name));
                }
            }
        }
        cases.push(row);
    }
    for row in cases {
        for path in [
            "project",
            "project-made",
            "snapshot",
            "snapshot-made",
            "install",
        ] {
            let t = row.admit(&c, &state, path);
            let d = &t.reply["diagnostics"][0];
            let at = &d["locations"][0]["logicalLocations"][0]["fullyQualifiedName"];
            let msg = d["message"]["text"].as_str().unwrap_or("");
            let accepted = t.reply["accepted"] == true;
            let right = match &row.expected {
                None => accepted,
                Some((rule, p, repair)) => {
                    !accepted
                        && d["ruleId"] == *rule
                        && *at == *p
                        && msg.contains(repair)
                        && (row.name != "R4-kind" || !msg.contains("Change the known part"))
                        && !msg.contains("CON-016: ")
                        && !msg.contains("index below 0")
                        && !msg.contains("snapshot-0: \"")
                        && (if path == "install" {
                            t.state.objects.is_empty()
                        } else {
                            t.state.objects == state.objects
                        })
                        && t.state.installed_packages.is_empty()
                        && t.external_intents.is_empty()
                }
            };
            if !right {
                errors.push(format!(
                    "{} {path}: expected {:?}, got {}",
                    row.name,
                    row.expected,
                    if accepted {
                        "accepted".into()
                    } else {
                        d.to_string()
                    }
                ));
            }
        }
    }
    assert!(errors.is_empty(), "{}", errors.join("\n"));
}

// Build objects directly from held templates. This deliberately starts after
// admission, so a registration refusal cannot prove itself. Expansion still
// does the real assignments, value lookup, defaults and reference expansion.
fn made(
    c: &Context,
    state: &State,
    row: &Row,
    evidence: &Evidence,
    setting: &Value,
) -> Vec<String> {
    let mut project = Project {
        manifest: Some(json!({"apiVersion":API,"address":"example.org/test/use"})),
        documents: row.templates.clone(),
        directory: None,
    };
    row.make(c, &mut project, false);
    if let Some(resource) = project
        .documents
        .iter_mut()
        .find(|d| d["metadata"]["name"] == "setting")
    {
        resource["arguments"]["value"] = setting.clone();
    }
    let (environment, indexes) =
        Catalog::diagnostic_context(c.builtin.as_ref().unwrap(), &[], &project);
    let held = Held {
        environment,
        indexes,
        contexts: json!({}),
        scope: "project".into(),
        object_inputs: BTreeMap::new(),
    };
    let mut b = Builder {
        context: c,
        evidence,
        state: state.clone(),
        allocation: Allocation {
            evidence,
            cursor: 0,
        },
        suffix: 0,
        objects: vec![],
        diagnostics: vec![],
        sources: BTreeMap::new(),
        templates: vec![],
        reserved_names: BTreeSet::new(),
        snapshots: vec![],
        trusted: false,
        replacement_declaration: None,
        submitted_resources: BTreeMap::new(),
        defer_children: false,
    };
    for doc in &project.documents {
        if doc.get("from").is_some() || packages::contract(doc) {
            continue;
        }
        let (id, revision) = b.allocate().unwrap();
        let mut spec = doc["spec"].clone();
        implicit(&mut spec, doc["kind"].as_str().unwrap());
        b.templates.push(json!({"kind":doc["kind"],"name":doc["metadata"]["name"],"id":id,"revision":revision,
            "metadata":doc["metadata"],"spec":spec,"held":held,"packages":[],"resolved_implementations":{}}));
    }
    b.expand_project_objects(&project, &held).unwrap();
    let all = state
        .objects
        .iter()
        .chain(&b.templates)
        .chain(&b.objects)
        .cloned()
        .collect::<Vec<_>>();
    let mut rules: Vec<String> = b.diagnostics.iter().map(|d| d.rule.clone()).collect();
    for object in &b.objects {
        let source = object["id"].as_str().and_then(|id| b.sources.get(id));
        let mut guards = vec![];
        if let Err(f) = resolve_object(state, object, &all, c, false, source, &mut guards) {
            rules.push(f.rule.into());
        }
        rules.extend(guards.into_iter().map(|f| f.rule.to_owned()));
    }
    assert!(
        !rules.is_empty() || b.objects.iter().any(|o| o["kind"] == "Conduit"),
        "{} made no Conduit",
        row.name
    );
    rules
}

#[test]
fn partial_made_controls() {
    let mut c = context();
    // Keep the real core contracts reachable from the rows. An object
    // freezes its indexes on every expansion, including each witness.
    c.builtin.as_mut().unwrap().documents.retain(|d| {
        let name = d["metadata"]["name"].as_str().unwrap_or("");
        match d["kind"].as_str().unwrap() {
            "Schema" => {
                name.ends_with("reference.v1")
                    || name.contains("name")
                    || name.contains("address")
                    || name == "id.v1"
            }
            _ => true,
        }
    });
    let state = start(&c);
    let input: Value = serde_json::from_str(include_str!(
        "../../../../conformance/language/contracts/offer-versions/case.yaml"
    ))
    .unwrap();
    let evidence = serde_json::from_value(input["steps"][1]["input"]["evidence"].clone()).unwrap();
    let mut errors = vec![];
    for mut row in optional_suppliers(&c) {
        let rules = made(&c, &state, &row, &evidence, &json!("test"));
        assert!(rules.is_empty(), "{} supplied: {rules:?}", row.name);
        row.object.as_object_mut().unwrap().remove("arguments");
        let rules = made(&c, &state, &row, &evidence, &json!("test"));
        let expected = if row.expected.is_some() {
            "PROTO-005"
        } else {
            "TPL-104"
        };
        assert!(
            rules.iter().any(|r| r == expected),
            "{} omitted: {rules:?}",
            row.name
        );
    }
    for mut row in rows(&c) {
        let rules = made(&c, &state, &row, &evidence, &json!("test"));
        let Some((rule, _, _)) = &row.expected else {
            if !rules.is_empty() {
                errors.push(format!("{}: {rules:?}", row.name));
            }
            continue;
        };
        if !rules.iter().any(|r| {
            r == rule
                || matches!(
                    (*rule, r.as_str()),
                    ("TPL-123", "CON-016") | ("PROTO-005", "PROTO-007")
                )
        }) {
            errors.push(format!("{}: expected {rule}, got {rules:?}", row.name));
        }
        if row.templates.last().unwrap()["spec"]["conduits"]["read"]
            .get("values")
            .is_some()
        {
            for w in crate::schemas::partial_tests::witnesses(&json!(row.templates))
                .iter()
                .filter(|w| w.is_boolean() || w.is_number() || w.is_string())
            {
                let rules = made(&c, &state, &row, &evidence, w);
                if !rules.iter().any(|r| r == rule) {
                    errors.push(format!("{}: {rules:?} with value {w}", row.name));
                }
            }
        }
        if row.object.get("arguments").is_none() {
            continue;
        }
        let choices = if row.object["arguments"].get("second").is_some() {
            let ws = [json!(null), json!(1), json!("1s"), json!({})];
            ws.iter()
                .flat_map(|a| ws.iter().map(move |b| json!({"late":a,"second":b})))
                .collect::<Vec<_>>()
        } else {
            crate::schemas::partial_tests::witnesses(&json!(row.templates))
                .iter()
                .map(|x| json!({"late":x}))
                .collect()
        };
        for args in choices {
            row.object["arguments"] = args;
            let rules = made(&c, &state, &row, &evidence, &json!("test"));
            if !rules.iter().any(|r| {
                matches!(
                    r.as_str(),
                    "CON-016"
                        | "CON-033"
                        | "CON-034"
                        | "TPL-123"
                        | "NAM-007"
                        | "PROTO-005"
                        | "PROTO-007"
                        | "TPL-103"
                        | "TPL-105"
                        | "TPL-111"
                        | "OBJ-013"
                )
            }) {
                errors.push(format!(
                    "{}: {:?} with {}",
                    row.name, rules, row.object["arguments"]
                ));
                break;
            }
        }
    }
    assert!(errors.is_empty(), "{}", errors.join("\n"));
}

#[test]
fn flat_aliases_resolve_bare_names_and_trace_requests_without_a_hop_limit() {
    let c=context();
    let core=&c.core_package;
    let held=Held {environment:c.core_environment.clone(),indexes:BTreeMap::new(),contexts:Value::Null,scope:"core".into(),object_inputs:BTreeMap::new()};
    let mut schema=json!({"$defs":{"n0":{"$ref":c.qualified("machine-reference.v1")}}});
    let supplied=json!({"kind":"Machine","id":"example"});
    for i in 1..=10_000 {
        schema["$defs"][format!("n{i}")]=json!({"$ref":format!("#/$defs/n{}",i-1)});
        if !matches!(i,130|10_000) {continue;}
        schema["$ref"]=json!(format!("#/$defs/n{i}"));
        assert_eq!(expand_bare(&held,&schema,json!("worker"),core).unwrap(),json!({"kind":"Machine","name":"worker"}));
        assert!(request_has_id(&held.environment,"core",&schema,&supplied,&supplied,core).unwrap());
        assert!(!request_has_id(&held.environment,"core",&schema,&json!({}),&supplied,core).unwrap());
    }
    schema["$defs"]["n0"]=json!({"$ref":c.qualified("secret-reference.v1")});
    assert_eq!(expand_bare(&held,&schema,json!("worker"),core).unwrap(),json!("worker"));
}

/// One preparation for a submission's defaults and one per checked value, never one per
/// default, per alternative or per held contract (DL10). A registration prepares as often with
/// 1,000 defaults as with 10, and as often under 100 levels of 65 alternatives as under 10.
/// Main prepared the whole environment once for each default and once for each alternative a
/// literal reached.
#[test]
fn registration_prepares_once_per_checked_value() {
    let c = context();
    let state = start(&c);
    let op = c.qualified("inspect.v1");
    let prepared = |schema: Value, ops: Value| {
        let mut docs = observer(&c, false);
        docs[0]["spec"]["inputs"]["ops"]["schema"] = schema;
        docs[1]["spec"]["conduits"]["read"]["arguments"] = json!({ "ops": ops });
        crate::schemas::count_preparations(|| submit(&c, &state, docs))
    };
    let mut counts = vec![];
    for (defaults, levels) in [(10, 10), (1_000, 100)] {
        let mut schema = json!({"type":"object","properties":{}});
        for i in 0..defaults {
            schema["properties"][format!("p{i:04}")] = json!({"type":"string","default":"v"});
        }
        // Admission checks every default; the filled value is then checked once. Its
        // names are not operations (TPL-123), which ends the registration there.
        let (filled, t) = prepared(schema, json!({}));
        assert_eq!(t.reply["diagnostics"][0]["ruleId"], "TPL-123", "{}", t.reply);
        // The alternatives lead to a reference, so registration's walk decides them.
        let mut schema = json!({"$defs":{"a0":{"type":"object",
                "properties":{"peer":{"$ref":c.qualified("pool-reference.v1")}}}},
            "properties":{(&op):{"$ref":format!("#/$defs/a{levels}")}}});
        for i in 1..=levels {
            let mut alternatives = vec![json!({"type":"null"}); 64];
            alternatives.push(json!({"$ref":format!("#/$defs/a{}", i - 1)}));
            schema["$defs"][format!("a{i}")] = json!({ "anyOf": alternatives });
        }
        // The value is checked once, and expanded once with every alternative decided.
        let (expanded, t) = prepared(schema, json!({(&op): {}}));
        assert_eq!(t.reply["accepted"], true, "{}", t.reply);
        counts.push((filled, expanded));
    }
    assert_eq!(counts, [(2, 2), (2, 2)]);
}
