//! The peer implements Docker's list filters. Ignoring the query would hide a missing label,
//! and returning only running units would mistake an exited container for a removed one.
use super::*;
use runtime_provider_kit::Cleanup;
use std::sync::Mutex;
use support::{IMAGE, OBJECT, Served, config, outcome};
use tokio::io::AsyncReadExt;

#[derive(Default)]
struct Peer {
    units: Vec<Value>,
    lists: Vec<(bool, Vec<String>)>,
    list_failure: Option<std::ops::RangeFrom<usize>>,
    fail_presence: bool,
    create_error: Option<u16>,
    created_unit: Option<Value>,
    creates: usize,
    refuse_stop: bool,
    keep_after_delete: bool,
    effects: Vec<String>,
}

impl Peer {
    fn answer(&mut self, method: &str, target: &str) -> (u16, Value) {
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        let path = path.split_once("/containers/").unwrap().1;
        match (method, path) {
            ("GET", "json") => {
                let params: std::collections::HashMap<_, _> =
                    form_urlencoded::parse(query.as_bytes()).collect();
                let all = params.get("all").is_some_and(|a| a == "true");
                let filters: Value = serde_json::from_str(&params["filters"]).unwrap();
                let labels: Vec<String> = serde_json::from_value(filters["label"].clone()).unwrap();
                let units: Vec<_> = self
                    .units
                    .iter()
                    .filter(|unit| {
                        (all || unit["State"] == "running")
                            && labels.iter().all(|label| {
                                let (k, v) = label.split_once('=').unwrap();
                                unit["Labels"][k] == v
                            })
                    })
                    .collect();
                self.lists.push((all, labels));
                let n = self.lists.len();
                if self.list_failure.as_ref().is_some_and(|r| r.contains(&n))
                    || (self.fail_presence && n == 3)
                {
                    return (503, json!({"message":"list unavailable"}));
                }
                (200, json!(units))
            }
            ("POST", "create") => {
                self.creates += 1;
                self.units.extend(self.created_unit.take());
                (
                    self.create_error.unwrap(),
                    json!({"message":"create refused"}),
                )
            }
            _ => {
                self.effects.push(format!("{method} {path}"));
                match (method, path) {
                    ("POST", "i/stop") if self.refuse_stop => {
                        (500, json!({"message":"stop refused"}))
                    }
                    ("POST", "i/stop") => (304, Value::Null),
                    ("POST", "i/wait") => (200, json!({"StatusCode":0})),
                    ("DELETE", "i") => {
                        if !self.keep_after_delete {
                            self.units.retain(|unit| unit["Id"] != "i");
                        }
                        (204, Value::Null)
                    }
                    _ => (500, json!({"message":"unexpected request"})),
                }
            }
        }
    }
}

struct Fixture {
    _dir: tempfile::TempDir,
    backend: Arc<DockerBackend>,
    ledger: Arc<Ledger>,
    peer: Arc<Mutex<Peer>>,
}

