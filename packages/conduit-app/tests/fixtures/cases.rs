//! Synthetic replies enter at the public client's typed observation boundary.
//! No socket, provider, signing, join or attended action is run.
use crate::{
    catalog::{Catalog, Schemas, ordinary},
    client::{Body, Query, Ticket},
    identity::{Destination, Partition},
    results::{Received, receive},
    *,
};
use conduit_client::{
    Error, Observation, Reply,
    exchange::Page,
    operation::{ClientList, Descriptor, TaskId},
    task::Task,
};
use serde_json::{Value, json};

const CLIENTS: &str = "github.com/shrav-k/conduit/core#list-clients.v1";
const MAIN: u64 = 7;
fn replies() -> Value {
    serde_json::from_str(include_str!("replies.json")).unwrap()
}
fn expected() -> Value {
    serde_json::from_str(include_str!("expected.json")).unwrap()
}
fn exchanges() -> Value {
    serde_json::from_str(include_str!(
        "../../../../conduitd/vectors/client/exchanges.json"
    ))
    .unwrap()
}
fn problems() -> Value {
    serde_json::from_str(include_str!(
        "../../../../conduitd/vectors/client/problems.json"
    ))
    .unwrap()
}

fn target(kind: &str, name: &str, id: &str) -> Target {
    Target {
        kind: kind.into(),
        name: name.into(),
        id: id.into(),
        revision: "r2".into(),
    }
}
fn authority() -> Authority {
    let root = target("Interface", "root", "interface-0001");
    let management = target("Resource", "management", "resource-0001");
    let store = target("Resource", "store", "resource-0002");
    let issues = target("Resource", "issues", "resource-0003");
    let grant = |local: &str, id: &str, t: &Target, ops: &[&str]| Grant {
        id: id.into(),
        local: local.into(),
        consumer: root.id.clone(),
        target: t.clone(),
        open: true,
        protocol: "mcp".into(),
        operations: ops.iter().map(|s| s.to_string()).collect(),
        contracts_digest: None,
    };
    let mut tracker = grant(
        "reports",
        "grant-c",
        &issues,
        &[Read::Issue.operation(), Read::Issues.operation()],
    );
    tracker.contracts_digest = Some(Catalog::pinned().unwrap().tracker_digest.clone());
    Authority {
        identity: Identity {
            installation: "installation".into(),
            admission: "client".into(),
            interface: root.id.clone(),
        },
        objects: vec![
            root.clone(),
            management.clone(),
            store.clone(),
            issues,
            target("Fleet", "work", "9007199254740993"),
        ],
        grants: vec![
            grant(
                "management",
                "grant-a",
                &management,
                &[Read::List.operation(), Read::Inspect.operation(), CLIENTS],
            ),
            grant("meter", "grant-b", &store, &[Read::StoreSize.operation()]),
            tracker,
        ],
        root,
        management,
        store: Some(store),
    }
}

fn start() -> (Session, Window) {
    let session = Session::synthetic(authority()).unwrap();
    let window = session.open(MAIN, WindowKind::Main).unwrap();
    (session, window)
}

fn reply<T>(observation: Observation<T>) -> Reply<T> {
    Reply {
        operation: None,
        correlation: Some("PRIVATE".into()),
        idempotency_key: Some("PRIVATE".into()),
        interface: Some("interface-0001".parse().unwrap()),
        invocation: Some("receipt".parse().unwrap()),
        restriction: None,
        unanswered: None,
        pending_action: None,
        sign_in_login: None,
        observation,
    }
}

fn deliver(
    session: &Session,
    window: &Window,
    ticket: Ticket,
    received: Result<Received<Body>, Local>,
) -> Value {
    let mut value = Value::Null;
    session
        .deliver(window, window.actual, ticket, received, |report| {
            value = serde_json::to_value(report).unwrap()
        })
        .unwrap();
    assert!(!value.to_string().contains("PRIVATE"));
    value
}
fn success(session: &Session, window: &Window, ticket: Ticket, body: Body) -> Value {
    let received = receive(
        &authority().identity,
        reply(Observation::Succeeded(body)),
        |v| v,
    );
    let value = deliver(session, window, ticket, received);
    assert_eq!(value["outcome"]["state"], "succeeded", "{value}");
    value["outcome"]["result"].clone()
}
fn field<'a>(root: &'a Field, name: &str) -> &'a Field {
    let Control::Object(fields) = &root.control else {
        panic!("expected object")
    };
    fields.iter().find(|f| f.name == name).unwrap()
}
fn command(form: &Form, name: &str, input: Input) -> Command {
    Command::Submit {
        form: form.handle.clone(),
        entries: vec![Entry {
            field: field(&form.root, name).handle,
            value: input,
        }],
    }
}
fn empty(form: &Form) -> Command {
    Command::Submit {
        form: form.handle.clone(),
        entries: vec![],
    }
}
fn submit(s: &Session, w: &Window, c: Command, op: Read) -> Ticket {
    let (ticket, Query::Generated(call)) = s.prepare(w, MAIN, c).unwrap() else {
        panic!("expected descriptor call")
    };
    assert_eq!(call.operation(), op.operation());
    assert!(call.correlation().is_some());
    ticket
}

