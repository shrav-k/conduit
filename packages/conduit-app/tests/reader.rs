//! Compile the exact reader modules as a test target to enable their cfg(test)
//! transport. The release library exposes neither that constructor nor a provider.
// Test the private response decoder in the same crate as its Reply types.
extern crate client_vectors as conduit_client;

#[path = "../src/catalog.rs"]
mod catalog;
#[path = "../src/client.rs"]
mod client;
#[path = "../src/facts.rs"]
mod facts;
#[path = "../src/forms.rs"]
mod forms;
#[path = "../src/identity.rs"]
mod identity;
#[path = "../src/installed.rs"]
mod installed;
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
        kind: "test".into(),
        operation: None,
        serving: None,
        caller: None,
        fleet: None,
        target: None,
        subject: None,
        subjects: vec![],
        action: None,
        effect: None,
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

fn live_authority() -> Authority {
    let mut a = authority();
    a.grants[0].operations.push(client::CLIENTS.into());
    a
}

fn snapshot_reply(q: Query) -> Result<Received<Body>, Local> {
    let exchanges: Value = serde_json::from_str(include_str!(
        "../../../conduitd/vectors/client/exchanges.json"
    ))
    .unwrap();
    let result = match q {
        Query::Clients(call) => {
            assert_eq!(call.operation(), client::CLIENTS);
            let mut clients = exchanges[3]["result"]["result"]["outputs"].clone();
            clients["clients"][0]["id"] = json!("reader");
            Body::Clients(serde_json::from_value(clients).unwrap())
        }
        Query::Detail(id) => {
            let mut detail = exchanges[2]["result"].clone();
            detail["id"] = json!(id.as_str());
            detail["review"]["question"] = json!("PRIVATE");
            Body::Detail(serde_json::from_value(detail).unwrap())
        }
        q => return answer(q),
    };
    Ok(Received {
        invocation: None,
        result: Ok(result),
    })
}

fn live_bridge(responder: fn(Query) -> Result<Received<Body>, Local>) -> Bridge {
    let session = Session::with_responder(live_authority(), responder).unwrap();
    Bridge::bound(Reader::new(session, authority().identity).unwrap())
}

#[tokio::test]
async fn bounded_dashboard_and_refreshed_selections() {
    let b = live_bridge(snapshot_reply);
    let request = json!({"snapshot":true});
    let first = send(&b, Main, "refresh", request.clone()).await.unwrap();
    let data = &first["snapshot"];
    assert_eq!(data["inspected"], true);
    let reports = &data["reports"];
    let names: Vec<_> = reports
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["outcome"]["result"]["view"].as_str())
        .collect();
    assert_eq!(
        names,
        [
            Some("objects"),
            Some("clients"),
            Some("detail"),
            Some("inspection"),
            None
        ]
    );
    assert_eq!(reports[4]["outcome"]["result"]["rule"], "IFC-061");
    assert_eq!(
        reports[1]["outcome"]["result"]["data"][0]["device"],
        "device-p256"
    );
    assert!(data["reference"].is_string());
    let next = send(&b, Main, "refresh", request).await.unwrap();
    let old = &reports[0]["outcome"]["result"]["data"]["objects"][0]["selection"];
    let stale = submission(
        &next,
        "inspect",
        json!([{"field":2,"value":{"selection":old}}]),
    );
    assert_eq!(
        send(&b, Main, "submit_read", stale).await,
        Err(Local::Stale)
    );
    assert_eq!(
        send(
            &b,
            Main,
            "open_records",
            json!({"generation":next["generation"],"reference":data["reference"]})
        )
        .await,
        Err(Local::Stale)
    );
    for bad in [
        json!({"snapshot":true,"scope":"full"}),
        json!({"snapshot":true,"route":"other"}),
    ] {
        assert_eq!(send(&b, Main, "refresh", bad).await, Err(Local::Input));
    }
}

#[tokio::test]
async fn access_loss_discards_the_whole_snapshot() {
    for responder in [
        |q| {
            if matches!(q, Query::Records(_)) {
                Err(Local::Binding)
            } else {
                snapshot_reply(q)
            }
        },
        |q| {
            if matches!(q, Query::Detail(_)) {
                Err(Local::Replaced)
            } else {
                snapshot_reply(q)
            }
        },
    ] {
        let b = live_bridge(responder);
        let out = send(&b, Main, "refresh", json!({"snapshot":true}))
            .await
            .unwrap();
        assert!(out["snapshot"].is_null());
        assert_eq!(out["forms"], json!([]));
        assert!(!out.to_string().contains("pending"));
        assert!(!b.reader.unwrap().active());
    }
}

