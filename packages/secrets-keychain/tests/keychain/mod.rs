//! Only the settings command's output and the Security framework calls are doubled. The
//! default-path parsing, interaction guard, locator, file identity, status mapping, MCP
//! handler and serialization run as built, on both platforms.
//!
//! Each test installs one fixture on its own thread. The tests run on Tokio's
//! current-thread runtime, so the in-process server answers on that thread too. A doubled
//! call with no fixture installed fails the test instead of reaching anything real.
use crate::{
    EXTENSION, KeychainServer, OPERATION, OUTCOME, PREFIX, REASON, RESTRICTION,
    keychain::{ITEM_NOT_FOUND, UNLOCK_STATE, read, read_item},
};
use rmcp::{
    RoleClient, RoleServer, ServiceExt,
    model::*,
    service::{RunningService, ServiceError},
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    cell::RefCell,
    fs, io,
    os::unix::{fs::symlink, process::ExitStatusExt},
    path::{Path, PathBuf},
    process::{ExitStatus, Output},
};

const SERVICE: &str = "fixture";
const ACCOUNT: &str = "selected";
// The framework's codes for a lookup refused without interaction and a refused item.
const INTERACTION_NOT_ALLOWED: i32 = -25308;
const AUTHENTICATION_FAILED: i32 = -25293;
const CANCELLED: i32 = -128;
// Distinct prefixes before the bad byte and the padding, so an echoed prefix is caught.
const INVALID_MARKER: &str = "invalid-prefix-marker";
const OVERSIZED_MARKER: &str = "oversized-prefix-marker";

const LOCKED: &str = "keychain store could not be read: keychain is locked";
const MISSING: &str = "keychain store could not be read: generic password item is missing";
const REFUSED: &str = "keychain store could not be read: access to the item was refused";
const DEFAULT_CHECK: &str =
    "keychain store could not be read: the default keychain path could not be verified";
const INTERACTION: &str =
    "keychain store could not be read: user interaction could not be disabled";
const OPEN: &str = "keychain store could not be read: keychain file could not be opened";

/// One call through the doubled seam, in the order the store made it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Call {
    Command,
    Disable,
    Allowed,
    Open,
    Find,
    Status,
    Restore,
}
use Call::*;

/// What the settings command does when asked for the user's default keychain.
#[derive(Clone)]
enum Settings {
    Prints(Vec<u8>),
    Exits(i32, Vec<u8>),
    CannotStart,
}

/// The doubled machine. It starts as a working, unlocked dedicated store whose settings
/// report one fixed protected path.
struct Machine {
    protected: PathBuf,
    store: PathBuf,
    settings: Settings,
    disable_fails: bool,
    allowed: Result<bool, ()>,
    open_fails: bool,
    /// The store's own status bits. Bit 0 clear means locked, for every item alike.
    bits: u32,
    /// What the status call returns. Only zero reports the bits.
    status_result: i32,
    /// A lookup code that replaces every unlocked item's own answer.
    lookup: Option<i32>,
    calls: Vec<Call>,
}

thread_local! {
    static MACHINE: RefCell<Option<Machine>> = const { RefCell::new(None) };
}

fn machine<R>(f: impl FnOnce(&mut Machine) -> R) -> R {
    MACHINE.with_borrow_mut(|machine| f(machine.as_mut().expect("no doubled machine installed")))
}

fn record(call: Call) {
    machine(|m| m.calls.push(call));
}

/// A scratch directory whose `selected` file is the only store the double opens.
struct Fixture {
    directory: tempfile::TempDir,
}

impl Fixture {
    fn new(selected: &[u8]) -> Self {
        let directory = tempfile::tempdir().unwrap();
        let store = directory.path().join("selected");
        fs::write(&store, selected).unwrap();
        let protected = directory.path().join("protected");
        let printed = format!("    \"{}\"\n", protected.display()).into_bytes();
        MACHINE.with_borrow_mut(|machine| {
            *machine = Some(Machine {
                protected,
                store: store.canonicalize().unwrap(),
                settings: Settings::Prints(printed),
                disable_fails: false,
                allowed: Ok(false),
                open_fails: false,
                bits: UNLOCK_STATE,
                status_result: 0,
                lookup: None,
                calls: vec![],
            })
        });
        Self { directory }
    }