impl Fixture {
    async fn new(peer: Peer) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("adapter.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        let ledger = Arc::new(Ledger::open(dir.path()).unwrap());
        let settings = support::settings(dir.path(), &socket);
        let backend = Arc::new(DockerBackend::new(&settings, ledger.clone()).unwrap());
        let peer = Arc::new(Mutex::new(peer));
        let shared = peer.clone();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let mut stream = BufReader::new(stream);
                let mut request = String::new();
                stream.read_line(&mut request).await.unwrap();
                let mut length = 0;
                loop {
                    let mut header = String::new();
                    if stream.read_line(&mut header).await.unwrap() == 0 || header == "\r\n" {
                        break;
                    }
                    if let Some(size) = header.to_ascii_lowercase().strip_prefix("content-length:")
                    {
                        length = size.trim().parse().unwrap();
                    }
                }
                stream.read_exact(&mut vec![0; length]).await.unwrap();
                let mut parts = request.split_whitespace();
                let (code, body) = shared
                    .lock()
                    .unwrap()
                    .answer(parts.next().unwrap(), parts.next().unwrap());
                let body = if body.is_null() {
                    String::new()
                } else {
                    format!("{body}\n")
                };
                let response = format!(
                    "HTTP/1.1 {code} Test\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                stream
                    .get_mut()
                    .write_all(response.as_bytes())
                    .await
                    .unwrap();
            }
        });
        Self {
            _dir: dir,
            backend,
            ledger,
            peer,
        }
    }
    fn running_row(&self, id: &str) -> RunRecord {
        let mut row = ended(id);
        row.context.machine_id = "guest".into();
        row.context.provider = "p".into();
        row.context.revision = "r1".into();
        row.object = OBJECT.into();
        row.state = RunState::Running;
        row
    }
    fn unit(&self, row: &RunRecord, state: &str) -> Value {
        let labels = shape::labels(self.backend.provider(), OBJECT, &row.context);
        json!({"Id":row.context.instance,"Labels":labels,"State":state})
    }
    async fn seed(&self, id: &str, state: &str) -> RunRecord {
        let row = self.running_row(id);
        self.ledger.save(&row).await.unwrap();
        self.peer.lock().unwrap().units.push(self.unit(&row, state));
        row
    }
    async fn check_row(&self, removed: bool) {
        let rows = self.ledger.load().await.unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].context.instance, "i");
        assert_eq!(rows[0].owed_stop, !removed);
        assert_eq!(
            rows[0].state,
            if removed {
                RunState::Stopped
            } else {
                RunState::Unknown
            }
        );
    }
}
fn target() -> Value {
    json!({"machine":"guest","instance":"i","object":OBJECT,"facts":support::machine(),"runtimeIdentity":support::RUNTIME})
}

async fn after_cleanup(code: u16, outage: Option<usize>, proved: bool) {
    let f = Fixture::new(Peer {
        create_error: Some(code),
        list_failure: outage.map(|n| n..),
        ..Peer::default()
    })
    .await;
    let served = Served::new(f.backend.clone(), f.ledger.clone()).await;
    let start = served
        .call(
            "start-instance.v1",
            support::run_args(&["/fake"]),
            config(IMAGE),
        )
        .await;
    assert_eq!(f.peer.lock().unwrap().creates, 1);
    assert_eq!(outcome(&start), if proved { "failed" } else { "unknown" });
    f.check_row(proved).await;
    let stop = served
        .call("stop-instance.v1", target(), config(IMAGE))
        .await;
    assert_eq!(outcome(&stop), if proved { "succeeded" } else { "unknown" });
    assert_eq!(served.shutdown().await.is_ok(), proved);
    f.check_row(proved).await;
    if proved {
        assert_eq!(f.peer.lock().unwrap().lists.len(), 3);
    }
}