#[tokio::test]
async fn client_status_must_identify_one_active_reader() {
    for responder in [
        |q| {
            if matches!(q, Query::Clients(_)) {
                client_status("other", json!(["active"]))
            } else {
                snapshot_reply(q)
            }
        },
        |q| {
            if matches!(q, Query::Clients(_)) {
                client_status("reader", json!([]))
            } else {
                snapshot_reply(q)
            }
        },
        |q| {
            if matches!(q, Query::Clients(_)) {
                client_status("reader", json!(["active", "active"]))
            } else {
                snapshot_reply(q)
            }
        },
        |q| {
            if matches!(q, Query::Clients(_)) {
                client_status("reader", json!(["frozen"]))
            } else {
                snapshot_reply(q)
            }
        },
    ] {
        let b = live_bridge(responder);
        let out = send(&b, Main, "refresh", json!({"snapshot":true}))
            .await
            .unwrap();
        assert_eq!(out["report"]["outcome"]["result"]["rule"], "IFC-062");
        assert!(!b.reader.unwrap().active());
    }
}

fn client_status(id: &str, states: Value) -> Result<Received<Body>, Local> {
    let clients = states
        .as_array()
        .unwrap()
        .iter()
        .map(|state| {
            json!({
                "id":id,"name":"app","deviceKind":"device-p256","state":state,"lastUse":null
            })
        })
        .collect::<Vec<_>>();
    let body = Body::Clients(serde_json::from_value(json!({"clients":clients})).unwrap());
    Ok(Received {
        invocation: None,
        result: Ok(body),
    })
}

#[test]
fn installed_inventory_requires_live_exact_root_grants() {
    let actor = authority().identity;
    let list = json!({"objects":[
        {"kind":"Interface","name":"root","template":false,"id":"actor","revision":"r2"},
        {"kind":"Resource","name":"management","template":false,"id":"catalog","revision":"r2"}
    ]});
    let inspect = json!({"id":"actor","revision":"r2","inventory":{"consumes":[{
        "conduit":{"kind":"Conduit","id":"grant","name":"control"},
        "target":{"kind":"Resource","name":"management","id":"catalog"},
        "consumer":{"kind":"Interface","name":"root","id":"actor"},
        "localName":"management","state":"ready","protocol":"mcp",
        "operations":[Read::List.operation(),Read::Inspect.operation(),client::CLIENTS]}]}});
    let bind = |list: &Value, details: &Value| {
        let objects = installed::listed(list, &actor)?;
        installed::inventory(actor.clone(), objects, details)
    };
    assert!(bind(&list, &inspect).is_ok());
    for (field, wrong) in [
        ("/id", "other"),
        ("/revision", "r1"),
        ("/inventory/consumes/0/consumer/id", "other"),
        ("/inventory/consumes/0/consumer/kind", "Agent"),
        ("/inventory/consumes/0/target/id", "other"),
        ("/inventory/consumes/0/target/name", "other"),
        ("/inventory/consumes/0/target/kind", "Machine"),
        ("/inventory/consumes/0/localName", "other"),
        ("/inventory/consumes/0/state", "registered"),
        ("/inventory/consumes/0/protocol", "http"),
        ("/inventory/consumes/0/operations/0", "other"),
    ] {
        let mut changed = inspect.clone();
        *changed.pointer_mut(field).unwrap() = json!(wrong);
        assert!(bind(&list, &changed).is_err(), "{field}");
    }
    let mut wrong = list.clone();
    wrong["objects"][0]["id"] = json!("reused");
    assert!(installed::listed(&wrong, &actor).is_err());
    for (name, id) in [("another", "catalog"), ("management", "another")] {
        let mut extra = list.clone();
        extra["objects"]
            .as_array_mut()
            .unwrap()
            .push(json!({"kind":"Resource","name":name,"id":id,"template":false,"revision":"r1"}));
        assert!(installed::listed(&extra, &actor).is_err());
    }
}

#[test]
fn machine_evidence_is_dated_and_admission_limited() {
    let mut body = json!({"status":{"state":"registered","available":false,"reachable":true,
        "cause":{"id":"host"},"sharing":{"neighbors":42},"facts":{"hostname":"PRIVATE","capacity":{"processors":16}},
        "conditions":[{"type":"machine-hostname","status":"true","message":"PRIVATE","source":"test","lastHeartbeatTime":"then"},
        {"type":"machine-platform-mismatch","status":"true","message":"PRIVATE"},
        {"type":"machine-capacity","status":"true","source":"report","lastHeartbeatTime":"now"}]}});
    let show = |v: &Value| serde_json::to_string(&facts::facts("Machine", v)).unwrap();
    let before = show(&body);
    assert!(before.contains("mismatch") && before.contains("Reachable"));
    assert!(
        !before.contains("PRIVATE") && !before.contains("42") && !before.contains("processors")
    );
    body["status"]["state"] = json!("ready");
    body["status"]["conditions"][0]["status"] = json!("unknown");
    let ready = show(&body);
    for expected in ["host", "processors", "now", "report", "42", "unknown"] {
        assert!(ready.contains(expected))
    }
    assert!(!ready.contains("PRIVATE"));
    body["status"]["conditions"][0]["status"] = json!("true");
    let hostname = &mut body["status"]["conditions"][0];
    hostname["lastHeartbeatTime"] = Value::Null;
    assert!(!show(&body).contains("PRIVATE"));
    body["status"]["conditions"][0]["lastHeartbeatTime"] = json!("later");
    body["status"]["conditions"][0]["source"] = Value::Null;
    assert!(!show(&body).contains("PRIVATE"));
    body["status"]["conditions"][0]["source"] = json!("provider");
    body["status"]["facts"]["hostname"] = json!("guest");
    let restored = show(&body);
    assert!(
        restored.contains("guest") && restored.contains("later") && restored.contains("provider")
    );
    assert!(!restored.contains("PRIVATE"));
}