    fn dir(&self) -> &Path {
        self.directory.path()
    }

    fn store(&self) -> PathBuf {
        self.dir().join("selected")
    }

    fn set(&self, f: impl FnOnce(&mut Machine)) {
        machine(f);
    }

    fn take_calls(&self) -> Vec<Call> {
        machine(|m| std::mem::take(&mut m.calls))
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        MACHINE.with_borrow_mut(Option::take);
    }
}

pub(crate) async fn default_keychain_output() -> io::Result<Output> {
    record(Command);
    let output = |code: i32, stdout| Output {
        status: ExitStatus::from_raw(code << 8),
        stdout,
        stderr: vec![],
    };
    match machine(|m| m.settings.clone()) {
        Settings::Prints(stdout) => Ok(output(0, stdout)),
        Settings::Exits(code, stdout) => Ok(output(code, stdout)),
        Settings::CannotStart => Err(io::ErrorKind::NotFound.into()),
    }
}

/// Dropping it enables interaction again, as the framework's guard does.
pub(crate) struct Interaction;

impl Drop for Interaction {
    fn drop(&mut self) {
        record(Restore);
    }
}

pub(crate) fn disable_user_interaction() -> Result<Interaction, ()> {
    record(Disable);
    if machine(|m| m.disable_fails) {
        Err(())
    } else {
        Ok(Interaction)
    }
}

pub(crate) fn user_interaction_allowed() -> Result<bool, ()> {
    record(Allowed);
    machine(|m| m.allowed)
}

pub(crate) struct Keychain(PathBuf);

pub(crate) fn open(path: &Path) -> Result<Keychain, ()> {
    record(Open);
    let (store, fails) = machine(|m| (m.store.clone(), m.open_fails));
    assert!(
        path == store,
        "the store opened a keychain it was not given"
    );
    if fails { Err(()) } else { Ok(Keychain(store)) }
}

pub(crate) fn find_generic_password(
    keychain: &Keychain,
    service: &str,
    account: &str,
) -> Result<Vec<u8>, i32> {
    record(Find);
    assert_eq!(service, SERVICE);
    let (bits, lookup) = machine(|m| (m.bits, m.lookup));
    // With interaction disabled, a locked store answers no item lookup at all.
    if bits & UNLOCK_STATE == 0 {
        return Err(INTERACTION_NOT_ALLOWED);
    }
    if let Some(code) = lookup {
        return Err(code);
    }
    let padded = |marker: &str, tail: &[u8]| [marker.as_bytes(), tail].concat();
    match account {
        "untrusted" => Err(AUTHENTICATION_FAILED),
        "missing" => Err(ITEM_NOT_FOUND),
        "invalid" => Ok(padded(INVALID_MARKER, &[0xff])),
        "oversized" => {
            let pad = crate::MAX_VALUE_BYTES + 1 - OVERSIZED_MARKER.len();
            Ok(padded(OVERSIZED_MARKER, &vec![b'x'; pad]))
        }
        ACCOUNT => Ok(fs::read(&keychain.0).unwrap()),
        _ => panic!("unexpected item"),
    }
}

pub(crate) fn keychain_status(_: &Keychain, status: &mut u32) -> i32 {
    record(Status);
    let (result, bits) = machine(|m| (m.status_result, m.bits));
    if result == 0 {
        *status = bits;
    }
    result
}

fn request(config: Value) -> CallToolRequestParams {
    serde_json::from_value(json!({"name":"get-secret.v1","arguments":{},"_meta":{
        "io.modelcontextprotocol/clientCapabilities":{"extensions":{EXTENSION:{"revision":"v0"}}},
        "io.github.shrav-k.conduit/object":"secret-object",
        "io.github.shrav-k.conduit/operation":OPERATION,
        "io.github.shrav-k.conduit/invocation":"test-invocation",
        "io.github.shrav-k.conduit/caller":"setup-caller",
        "io.github.shrav-k.conduit/filters":[],
        "io.github.shrav-k.conduit/config":config,
        "io.github.shrav-k.conduit/revision":"r1",
        "io.github.shrav-k.conduit/conduit":"object-secret-conduit"
    }}))
    .expect("build request")
}