#[test]
fn inspection_binds_only_a_listed_object_and_preserves_instance_constraints() {
    let inspect = &Catalog::pinned().unwrap().reads[&Read::Inspect];
    let root = &inspect.fields;
    let Control::Object(fields) = &root.control else {
        panic!("inspection needs an object selection")
    };
    assert_eq!(fields.len(), 1);
    assert_eq!(fields[0].name, "object");
    assert!(fields[0].required && matches!(fields[0].control, Control::Selection));
    assert!(root.arguments(vec![]).is_err());
    assert!(root.limits.iter().all(|l| l.exclusive_sets.is_none()));

    let prepare = |args: Value| {
        inspect
            .descriptor
            .prepare("management", &serde_json::to_vec(&args).unwrap())
    };
    assert!(prepare(json!({"instance":"i1"})).is_ok());
    assert!(prepare(json!({"instance":"i1","expectedId":"o1"})).is_err());
    let object = json!({"kind":"Pool","name":"work"});
    assert!(prepare(json!({"object":object,"expectedId":"o1"})).is_ok());
    assert!(prepare(json!({"object":object,"instance":"i1"})).is_err());
    assert!(prepare(json!({"object":object,"instance":"i1","expectedId":"o1"})).is_err());
}

#[test]
fn list_and_inspect_resolve_the_same_instance_status() {
    let reads = &Catalog::pinned().unwrap().reads;
    let mut list = replies()["list"].take();
    let mut object = replies()["inspect"].take();
    for (state, valid) in [("running", true), ("lost", false)] {
        // A lost Instance needs evidence, even inside another result.
        let instance = json!({"id":"i1","label":"worker@local","state":state});
        list["objects"][0]["instance"] = instance.clone();
        object["status"]["instance"] = instance.clone();
        assert_eq!(reads[&Read::List].output.is_valid(&list), valid);
        assert_eq!(reads[&Read::Inspect].output.is_valid(&object), valid);
        assert_eq!(reads[&Read::Inspect].output.is_valid(&instance), valid);
    }
}

#[test]
fn root_exclusion_refuses_only_the_complete_set() {
    let mut schema = json!({
        "type":"object","properties":{
            "a":{"type":"string"},"b":{"type":["string","null"]},"c":{"type":"boolean"}
        }
    });
    for (names, pair_allowed) in [(json!(["a", "b"]), false), (json!(["a", "b", "c"]), true)] {
        schema["not"] = json!({"required":names});
        let root = Field::generate(&schema, false).unwrap();
        let entry = |name: &str, value| Entry {
            field: field(&root, name).handle,
            value,
        };
        let a = || entry("a", Input::Text(String::new()));
        let b = || entry("b", Input::Null);
        let c = || entry("c", Input::Boolean(false));
        assert!(root.arguments(vec![]).is_ok());
        assert!(root.arguments(vec![a()]).is_ok());
        assert!(root.arguments(vec![b()]).is_ok());
        assert!(root.arguments(vec![b(), c()]).is_ok());
        assert_eq!(root.arguments(vec![a(), b()]).is_ok(), pair_allowed);
        assert!(matches!(
            root.arguments(vec![c(), b(), a()]),
            Err(Local::Input)
        ));
    }
}

#[test]
fn unsupported_root_exclusions_are_schema_errors() {
    let mut schema = json!({"type":"object","properties":{"a":{"type":"string"}}});
    for invalid in [
        json!({"required":["missing"]}),
        json!({"required":[]}),
        json!({"required":["a","a"]}),
        json!({"required":["a"],"extra":true}),
        json!({"required":"a"}),
        json!({"pattern":"x"}),
        json!(false),
    ] {
        schema["not"] = invalid;
        assert!(matches!(
            Field::generate(&schema, false),
            Err(Local::Schema)
        ));
    }
}

#[test]
fn branch_exclusions_must_name_declared_properties() {
    let mut schema = json!({
        "type":"object","properties":{"a":{"type":"string"},"b":{"type":"string"}},
        "oneOf":[{"required":["a"]},{"required":["b"],"not":{"required":["a"]}}]
    });
    let root = Field::generate(&schema, false).unwrap();
    assert!(matches!(&root.control, Control::Object(fields) if fields.len() == 2));
    for invalid in [
        json!({"required":["missing"]}),
        json!({"required":[]}),
        json!({"required":["a"],"extra":true}),
        json!({"pattern":"x"}),
    ] {
        schema["oneOf"][1]["not"] = invalid;
        assert!(Field::generate(&schema, false).is_err());
    }
}