#[test]
fn inventory_keeps_parallel_grants_distinct_without_raw_properties() {
    let grant = |id: &str| {
        json!({"conduit":{"id":id},"localName":id,"consumer":{"id":"worker"},"target":{"id":"service"},"state":"ready","protocol":"mcp",
        "operations":{"read":{"when":"allowed","rate":{"calls":1,"per":"1h"}}},"provenance":{"actor":"caller","openedThrough":["access"]},"extra":"PRIVATE"})
    };
    for (key, id) in [("consumes", "worker"), ("targetOf", "service")] {
        let mut unrelated = grant("PRIVATE");
        unrelated["consumer"]["id"] = json!("other");
        unrelated["target"]["id"] = json!("other");
        let body = json!({"id":id,"inventory":{key:[grant("left"),grant("right"),unrelated]}});
        let rows = facts::relations(&body);
        assert_eq!(rows.len(), 2);
        assert_ne!(rows[0].id, rows[1].id);
        let output = serde_json::to_string(&rows).unwrap();
        assert!(
            output.contains("allowed") && output.contains("access") && !output.contains("PRIVATE")
        );
    }
}

#[test]
fn installed_host_never_searches_for_a_client() {
    assert!(matches!(
        Reader::installed("relative/missing-reader-directory".into()),
        Err(Local::Binding)
    ));
}

#[test]
fn a_reopened_route_cannot_retain_an_old_grant() {
    let prior = live_authority();
    assert!(prior.retains(&prior));
    for change in [
        |g: &mut Grant| g.id.push('x'),
        |g: &mut Grant| g.local.push('x'),
        |g: &mut Grant| g.target.id.push('x'),
        |g: &mut Grant| g.protocol.push('x'),
        |g: &mut Grant| g.operations.clear(),
    ] {
        let mut next = prior.clone();
        change(&mut next.grants[1]);
        assert!(!next.retains(&prior));
    }
}

#[tokio::test]
async fn renew_replaces_uncertain_handles_and_revocation_drops_them() {
    let session = Session::with_responder(authority(), |_| Err(Local::Uncertain)).unwrap();
    let window = session.open(1, WindowKind::Main).unwrap();
    let form = session.form(&window, 1, Read::StoreSize).unwrap();
    let command = Command::Submit {
        form: form.handle,
        entries: vec![],
    };
    session
        .read(&window, 1, command, |report| {
            assert_eq!(report.needs_checking, 1)
        })
        .await
        .unwrap();
    let old = session.checks(&window).unwrap().pop().unwrap();
    session.renew(&window, 1).unwrap();
    let next = session.checks(&window).unwrap().pop().unwrap();
    assert!(old != next);
    assert!(matches!(
        session.prepare(&window, 1, Command::Check(old)),
        Err(Local::Stale)
    ));
    session.invalidate().unwrap();
    assert!(session.checks(&window).unwrap().is_empty());
}

#[test]
fn tombstones_belong_to_an_endpoint() {
    let stone = json!({"object":{"id":"closed"},"localName":"old",
        "consumer":{"id":"a"},"target":{"id":"r"},"time":"then","cause":"retired"});
    for id in ["a", "r", "another"] {
        let body = json!({"id":id,"inventory":{"tombstones":[stone]}});
        let entries = facts::relations(&body);
        if id == "another" {
            assert!(entries.is_empty())
        } else {
            assert_eq!(entries[0].end.as_deref(), Some("then · retired"))
        }
    }
}

fn management_reply(query: Query) -> Result<Received<Body>, Local> {
    let Query::Generated(call) = query else {
        panic!("expected generated read")
    };
    let value = match Read::from_operation(call.operation()).unwrap() {
        Read::List => json!({"packages":[],"tombstones":[],"objects":[
            {"kind":"Interface","name":"root","template":false,"state":"ready","id":"actor","revision":"r2"},
            {"kind":"Resource","name":"management","template":false,"state":"ready","id":"catalog","revision":"r2"}
        ]}),
        Read::Inspect => json!({"id":"actor","revision":"r2","packages":[],"records":[],
            "recordGaps":[],"recordsComplete":true,
            "declared":{},"status":{"state":"ready","unreconciled":[]},
            "inventory":{"targetOf":[],"tombstones":[],"scope":[],"consumes":[{
            "conduit":{"kind":"Conduit","id":"grant-management","name":"management"},
            "target":{"kind":"Resource","name":"management","id":"catalog"},
            "consumer":{"kind":"Interface","name":"root","id":"actor"},
            "localName":"management","state":"ready","protocol":"mcp",
            "operations":[Read::List.operation(),Read::Inspect.operation(),client::CLIENTS]}]}}),
        _ => panic!("discovery cannot dispatch another operation"),
    };
    Ok(Received {
        invocation: None,
        result: Ok(Body::Generated(value)),
    })
}