fn with_meta(request: CallToolRequestParams, key: &str, value: Value) -> CallToolRequestParams {
    let mut wire = serde_json::to_value(request).expect("serialize request");
    wire["_meta"][key] = value;
    serde_json::from_value(wire).expect("build request")
}

pub fn failed(wire: &Value, message: &str) {
    assert!(
        wire["isError"] == true && wire["_meta"][OUTCOME] == "failed",
        "expected failed outcome"
    );
    assert!(
        wire.get("structuredContent").is_none(),
        "failed read included a value"
    );
    assert!(
        wire["content"][0]["text"] == message,
        "unexpected failure diagnostic"
    );
}

fn locator(path: &Path, account: &str) -> Value {
    json!({"keychain":path,"service":SERVICE,"account":account})
}

fn succeeded(wire: &Value, expected: &str) {
    assert!(
        wire["isError"] == false && wire["_meta"][crate::OUTCOME] == "succeeded",
        "synthetic read did not succeed"
    );
    let value = wire["structuredContent"]["value"]
        .as_str()
        .expect("read returned no value");
    assert!(
        Sha256::digest(value) == Sha256::digest(expected),
        "read returned unexpected bytes"
    );
}

fn refuses(wire: &Value, message: &str, markers: &[&str]) {
    failed(wire, message);
    let reply = wire.to_string();
    assert!(
        markers.iter().all(|value| !reply.contains(value)),
        "refusal included a marker"
    );
}

/// The handler served in process over a duplex pipe, so every lookup meets the double.
struct Served {
    client: RunningService<RoleClient, ()>,
    server: RunningService<RoleServer, KeychainServer>,
}

impl Served {
    async fn start() -> Self {
        let (tx, rx) = tokio::io::duplex(4096);
        let (client, server) = tokio::join!(().serve(tx), KeychainServer.serve(rx));
        Self {
            client: client.unwrap(),
            server: server.unwrap(),
        }
    }

    async fn send(&self, request: CallToolRequestParams) -> Result<Value, ServiceError> {
        tokio::time::timeout(
            std::time::Duration::from_secs(5),
            self.client.call_tool(request),
        )
        .await
        .expect("read stalled")
        .map(|result| serde_json::to_value(result).unwrap())
    }

    async fn call(&self, request: CallToolRequestParams) -> Value {
        self.send(request)
            .await
            .unwrap_or_else(|_| panic!("read failed"))
    }

    async fn stop(self) {
        self.client.cancel().await.unwrap();
        self.server.waiting().await.unwrap();
    }
}

#[test]
fn a_locked_store_yields_no_item_and_reports_the_lock_first() {
    let fixture = Fixture::new(b"locked-marker");
    let store = fixture.store().canonicalize().unwrap();
    fixture.set(|m| m.bits = 0);
    // The lock belongs to the store, so no item's own state can answer before it.
    for item in [ACCOUNT, "missing", "untrusted", "invalid", "oversized"] {
        assert!(
            read_item(&store, SERVICE, item).err() == Some(LOCKED),
            "a locked store answered an item lookup with something other than its lock"
        );
        assert_eq!(
            fixture.take_calls(),
            [Disable, Allowed, Open, Find, Status, Restore]
        );
    }
}

#[test]
fn status_and_lock_bits_map_every_failed_lookup() {
    let fixture = Fixture::new(b"");
    let store = fixture.store().canonicalize().unwrap();
    for code in [
        ITEM_NOT_FOUND,
        INTERACTION_NOT_ALLOWED,
        AUTHENTICATION_FAILED,
        CANCELLED,
    ] {
        let item = if code == ITEM_NOT_FOUND {
            MISSING
        } else {
            REFUSED
        };
        for status_result in [0, -1] {
            for bits in 0..8 {
                fixture.set(|m| {
                    m.lookup = Some(code);
                    m.bits = bits;
                    m.status_result = status_result;
                });
                let locked = bits & UNLOCK_STATE == 0;
                // An unreadable status cannot report a lock. A locked store's lookup is
                // then the framework's refusal without interaction.
                let expected = match (status_result == 0, locked) {
                    (true, true) => LOCKED,
                    (false, true) => REFUSED,
                    (_, false) => item,
                };
                assert_eq!(read_item(&store, SERVICE, ACCOUNT).err(), Some(expected));
                assert_eq!(
                    fixture.take_calls(),
                    [Disable, Allowed, Open, Find, Status, Restore]
                );
            }
        }
    }
}

