//! REC-001. Compare each actual reply with just the records made for that read.
use super::*;
use futures_util::StreamExt;
use tokio::time::{Duration as Wall, timeout};

#[derive(Debug, Clone, Copy, PartialEq)]
enum Transport {
    Mcp,
    Page,
    Poll,
    Stream,
}
#[derive(Debug, Clone, Copy, PartialEq)]
enum Point {
    Immediate,
    Waiting,
    Midstream,
}
#[derive(Debug, Clone, Copy, PartialEq)]
enum Outcome {
    Success,
    Lost,
    Oversize,
    Refused,
    Frozen,
    Invalid,
    Conflict,
}
use Outcome::*;
use Point::*;
use Transport::*;

fn trigger(lab: &AgentFeed, outcome: Outcome) {
    change(&lab.shell, |s, batch| {
        let id = format!("change-{}", s.records.len());
        match outcome {
            Success => publish(s, batch, &id, "one")?,
            Oversize => publish(s, batch, &(id + &"x".repeat(256 * 1024)), "one")?,
            Lost => s.journals.get_mut("red").unwrap().generation += 1,
            Refused => {
                s.objects.iter_mut().find(|o| o["id"] == "journal").unwrap()["open"] = json!(false)
            }
            Frozen => s
                .trust
                .active_mut()?
                .cut_client(lab.ids["client"].as_str().unwrap(), false)?,
            Invalid | Conflict => (),
        }
        Ok(())
    });
}

fn compare(
    shell: &crate::Shell,
    start: usize,
    transport: Transport,
    outcome: Outcome,
    reason: Option<&str>,
    rule: &str,
    gap: Option<&Value>,
) {
    match outcome {
        Success => {
            assert_eq!(reason, None);
            assert_eq!(
                rule,
                match transport {
                    Mcp => "IFC-078",
                    Page | Poll => "IFC-074",
                    Stream => "IFC-075",
                }
            );
        }
        Lost | Oversize => {
            assert_eq!(reason, Some("unavailable"));
            assert_eq!(rule, "IFC-076");
            if outcome == Lost {
                assert_eq!(
                    gap.unwrap(),
                    &json!({"from":"after-cursor","to":"retained-boundary"})
                );
            } else {
                assert_eq!(gap.unwrap()["missing"], "event");
                assert!(!gap.unwrap()["cursor"].as_str().unwrap().is_empty());
            }
        }
        Frozen => assert_eq!((reason, rule), (Some("refused"), "CLT-004")),
        Refused => assert_eq!((reason, rule), (Some("refused"), "ACC-001")),
        Invalid => assert_eq!((reason, rule), (Some("invalid"), "IFC-076")),
        Conflict => assert_eq!((reason, rule), (Some("conflict"), "IFC-076")),
    }
    let state = shell.state().unwrap();
    let mut results = state.records[start..]
        .iter()
        .filter(|r| r["type"] == "feed-read");
    let data = &results.next().expect("missing feed-read")["data"];
    assert!(results.next().is_none(), "duplicate feed-read");
    assert_eq!(
        data["exchange"],
        if transport == Stream {
            "stream"
        } else {
            "history"
        }
    );
    assert_eq!(data["ruleId"], rule);
    assert_eq!(data.get("reason").map(|v| v.as_str().unwrap()), reason);
    assert_eq!(data.get("gap"), gap);
    if reason.is_none() {
        assert_eq!(data["decision"], "allow");
        assert_eq!(data["outcome"], "succeeded");
    } else {
        assert!(data.get("outcome").is_none());
        if gap.is_some() {
            assert_eq!(data["permitted"], true);
            assert!(data.get("decision").is_none());
        } else {
            assert_eq!(data["decision"], "deny");
        }
    }
}