#[tokio::test]
async fn always_available() {
    after_cleanup(404, None, true).await;
}
#[tokio::test]
async fn no_cleanup_proof() {
    after_cleanup(500, Some(3), false).await;
}
#[tokio::test]
async fn absent_image_cleanup_proved_then_unavailable() {
    after_cleanup(404, Some(4), true).await;
}
#[tokio::test]
async fn ambiguous_create_cleanup_proved_then_unavailable() {
    after_cleanup(500, Some(4), true).await;
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Path {
    Start(u16),
    Stop,
    Inspect,
    Shutdown,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Listing {
    Empty,
    Unreadable,
    Removed,
    ConfirmationUnavailable,
    StillPresent,
}

// A readable first list reflects the unit. A failed list can hide any of the
// three realities. Only a nonempty list leads to deletion and confirmation.
#[tokio::test]
async fn absence_proof_table() {
    use Listing::*;
    for path in [
        Path::Start(404),
        Path::Start(500),
        Path::Stop,
        Path::Inspect,
        Path::Shutdown,
    ] {
        for unit in [None, Some("running"), Some("exited")] {
            listing_case(path, unit, Unreadable).await;
            if unit.is_none() {
                listing_case(path, unit, Empty).await;
            } else {
                for sequence in [Removed, ConfirmationUnavailable, StillPresent] {
                    listing_case(path, unit, sequence).await;
                }
            }
        }
    }
}

async fn listing_case(path: Path, state: Option<&str>, sequence: Listing) {
    use Listing::*;
    let case = format!("{path:?}, {state:?}, {sequence:?}");
    let f = Fixture::new(Peer::default()).await;
    let served = Served::new(f.backend.clone(), f.ledger.clone()).await;
    let row = f.running_row("i");
    let unit = state.map(|s| f.unit(&row, s));
    let starting = matches!(path, Path::Start(_));
    if !starting {
        f.ledger.save(&row).await.unwrap();
    }
    // Startup is global. A start also checks the proposed ID *before* create.
    // Even a failed create can leave a unit, visible only from the next list.
    let first = 2 + usize::from(starting);
    let confirming = first + 1 + usize::from(path == Path::Inspect);
    {
        let mut peer = f.peer.lock().unwrap();
        if let Path::Start(code) = path {
            peer.create_error = Some(code);
            peer.created_unit = unit;
        } else {
            peer.units.extend(unit);
        }
        peer.keep_after_delete = sequence == StillPresent;
        // Cut off further reads immediately after the first proof, or at the
        // failed step. The kit's retry cannot obtain a new proof by accident.
        peer.list_failure = match sequence {
            Unreadable => Some(first..),
            Empty => Some(first + 1..),
            Removed => Some(confirming + 1..),
            ConfirmationUnavailable => Some(confirming..),
            StillPresent => None,
        };
    }
    let proved = matches!(sequence, Empty | Removed);
    match path {
        Path::Start(_) => {
            let answer = served
                .call(
                    "start-instance.v1",
                    support::run_args(&["/fake"]),
                    config(IMAGE),
                )
                .await;
            assert_eq!(
                outcome(&answer),
                if proved { "failed" } else { "unknown" },
                "{case}"
            );
            assert!(answer.structured_content.is_none(), "{case}");
            f.check_row(proved).await;
        }
        Path::Stop => {
            let answer = served
                .call("stop-instance.v1", target(), config(IMAGE))
                .await;
            assert_eq!(
                outcome(&answer),
                if proved { "succeeded" } else { "unknown" },
                "{case}"
            );
            assert_eq!(
                answer.structured_content.unwrap()["state"],
                if proved { "stopped" } else { "owed" },
                "{case}"
            );
            f.check_row(proved).await;
        }
        Path::Inspect => {
            let answer = served
                .call("inspect-instance.v1", target(), config(IMAGE))
                .await;
            let observed = match (sequence, state) {
                (Unreadable, _) => "unknown",
                (_, Some("running")) => "running",
                _ => "stopped",
            };
            assert_eq!(outcome(&answer), "succeeded", "{case}");
            assert_eq!(
                answer.structured_content.unwrap()["state"],
                observed,
                "{case}"
            );
            let rows = f.ledger.load().await.unwrap();
            assert_eq!(rows.len(), 1);
            let expected = if sequence == Empty {
                RunState::Stopped
            } else {
                RunState::Running
            };
            assert_eq!(
                (rows[0].state, rows[0].owed_stop),
                (expected, false),
                "{case}"
            );
            let peer = f.peer.lock().unwrap();
            assert!(peer.effects.is_empty(), "{case}");
            assert_eq!(peer.lists.len(), first, "{case}");
        }
        Path::Shutdown => {}
    }
    if sequence == Empty && path != Path::Shutdown {
        let repeat = served
            .call("stop-instance.v1", target(), config(IMAGE))
            .await;
        assert_eq!(outcome(&repeat), "succeeded", "{case}");
    }
    assert_eq!(served.shutdown().await.is_ok(), proved, "{case}");
    f.check_row(proved).await;
    let peer = f.peer.lock().unwrap();
    assert_eq!(peer.creates, usize::from(starting), "{case}");
    assert_eq!(
        peer.lists[0],
        (
            true,
            vec![format!("conduit.provider={}", f.backend.provider())]
        )
    );
    for list in &peer.lists[1..] {
        assert_target(list, f.backend.provider(), "i");
    }
    match sequence {
        Empty | Unreadable => {
            assert!(peer.effects.is_empty(), "{case}");
            if sequence == Empty {
                assert_eq!(peer.lists.len(), first, "{case}");
            }
        }
        Removed | ConfirmationUnavailable | StillPresent => {
            assert!(peer.lists.len() >= confirming, "{case}");
            assert!(
                peer.effects.starts_with(&[
                    "POST i/stop".into(),
                    "POST i/wait".into(),
                    "DELETE i".into()
                ]),
                "{case}"
            );
            if sequence == Removed {
                assert_eq!(peer.lists.len(), confirming, "{case}");
                assert_eq!(peer.effects.len(), 3, "{case}");
            }
        }
    }
    assert_eq!(
        !peer.units.is_empty(),
        state.is_some() && matches!(sequence, Unreadable | StillPresent),
        "{case}"
    );
}

#[tokio::test]
async fn empty_incumbent_lookup_then_503_preserves_only_incumbent_end() {
    let f = Fixture::new(Peer {
        list_failure: Some(3..),
        ..Peer::default()
    })
    .await;
    let served = Served::new(f.backend.clone(), f.ledger.clone()).await;
    f.ledger.save(&f.running_row("i")).await.unwrap();
    let mut next = support::run_args(&["/fake"]);
    next["instance"] = json!("j");
    let answer = served.call("start-instance.v1", next, config(IMAGE)).await;
    assert_eq!(outcome(&answer), "unknown");
    f.check_row(true).await;
    let stop = served
        .call("stop-instance.v1", target(), config(IMAGE))
        .await;
    assert_eq!(outcome(&stop), "succeeded");
    served.shutdown().await.unwrap();
    let peer = f.peer.lock().unwrap();
    assert_eq!(peer.creates, 0);
    assert!(peer.effects.is_empty());
    assert_eq!(peer.lists.len(), 3);
    assert_target(&peer.lists[1], f.backend.provider(), "i");
    assert_target(&peer.lists[2], f.backend.provider(), "j");
}

#[tokio::test]
async fn nonempty_stop_needs_a_post_delete_confirmation() {
    let f = Fixture::new(Peer {
        list_failure: Some(3..),
        ..Peer::default()
    })
    .await;
    let served = Served::new(f.backend.clone(), f.ledger.clone()).await;
    f.seed("i", "exited").await;
    let stop = served
        .call("stop-instance.v1", target(), config(IMAGE))
        .await;
    assert_eq!(outcome(&stop), "unknown");
    f.check_row(false).await;
    {
        let mut peer = f.peer.lock().unwrap();
        assert_eq!(peer.lists.len(), 3);
        assert_eq!(peer.effects, ["POST i/stop", "POST i/wait", "DELETE i"]);
        assert!(peer.units.is_empty());
        peer.list_failure = None;
    }
    served.shutdown().await.unwrap();
    f.check_row(true).await;
    assert_eq!(f.peer.lock().unwrap().lists.len(), 4);
}

#[tokio::test]
async fn five_independent_label_mismatches_and_escaped_id() {
    let f = Fixture::new(Peer::default()).await;
    let row = f.running_row("i +,%=.ø");
    let mut target = f.unit(&row, "exited");
    target["Id"] = json!("i");
    {
        let mut peer = f.peer.lock().unwrap();
        peer.units.push(target.clone());
        for key in target["Labels"].as_object().unwrap().keys() {
            let mut other = target.clone();
            other["Id"] = json!(key);
            other["Labels"][key] = json!("other");
            other["State"] = json!("running");
            peer.units.push(other);
        }
    }
    let observation = f.backend.observe(&row.context, OBJECT).await.unwrap();
    assert_eq!(
        (observation.state, observation.presence),
        (RunState::Stopped, Cleanup::Present)
    );
    f.backend.stop(&row.context, OBJECT).await.unwrap();
    let peer = f.peer.lock().unwrap();
    assert_eq!(peer.lists.len(), 3);
    for list in &peer.lists {
        assert_target(list, f.backend.provider(), &row.context.instance);
    }
    assert_eq!(peer.effects, ["POST i/stop", "POST i/wait", "DELETE i"]);
    assert_eq!(peer.units.len(), 5);
    assert!(peer.units.iter().all(|unit| unit["State"] == "running"));
}

#[tokio::test]
async fn an_exited_incumbent_and_its_running_successor_are_each_observed_once() {
    let f = Fixture::new(Peer::default()).await;
    let served = Served::new(f.backend.clone(), f.ledger.clone()).await;
    f.seed("i", "exited").await;
    f.seed("j", "running").await;
    let mut next = support::run_args(&["/fake"]);
    next["instance"] = json!("k");
    let answer = served.call("start-instance.v1", next, config(IMAGE)).await;
    assert_eq!(outcome(&answer), "succeeded");
    assert_eq!(answer.structured_content.unwrap()["instance"], "j");
    {
        let peer = f.peer.lock().unwrap();
        assert_eq!(peer.creates, 0);
        assert_eq!(peer.lists.len(), 4);
        for (list, id) in peer.lists[1..].iter().zip(["i", "j", "k"]) {
            assert_target(list, f.backend.provider(), id);
        }
    }
    let rows = f.ledger.load().await.unwrap();
    assert_eq!(rows.len(), 2);
    assert!(
        rows.iter()
            .all(|r| r.state == RunState::Running && !r.owed_stop)
    );
    let stopped = served
        .call("stop-instance.v1", target(), config(IMAGE))
        .await;
    assert_eq!(outcome(&stopped), "succeeded");
    {
        let mut peer = f.peer.lock().unwrap();
        assert_eq!(peer.effects, ["POST i/stop", "POST i/wait", "DELETE i"]);
        assert_eq!(peer.units.len(), 1);
        assert_eq!(peer.units[0]["Id"], "j");
        assert_eq!(peer.units[0]["State"], "running");
        peer.units.clear();
    }
    served.shutdown().await.unwrap();
}

async fn exited(fail_presence: bool) {
    let f = Fixture::new(Peer {
        fail_presence,
        refuse_stop: true,
        ..Peer::default()
    })
    .await;
    let served = Served::new(f.backend.clone(), f.ledger.clone()).await;
    f.seed("i", "exited").await;
    let inspected = served
        .call("inspect-instance.v1", target(), config(IMAGE))
        .await;
    assert_eq!(inspected.structured_content.unwrap()["state"], "stopped");
    assert_eq!(f.peer.lock().unwrap().lists.len(), 2);
    let stop = served
        .call("stop-instance.v1", target(), config(IMAGE))
        .await;
    assert_eq!(outcome(&stop), "unknown");
    assert!(served.shutdown().await.is_err());
    f.check_row(false).await;
    let peer = f.peer.lock().unwrap();
    assert_eq!(peer.units.len(), 1);
    assert!(peer.effects.iter().any(|s| s == "POST i/stop"));
}
#[tokio::test]
async fn still_present() {
    exited(false).await;
}
#[tokio::test]
async fn inventory_outage_does_not_prove_container_removal() {
    exited(true).await;
}

async fn remove_exited(with_successor: bool) {
    let f = Fixture::new(Peer::default()).await;
    let r = f.seed("i", "exited").await;
    if with_successor {
        f.seed("j", "running").await;
    }
    let b = &f.backend;
    assert_eq!(
        b.state(&r.context, OBJECT).await.unwrap(),
        RunState::Stopped
    );
    assert_eq!(b.presence(&r.context, OBJECT).await, Cleanup::Present);
    b.stop(&r.context, OBJECT).await.unwrap();
    assert_eq!(b.presence(&r.context, OBJECT).await, Cleanup::Absent);
    let peer = f.peer.lock().unwrap();
    assert_eq!(peer.lists.len(), 5);
    for list in &peer.lists {
        assert_target(list, b.provider(), "i");
    }
    assert_eq!(peer.effects, ["POST i/stop", "POST i/wait", "DELETE i"]);
    assert_eq!(peer.units.len(), usize::from(with_successor));
    if with_successor {
        assert_eq!(peer.units[0]["Id"], "j");
        assert_eq!(peer.units[0]["State"], "running");
    }
}

fn assert_target((all, labels): &(bool, Vec<String>), provider: &str, id: &str) {
    assert!(*all);
    let mut expected = vec![
        format!("conduit.provider={provider}"),
        format!("conduit.object={OBJECT}"),
        "conduit.machine=guest".into(),
        format!("conduit.instance={id}"),
        "conduit.owner=p".into(),
    ];
    expected.sort();
    let mut actual = labels.clone();
    actual.sort();
    assert_eq!(actual, expected);
}

#[tokio::test]
async fn presence_and_cleanup_list_by_all_five_labels_including_exited() {
    remove_exited(false).await;
}
#[tokio::test]
async fn an_exited_predecessor_is_removed_without_touching_its_running_successor() {
    remove_exited(true).await;
}