#[tokio::test]
async fn discover_through_reviewed_descriptors_and_cut_on_loss() {
    let mut actor = authority();
    actor.grants.truncate(1);
    let session = Session::with_responder(actor, management_reply).unwrap();
    assert!(session.discover_inventory().await.is_ok());
    let window = session.open(1, WindowKind::Main).unwrap();
    assert!(session.prepare(&window, 1, Command::Clients).is_ok());
    let session = Session::with_responder(authority(), management_reply).unwrap();
    assert!(matches!(
        session.discover_inventory().await,
        Err(Outcome::Local(Local::Binding))
    ));
}

#[tokio::test]
async fn visible_objects_need_their_own_inspection_route() {
    let mut a = authority();
    a.grants[0]
        .operations
        .retain(|op| op != Read::Inspect.operation());
    let b = Bridge::bound(
        Reader::new(
            Session::with_responder(a, answer).unwrap(),
            authority().identity,
        )
        .unwrap(),
    );
    let page = send(&b, Main, "refresh", json!({})).await.unwrap();
    let result = send(
        &b,
        Main,
        "submit_read",
        submission(&page, "list", json!([])),
    )
    .await
    .unwrap();
    let fleet = &result["report"]["outcome"]["result"]["data"]["objects"][0];
    assert_eq!(fleet["kind"], "Fleet");
    assert!(fleet["selection"].is_null());
}

#[tokio::test]
async fn missing_unreconciled_does_not_establish_complete_coverage() {
    let b = live_bridge(|q| {
        let mut reply = snapshot_reply(q)?;
        if let Ok(Body::Generated(value)) = &mut reply.result
            && let Some(status) = value["status"].as_object_mut()
        {
            status.remove("unreconciled");
        }
        Ok(reply)
    });
    let page = send(&b, Main, "refresh", json!({"snapshot":true}))
        .await
        .unwrap();
    assert_eq!(page["snapshot"]["inspected"], false);
}

#[tokio::test]
async fn bounded_actions_never_truncate_the_inbox() {
    let b = live_bridge(|q| {
        if let Query::Inbox = q {
            let actions: Vec<_> = (0..39).map(|n| format!("pending-{n}")).collect();
            return Ok(Received {
                invocation: None,
                result: Ok(Body::Inbox(
                    serde_json::from_value(json!({"actions":actions})).unwrap(),
                )),
            });
        }
        snapshot_reply(q)
    });
    let page = send(&b, Main, "refresh", json!({"snapshot":true}))
        .await
        .unwrap();
    let actions = page["report"]["outcome"]["result"]["data"]
        .as_array()
        .unwrap();
    assert_eq!(actions.len(), 39);
    let reports = page["snapshot"]["reports"].as_array().unwrap();
    assert_eq!(
        reports
            .iter()
            .filter(|r| r["outcome"]["result"]["view"] == "detail")
            .count(),
        32
    );
    let id = &actions[38]["handle"];
    let detail = send(
        &b,
        Main,
        "select_entry",
        json!({"generation":page["generation"],"entry":{"action":id}}),
    )
    .await
    .unwrap();
    assert_eq!(
        detail["report"]["outcome"]["result"]["data"]["id"],
        actions[38]["id"]
    );
}

fn discovery_session(respond: fn(Query) -> Result<Received<Body>, Local>) -> Session {
    let mut a = live_authority();
    a.grants.truncate(1);
    Session::with_responder(a, respond).unwrap()
}

fn controller_projection(q: Query) -> Result<Received<Body>, Local> {
    // OPS-036 on the current controller supplies state but no revision or owner.
    if !matches!(q, Query::Generated(_)) {
        return snapshot_reply(q);
    }
    let mut reply = management_reply(q)?;
    if let Ok(Body::Generated(body)) = &mut reply.result
        && body["objects"].is_array()
    {
        let case:Value = serde_json::from_str(include_str!(
            "../../../conduitd/crates/conformance/tests/fixtures/cases/conventions/list/from-first-start/case.yaml"
        )).unwrap();
        *body = case["steps"][1]["expect"]["reply"]["structuredContent"].clone();
        // Bind the two IDs used by the synthetic root inspection.
        for row in body["objects"].as_array_mut().unwrap() {
            assert!(row.get("revision").is_none() && row.get("owner").is_none());
            if row["name"] == "management" {
                row["id"] = json!("catalog");
            }
            if row["name"] == "root" {
                row["id"] = json!("actor");
            }
        }
        assert!(
            catalog::Catalog::pinned().unwrap().reads[&Read::List]
                .output
                .is_valid(body)
        );
    }
    Ok(reply)
}