async fn exchange(
    lab: &AgentFeed,
    path: &std::path::Path,
    transport: Transport,
    point: Point,
    outcome: Outcome,
) {
    let shell = &lab.shell;
    let initial = lab
        .client
        .call_tool(history_call(json!({"fleet":"red","limit":1})))
        .await
        .unwrap()
        .structured_content
        .unwrap();
    let mut cursor = initial["through"].as_str().unwrap();
    let mut input = json!({"fleet":"red"});
    if outcome == Invalid {
        cursor = "broken";
    } else if outcome == Conflict {
        input["filter"] = json!(["record"]);
    }
    if point == Immediate && outcome == Refused {
        input["fleet"] = json!("absent");
    } else if point == Immediate {
        trigger(lab, outcome);
    } else if point == Midstream {
        trigger(lab, Success);
    }
    let mut start = shell.state().unwrap().records.len();
    if transport == Stream {
        input["cursor"] = json!(cursor);
        let response = wire(path, &lab.ids, "/client/stream", input, Some(cursor)).await;
        if response.status().is_success() {
            let mut frames = body::Body::new(response.into_body()).into_data_stream();
            if point == Midstream {
                let frame = frames.next().await.unwrap().unwrap();
                assert!(frame.starts_with(b"id: "));
                compare(shell, start, Stream, Success, None, "IFC-075", None);
                start = shell.state().unwrap().records.len();
            }
            if point != Immediate {
                trigger(lab, outcome);
            }
            let next = frames.next().await;
            if outcome == Frozen {
                // Once headers are out, revocation cuts the socket. No
                // diagnostic or protected bytes can cross that boundary.
                assert!(!matches!(next, Some(Ok(bytes)) if !bytes.is_empty()));
                compare(
                    shell,
                    start,
                    Stream,
                    Frozen,
                    Some("refused"),
                    "CLT-004",
                    None,
                );
                return;
            }
            let bytes = next.unwrap().unwrap();
            let frame = std::str::from_utf8(&bytes).unwrap();
            let (kind, data) = frame.split_once("\ndata: ").unwrap();
            let data: Value = serde_json::from_str(data).unwrap();
            if kind.starts_with("id: ") {
                assert_eq!(data["kind"], "record");
                compare(shell, start, Stream, outcome, None, "IFC-075", None);
            } else {
                assert_eq!(kind, "event: gap");
                compare(
                    shell,
                    start,
                    Stream,
                    outcome,
                    Some("unavailable"),
                    data["ruleId"].as_str().unwrap(),
                    data.get("gap"),
                );
            }
            return;
        }
        return http_result(shell, start, transport, outcome, response).await;
    }
    input["after"] = json!(cursor);
    if transport == Poll || point == Waiting {
        input["wait"] = json!(30);
    }
    let request = async {
        if transport == Mcp {
            match lab.client.call_tool(history_call(input)).await {
                Ok(reply) => {
                    assert_eq!(
                        reply.structured_content.unwrap()["events"][0]["kind"],
                        "record"
                    );
                    compare(shell, start, Mcp, outcome, None, "IFC-078", None);
                }
                Err(rmcp::ServiceError::McpError(error)) => {
                    let data = error.data.unwrap();
                    compare(
                        shell,
                        start,
                        Mcp,
                        outcome,
                        data[format!("{}reason", shell.context.meta_prefix)].as_str(),
                        data["diagnostics"][0]["ruleId"].as_str().unwrap(),
                        data.get("gap"),
                    );
                }
                Err(_) => panic!("expected a history reply"),
            }
        } else {
            let response = wire(path, &lab.ids, "/client/history", input, None).await;
            http_result(shell, start, transport, outcome, response).await;
        }
    };
    tokio::pin!(request);
    if point == Waiting {
        tokio::select! {
            _=&mut request=>panic!("empty poll returned early"),
            _=wait_for_reader(shell,start)=>()
        }
        trigger(lab, outcome);
    }
    request.await;
}