#[test]
fn list_inspect() {
    let (s, w) = start();
    let list = s.form(&w, MAIN, Read::List).unwrap();
    assert!(
        s.prepare(
            &w,
            MAIN,
            command(&list, "kind", Input::Text("Unknown".into()))
        )
        .is_err()
    );
    let t = submit(&s, &w, empty(&list), Read::List);
    let value = success(&s, &w, t, Body::Generated(replies()["list"].clone()));
    assert_eq!(
        value["data"]["delays"][0]["subjects"],
        json!(["9007199254740993"])
    );
    assert_eq!(value["data"]["objects"][0]["id"], "9007199254740993");
    assert!(value["data"]["objects"][1]["selection"].is_null());
    let selected: Handle =
        serde_json::from_value(value["data"]["objects"][0]["selection"].clone()).unwrap();
    let inspect = s.form(&w, MAIN, Read::Inspect).unwrap();
    assert!(
        !serde_json::to_string(&inspect)
            .unwrap()
            .contains("expectedId")
    );
    let inspect_command = || command(&inspect, "object", Input::Selection(selected.clone()));
    assert!(
        s.prepare(
            &w,
            MAIN,
            command(&inspect, "object", Input::Text("work".into()))
        )
        .is_err()
    );
    let t = submit(&s, &w, inspect_command(), Read::Inspect);
    assert_eq!(
        success(&s, &w, t, Body::Generated(replies()["inspect"].clone())),
        expected()["inspection"]
    );
    for property in ["id", "revision"] {
        let mut changed = replies()["inspect"].clone();
        changed[property] = json!("replacement");
        let t = submit(&s, &w, inspect_command(), Read::Inspect);
        let v = deliver(
            &s,
            &w,
            t,
            Ok(Received {
                invocation: None,
                result: Ok(Body::Generated(changed)),
            }),
        );
        assert_eq!(v["outcome"]["result"]["rule"], "LIF-031");
    }
    let t = submit(&s, &w, empty(&list), Read::List);
    success(&s, &w, t, Body::Generated(replies()["list"].clone()));
    assert!(matches!(
        s.prepare(&w, MAIN, inspect_command()),
        Err(Local::Stale)
    ));
}

#[test]
fn typed_clients() {
    let (s, w) = start();
    let mut missing = Catalog::load().unwrap();
    missing.management.retain(|op| op != CLIENTS);
    assert!(matches!(
        s.prepare_from(&w, MAIN, Command::Clients, &missing),
        Err(Local::Route)
    ));
    let (ticket, Query::Clients(call)) = s.prepare(&w, MAIN, Command::Clients).unwrap() else {
        panic!()
    };
    assert_eq!(call.operation(), CLIENTS);
    let body = &exchanges()[3]["result"]["result"]["outputs"];
    let clients: ClientList = serde_json::from_value(body.clone()).unwrap();
    let r = receive(
        &authority().identity,
        reply(Observation::Succeeded(clients)),
        Body::Clients,
    );
    assert_eq!(
        deliver(&s, &w, ticket, r)["outcome"]["result"],
        expected()["clients"]
    );
    assert!(
        serde_json::from_value::<ClientList>(json!({"clients":[],"review":"PRIVATE"})).is_err()
    );
}

#[test]
fn package_reads() {
    let (s, w) = start();
    let list = s.form(&w, MAIN, Read::Issues).unwrap();
    let read = s.form(&w, MAIN, Read::Issue).unwrap();
    for n in [
        "0",
        "-1",
        "1.5",
        "9007199254740992",
        "1e500",
        "1.00000000000000001",
        "00",
        "null",
    ] {
        assert!(
            s.prepare(&w, MAIN, command(&list, "limit", Input::Number(n.into())))
                .is_err(),
            "{n}"
        );
    }
    for text in ["", "-bad", "a/b", "abc\n"] {
        assert!(
            s.prepare(&w, MAIN, command(&read, "issue", Input::Text(text.into())))
                .is_err()
        );
    }
    let t = submit(
        &s,
        &w,
        command(&list, "limit", Input::Number("1".into())),
        Read::Issues,
    );
    let mut fixture = replies()["issue"].clone();
    assert_eq!(
        success(&s, &w, t, Body::Generated(json!({"issues":[fixture]}))),
        expected()["issues"]
    );
    let t = submit(
        &s,
        &w,
        command(&read, "issue", Input::Text("REPORT-7".into())),
        Read::Issue,
    );
    fixture["comments"] = json!([]);
    fixture["answer"] = json!("PRIVATE");
    assert_eq!(
        success(&s, &w, t, Body::Generated(json!({"issue":fixture}))),
        expected()["issues"]
    );
}

#[test]
fn store_size() {
    let (s, w) = start();
    let form = s.form(&w, MAIN, Read::StoreSize).unwrap();
    let ticket = submit(&s, &w, empty(&form), Read::StoreSize);
    assert_eq!(
        success(&s, &w, ticket, Body::Generated(replies()["store"].clone())),
        expected()["store"]
    );
}

#[test]
fn inbox_detail() {
    let (s, w) = start();
    let (ticket, Query::Inbox) = s.prepare(&w, MAIN, Command::Inbox).unwrap() else {
        panic!()
    };
    let mut ids = exchanges()[0]["result"].clone();
    ids["actions"]
        .as_array_mut()
        .unwrap()
        .push(json!("action-b"));
    let actions = success(
        &s,
        &w,
        ticket,
        Body::Inbox(serde_json::from_value(ids).unwrap()),
    );
    assert_eq!(actions["data"].as_array().unwrap().len(), 2);
    let h: Handle = serde_json::from_value(actions["data"][1]["handle"].clone()).unwrap();
    let (ticket, Query::Detail(id)) = s.prepare(&w, MAIN, Command::Detail(h.clone())).unwrap()
    else {
        panic!()
    };
    assert_eq!(id.as_str(), "action-b");
    let mut detail = exchanges()[2]["result"].clone();
    detail["state"] = json!("awaiting-enrollment");
    detail["review"]["question"] = json!("PRIVATE");
    assert_eq!(
        success(
            &s,
            &w,
            ticket,
            Body::Detail(serde_json::from_value(detail).unwrap())
        ),
        expected()["detail"]
    );
    let (t, _) = s.prepare(&w, MAIN, Command::Inbox).unwrap();
    success(
        &s,
        &w,
        t,
        Body::Inbox(serde_json::from_value(json!({"actions":[]})).unwrap()),
    );
    assert!(matches!(
        s.prepare(&w, MAIN, Command::Detail(h)),
        Err(Local::Stale)
    ));
}