#[tokio::test]
async fn controller_list_without_revisions_is_incomplete_not_revoked() {
    let session = discovery_session(controller_projection);
    assert!(matches!(
        session.discover_inventory().await,
        Err(Outcome::Local(Local::Stale))
    ));
    let main = session.open(1, WindowKind::Main).unwrap();
    assert!(session.prepare(&main, 1, Command::Clients).is_err());
    assert!(session.prepare(&main, 1, Command::Inbox).is_ok());
    let b = Bridge::bound(Reader::new(session, authority().identity).unwrap());
    for _ in 0..2 {
        let page = send(&b, Main, "refresh", json!({"snapshot":true}))
            .await
            .unwrap();
        assert_eq!(
            page["report"]["outcome"]["result"]["data"][0]["id"],
            "pending"
        );
        assert_eq!(page["forms"], json!([]));
        let data = &page["snapshot"];
        assert_eq!(data["inspected"], false);
        let reports = data["reports"].as_array().unwrap();
        assert!(
            reports
                .iter()
                .any(|r| r["outcome"]["result"]["view"] == "detail")
        );
        assert!(
            reports
                .iter()
                .any(|r| r["outcome"]["result"]["rule"] == "IFC-061")
        );
        assert!(
            reports
                .iter()
                .any(|r| r["outcome"]["result"]["rule"] == "LIF-031")
        );
    }
}

#[tokio::test]
async fn contract_rows_do_not_bind_lifecycle_destinations() {
    let session = discovery_session(|q| {
        if !matches!(q, Query::Generated(_)) {
            return snapshot_reply(q);
        }
        let mut reply = management_reply(q)?;
        if let Ok(Body::Generated(body)) = &mut reply.result
            && let Some(rows) = body["objects"].as_array_mut()
        {
            for kind in ["Operation", "Type", "Requirement", "Capability", "Schema"] {
                rows.push(json!({"kind":kind,"name":"read.v1","template":false,"id":kind}));
            }
            assert_eq!(installed::listed(body, &authority().identity)?.len(), 2);
            assert!(
                catalog::Catalog::pinned().unwrap().reads[&Read::List]
                    .output
                    .is_valid(body)
            );
        }
        Ok(reply)
    });
    assert!(session.discover_inventory().await.is_ok());
    let window = session.open(1, WindowKind::Main).unwrap();
    assert!(session.prepare(&window, 1, Command::Clients).is_ok());
    let b = Bridge::bound(Reader::new(session, authority().identity).unwrap());
    let page = send(&b, Main, "refresh", json!({"snapshot":true}))
        .await
        .unwrap();
    // Management is a Resource without an owning Pool here. It cannot be inspected.
    let rows = &page["snapshot"]["reports"][0]["outcome"]["result"]["data"]["objects"];
    assert!(rows[0]["selection"].is_string());
    assert!(rows[1]["selection"].is_null());
    assert_eq!(
        page["snapshot"]["reports"][1]["outcome"]["result"]["view"],
        "clients"
    );
}

fn detail_denied(rule: &str) -> Result<Received<Body>, Local> {
    Ok(Received {
        invocation: None,
        result: Err(Outcome::Refused(Diagnostic::project(
            403,
            "/problems/refused",
            "Request refused",
            "PRIVATE",
            &json!({"ruleId":rule}),
            None,
        )?)),
    })
}

fn inbox(ids: &[&str]) -> Result<Received<Body>, Local> {
    Ok(Received {
        invocation: None,
        result: Ok(Body::Inbox(
            serde_json::from_value(json!({"actions":ids})).unwrap(),
        )),
    })
}

#[tokio::test]
async fn expired_between_inbox_and_detail_still_allows_refresh() {
    use std::sync::atomic::{AtomicBool, Ordering};
    static EXPIRED: AtomicBool = AtomicBool::new(false);
    let b = live_bridge(|q| match q {
        Query::Inbox if EXPIRED.load(Ordering::SeqCst) => inbox(&[]),
        Query::Detail(_) => {
            EXPIRED.store(true, Ordering::SeqCst);
            detail_denied("PND-009")
        }
        _ => snapshot_reply(q),
    });
    let first = send(&b, Main, "refresh", json!({"snapshot":true}))
        .await
        .unwrap();
    let next = send(&b, Main, "refresh", json!({"snapshot":true}))
        .await
        .unwrap();
    for page in [&first, &next] {
        assert_eq!(page["report"]["outcome"]["result"]["data"], json!([]));
        assert!(page["snapshot"]["reference"].is_string());
        assert!(page["snapshot"]["inspected"].as_bool().unwrap());
    }
    assert!(first["snapshot"].to_string().contains("PND-009"));
    assert!(!next.to_string().contains("PND-009"));
}