#[tokio::test]
async fn each_refusal_stops_before_the_next_call() {
    let fixture = Fixture::new(b"step-marker");
    let store = fixture.store();
    let protected = machine(|m| m.protected.clone());
    let quoted = |path: &str| format!("\"{path}\"\n").into_bytes();
    let malformed = [
        format!("{}\n", protected.display()).into_bytes(),
        quoted("relative/login.keychain-db"),
        quoted("/a\"b"),
        quoted("/a\\b"),
        quoted("/a\nb"),
        quoted("/a\0b"),
        b"\"/a\xffb\"\n".to_vec(),
        b"\"\"\n".to_vec(),
        vec![],
    ];
    let mut settings: Vec<_> = malformed.into_iter().map(Settings::Prints).collect();
    settings.push(Settings::Exits(1, quoted(&protected.display().to_string())));
    settings.push(Settings::CannotStart);
    for answer in settings {
        fixture.set(|m| m.settings = answer);
        let result = read(&store, SERVICE, ACCOUNT).await;
        assert_eq!(result.err(), Some(DEFAULT_CHECK));
        assert_eq!(fixture.take_calls(), [Command]);
    }
    let printed = format!("    \"{}\"\n", protected.display()).into_bytes();
    // A fault in one step, the refusal it gives and every call made up to it.
    type Step = (fn(&mut Machine), &'static str, &'static [Call]);
    let steps: [Step; 4] = [
        (|m| m.disable_fails = true, INTERACTION, &[Command, Disable]),
        (
            |m| m.allowed = Ok(true),
            INTERACTION,
            &[Command, Disable, Allowed, Restore],
        ),
        (
            |m| m.allowed = Err(()),
            INTERACTION,
            &[Command, Disable, Allowed, Restore],
        ),
        (
            |m| m.open_fails = true,
            OPEN,
            &[Command, Disable, Allowed, Open, Restore],
        ),
    ];
    for (fault, message, calls) in steps {
        fixture.set(|m| {
            m.settings = Settings::Prints(printed.clone());
            m.disable_fails = false;
            m.allowed = Ok(false);
            m.open_fails = false;
            fault(m);
        });
        assert_eq!(read(&store, SERVICE, ACCOUNT).await.err(), Some(message));
        assert_eq!(fixture.take_calls(), calls);
    }
    fixture.set(|m| m.open_fails = false);
    // A found item needs no status call, and interaction is restored after the lookup.
    assert_eq!(
        read(&store, SERVICE, ACCOUNT).await.as_deref(),
        Ok("step-marker")
    );
    assert_eq!(
        fixture.take_calls(),
        [Command, Disable, Allowed, Open, Find, Restore]
    );
}