#[test]
fn filtered_records() {
    let (s, w) = start();
    assert!(matches!(
        s.prepare(&w, MAIN, Command::Records),
        Err(Local::Binding)
    ));
    let records = s.open(9, WindowKind::Records).unwrap();
    assert!(matches!(
        s.prepare(&records, 9, Command::Inbox),
        Err(Local::Binding)
    ));
    let (ticket, Query::Records(None)) = s.prepare(&records, 9, Command::Records).unwrap() else {
        panic!("the first page must start without a continuation")
    };
    let mut p = Partition::new(WindowKind::Records, Handle::fresh().unwrap());
    let mut data = exchanges()[9]["result"].clone();
    let row = &mut data["records"][0];
    row["data"]["outputs"] = json!({"value":"PRIVATE"});
    row["data"]["requestState"] = json!("PRIVATE");
    row["review"] = json!("PRIVATE");
    let page: Page = serde_json::from_value(data).unwrap();
    let projected = success(
        &s,
        &records,
        ticket,
        Body::Records(client::Filtered::Fixture(page, true)),
    );
    let next: Handle = serde_json::from_value(projected["data"]["next"].clone()).unwrap();
    assert!(matches!(
        s.prepare(&records, 9, Command::Next(next.clone())),
        Ok((_, Query::Records(Some(_))))
    ));
    assert!(matches!(
        s.prepare(&records, 9, Command::Next(next)),
        Err(Local::Stale)
    ));
    let first = &projected["data"]["records"][0];
    assert_eq!(first["requester"], "client");
    assert_eq!(first["effect"], "client-removed");
    assert_eq!(first["subjects"], json!(["interface-0001", "target-a"]));
    assert_eq!(first["attempt"], "1");
    for hidden in [
        "PRIVATE",
        "test-next-page",
        "keyId",
        "idempotencyKey",
        "outputs",
        "requestState",
    ] {
        assert!(!projected.to_string().contains(hidden));
    }
    let gap = serde_json::from_value(exchanges()[10]["result"].clone()).unwrap();
    let last = serde_json::from_value(exchanges()[11]["result"].clone()).unwrap();
    p.records(&gap, None);
    assert!(matches!(
        p.records(&last, None),
        View::Records {
            complete: false,
            ..
        }
    ));
    let mut fresh = Partition::new(WindowKind::Records, Handle::fresh().unwrap());
    assert!(matches!(
        fresh.records(&last, None),
        View::Records { complete: true, .. }
    ));
}

fn problem(value: &Value) -> Diagnostic {
    Diagnostic::project(
        value["status"].as_u64().unwrap() as u16,
        value["type"].as_str().unwrap(),
        value["title"].as_str().unwrap(),
        value["detail"].as_str().unwrap(),
        &value["diagnostic"],
        None,
    )
    .unwrap()
}

#[test]
fn outcomes() {
    let cases = problems();
    let oracle = expected();
    assert_eq!(
        cases.as_array().unwrap().len(),
        oracle["problems"].as_array().unwrap().len()
    );
    for (case, expected) in cases
        .as_array()
        .unwrap()
        .iter()
        .zip(oracle["problems"].as_array().unwrap())
    {
        let body = &case["response"]["body"];
        let d = problem(body);
        assert_eq!(d.detail, body["detail"]);
        let outcome = match (d.status, d.rule.as_str(), d.kind.as_str()) {
            (400, ..) => Outcome::Invalid(d),
            (401, "CLT-004", _) => Outcome::Frozen(d),
            (401, "CNF-006", _) => Outcome::Paused(d),
            (401, ..) => Outcome::Unauthenticated(d),
            (403, ..) => Outcome::Refused(d),
            (409, ..) => Outcome::Conflict(d),
            (502, _, "/problems/failed") => Outcome::Failed(d),
            (502, _, "/problems/unknown") => Outcome::Unknown(d),
            (503, ..) => Outcome::Unavailable(d),
            _ => panic!(),
        };
        let projected = serde_json::to_value(outcome).unwrap();
        assert_eq!(
            json!([
                projected["result"]["status"],
                projected["result"]["rule"],
                projected["state"]
            ]),
            *expected
        );
        let mut tainted = body.clone();
        tainted["diagnostic"]["message"]["text"] = json!("PRIVATE");
        tainted["detail"] = json!("PRIVATE");
        tainted["extensions"] = json!({"requestToken":"PRIVATE"});
        assert!(
            !serde_json::to_string(&problem(&tainted))
                .unwrap()
                .contains("PRIVATE")
        );
    }
    let (s, w) = start();
    let (t, _) = s.prepare(&w, MAIN, Command::Inbox).unwrap();
    let task: TaskId = "task-a".parse().unwrap();
    let accepted = receive(
        &authority().identity,
        reply(Observation::Accepted(Task::from(&task))),
        |_| unreachable!("a pending task has no result"),
    );
    assert_eq!(
        deliver(&s, &w, t, accepted)["outcome"],
        json!({"state":"accepted","result":{"taskId":"task-a"}})
    );
    let (t, _) = s.prepare(&w, MAIN, Command::Inbox).unwrap();
    assert_eq!(
        deliver(
            &s,
            &w,
            t,
            Err(Error::Unavailable { check: "PRIVATE" }.into())
        )["outcome"]["result"]["rule"],
        "IFC-061"
    );
    let mut switched = reply(Observation::Succeeded(json!({})));
    switched.interface = Some("other".parse().unwrap());
    assert!(matches!(
        receive(&authority().identity, switched, Body::Generated),
        Err(Local::Binding)
    ));
}