#[tokio::test]
async fn cli_resolution_retires_only_the_refused_action() {
    let b = live_bridge(|q| match q {
        Query::Inbox => inbox(&["answered-elsewhere", "remaining"]),
        Query::Detail(id) if id.as_str() == "answered-elsewhere" => detail_denied("PND-009"),
        Query::Generated(_) => {
            let mut reply = snapshot_reply(q)?;
            if let Ok(Body::Generated(body)) = &mut reply.result {
                let pending = json!({"id":"answered-elsewhere","kind":"notice","subject":[{"id":"work","name":"work","kind":"Fleet"}],"expiry":"2030-01-01T00:00:00Z","evidence":[]});
                if body["objects"].is_array() {
                    body["pending"].as_array_mut().unwrap().push(pending);
                } else {
                    let mut delay = pending.clone();
                    delay.as_object_mut().unwrap().remove("evidence");
                    delay["state"] = json!("pending");
                    body["status"]["pending"] = json!([pending, delay]);
                }
            }
            Ok(reply)
        }
        _ => snapshot_reply(q),
    });
    let page = send(&b, Main, "refresh", json!({"snapshot":true}))
        .await
        .unwrap();
    let actions = &page["report"]["outcome"]["result"]["data"];
    assert_eq!(actions[0]["id"], "remaining");
    assert_eq!(actions.as_array().unwrap().len(), 1);
    assert!(!page.to_string().contains("answered-elsewhere"));
    assert_eq!(page["snapshot"]["inspected"], true);
    assert!(page.to_string().contains("delay"));
    let reports = page["snapshot"]["reports"].as_array().unwrap();
    assert!(
        reports
            .iter()
            .any(|r| r["outcome"]["result"]["view"] == "clients")
    );
    assert!(
        reports
            .iter()
            .any(|r| r["outcome"]["result"]["data"]["id"] == "remaining")
    );
    assert!(b.reader.as_ref().unwrap().active());
}

#[tokio::test]
async fn detail_grant_loss_still_cuts_the_reader() {
    let b = live_bridge(|q| match q {
        Query::Detail(_) => detail_denied("ACC-001"),
        _ => snapshot_reply(q),
    });
    let page = send(&b, Main, "refresh", json!({"snapshot":true}))
        .await
        .unwrap();
    assert_eq!(page["report"]["outcome"]["result"]["rule"], "ACC-001");
    assert!(page["snapshot"].is_null());
    assert!(!b.reader.as_ref().unwrap().active());
}

#[tokio::test]
async fn snapshot_export_stops_at_eight_without_consuming_the_records_cursor() {
    use client::Filtered;
    use std::sync::atomic::{AtomicUsize, Ordering};
    static CALLS: AtomicUsize = AtomicUsize::new(0);
    let b = live_bridge(|q| {
        let Query::Records(previous) = q else {
            return snapshot_reply(q);
        };
        let call = CALLS.fetch_add(1, Ordering::SeqCst);
        let (stream, number) = match previous {
            None => (if call == 0 { "window" } else { "dashboard" }, 1),
            Some(Filtered::Fixture(page, true)) => {
                let previous = &page.records[0];
                (
                    if previous.source == "window" {
                        "window"
                    } else {
                        "dashboard"
                    },
                    previous.id.as_str().parse::<usize>().unwrap() + 1,
                )
            }
            _ => panic!("unexpected continuation"),
        };
        let examples: Value = serde_json::from_str(include_str!(
            "../../../conduitd/vectors/client/exchanges.json"
        ))
        .unwrap();
        let mut data = examples[9]["result"].clone();
        data["records"][0]["source"] = json!(stream);
        data["records"][0]["id"] = json!(number.to_string());
        if stream == "dashboard" && number == 2 {
            data["gaps"] = examples[10]["result"]["gaps"].clone();
        }
        let more = number < if stream == "window" { 2 } else { 9 };
        if !more {
            data.as_object_mut().unwrap().remove("next");
            data["complete"] = json!(true);
        }
        Ok(Received {
            invocation: None,
            result: Ok(Body::Records(Filtered::Fixture(
                serde_json::from_value(data).unwrap(),
                more,
            ))),
        })
    });
    let page = dashboard(&b).await;
    let list = send(
        &b,
        Main,
        "submit_read",
        submission(&page, "list", json!([])),
    )
    .await
    .unwrap();
    send(
        &b,
        Main,
        "open_records",
        json!({"generation":page["generation"],"reference":list["reference"]}),
    )
    .await
    .unwrap();
    let first = send(&b, Records, "records_page", json!({})).await.unwrap();
    let next = &first["report"]["outcome"]["result"]["data"]["next"];
    assert!(next.is_string());
    let dashboard = send(&b, Main, "refresh", json!({"snapshot":true}))
        .await
        .unwrap();
    let pages = dashboard["snapshot"]["reports"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| &r["outcome"]["result"])
        .filter(|v| v["view"] == "records")
        .map(|v| &v["data"])
        .collect::<Vec<_>>();
    assert_eq!(pages.len(), 8);
    assert_eq!(pages[1]["gaps"][0]["cause"], "unreadable");
    assert_eq!(pages[7]["records"][0]["id"], "8");
    assert!(
        pages
            .iter()
            .all(|p| p["records"][0]["source"] == "dashboard"
                && p["complete"] == false
                && p["next"].is_null())
    );
    assert!(!dashboard.to_string().contains("test-next-page"));
    let second = send(
        &b,
        Records,
        "records_page",
        json!({"generation":first["generation"],"next":next}),
    )
    .await
    .unwrap();
    let data = &second["report"]["outcome"]["result"]["data"];
    assert_eq!(data["records"][0]["source"], "window");
    assert_eq!(data["records"][0]["id"], "2");
    assert_eq!(data["complete"], true);
    assert_eq!(CALLS.load(Ordering::SeqCst), 10);
}

