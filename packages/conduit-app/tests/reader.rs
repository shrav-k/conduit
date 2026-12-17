//! Compile the exact reader modules as a test target to enable their cfg(test)
//! transport. The release library exposes neither that constructor nor a provider.
// Test the private response decoder in the same crate as its Reply types.
extern crate client_vectors as conduit_client;

#[path = "../src/catalog.rs"]
mod catalog;
#[path = "../src/client.rs"]
mod client;
#[path = "../src/forms.rs"]
mod forms;
#[path = "../src/identity.rs"]
mod identity;
#[path = "../src/results.rs"]
mod results;
#[path = "../src/views.rs"]
mod views;
pub use catalog::Read;
pub use client::{Command, Session};
pub use forms::{Control, Entry, Field, Form, Input, Limits};
pub use identity::{Authority, Grant, Handle, Identity, Target, Window, WindowKind};
pub use results::{Diagnostic, Local, Outcome, Report};
pub use views::*;

#[path = "../src/binding.rs"]
mod binding;
#[path = "../src/commands.rs"]
mod commands;

use binding::{
    Bridge,
    Caller::{self, Main, Records},
    Reader,
};
use client::{Body, Query};
use results::Received;
use serde_json::{Value, json};

fn authority() -> Authority {
    let target = |kind: &str, name: &str, id: &str| Target {
        kind: kind.into(),
        name: name.into(),
        id: id.into(),
        revision: "r2".into(),
    };
    let root = target("Interface", "root", "actor");
    let management = target("Resource", "management", "catalog");
    let store = target("Resource", "store", "store");
    let tracker = target("Resource", "issues", "tracker");
    let grant = |route: &str, t: &Target, reads: &[Read]| Grant {
        id: format!("grant-{route}"),
        local: route.into(),
        consumer: root.id.clone(),
        target: t.clone(),
        open: true,
        protocol: "mcp".into(),
        operations: reads.iter().map(|r| r.operation().into()).collect(),
        contracts_digest: (route == "reports")
            .then(|| catalog::Catalog::pinned().unwrap().tracker_digest.clone()),
    };
    Authority {
        identity: Identity {
            installation: "test".into(),
            admission: "reader".into(),
            interface: root.id.clone(),
        },
        objects: vec![
            root.clone(),
            management.clone(),
            store.clone(),
            tracker.clone(),
            target("Fleet", "work", "9007199254740993"),
        ],
        grants: vec![
            grant("management", &management, &[Read::List, Read::Inspect]),
            grant("reports", &tracker, &[Read::Issue, Read::Issues]),
            grant("meter", &store, &[Read::StoreSize]),
        ],
        root,
        management,
        store: Some(store),
    }
}

fn answer(q: Query) -> Result<Received<Body>, Local> {
    let samples: Value = serde_json::from_str(include_str!("fixtures/replies.json")).unwrap();
    let result = match q {
        Query::Inbox => {
            Body::Inbox(serde_json::from_value(json!({"actions":["pending","pending"]})).unwrap())
        }
        Query::Generated(call) => {
            let mut issue = samples["issue"].clone();
            Body::Generated(match Read::from_operation(call.operation()).unwrap() {
                Read::List => samples["list"].clone(),
                Read::Inspect => samples["inspect"].clone(),
                Read::StoreSize => samples["store"].clone(),
                Read::Issues => json!({"issues":[issue]}),
                Read::Issue => {
                    issue["comments"] = json!([]);
                    issue["answer"] = Value::Null;
                    json!({"issue":issue})
                }
            })
        }
        Query::Records(None) => return Err(Local::Unavailable),
        _ => panic!("unexpected request"),
    };
    Ok(Received {
        invocation: Some("invocation".into()),
        result: Ok(result),
    })
}
fn bridge() -> Bridge {
    Bridge::bound(
        Reader::new(
            Session::with_responder(authority(), answer).unwrap(),
            authority().identity,
        )
        .unwrap(),
    )
}
async fn send(b: &Bridge, caller: Caller, name: &str, body: Value) -> Result<Value, Local> {
    let mut value = None;
    let result = b
        .dispatch(caller, name, body, || Ok(()), |v| value = Some(v))
        .await;
    if result.is_err() {
        assert!(value.is_none(), "a refused call delivered a result")
    }
    result?;
    let value = value.unwrap();
    assert!(!value.to_string().contains("PRIVATE"));
    Ok(value)
}
async fn dashboard(b: &Bridge) -> Value {
    send(b, Main, "refresh", json!({})).await.unwrap()
}
fn form(page: &Value, name: &str) -> Value {
    page["forms"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["read"] == name)
        .unwrap()
        .clone()
}
fn submission(page: &Value, name: &str, entries: Value) -> Value {
    json!({"generation":page["generation"],"form":form(page,name)["handle"],"entries":entries})
}

