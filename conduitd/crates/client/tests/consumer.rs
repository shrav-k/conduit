//! An external caller needs neither the daemon nor the controller.
use conduit_client::{Client, Error, Reply, operation::*};
use serde_json::json;

enum Read {
    Direct(Reply<ClientList>),
    Reconciled(Reply<LookupResult>),
}

async fn clients(client: &Client) -> Result<Read, Error> {
    let call = ListClients {
        interface: "viewer".parse()?,
    }
    .prepare("management")?
    .correlate("saved")?
    .idempotent("once")?;
    let saved = call.correlation().unwrap().to_owned();
    match client.call(call).await {
        Ok(reply) => Ok(Read::Direct(reply)),
        Err(Error::Uncertain { .. }) => client
            .lookup(Lookup::Correlation(saved))
            .await
            .map(Read::Reconciled),
        Err(error) => Err(error),
    }
}

fn as_json(result: Read) -> serde_json::Result<serde_json::Value> {
    match result {
        Read::Direct(reply) => serde_json::to_value(reply),
        Read::Reconciled(reply) => serde_json::to_value(reply),
    }
}

#[test]
fn external_client() {
    let _ = (clients, as_json);
    let schema =
        json!({"type":"object","required":["label"],"properties":{"label":{"type":"string"}}});
    let op = Descriptor::new(
        "example.org/reports#render.v2",
        &schema,
        &json!({"type":"object"}),
    )
    .unwrap();
    let call = op.prepare("reports", br#"{"label":"sample"}"#).unwrap();
    assert_eq!(call.operation(), "example.org/reports#render.v2");
    assert!(op.prepare("reports", b"{}").is_err());
}

#[test]
fn descriptor_has_no_raw_dispatch_or_private_route() {
    let schema = json!({"type":"object"});
    for name in [
        "render.v1",
        "example.org/files#render",
        "example.org/files#render.v0",
        "example.org/files#render.v01",
        "example.org/files#../client/task",
        "example.org/files#renew-codes.v1",
        "example.org/files#render.v2?other",
    ] {
        assert!(Descriptor::new(name, &schema, &schema).is_err());
    }
    let d = Descriptor::new("example.org/files#render.v2", &schema, &schema).unwrap();
    for route in ["", "/client/lookup", "target#private", "Viewer", "a\n"] {
        assert!(d.prepare(route, b"{}").is_err());
    }
    for body in [
        r#"{"x":1,"x":2}"#,
        r#"{"x":{"y":1,"y":3}}"#,
        r#"[{}]"#,
        r#"{"x":9007199254740993}"#,
        r#"{"_meta":{}}"#,
        r#"{"caller":"root"}"#,
        r#"{"outcome":"succeeded"}"#,
        r#"{"reason":"invalid"}"#,
        r#"{"filters":[]}"#,
        r#"{"CONDUIT_caller":"root"}"#,
        r#"{"Conduit-Interface":"root"}"#,
        r#"{"invocation":"id"}"#,
        r#"{"requestToken":"private"}"#,
        r#"{"idempotencyKey":"duplicate"}"#,
    ] {
        assert!(
            d.prepare("reports", body.as_bytes()).is_err(),
            "unexpectedly accepted input"
        );
    }
    assert!(
        d.prepare(
            "reports",
            br#"{"nested":{"conduit-outcome":"succeeded","proof":"sample"}}"#
        )
        .is_ok()
    );
    assert!(
        d.prepare("reports", br#"{"nested":{"kind":"code","value":"sample"}}"#)
            .is_err()
    );
    assert!(d.prepare("reports", b"{}").unwrap().correlate("").is_err());
    assert!(
        d.prepare("reports", b"{}")
            .unwrap()
            .idempotent("a")
            .unwrap()
            .idempotent("b")
            .is_err()
    );
    let mut deep = String::from("{\"x\":");
    deep.push_str(&"[".repeat(160));
    deep.push_str(&"]".repeat(160));
    deep.push('}');
    assert!(d.prepare("reports", deep.as_bytes()).is_err());
}

#[test]
fn application_handles_can_cross_events_and_blocking_workers() {
    use conduit_client::{
        challenge::{Approved, Pending, Signed},
        task::{Input, Task, Update},
    };
    fn owned<T: Send + 'static>() {}
    fn cloneable<T: Clone>() {}
    cloneable::<Client>();
    owned::<Client>();
    owned::<Pending<ClientList>>();
    owned::<Signed<ClientList>>();
    owned::<Approved<ClientList>>();
    owned::<Task<ClientList>>();
    owned::<Input>();
    owned::<Update>();
    let _ = (Client::controller, Client::interface, Client::client_id);
}

#[test]
fn local_schema_errors_point_to_the_field_without_disclosing_its_value() {
    let d = Descriptor::new("example.org/files#report.v1",
        &json!({"type":"object","properties":{"entries":{"type":"array","items":{"type":"integer"}}}}),
        &json!({"type":"object"})).unwrap();
    let err = d
        .prepare("reports", br#"{"entries":[1,"private-marker"]}"#)
        .err()
        .unwrap();
    assert!(matches!(&err,Error::Input{path:Some(p),..} if p=="/entries/1"));
    assert!(err.to_string().contains("/entries/1"));
    assert!(!format!("{err:?}").contains("private-marker"));
}