#[test]
fn denied_and_late() {
    for (i, wrap) in [
        (2, Outcome::Frozen as fn(Diagnostic) -> Outcome),
        (3, Outcome::Paused),
        (4, Outcome::Refused),
    ] {
        let (s, w) = start();
        let records = s.open(8, WindowKind::Records).unwrap();
        let (queued, _) = s.prepare(&records, 8, Command::Records).unwrap();
        let (t, _) = s.prepare(&w, MAIN, Command::Inbox).unwrap();
        let diagnostic = problem(&problems()[i]["response"]["body"]);
        let reply = deliver(
            &s,
            &w,
            t,
            Ok(Received {
                invocation: None,
                result: Err(wrap(diagnostic)),
            }),
        );
        assert_eq!(reply["needsChecking"], 0);
        assert!(s.open(9, WindowKind::Main).is_err());
        assert!(
            s.deliver(&records, 8, queued, Err(Local::Unavailable), |_| panic!(
                "late disclosure"
            ))
            .is_err()
        );
    }
    let (s, w) = start();
    let form = s.form(&w, MAIN, Read::List).unwrap();
    let t = submit(&s, &w, empty(&form), Read::List);
    let result = Received {
        invocation: None,
        result: Err(Outcome::Refused(problem(
            &problems()[6]["response"]["body"],
        ))),
    };
    let v = deliver(&s, &w, t, Ok(result));
    assert_eq!(v["outcome"]["result"]["rule"], "ACC-001");
    assert!(s.prepare(&w, MAIN, empty(&form)).is_err());
}

#[test]
fn loss() {
    let (s, w) = start();
    let f = s.form(&w, MAIN, Read::List).unwrap();
    let ticket = submit(&s, &w, empty(&f), Read::List);
    let loss = Error::Uncertain {
        repair: "PRIVATE",
        check: "PRIVATE",
        correlation: Some("PRIVATE".into()),
    };
    let v = deliver(&s, &w, ticket, Err(loss.into()));
    assert_eq!(v["needsChecking"], 1);
    let key: Handle = serde_json::from_value(v["check"].clone()).unwrap();
    let other = s.open(10, WindowKind::Main).unwrap();
    assert!(s.prepare(&other, 10, Command::Check(key.clone())).is_err());
    let (t, Query::Lookup(_)) = s.prepare(&w, MAIN, Command::Check(key.clone())).unwrap() else {
        panic!("no replay")
    };
    let v = deliver(&s, &w, t, Err(Local::Unavailable));
    assert_eq!(v["needsChecking"], 1);
    let (t, Query::Lookup(_)) = s.prepare(&w, MAIN, Command::Check(key.clone())).unwrap() else {
        panic!()
    };
    let mut body = exchanges()[3]["result"].clone();
    body["authority"]["operation"] = json!(Read::List.operation());
    body["result"]["outputs"] = json!({"code":"PRIVATE"});
    success(
        &s,
        &w,
        t,
        Body::Lookup(serde_json::from_value(body).unwrap()),
    );
    assert!(s.prepare(&w, MAIN, Command::Check(key)).is_err());
    let t = submit(&s, &w, empty(&f), Read::List);
    let malformed = Received {
        invocation: None,
        result: Ok(Body::Generated(
            json!({"objects":[],"requestToken":"PRIVATE"}),
        )),
    };
    let v = deliver(&s, &w, t, Ok(malformed));
    assert_eq!(v["needsChecking"], 1);
    let new = s.open(MAIN, WindowKind::Main).unwrap();
    let (t, _) = s.prepare(&new, MAIN, Command::Inbox).unwrap();
    assert_eq!(
        deliver(&s, &new, t, Err(Local::Unavailable))["needsChecking"],
        0
    );
}

#[test]
fn binding() {
    let (s, w) = start();
    let f = s.form(&w, MAIN, Read::List).unwrap();
    assert!(s.prepare(&w, MAIN + 1, empty(&f)).is_err());
    let (late, _) = s.prepare(&w, MAIN, Command::Inbox).unwrap();
    let (latest, _) = s.prepare(&w, MAIN, Command::Inbox).unwrap();
    assert!(
        s.deliver(&w, MAIN, late, Err(Local::Stale), |_| panic!())
            .is_err()
    );
    let new = s.open(MAIN, WindowKind::Main).unwrap();
    assert!(
        s.deliver(&w, MAIN, latest, Err(Local::Stale), |_| panic!())
            .is_err()
    );
    assert!(s.prepare(&new, MAIN, empty(&f)).is_err());
    for index in 0..3 {
        let a = authority();
        let mut identity = a.identity.clone();
        match index {
            0 => identity.admission.push('x'),
            1 => identity.installation.push('x'),
            _ => identity.interface.push('x'),
        }
        assert_eq!(a.check(&identity), Err(Local::Binding));
    }
    let (other, foreign) = start();
    assert!(other.prepare(&new, MAIN, Command::Inbox).is_err());
    assert!(other.prepare(&foreign, MAIN, empty(&f)).is_err());
    let (t, _) = s.prepare(&new, MAIN, Command::Inbox).unwrap();
    s.invalidate().unwrap();
    assert!(
        s.deliver(&new, MAIN, t, Err(Local::Stale), |_| panic!())
            .is_err()
    );
}