#[tokio::test]
async fn five_ordinary_reads_and_fresh_bindings() {
    let b = bridge();
    let page = dashboard(&b).await;
    assert_eq!(
        page["report"]["outcome"]["result"]["data"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let mut selection = Value::Null;
    for (name, view) in [
        ("list", "objects"),
        ("inspect", "inspection"),
        ("issues", "issues"),
        ("issue", "issues"),
        ("store-size", "store"),
    ] {
        let root = form(&page, name);
        let fields = root["root"]["control"]["object"].as_array().unwrap();
        let entries = match name {
            "issues" => json!([{"field":fields[0]["handle"],"value":{"number":"1"}}]),
            "inspect" => json!([{"field":fields[0]["handle"],"value":{"selection":selection}}]),
            "issue" => json!([{"field":fields[0]["handle"],"value":{"text":"REPORT-7"}}]),
            _ => json!([]),
        };
        let reply = send(&b, Main, "submit_read", submission(&page, name, entries))
            .await
            .unwrap();
        let projected = &reply["report"]["outcome"]["result"];
        assert_eq!(projected["view"], view, "{reply}");
        if name == "list" {
            selection = projected["data"]["objects"][0]["selection"].clone();
            assert_eq!(projected["data"]["objects"][0]["id"], "9007199254740993");
        }
    }
    let fresh = dashboard(&b).await;
    let selector = &form(&fresh, "inspect")["root"]["control"]["object"][0]["handle"];
    let old_selection = submission(
        &fresh,
        "inspect",
        json!([{"field":selector,"value":{"selection":selection}}]),
    );
    assert_eq!(
        send(&b, Main, "submit_read", old_selection).await,
        Err(Local::Stale)
    );
    let mut old = submission(&page, "issue", json!([]));
    assert_eq!(
        send(&b, Main, "submit_read", old.clone()).await,
        Err(Local::Stale)
    );
    old["generation"] = fresh["generation"].clone();
    assert_eq!(send(&b, Main, "submit_read", old).await, Err(Local::Stale));
}

#[tokio::test]
async fn only_bound_edits_and_actual_windows() {
    assert!(Caller::from_labels("records", "main").is_err());
    assert!(Caller::from_labels("main-2", "main-2").is_err());
    assert!(matches!(Caller::from_labels("main", "main"), Ok(Main)));
    let b = bridge();
    let page = dashboard(&b).await;
    for name in commands::COMMANDS {
        let wrong = if *name == "records_page" {
            Main
        } else {
            Records
        };
        assert_eq!(send(&b, wrong, name, json!({})).await, Err(Local::Binding));
    }
    for name in [
        "review",
        "write",
        "answer",
        "sign",
        "plugin:opener|open_url",
    ] {
        assert_eq!(send(&b, Main, name, json!({})).await, Err(Local::Binding));
    }
    let valid = submission(&page, "list", json!([]));
    for key in [
        "route",
        "operation",
        "actor",
        "metadata",
        "terms",
        "expectedId",
        "class",
        "expiry",
        "grant",
        "answer",
    ] {
        let mut attack = valid.clone();
        attack[key] = json!("forged");
        assert_eq!(
            send(&b, Main, "submit_read", attack).await,
            Err(Local::Input)
        );
    }
    for entries in [
        json!([{"field":999,"value":{"text":"Fleet"}}]),
        json!([{"field":1,"value":{"text":"Fleet"},"route":"elsewhere"}]),
        json!([{"field":1,"value":{"text":"Fleet","route":"elsewhere"}}]),
        json!([{"field":1,"value":{"text":"Fleet"}},{"field":1,"value":{"text":"Agent"}}]),
    ] {
        assert!(
            send(&b, Main, "submit_read", submission(&page, "list", entries))
                .await
                .is_err()
        );
    }
    assert!(
        send(
            &b,
            Main,
            "select_entry",
            json!({"generation":page["generation"],"entry":{"action":"pending"}})
        )
        .await
        .is_err()
    );
    let result = send(&b, Main, "submit_read", valid).await.unwrap();
    let open = json!({"generation":page["generation"],"reference":result["reference"]});
    assert!(send(&b, Records, "records_page", json!({})).await.is_err());
    assert!(
        send(
            &b,
            Main,
            "open_records",
            json!({"generation":page["generation"],"reference":"other"})
        )
        .await
        .is_err()
    );
    send(&b, Main, "open_records", open).await.unwrap();
    assert!(
        send(&b, Records, "records_page", json!({"scope":"full"}))
            .await
            .is_err()
    );
    let first = send(&b, Records, "records_page", json!({})).await.unwrap();
    assert_eq!(
        first["report"]["outcome"]["result"]["kind"],
        "local-unavailable"
    );
    assert!(send(&b, Records, "records_page", json!({})).await.is_err());
    assert!(
        send(
            &b,
            Records,
            "records_page",
            json!({"generation":first["generation"],"next":"unlisted"})
        )
        .await
        .is_err()
    );
    b.reader.as_ref().unwrap().close_records().unwrap();
    assert!(send(&b, Records, "records_page", json!({})).await.is_err());
}

#[tokio::test]
async fn no_delivery_after_cut_or_actor_change() {
    for key in ["installation", "client", "interface"] {
        let mut id = authority().identity;
        match key {
            "installation" => id.installation.clear(),
            "client" => id.admission.clear(),
            _ => id.interface.clear(),
        }
        assert!(matches!(
            Reader::new(Session::with_responder(authority(), answer).unwrap(), id),
            Err(Local::Binding)
        ));
    }
    let b = bridge();
    let page = dashboard(&b).await;
    b.reader.as_ref().unwrap().invalidate().unwrap();
    assert!(!b.reader.as_ref().unwrap().active());
    assert_eq!(
        send(
            &b,
            Main,
            "submit_read",
            submission(&page, "list", json!([]))
        )
        .await,
        Err(Local::Binding)
    );
    let s = Session::synthetic(authority()).unwrap();
    let w = s.open(1, WindowKind::Main).unwrap();
    let (late, q) = s.prepare(&w, 1, Command::Inbox).unwrap();
    s.invalidate().unwrap();
    assert_eq!(
        s.deliver(&w, 1, late, answer(q), |_| panic!("late result")),
        Err(Local::Binding)
    );
    assert_eq!(
        send(&Bridge::default(), Main, "refresh", json!({})).await,
        Err(Local::Unavailable)
    );
}

async fn controls() -> String {
    let mut page = dashboard(&bridge()).await;
    let forms = page["forms"].as_array_mut().unwrap();
    for f in forms.iter_mut() {
        f["handle"] = f["read"].clone();
    }
    format!("{}\n", serde_json::to_string_pretty(forms).unwrap())
}
#[tokio::test]
async fn ui_uses_reader_descriptions() {
    assert_eq!(
        std::fs::read_to_string("ui/tests/forms.json").unwrap(),
        controls().await
    );
}
#[tokio::test]
#[ignore = "explicit regeneration"]
async fn regenerate() {
    std::fs::write("ui/tests/forms.json", controls().await).unwrap();
}

#[test]
fn bound_records_suppress_other_invocations_and_gap_ids() {
    let row = |id: &str| Record {
        source: "public".into(),
        id: id.into(),
        time: "2031-01-01T01:00:00Z".into(),
        invocation: Some(id.into()),
        attempt: None,
        interface: None,
        requester: None,
        approver: None,
        rule: None,
        outcome: None,
        reason: None,
    };
    let report = Report {
        actor: authority().identity,
        invocation: None,
        check: None,
        needs_checking: 0,
        outcome: Outcome::Succeeded(View::Records {
            records: vec![row("match"), row("PRIVATE")],
            gaps: vec![Gap {
                source: "unrelated".into(),
                ids: vec!["PRIVATE".into()],
                cause: "missing".into(),
            }],
            complete: false,
            next: Some(Handle::fresh().unwrap()),
        }),
    };
    let scoped = binding::records_projection("generation", Some("match"), &report).unwrap();
    assert!(!scoped.to_string().contains("PRIVATE"));
    let data = &scoped["report"]["outcome"]["result"]["data"];
    assert_eq!(data["records"][0]["id"], "match");
    assert_eq!(data["complete"], false);
    assert!(data["next"].is_string());
    let all = binding::records_projection("generation", None, &report).unwrap();
    assert_eq!(
        all["report"]["outcome"]["result"]["data"]["records"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
}

#[tokio::test]
async fn missing_and_ambiguous_grants_withhold_controls() {
    let mut a = authority();
    a.grants.push(a.grants[1].clone());
    a.grants[2].open = false;
    let b = Bridge::bound(
        Reader::new(
            Session::with_responder(a, answer).unwrap(),
            authority().identity,
        )
        .unwrap(),
    );
    let page = dashboard(&b).await;
    assert_eq!(page["forms"].as_array().unwrap().len(), 2);
    assert_eq!(page["missing"].as_array().unwrap().len(), 3);
    for item in page["missing"].as_array().unwrap() {
        assert_eq!(item["reason"]["rule"], "IFC-064");
    }
}

#[tokio::test]
async fn replacement_invalidates_the_bridge() {
    let s = Session::with_responder(authority(), |_| Err(Local::Replaced)).unwrap();
    let b = Bridge::bound(Reader::new(s, authority().identity).unwrap());
    let page = send(&b, Main, "refresh", json!({})).await.unwrap();
    assert_eq!(page["report"]["outcome"]["result"]["kind"], "replaced");
    assert_eq!(page["forms"], json!([]));
    assert!(!b.reader.as_ref().unwrap().active());
    assert_eq!(
        send(&b, Main, "refresh", json!({})).await,
        Err(Local::Binding)
    );
}

#[tokio::test]
async fn late_socket_change_after_records_closed_cuts_main() {
    use std::sync::OnceLock;
    static BRIDGE: OnceLock<Bridge> = OnceLock::new();
    let session = Session::with_responder(authority(), |query| {
        if matches!(query, Query::Records(None)) {
            // The host closed this window while the export was in flight.
            BRIDGE
                .get()
                .unwrap()
                .reader
                .as_ref()
                .unwrap()
                .close_records()
                .unwrap();
            return Err(Local::Replaced);
        }
        answer(query)
    })
    .unwrap();
    let bridge =
        BRIDGE.get_or_init(|| Bridge::bound(Reader::new(session, authority().identity).unwrap()));
    let page = dashboard(bridge).await;
    let list = send(
        bridge,
        Main,
        "submit_read",
        submission(&page, "list", json!([])),
    )
    .await
    .unwrap();
    let open = json!({"generation": page["generation"], "reference": list["reference"]});
    send(bridge, Main, "open_records", open).await.unwrap();
    assert!(
        send(bridge, Records, "records_page", json!({}))
            .await
            .is_err()
    );
    assert!(!bridge.reader.as_ref().unwrap().active());
    assert_eq!(
        send(bridge, Main, "refresh", json!({})).await,
        Err(Local::Binding)
    );
}

#[tokio::test]
async fn mismatched_selection_sends_nothing() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static SENDS: AtomicUsize = AtomicUsize::new(0);
    let mut counts = Vec::new();
    for field in ["installation", "admission", "interface"] {
        let session = Session::with_responder(authority(), |q| {
            SENDS.fetch_add(1, Ordering::Relaxed);
            answer(q)
        })
        .unwrap();
        let mut selected = authority().identity;
        match field {
            "installation" => selected.installation = "other".into(),
            "admission" => selected.admission = "other".into(),
            _ => selected.interface = "other".into(),
        }
        let result = match Reader::new(session, selected) {
            Ok(reader) => send(&Bridge::bound(reader), Main, "refresh", json!({})).await,
            Err(reason) => Err(reason),
        };
        assert_eq!(result, Err(Local::Binding));
        counts.push(SENDS.swap(0, Ordering::Relaxed));
    }
    assert_eq!(counts, [0, 0, 0]);
}

#[tokio::test]
async fn unread_refresh_retires_action_handles() {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    static SEEN: AtomicBool = AtomicBool::new(false);
    static DETAILS: AtomicUsize = AtomicUsize::new(0);
    let session = Session::with_responder(authority(), |q| match q {
        Query::Inbox if SEEN.swap(true, Ordering::Relaxed) => Err(Local::Unread),
        Query::Detail(_) => {
            DETAILS.fetch_add(1, Ordering::Relaxed);
            let examples: Value = serde_json::from_str(include_str!(
                "../../../conduitd/vectors/client/exchanges.json"
            ))
            .unwrap();
            let mut d = examples[2]["result"].clone();
            d["id"] = json!("pending");
            d["review"]["question"] = json!("PRIVATE");
            Ok(Received {
                invocation: None,
                result: Ok(Body::Detail(serde_json::from_value(d).unwrap())),
            })
        }
        q => answer(q),
    })
    .unwrap();
    let b = Bridge::bound(Reader::new(session, authority().identity).unwrap());
    let first = dashboard(&b).await;
    let next = dashboard(&b).await;
    assert_ne!(first["generation"], next["generation"]);
    assert_eq!(next["report"]["outcome"]["result"]["kind"], "unread");
    let old = &first["report"]["outcome"]["result"]["data"][0]["handle"];
    assert!(old.is_string());
    let body = json!({"generation":next["generation"],"entry":{"action":old}});
    let result = send(&b, Main, "select_entry", body).await;
    assert_eq!(DETAILS.load(Ordering::Relaxed), 0);
    assert_eq!(result, Err(Local::Stale));
}

#[test]
fn decoded_problems_without_an_interface_echo() {
    let rows: Value = serde_json::from_str(include_str!(
        "../../../conduitd/vectors/client/problems.json"
    ))
    .unwrap();
    let oracle: Value = serde_json::from_str(include_str!("fixtures/expected.json")).unwrap();
    let mut observed = Vec::new();
    let mut expected = Vec::new();
    for (i, case) in rows.as_array().unwrap().iter().enumerate() {
        let response = &case["response"];
        if response["headers"].get("Conduit-Interface").is_some() {
            continue;
        }
        let reply = conduit_client::decode_problem(response).unwrap();
        assert!(reply.interface.is_none());
        let s = Session::synthetic(authority()).unwrap();
        let w = s.open(1, WindowKind::Main).unwrap();
        let (ticket, _) = s.prepare(&w, 1, Command::Inbox).unwrap();
        let received = results::receive(&authority().identity, reply, Body::Generated);
        let mut page = Value::Null;
        s.deliver(&w, 1, ticket, received, |report| {
            page = serde_json::to_value(report).unwrap()
        })
        .unwrap();
        let o = &page["outcome"];
        let r = &o["result"];
        observed.push(json!([
            case["name"],
            [r["status"], r["rule"], o["state"]],
            r["detail"],
            s.active()
        ]));
        expected.push(json!([
            case["name"],
            oracle["problems"][i],
            response["body"]["detail"],
            response["status"] != 401
        ]));
    }
    assert_eq!(observed.len(), 5);
    assert_eq!(observed, expected);
}

#[test]
fn conflicting_echoes_and_success_without_an_echo_are_rejected() {
    let rows: Value = serde_json::from_str(include_str!(
        "../../../conduitd/vectors/client/problems.json"
    ))
    .unwrap();
    for case in rows.as_array().unwrap() {
        let response = &case["response"];
        let mut missing = conduit_client::decode_problem(response).unwrap();
        if missing.interface.take().is_some() {
            assert!(matches!(
                results::receive(&authority().identity, missing, Body::Generated),
                Err(Local::Binding)
            ));
        }
        let mut conflict = conduit_client::decode_problem(response).unwrap();
        conflict.interface = Some("other".parse().unwrap());
        assert!(matches!(
            results::receive(&authority().identity, conflict, Body::Generated),
            Err(Local::Binding)
        ));
    }
    let mut success = conduit_client::decode_problem(&rows[0]["response"]).unwrap();
    success.observation = conduit_client::Observation::Succeeded(Value::Null);
    assert!(matches!(
        results::receive(&authority().identity, success, Body::Generated),
        Err(Local::Binding)
    ));
}

#[test]
fn discarded_reply_keeps_rule_and_recovery() {
    use conduit_client::Error;
    let mut actual = Vec::new();
    for read in [None, Some(Read::List)] {
        let s = Session::synthetic(authority()).unwrap();
        let w = s.open(1, WindowKind::Main).unwrap();
        let cmd = if let Some(read) = read {
            let form = s.form(&w, 1, read).unwrap();
            Command::Submit {
                form: form.handle,
                entries: vec![],
            }
        } else {
            Command::Inbox
        };
        let (ticket, query) = s.prepare(&w, 1, cmd).unwrap();
        let error = match query {
            Query::Inbox => conduit_client::inbox_mismatch(),
            Query::Generated(call) => conduit_client::operation_mismatch(&call),
            _ => panic!("unexpected query"),
        };
        let private = match &error {
            Error::Unread { .. } => None,
            Error::Uncertain {
                repair,
                correlation: Some(id),
                ..
            } => Some((*repair, id.clone())),
            _ => panic!("unexpected transport error"),
        };
        let mut page = Value::Null;
        s.deliver(&w, 1, ticket, Err(error.into()), |report| {
            page = serde_json::to_value(report).unwrap()
        })
        .unwrap();
        assert!(!page.to_string().contains("PRIVATE"));
        assert!(!page.to_string().contains("IFC-080"));
        if let Some((repair, correlation)) = private {
            let display = page.to_string();
            assert!(!display.contains(repair));
            assert!(!display.contains(&correlation));
        }
        let reason = &page["outcome"]["result"];
        actual.push(json!([
            reason["kind"],
            reason["rule"],
            page["needsChecking"],
            page["check"].is_string()
        ]));
        if page["check"].is_string() {
            let handle = serde_json::from_value(page["check"].clone()).unwrap();
            let (refresh, _) = s.prepare(&w, 1, Command::Inbox).unwrap();
            s.deliver(&w, 1, refresh, Err(Local::Unread), |report| {
                assert_eq!(report.needs_checking, 1)
            })
            .unwrap();
            assert!(matches!(
                s.prepare(&w, 1, Command::Check(handle)),
                Ok((_, Query::Lookup(_)))
            ));
        }
    }
    assert_eq!(
        actual,
        [
            json!(["unread", "IFC-062", 0, false]),
            json!(["uncertain", "IFC-062", 1, true])
        ]
    );
}
