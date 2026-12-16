//! Exercise the real adapter and ledger against a private Unix socket.
#[path = "recovery/cleanup.rs"]
mod cleanup;
mod support;

use docker::{DockerBackend, Ledger, shape};
use runtime_provider_kit::{RunRecord, RunState, RuntimeBackend, StateStore};
use serde_json::{Value, json};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::UnixListener,
};

struct Inventory {
    _dir: tempfile::TempDir,
    backend: Arc<DockerBackend>,
    ledger: Arc<Ledger>,
    lists: Arc<AtomicUsize>,
}

impl Inventory {
    async fn new(observed: &[&str]) -> Self {
        Self::with_labels(observed, None).await
    }
    async fn with_labels(observed: &[&str], wrong: Option<&str>) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("list.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        let ledger = Arc::new(Ledger::open(dir.path()).unwrap());
        let settings = support::settings(dir.path(), &socket);
        let backend = Arc::new(DockerBackend::new(&settings, ledger.clone()).unwrap());
        for id in ["first", "second"] {
            ledger.save(&ended(id)).await.unwrap();
        }
        let units: Vec<Value> = observed
            .iter()
            .map(|id| {
                let r = ended(id);
                let mut labels = shape::labels(backend.provider(), &r.object, &r.context);
                if let Some(key) = wrong {
                    labels.insert(key.into(), "wrong".into());
                }
                json!({"Id":id,"Labels":labels})
            })
            .collect();
        let body = json!(units).to_string();
        let lists = Arc::<AtomicUsize>::default();
        let calls = lists.clone();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let mut stream = BufReader::new(stream);
                let mut line = String::new();
                stream.read_line(&mut line).await.unwrap();
                assert!(line.starts_with("GET ") && line.contains("/containers/json?"));
                loop {
                    line.clear();
                    if stream.read_line(&mut line).await.unwrap() == 0 || line == "\r\n" {
                        break;
                    }
                }
                let (status, payload) = if calls.fetch_add(1, Ordering::SeqCst) == 0 {
                    ("200 OK", body.as_str())
                } else {
                    ("503 Unavailable", "{}")
                };
                let response = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
                    payload.len()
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
            lists,
        }
    }
    async fn rows(&self) -> Value {
        json!(self.ledger.load().await.unwrap())
    }
}

fn ended(id: &str) -> RunRecord {
    serde_json::from_value(json!({
        "object":"object", "context":{"provider":"provider","instance":id,"machine_id":"machine","revision":"rev","runtime_identity":support::RUNTIME},
        "state":"stopped","owed_stop":false
    })).unwrap()
}

#[tokio::test]
async fn empty_inventory_never_reopens_confirmed_ends_even_if_the_socket_then_fails() {
    let fixture = Inventory::new(&[]).await;
    let original = fixture.rows().await;
    let served = support::Served::new(fixture.backend.clone(), fixture.ledger.clone()).await;
    assert_eq!(fixture.rows().await, original);
    served.shutdown().await.unwrap();
    assert_eq!(fixture.rows().await, original);
    assert_eq!(fixture.lists.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn only_a_matching_survivor_can_reopen_its_own_stop() {
    let fixture = Inventory::new(&["second"]).await;
    let served = support::Served::new(fixture.backend.clone(), fixture.ledger.clone()).await;
    assert!(served.shutdown().await.is_err());
    let mut debt = ended("second");
    debt.state = RunState::Unknown;
    debt.owed_stop = true;
    assert_eq!(fixture.rows().await, json!([ended("first"), debt]));
    assert!(fixture.lists.load(Ordering::SeqCst) > 1);
}

#[tokio::test]
async fn a_matching_unit_does_not_hide_an_orphan_or_a_failed_list() {
    let fixture = Inventory::new(&["second", "third"]).await;
    assert!(fixture.backend.inventory().await.is_err());
    assert!(fixture.backend.startup_refusal().contains("no record"));
    assert!(fixture.backend.inventory().await.is_err());
    assert_eq!(
        fixture.rows().await,
        json!([ended("first"), ended("second")])
    );
}

#[tokio::test]
async fn the_same_instance_label_alone_cannot_reopen_a_stop() {
    for label in [
        shape::PROVIDER_LABEL,
        shape::OWNER_LABEL,
        shape::MACHINE_LABEL,
        shape::OBJECT_LABEL,
    ] {
        let fixture = Inventory::with_labels(&["second"], Some(label)).await;
        assert!(fixture.backend.inventory().await.is_err(), "{label}");
        assert_eq!(
            fixture.rows().await,
            json!([ended("first"), ended("second")])
        );
    }
}