#[test]
fn wrong_routes() {
    for change in 0..8 {
        let mut a = authority();
        let mut extra = a.grants[2].clone();
        match change {
            0 => a.grants[2].open = false,
            1 => a.grants[2].consumer = "another".into(),
            2 => a.grants[2].operations = vec!["example.org/conduit/tracker#list-issues.v2".into()],
            3 => a.grants[2].target.revision = "old".into(),
            4 => a.grants[2].contracts_digest = None,
            5 => {
                extra.local = "another".into();
                extra.id = "other".into();
                a.grants.push(extra);
            }
            6 => a.grants[2].protocol = "filesystem".into(),
            _ => a.grants[2].local = "/client/export".into(),
        }
        let s = Session::synthetic(a).unwrap();
        let w = s.open(MAIN, WindowKind::Main).unwrap();
        assert!(s.form(&w, MAIN, Read::Issues).is_err());
    }
    let mut a = authority();
    a.grants[0].local = "other".into();
    assert!(
        a.route(Read::List.operation(), None, Catalog::pinned().unwrap())
            .is_err()
    );
}

#[test]
fn protected_and_reserved() {
    for key in [
        CLIENTS,
        "github.com/shrav-k/conduit/core#invite-client.v1",
        "/client/inbox",
        "/client/secret-read",
        "example.org/conduit/tracker#update-issue.v1",
        "github.com/shrav-k/conduit/core#get-secret.v1",
        "github.com/shrav-k/conduit/core#set-secret.v1",
        "github.com/shrav-k/conduit/core#install.v1",
        "example.org/conduit/agent#turn.v1",
        "example.org/conduit/agent-claude-code#set-guard.v1",
        "list.v1",
        "example.org/conduit/tracker#read-issue.v2",
    ] {
        assert_eq!(Read::from_operation(key), Err(Local::Withheld));
    }
    for key in [
        "changes",
        "effect",
        "startsModelWork",
        "destroysData",
        "reservedToRoot",
    ] {
        assert!(!ordinary(&json!({key:true})));
    }
    let descriptor = &Catalog::pinned().unwrap().reads[&Read::List].descriptor;
    for key in [
        "_meta",
        "requestToken",
        "Conduit-Route",
        "caller",
        "invocation",
        "filters",
        "outcome",
        "reason",
        "idempotencyKey",
    ] {
        assert!(
            descriptor
                .prepare(
                    "management",
                    &serde_json::to_vec(&json!({key:"PRIVATE"})).unwrap()
                )
                .is_err()
        );
    }
    let (s, w) = start();
    let form = s.form(&w, MAIN, Read::List).unwrap();
    let bad = Command::Submit {
        form: form.handle.clone(),
        entries: vec![Entry {
            field: 200,
            value: Input::Null,
        }],
    };
    assert!(matches!(s.prepare(&w, MAIN, bad), Err(Local::Input)));
    let duplicate = (0..2)
        .map(|_| Entry {
            field: field(&form.root, "kind").handle,
            value: Input::Text("Fleet".into()),
        })
        .collect();
    assert!(
        s.prepare(
            &w,
            MAIN,
            Command::Submit {
                form: form.handle,
                entries: duplicate
            }
        )
        .is_err()
    );
    for value in [
        json!({"submit":{"form":"unknown","entries":[],"route":"management"}}),
        json!({"challenge":"x"}),
        json!({"call":{"operation":"anything"}}),
        json!({"answer":"yes"}),
    ] {
        assert!(serde_json::from_value::<Command>(value).is_err());
    }
    let (ticket, _) = s.prepare(&w, MAIN, Command::Inbox).unwrap();
    let private = exchanges()[12]["result"].clone();
    let r = Received {
        invocation: None,
        result: Ok(Body::Generated(private)),
    };
    let v = deliver(&s, &w, ticket, Ok(r));
    assert_eq!(v["outcome"]["result"]["rule"], "IFC-062");
    assert!(!v.to_string().contains("synthetic-read"));
}