#[tokio::test]
async fn named_item_rotation_lock_and_refusals() {
    let fixture = Fixture::new(b"first-marker\n");
    let dir = fixture.dir();
    let file = fixture.store();
    let other = dir.join("other");
    let login = dir.join("login.keychain-db");
    let alias = dir.join("alias");
    let reported = dir.join("reported");
    let protected = machine(|m| m.protected.clone());
    fs::write(&other, "second-marker").unwrap();
    fs::write(&login, []).unwrap();
    fs::write(&protected, []).unwrap();
    symlink(&login, &alias).unwrap();
    symlink(&protected, &reported).unwrap();
    let served = Served::start().await;
    let call = |path: &Path, account: &str| served.call(request(locator(path, account)));
    succeeded(&call(&file, ACCOUNT).await, "first-marker\n");
    fs::write(&file, "updated-marker").unwrap();
    succeeded(&call(&file, ACCOUNT).await, "updated-marker");
    let markers = [
        "first-marker",
        "updated-marker",
        "second-marker",
        INVALID_MARKER,
        OVERSIZED_MARKER,
    ];
    fixture.set(|m| m.bits = 0);
    // While the store is locked, every item answers with the lock and none returns bytes.
    for item in [ACCOUNT, "missing", "untrusted", "invalid", "oversized"] {
        refuses(&call(&file, item).await, LOCKED, &markers);
    }
    fixture.set(|m| m.bits = UNLOCK_STATE);
    for (path, item, why) in [
        (&dir.join("missing"), ACCOUNT, "keychain file is missing"),
        (&dir.to_owned(), ACCOUNT, "path is not a regular file"),
        (&file, "missing", "generic password item is missing"),
        (&file, "untrusted", "access to the item was refused"),
        (&file, "invalid", "value is not valid UTF-8"),
        (&file, "oversized", "value exceeds 65536 bytes"),
        (&login, ACCOUNT, "only a dedicated keychain is allowed"),
        (&alias, ACCOUNT, "only a dedicated keychain is allowed"),
        (&protected, ACCOUNT, "only a dedicated keychain is allowed"),
        (&reported, ACCOUNT, "only a dedicated keychain is allowed"),
    ] {
        refuses(
            &call(path, item).await,
            &format!("keychain store could not be read: {why}"),
            &markers,
        );
    }
    succeeded(&call(&file, ACCOUNT).await, "updated-marker");
    assert_eq!(fs::read(other).unwrap(), b"second-marker");
    served.stop().await;
}

#[tokio::test]
async fn capability_and_filter_refusals_reach_no_os_call() {
    let fixture = Fixture::new(b"selected-marker");
    let served = Served::start().await;
    let config = locator(&fixture.store(), ACCOUNT);
    for capabilities in [
        json!({}),
        json!({"extensions":{EXTENSION:{"revision":"wrong"}}}),
    ] {
        let response = served
            .send(with_meta(
                request(config.clone()),
                "io.modelcontextprotocol/clientCapabilities",
                capabilities,
            ))
            .await;
        let Err(ServiceError::McpError(error)) = response else {
            panic!("missing or unsupported extension was not refused");
        };
        assert_eq!(error.code.0, -32021);
        assert_eq!(
            error.data.unwrap()["requiredCapabilities"]["extensions"][EXTENSION]["revision"],
            "v0"
        );
    }
    let restriction = json!({"operation":"filter.v1","arguments":{"label":"selected"}});
    let response = served
        .call(with_meta(
            request(config),
            &format!("{PREFIX}filters"),
            json!([restriction]),
        ))
        .await;
    assert!(response["isError"] == true);
    assert!(response["_meta"][REASON] == "unavailable");
    assert!(response["_meta"][RESTRICTION] == restriction);
    assert!(response["_meta"].get(OUTCOME).is_none());
    assert!(response.get("structuredContent").is_none());
    assert!(!response.to_string().contains("selected-marker"));
    assert!(fixture.take_calls().is_empty());
    served.stop().await;
}

#[tokio::test]
async fn malformed_locators_fail_before_any_read() {
    let fixture = Fixture::new(b"selected-marker");
    let served = Served::start().await;
    let absolute = fixture.store();
    let keys = "keychain store could not be read: configuration must contain only keychain, service and account";
    for (locator, message) in [
        (json!("locator"), keys),
        (json!({"keychain":absolute,"service":SERVICE}), keys),
        (
            json!({"keychain":absolute,"service":SERVICE,"account":ACCOUNT,"extra":true}),
            keys,
        ),
        (
            json!({"keychain":"relative","service":SERVICE,"account":ACCOUNT}),
            "keychain store could not be read: keychain must be an absolute path",
        ),
        (
            json!({"keychain":absolute,"service":"","account":ACCOUNT}),
            "keychain store could not be read: service must be a non-empty string",
        ),
        (
            json!({"keychain":absolute,"service":SERVICE,"account":""}),
            "keychain store could not be read: account must be a non-empty string",
        ),
    ] {
        refuses(
            &served.call(request(locator)).await,
            message,
            &["selected-marker"],
        );
    }
    assert!(fixture.take_calls().is_empty());
    served.stop().await;
}