async fn http_result(
    shell: &crate::Shell,
    start: usize,
    transport: Transport,
    outcome: Outcome,
    response: hyper::Response<hyper::body::Incoming>,
) {
    if response.status().is_success() {
        assert_eq!(response.headers()["conduit-outcome"], "succeeded");
        assert_eq!(json_body(response).await["events"][0]["kind"], "record");
        compare(shell, start, transport, outcome, None, "IFC-074", None);
    } else {
        let reason = response.headers()["conduit-reason"]
            .to_str()
            .unwrap()
            .to_owned();
        let problem = json_body(response).await;
        compare(
            shell,
            start,
            transport,
            outcome,
            Some(&reason),
            problem["diagnostic"]["ruleId"].as_str().unwrap(),
            problem.get("gap"),
        );
    }
}

async fn enumerate(cases: &[(Transport, Point)], outcomes: &[Outcome]) {
    let lab = agent_feed().await;
    change(&lab.shell, |s, batch| publish(s, batch, "previous", "one"));
    let socket = service::bind(&lab.shell).unwrap().unwrap();
    let path = socket.path().to_owned();
    let end = tokio_util::sync::CancellationToken::new();
    let executor = Arc::new(crate::server::ServingExecutor::new(Arc::new(
        crate::MissingExecutor,
    )));
    let task = tokio::spawn(service::serve(
        socket,
        lab.shell.clone(),
        executor,
        end.clone(),
    ));
    for &outcome in outcomes {
        for &(transport, point) in cases {
            if point != Immediate && matches!(outcome, Invalid | Conflict) {
                continue; // The cursor and filter are checked before a wait can begin.
            }
            let outcome = if outcome == Refused && point != Immediate && transport != Mcp {
                Frozen
            } else {
                outcome
            };
            eprintln!("{transport:?} {point:?} {outcome:?}");
            timeout(
                Wall::from_secs(15),
                exchange(&lab, &path, transport, point, outcome),
            )
            .await
            .unwrap();
            if transport == Stream {
                // Drop the old receiver before changing the next case's state.
                let changes = lab.shell.writer.lock().unwrap().store.publications.clone();
                timeout(Wall::from_secs(5), async {
                    while changes.receiver_count() != 0 {
                        tokio::time::sleep(Wall::from_millis(5)).await;
                    }
                })
                .await
                .unwrap();
            }
            if outcome == Oversize {
                // Leave a readable newest event for the next cut.
                trigger(&lab, Success);
            }
            if point != Immediate && matches!(outcome, Refused | Frozen) {
                change(&lab.shell, |s, _| {
                    if outcome == Frozen {
                        s.trust
                            .active_mut()?
                            .clients
                            .get_mut(lab.ids["client"].as_str().unwrap())
                            .unwrap()
                            .frozen = false;
                    } else {
                        s.objects.iter_mut().find(|o| o["id"] == "journal").unwrap()["open"] =
                            json!(true);
                    }
                    Ok(())
                });
            }
        }
    }
    end.cancel();
    task.await.unwrap().unwrap();
    lab.client.cancel().await.unwrap();
    lab.stop.cancel();
    lab.task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn feed_result_history_lost_during_wait() {
    enumerate(&[(Mcp, Waiting)], &[Lost]).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn feed_result_long_poll_lost_during_wait() {
    enumerate(&[(Poll, Waiting)], &[Lost]).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn feed_result_stream_lost_during_wait() {
    enumerate(&[(Stream, Waiting)], &[Lost]).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn feed_result_matrix() {
    // Pages return immediately. Only an open stream can have a prior frame.
    enumerate(
        &[
            (Mcp, Immediate),
            (Mcp, Waiting),
            (Page, Immediate),
            (Poll, Immediate),
            (Poll, Waiting),
            (Stream, Immediate),
            (Stream, Waiting),
            (Stream, Midstream),
        ],
        &[Success, Lost, Refused, Invalid, Conflict, Oversize],
    )
    .await;
}