#[test]
fn references_and_template_bounds() {
    let mut index = Schemas::default();
    index.0.insert(
        "example.org/a#count.v1".into(),
        json!({
            "$defs":{"positive":{"type":"integer","minimum":1}},
            "$ref":"#/$defs/positive","maximum":20
        }),
    );
    let schema = json!({"type":"object","properties":{
        "limit":{"$ref":"#count.v1"},
        "other":{"$ref":"#/properties/limit"}
    },"required":["limit"],"additionalProperties":false});
    let template = json!({"limit":{"schema":{"$defs":{"cap":{"maximum":4}},"$ref":"#/$defs/cap"}}});
    let resolved = index
        .input("example.org/a", &schema, Some(("example.org/b", &template)))
        .unwrap();
    let fields = Field::generate(&resolved, false).unwrap();
    let limits = &field(&fields, "limit").limits;
    assert_eq!(limits[0].minimum, Some(1.0));
    assert_eq!(limits.last().unwrap().maximum, Some(4.0));
    let d = Descriptor::new(
        "example.org/a#count-items.v1",
        &resolved,
        &json!({"type":"object","properties":{"count":{"type":"integer"}},"required":["count"]}),
    )
    .unwrap();
    assert!(d.prepare("inventory", br#"{"limit":4,"other":15}"#).is_ok());
    for raw in [
        r#"{"limit":0}"#,
        r#"{"limit":5}"#,
        r#"{"limit":2,"extra":3}"#,
        r#"{"other":2}"#,
    ] {
        assert!(d.prepare("inventory", raw.as_bytes()).is_err());
    }
    assert!(index.bundle("example.org/b", &schema).is_err());
    for unsupported in [
        json!({"type":"object","properties":{"x":{"$ref":"#/$defs/missing"}}}),
        json!({"type":"object","properties":{"x":{"$ref":"#/properties/x"}}}),
        json!({"type":"object","properties":{"x":{}}}),
        json!({"type":"object","properties":{"x":{"oneOf":[{"type":"number"},{"type":"number"}]}}}),
        json!({"type":"object","if":{"required":["x"]}}),
    ] {
        assert!(Field::generate(&unsupported, false).is_err());
    }
    let mut too_deep = json!({"type":"integer"});
    for _ in 0..20 {
        too_deep = json!({"type":"array","items":too_deep});
    }
    assert!(Field::generate(&too_deep, false).is_err());
}

#[test]
fn null_arrays_and_exclusive_choices() {
    let schema = json!({
        "type":"object","properties":{
            "groups":{"type":"array","items":{"type":"array","items":{"type":["string","null"]}}},
            "query":{"type":"string"},
            "tag":{"type":["string","null"]}
        },
        "additionalProperties":false,"oneOf":[{"required":["groups"]},{"required":["query"]}]
    });
    let root = Field::generate(&schema, false).unwrap();
    assert_eq!(root.limits[0].exclusive_sets.as_ref().unwrap().len(), 2);
    let descriptor = Descriptor::new(
        "example.org/reports#find.v1",
        &schema,
        &json!({"type":"object","properties":{"found":{"type":"boolean"}},"required":["found"]}),
    )
    .unwrap();
    let entry = |name: &str, value| Entry {
        field: field(&root, name).handle,
        value,
    };
    let groups = || {
        entry(
            "groups",
            Input::Array(vec![Input::Array(vec![
                Input::Null,
                Input::Text("x".into()),
            ])]),
        )
    };
    let (omitted, _) = root.arguments(vec![groups()]).unwrap();
    let (explicit, _) = root
        .arguments(vec![groups(), entry("tag", Input::Null)])
        .unwrap();
    assert_eq!(omitted, json!({"groups":[[null,"x"]]}));
    assert_eq!(explicit, json!({"groups":[[null,"x"]],"tag":null}));
    for valid in [explicit, omitted] {
        assert!(
            descriptor
                .prepare("reports", &serde_json::to_vec(&valid).unwrap())
                .is_ok()
        );
    }
    assert!(root.arguments(vec![entry("query", Input::Null)]).is_err());
    assert!(
        root.arguments(vec![entry(
            "groups",
            Input::Array((0..1025).map(|_| Input::Null).collect())
        )])
        .is_err()
    );
    let (both, _) = root
        .arguments(vec![groups(), entry("query", Input::Text("y".into()))])
        .unwrap();
    assert!(
        descriptor
            .prepare("reports", &serde_json::to_vec(&both).unwrap())
            .is_err()
    );
    assert!(descriptor.prepare("reports", b"{}").is_err());
}

#[tokio::test]
async fn execute_once() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static SENDS: AtomicUsize = AtomicUsize::new(0);
    let s = Session::with_responder(authority(), |query| {
        SENDS.fetch_add(1, Ordering::Relaxed);
        match query {
            Query::Inbox => receive(
                &authority().identity,
                reply(Observation::Succeeded(
                    serde_json::from_value(exchanges()[0]["result"].clone()).unwrap(),
                )),
                Body::Inbox,
            ),
            Query::Generated(call) => {
                assert_eq!(call.operation(), Read::Issues.operation());
                receive(
                    &authority().identity,
                    reply(Observation::Succeeded(
                        json!({"issues":[replies()["issue"]]}),
                    )),
                    Body::Generated,
                )
            }
            _ => panic!("unexpected request"),
        }
    })
    .unwrap();
    let w = s.open(MAIN, WindowKind::Main).unwrap();
    let form = s.form(&w, MAIN, Read::Issues).unwrap();
    s.read(&w, MAIN, Command::Inbox, |report| {
        assert!(matches!(report.outcome, Outcome::Succeeded(View::Inbox(_))));
    })
    .await
    .unwrap();
    s.read(
        &w,
        MAIN,
        command(&form, "limit", Input::Number("2".into())),
        |report| {
            assert_eq!(
                serde_json::to_value(report).unwrap()["outcome"]["result"],
                expected()["issues"]
            );
        },
    )
    .await
    .unwrap();
    assert_eq!(
        s.read(&w, MAIN, empty(&form), |_| panic!()).await,
        Err(Local::Input)
    );
    assert_eq!(SENDS.load(Ordering::Relaxed), 2);
}

#[test]
fn late_freeze_cuts_all_readers() {
    let (s, w) = start();
    let other = s.open(8, WindowKind::Records).unwrap();
    let (old, _) = s.prepare(&w, MAIN, Command::Inbox).unwrap();
    let (fresh, _) = s.prepare(&w, MAIN, Command::Inbox).unwrap();
    let frozen = Received {
        invocation: None,
        result: Err(Outcome::Frozen(problem(&problems()[2]["response"]["body"]))),
    };
    assert_eq!(
        s.deliver(&w, MAIN, old, Ok(frozen), |_| panic!("obsolete callback")),
        Err(Local::Stale)
    );
    assert!(s.prepare(&other, 8, Command::Records).is_err());
    assert!(
        s.deliver(&w, MAIN, fresh, Err(Local::Unavailable), |_| panic!(
            "frozen"
        ))
        .is_err()
    );
}

#[test]
fn unread_and_replaced() {
    let (s, w) = start();
    let form = s.form(&w, MAIN, Read::List).unwrap();
    let ticket = submit(&s, &w, empty(&form), Read::List);
    let unread = Error::Unread { check: "PRIVATE" };
    let report = deliver(&s, &w, ticket, Err(unread.into()));
    assert_eq!(report["outcome"]["result"]["kind"], "unread");
    assert_eq!(report["needsChecking"], 0);
    assert!(report["check"].is_null());

    let (late, _) = s.prepare(&w, MAIN, Command::Inbox).unwrap();
    let (current, _) = s.prepare(&w, MAIN, Command::Inbox).unwrap();
    let replaced = Error::Replaced { check: "PRIVATE" };
    assert!(
        s.deliver(&w, MAIN, late, Err(replaced.into()), |_| panic!())
            .is_err()
    );
    assert!(
        s.deliver(&w, MAIN, current, Err(Local::Unread), |_| panic!())
            .is_err()
    );
    assert!(s.open(MAIN, WindowKind::Main).is_err());
}

#[test]
fn root_grants_are_independent_of_read_forms() {
    let op = "github.com/shrav-k/conduit/core#register.v1";
    let mut a = authority();
    let catalog = Catalog::pinned().unwrap();
    a.grants[0].operations.push(op.into());
    assert!(
        a.grant(op, Destination::Object(&a.management), catalog)
            .is_ok()
    );
    assert!(matches!(a.route(op, None, catalog), Err(Local::Withheld)));
    assert_eq!(Read::from_operation(op), Err(Local::Withheld));
    a.grants[0].open = false;
    assert!(matches!(
        a.grant(op, Destination::Object(&a.management), catalog),
        Err(Local::Route)
    ));
}

#[test]
fn decimal_controls_round_trip_before_preparation() {
    let schema = json!({"type":"object","properties":{"quantity":{"type":"number"}},"required":["quantity"],"additionalProperties":false});
    let root = Field::generate(&schema, false).unwrap();
    let descriptor = Descriptor::new(
        "example.org/reports#find.v1",
        &schema,
        &json!({"type":"object","properties":{"found":{"type":"boolean"}},"required":["found"]}),
    )
    .unwrap();
    let encode = |text: &str| {
        root.arguments(vec![Entry {
            field: field(&root, "quantity").handle,
            value: Input::Number(text.into()),
        }])
    };
    for text in [
        "1e-400",
        "-1e-400",
        "1.0000000000000001",
        "9007199254740990.9",
    ] {
        assert!(matches!(encode(text), Err(Local::Input)), "{text}");
    }
    for (text, number) in [
        ("0.1", 0.1),
        ("1.2500e+1", 12.5),
        ("-0.025", -0.025),
        ("0e-400", 0.0),
    ] {
        let (args, _) = encode(text).unwrap();
        assert_eq!(args["quantity"].as_f64(), Some(number));
        assert!(
            descriptor
                .prepare("reports", &serde_json::to_vec(&args).unwrap())
                .is_ok()
        );
    }
}

#[test]
fn filtered_record_effect_matches_the_declared_operation() {
    let mut data = exchanges()[9]["result"].clone();
    let effect = "Ends this admission and any separately authorized revocation together.";
    let project = |data: &Value| {
        let page: Page = serde_json::from_value(data.clone()).unwrap();
        let mut partition = Partition::new(WindowKind::Records, Handle::fresh().unwrap());
        serde_json::to_value(partition.records(&page, None)).unwrap()["data"]["records"][0].clone()
    };
    data["records"][0]["data"]["effect"] = json!(effect);
    assert_eq!(project(&data)["effect"], effect);
    data["records"][0]["data"]["operation"] = json!(Read::List.operation());
    assert_ne!(project(&data)["effect"], effect);
    for private in ["PRIVATE extension.", "private-extension", "<b>PRIVATE</b>"] {
        data["records"][0]["data"]["effect"] = json!(private);
        assert!(!project(&data).to_string().contains(private));
    }
}