#[tokio::test]
async fn explicit_detail_expiry_drops_its_handle_and_preserves_the_list() {
    let b = live_bridge(|q| match q {
        Query::Detail(_) => detail_denied("PND-009"),
        _ => snapshot_reply(q),
    });
    let page = dashboard(&b).await;
    let list = send(
        &b,
        Main,
        "submit_read",
        submission(&page, "list", json!([])),
    )
    .await
    .unwrap();
    let request = json!({"generation":page["generation"],"entry":{"action":page["report"]["outcome"]["result"]["data"][0]["handle"]}});
    let refused = send(&b, Main, "select_entry", request.clone())
        .await
        .unwrap();
    assert_eq!(refused["report"]["outcome"]["result"]["rule"], "PND-009");
    assert_eq!(refused["reference"], list["reference"]);
    assert_eq!(
        send(&b, Main, "select_entry", request).await,
        Err(Local::Stale)
    );
    assert_eq!(
        dashboard(&b).await["report"]["outcome"]["state"],
        "succeeded"
    );
}

#[tokio::test]
async fn a_missing_inventory_cannot_hide_a_later_lost_grant() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static READS: AtomicUsize = AtomicUsize::new(0);
    let session = discovery_session(|q| {
        if matches!(&q, Query::Generated(call) if call.operation()==Read::List.operation())
            && READS.fetch_add(1, Ordering::SeqCst) < 2
        {
            return controller_projection(q);
        }
        let mut reply = management_reply(q)?;
        if let Ok(Body::Generated(v)) = &mut reply.result
            && v["inventory"].is_object()
        {
            v["inventory"]["consumes"][0]["conduit"]["id"] = json!("reopened");
        }
        Ok(reply)
    });
    for _ in 0..2 {
        assert!(matches!(
            session.discover_inventory().await,
            Err(Outcome::Local(Local::Stale))
        ));
    }
    assert!(matches!(
        session.discover_inventory().await,
        Err(Outcome::Local(Local::Binding))
    ));
}

#[tokio::test]
async fn contracts_do_not_count_against_inspection_coverage() {
    let b = live_bridge(|q| {
        let mut reply = snapshot_reply(q)?;
        if let Ok(Body::Generated(body)) = &mut reply.result
            && let Some(rows) = body["objects"].as_array_mut()
        {
            rows.insert(
                0,
                json!({"kind":"Operation","name":"list.v1","template":false,"id":"op"}),
            );
        }
        Ok(reply)
    });
    let page = send(&b, Main, "refresh", json!({"snapshot":true}))
        .await
        .unwrap();
    assert_eq!(page["snapshot"]["inspected"], true);
}

#[tokio::test]
async fn refused_or_unread_list_never_establishes_coverage() {
    for error in [Local::Binding, Local::Unread] {
        let b = if error == Local::Binding {
            live_bridge(|q| {
                if matches!(q, Query::Generated(_)) {
                    Err(Local::Binding)
                } else {
                    snapshot_reply(q)
                }
            })
        } else {
            live_bridge(|q| {
                if matches!(q, Query::Generated(_)) {
                    Err(Local::Unread)
                } else {
                    snapshot_reply(q)
                }
            })
        };
        let page = send(&b, Main, "refresh", json!({"snapshot":true}))
            .await
            .unwrap();
        if error == Local::Binding {
            assert!(page["snapshot"].is_null());
            assert!(!b.reader.unwrap().active());
        } else {
            assert_eq!(page["snapshot"]["inspected"], false);
            assert_eq!(page["report"]["outcome"]["result"]["view"], "inbox");
        }
    }
}

#[tokio::test]
async fn discovery_cuts_on_grant_loss_but_not_on_unread_or_missing_facts() {
    let session = discovery_session(|q| {
        let mut reply = management_reply(q)?;
        if let Ok(Body::Generated(v)) = &mut reply.result
            && v["inventory"].is_object()
        {
            v.as_object_mut().unwrap().remove("inventory");
        }
        Ok(reply)
    });
    assert!(matches!(
        session.discover_inventory().await,
        Err(Outcome::Local(Local::Stale))
    ));
    let session = discovery_session(|_| {
        Ok(Received {
            invocation: None,
            result: Ok(Body::Generated(json!({}))),
        })
    });
    assert!(matches!(
        session.discover_inventory().await,
        Err(Outcome::Local(Local::Unread))
    ));
    let session = discovery_session(|q| {
        if matches!(q, Query::Inbox) {
            return inbox(&["pending"]);
        }
        let mut reply = management_reply(q)?;
        if let Ok(Body::Generated(v)) = &mut reply.result
            && v["inventory"].is_object()
        {
            v["inventory"]["consumes"] = json!([]);
        }
        Ok(reply)
    });
    assert!(matches!(
        session.discover_inventory().await,
        Err(Outcome::Local(Local::Binding))
    ));
    let b = Bridge::bound(Reader::new(session, authority().identity).unwrap());
    let page = send(&b, Main, "refresh", json!({"snapshot":true}))
        .await
        .unwrap();
    assert_eq!(page["report"]["outcome"]["result"]["rule"], "IFC-062");
    assert!(page["snapshot"].is_null());
    assert!(!b.reader.unwrap().active());
}

#[tokio::test]
async fn incomplete_destinations_never_authorize_older_routes() {
    let session = discovery_session(|q| {
        let mut reply = management_reply(q)?;
        if let Ok(Body::Generated(body)) = &mut reply.result
            && let Some(rows) = body["objects"].as_array_mut()
        {
            rows.push(json!({"kind":"Resource","name":"store","template":false,"id":"store","state":"ready"}));
        } else if let Ok(Body::Generated(body)) = &mut reply.result {
            body["inventory"]["consumes"]
                .as_array_mut()
                .unwrap()
                .push(json!({
                    "conduit":{"kind":"Conduit","id":"grant-meter","name":"meter"},
                    "target":{"kind":"Resource","name":"store","id":"store"},
                    "consumer":{"kind":"Interface","name":"root","id":"actor"},
                    "localName":"meter","state":"ready","protocol":"mcp",
                    "operations":[Read::StoreSize.operation()]
                }));
        }
        Ok(reply)
    });
    assert!(session.discover_inventory().await.is_ok());
    let window = session.open(1, WindowKind::Main).unwrap();
    assert!(session.prepare(&window, 1, Command::Clients).is_ok());
    assert!(session.form(&window, 1, Read::StoreSize).is_err());
    let session = discovery_session(|q| {
        let mut reply = management_reply(q)?;
        if let Ok(Body::Generated(body)) = &mut reply.result
            && body["inventory"].is_object()
        {
            body["inventory"]["consumes"][0]
                .as_object_mut()
                .unwrap()
                .remove("protocol");
        }
        Ok(reply)
    });
    assert!(matches!(
        session.discover_inventory().await,
        Err(Outcome::Local(Local::Stale))
    ));
    let actor = authority().identity;
    assert!(matches!(
        installed::listed(&json!({"objects":[]}), &actor),
        Err(Local::Stale)
    ));
    let list = json!({"objects":[{"kind":"Interface","name":"root","template":false,"id":"actor","revision":"r2"}]});
    let targets = installed::listed(&list, &actor).unwrap();
    assert!(matches!(
        installed::inventory(actor, targets, &json!({})),
        Err(Local::Stale)
    ));
}

#[test]
fn an_unlisted_destination_neither_authorizes_reads_nor_proves_grant_loss() {
    let mut prior = live_authority();
    prior.grants.remove(1);
    let inspect = json!({"id":"actor","revision":"r2","inventory":{"consumes":[
        {"conduit":{"id":"grant-management"},"target":{"id":"catalog","kind":"Resource","name":"management"},
         "consumer":{"id":"actor","kind":"Interface"},"localName":"management","state":"ready","protocol":"mcp",
         "operations":[Read::List.operation(),Read::Inspect.operation(),client::CLIENTS]},
        {"conduit":{"id":"grant-meter"},"target":{"id":"store","kind":"Resource","name":"store"},
         "consumer":{"id":"actor","kind":"Interface"},"localName":"meter","state":"ready","protocol":"mcp",
         "operations":[Read::StoreSize.operation()]}
    ]}});
    let next = installed::inventory(
        prior.identity.clone(),
        vec![prior.root.clone(), prior.management.clone()],
        &inspect,
    )
    .unwrap();
    assert!(next.retains(&prior));
    assert!(
        next.route(
            Read::StoreSize.operation(),
            None,
            catalog::Catalog::pinned().unwrap()
        )
        .is_err()
    );
}

#[tokio::test]
async fn only_a_detail_refusal_is_action_scoped() {
    let b = live_bridge(|q| match q {
        Query::Inbox => detail_denied("PND-009"),
        _ => snapshot_reply(q),
    });
    let page = dashboard(&b).await;
    assert_eq!(page["report"]["outcome"]["state"], "refused");
    assert!(!b.reader.unwrap().active());
    let b = live_bridge(|q| match q {
        Query::Detail(_) => {
            let mut reply = detail_denied("PND-009")?;
            if let Err(Outcome::Refused(d)) = &mut reply.result {
                d.status = 401;
            }
            Ok(reply)
        }
        _ => snapshot_reply(q),
    });
    let page = send(&b, Main, "refresh", json!({"snapshot":true}))
        .await
        .unwrap();
    assert_eq!(page["report"]["outcome"]["state"], "refused");
    assert!(!b.reader.unwrap().active());
}
