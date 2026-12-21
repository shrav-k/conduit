use super::*;
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use p256::ecdsa::{Signature, SigningKey, VerifyingKey, signature::Signer, signature::Verifier};
use p256::elliptic_curve::rand_core::OsRng;
use std::fs;
use std::os::unix::fs::PermissionsExt;

// These regression tests cover storage, fault recovery and subscription
// cleanup in stores created with the retired helper contract. Pin that
// contract in the test's in-memory catalog only. The active installation
// tests and the portable old-input refusals use the shipping catalog.
pub(super) fn use_previous_catalog(context: &mut Context) {
    let contracts = &mut context
        .core_environment
        .scopes
        .get_mut("core")
        .unwrap()
        .contracts;
    for doc in &mut context.builtin.as_mut().unwrap().documents {
        if doc["kind"] != "Operation" {
            continue;
        }
        let name = doc["metadata"]["name"].as_str().unwrap().to_owned();
        let spec = &mut doc["spec"];
        match name.as_str() {
            "admit-client.v1" | "remove-client.v1" => {
                spec["reservedToRoot"] = json!(true);
                let input = &mut spec["inputSchema"];
                input["properties"]
                    .as_object_mut()
                    .unwrap()
                    .retain(|k, _| matches!(k.as_str(), "interface" | "name"));
                input["required"] = json!(["interface", "name"]);
                if name == "admit-client.v1" {
                    spec["outputSchema"]["properties"]["file"] = json!({"type":"string"});
                    spec["outputSchema"]["required"] = json!(["client", "file"]);
                }
            }
            "inspect.v1" => {
                let clients = spec
                    .pointer_mut("/outputSchema/properties/status/properties/clients")
                    .unwrap();
                clients["items"] = json!({"type":"object","properties":{
                    "id":{"$ref":format!("{}#id.v1",context.core_package)},
                    "name":{"$ref":format!("{}#name.v1",context.core_package)}
                },"required":["id","name"],"additionalProperties":false});
            }
            _ => continue,
        }
        contracts.insert(name, doc.clone());
    }
}

fn established(path: &Path) -> Shell {
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
    let repository = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let config = Config {
        controller_url: format!("http://{}/mcp", listener.local_addr().unwrap()),
        ..Config::default()
    };
    let mut context = boundary::context(&repository).unwrap();
    use_previous_catalog(&mut context);
    let shell = Shell::open(path, context, config).unwrap();
    shell.submit(json!({"kind":"first-start","machine":{"hostname":"client-tests.example","labels":{"kubernetes.io/hostname":"client-tests.example","kubernetes.io/os":"linux","kubernetes.io/arch":"amd64"},"state":"reachable"}}), &MissingExecutor).unwrap();
    shell
}

fn root(shell: &Shell) -> String {
    shell
        .state()
        .unwrap()
        .objects
        .iter()
        .find(|o| o["kind"] == "Interface" && o["name"] == "root" && o.get("spec").is_none())
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .into()
}

fn request(shell: &Shell, operation: &str) -> Value {
    json!({"kind":"invoke","request":{"identity":{"kind":"object","id":root(shell)},"tool":format!("management.{operation}"),"arguments":{"interface":"root","name":"app"}}})
}

fn admit(shell: &Shell) -> Value {
    let reply = shell
        .submit(request(shell, "admit-client.v1"), &MissingExecutor)
        .unwrap();
    assert!(reply["_meta"][format!("{}outcome", shell.context.meta_prefix)] == "succeeded");
    reply
}

fn clients(shell: &Shell) -> Value {
    let input = json!({"kind":"invoke","request":{"identity":{"kind":"object","id":root(shell)},"tool":"management.inspect.v1","arguments":{"object":{"kind":"Interface","name":"root"}}}});
    shell.submit(input, &MissingExecutor).unwrap()["structuredContent"]["status"]["clients"].clone()
}

// This legacy Shell fixture exercises CNF-012 with an ephemeral
// fixture signer. The writer checks the request and the current Interface
// (including revision and clients) together before the normal preflight.
pub(super) struct RetirementProof(VerifyingKey, Signature);

impl RetirementProof {
    fn act(request: &Value, state: &State) -> Option<Vec<u8>> {
        let id = request["arguments"]["expectedId"].as_str()?;
        let interface = state
            .objects
            .iter()
            .find(|o| o["kind"] == "Interface" && o["id"] == id)?;
        serde_json_canonicalizer::to_vec(&(request, interface)).ok()
    }

    pub(super) fn verify(self, request: &Value, state: &State) -> Option<String> {
        let act = Self::act(request, state)?;
        self.0.verify(&act, &self.1).ok()?;
        Some(request["arguments"]["expectedId"].as_str()?.to_owned())
    }
}

fn signed_retirement(shell: &Shell, name: &str, id: &Value) -> Value {
    let request = json!({
        "identity":{"kind":"object","id":root(shell)},
        "tool":"management.retire.v1",
        "arguments":{"object":{"kind":"Interface","name":name},"expectedId":id}
    });
    let signer = SigningKey::random(&mut OsRng);
    let act = RetirementProof::act(&request, &shell.state().unwrap()).unwrap();
    let proof = RetirementProof(*signer.verifying_key(), signer.sign(&act));
    assert!(
        shell
            .retirement_proof
            .lock()
            .unwrap()
            .replace(proof)
            .is_none()
    );
    json!({"kind":"invoke","request":request})
}

fn file_count(path: &Path) -> usize {
    fs::read_dir(path.join("clients"))
        .map(|entries| entries.count())
        .unwrap_or(0)
}

fn contains(bytes: &[u8], needle: &[u8]) -> bool {
    bytes.windows(needle.len()).any(|window| window == needle)
}

fn check_other_files(path: &Path, token_path: &Path, token: &[u8], signature: &[u8]) {
    for entry in fs::read_dir(path).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        if path == token_path {
            continue;
        }
        if entry.file_type().unwrap().is_dir() {
            check_other_files(&path, token_path, token, signature);
        } else if entry.file_type().unwrap().is_file() {
            let bytes = fs::read(&path).unwrap();
            assert!(
                !contains(&bytes, token),
                "token occurrence count must be zero"
            );
            assert!(
                !contains(&bytes, signature),
                "signature occurrence count must be zero"
            );
        }
    }
}

#[test]
fn admitting_a_client_writes_one_private_token_file() {
    let temp = tempfile::tempdir().unwrap();
    let shell = established(temp.path());
    let reply = admit(&shell);
    let output = &reply["structuredContent"];
    assert_eq!(
        output["file"],
        format!("clients/{}.jwt", output["client"]["id"].as_str().unwrap())
    );
    let path = temp.path().join(output["file"].as_str().unwrap());
    let metadata = fs::symlink_metadata(&path).unwrap();
    assert!(metadata.is_file());
    assert_eq!(metadata.permissions().mode() & 0o777, 0o600);
    assert_eq!(
        fs::metadata(path.parent().unwrap())
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o700
    );
    let token = fs::read_to_string(&path).unwrap();
    let parts: Vec<_> = token.split('.').collect();
    assert_eq!(parts.len(), 3);
    let identity = shell
        .materialize_identity(
            &shell
                .context
                .identity_descriptor(&json!(root(&shell)))
                .unwrap(),
        )
        .unwrap();
    let jwks: Value =
        serde_json::from_slice(&fs::read(identity.directory.join("jwks.json")).unwrap()).unwrap();
    let key = &jwks["keys"][0];
    let mut point = vec![4];
    point.extend(B64.decode(key["x"].as_str().unwrap()).unwrap());
    point.extend(B64.decode(key["y"].as_str().unwrap()).unwrap());
    let public = VerifyingKey::from_sec1_bytes(&point).unwrap();
    let signature = Signature::from_slice(&B64.decode(parts[2]).unwrap()).unwrap();
    assert!(
        public
            .verify(format!("{}.{}", parts[0], parts[1]).as_bytes(), &signature)
            .is_ok()
    );
    let claims: Value = serde_json::from_slice(&B64.decode(parts[1]).unwrap()).unwrap();
    assert!(
        claims["sub"]
            == format!(
                "spiffe://{}/conduit/object/{}",
                shell.authority.trust_domain(),
                root(&shell)
            )
    );
    assert!(claims["aud"] == json!([shell.config.controller_url]));
    assert!(claims["client_id"] == output["client"]["id"]);
    assert!(claims.get("scope").is_none());
    let header: Value = serde_json::from_slice(&B64.decode(parts[0]).unwrap()).unwrap();
    assert!(header["alg"] == "ES256" && header["kid"] == "store");
    assert!(
        claims["iat"].is_i64() && claims["exp"].as_i64().unwrap() > claims["iat"].as_i64().unwrap()
    );
    assert!(uuid::Uuid::parse_str(claims["jti"].as_str().unwrap()).is_ok());
    for value in [&reply, &json!(shell.state().unwrap().records)] {
        let bytes = serde_json::to_vec(value).unwrap();
        assert!(!contains(&bytes, token.as_bytes()));
        assert!(!contains(&bytes, parts[2].as_bytes()));
    }
    check_other_files(temp.path(), &path, token.as_bytes(), parts[2].as_bytes());
    assert_eq!(file_count(temp.path()), 1);
    assert_eq!(clients(&shell).as_array().unwrap().len(), 1);
}

#[test]
fn a_token_file_that_cannot_be_made_admits_nothing() {
    let temp = tempfile::tempdir().unwrap();
    let shell = established(temp.path());
    shell
        .client_file_fault
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let reply = shell
        .submit(request(&shell, "admit-client.v1"), &MissingExecutor)
        .unwrap();
    assert!(reply["_meta"][format!("{}outcome", shell.context.meta_prefix)] == "failed");
    assert!(
        shell
            .state()
            .unwrap()
            .records
            .iter()
            .rev()
            .find(|r| r["data"]["operation"]
                == format!("{}#admit-client.v1", shell.context.core_package))
            .unwrap()["data"]["outcome"]
            == "failed"
    );
    assert_eq!(file_count(temp.path()), 0);
    assert_eq!(clients(&shell), json!([]));
    shell
        .client_file_fault
        .store(false, std::sync::atomic::Ordering::SeqCst);
    admit(&shell);
    assert_eq!(file_count(temp.path()), 1);
}

#[test]
fn removing_a_client_deletes_its_file_and_a_repeat_writes_none() {
    let temp = tempfile::tempdir().unwrap();
    let shell = established(temp.path());
    let mut input = request(&shell, "admit-client.v1");
    input["key"] = json!(uuid::Uuid::new_v4().to_string());
    let first = shell.submit(input.clone(), &MissingExecutor).unwrap();
    let path = temp
        .path()
        .join(first["structuredContent"]["file"].as_str().unwrap());
    let bytes = fs::read(&path).unwrap();
    let repeat = shell.submit(input.clone(), &MissingExecutor).unwrap();
    assert!(repeat["structuredContent"] == first["structuredContent"]);
    assert!(fs::read(&path).unwrap() == bytes);
    assert_eq!(file_count(temp.path()), 1);
    let removed = shell
        .submit(request(&shell, "remove-client.v1"), &MissingExecutor)
        .unwrap();
    assert!(removed["structuredContent"]["client"] == first["structuredContent"]["client"]);
    assert!(!path.exists());
    assert_eq!(clients(&shell), json!([]));
    shell.submit(input, &MissingExecutor).unwrap();
    assert!(!path.exists());
    let next = admit(&shell);
    assert!(
        next["structuredContent"]["client"]["id"] != first["structuredContent"]["client"]["id"]
    );
    assert_eq!(file_count(temp.path()), 1);
}

#[test]
fn the_open_deletes_token_files_no_admitted_client_names() {
    let temp = tempfile::tempdir().unwrap();
    let shell = established(temp.path());
    let reply = admit(&shell);
    let path = temp
        .path()
        .join(reply["structuredContent"]["file"].as_str().unwrap());
    let bytes = fs::read(&path).unwrap();
    let orphan = temp
        .path()
        .join("clients")
        .join(format!("{}.jwt", uuid::Uuid::new_v4()));
    fs::write(&orphan, uuid::Uuid::new_v4().as_bytes()).unwrap();
    let context = shell.context.clone();
    let config = shell.config.clone();
    drop(shell);
    let _reopened = Shell::open(temp.path(), context, config).unwrap();
    assert!(!orphan.exists());
    assert!(fs::read(path).unwrap() == bytes);
}

#[test]
fn a_store_started_before_this_order_answers_by_its_existing_rules() {
    let temp = tempfile::tempdir().unwrap();
    let shell = established(temp.path());
    let context = shell.context.clone();
    let config = shell.config.clone();
    {
        let writer = shell.writer.lock().unwrap();
        let mut stored = writer.store.read().unwrap();
        let conduit = stored
            .state
            .objects
            .iter_mut()
            .find(|o| o["kind"] == "Conduit" && o["local_name"] == "management")
            .unwrap();
        conduit["operations"].as_array_mut().unwrap().retain(|op| {
            !["admit-client.v1", "remove-client.v1"]
                .iter()
                .any(|name| op == &format!("{}#{name}", context.core_package))
        });
        writer.store.write(&stored).unwrap();
    }
    drop(shell);
    let shell = Shell::open(temp.path(), context, config).unwrap();
    let reply = shell
        .submit(request(&shell, "admit-client.v1"), &MissingExecutor)
        .unwrap();
    let prefix = &shell.context.meta_prefix;
    let outcome = reply["_meta"][format!("{prefix}outcome")]
        .as_str()
        .or_else(|| reply["_meta"][format!("{prefix}reason")].as_str())
        .or_else(|| reply["error"]["data"][format!("{prefix}reason")].as_str())
        .unwrap_or("absent");
    let rule = reply["structuredContent"]["diagnostics"][0]["ruleId"]
        .as_str()
        .or_else(|| reply["error"]["data"]["diagnostics"][0]["ruleId"].as_str())
        .unwrap_or("absent");
    assert_eq!(outcome, "refused");
    assert_eq!(rule, "ACC-001");
    assert_eq!(file_count(temp.path()), 0);
    assert_eq!(clients(&shell), json!([]));
}

#[test]
fn client_files_never_follow_links_or_survive_failed_state_writes() {
    let temp = tempfile::tempdir().unwrap();
    let shell = established(temp.path());
    let clients_path = temp.path().join("clients");
    fs::remove_dir(&clients_path).unwrap();
    let outside = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(outside.path(), &clients_path).unwrap();
    let reply = shell
        .submit(request(&shell, "admit-client.v1"), &MissingExecutor)
        .unwrap();
    assert!(reply["_meta"][format!("{}outcome", shell.context.meta_prefix)] == "failed");
    assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 0);
    assert_eq!(clients(&shell), json!([]));
    fs::remove_file(&clients_path).unwrap();
    let admitted = admit(&shell);
    let id = admitted["structuredContent"]["client"]["id"]
        .as_str()
        .unwrap();
    let path = temp
        .path()
        .join(admitted["structuredContent"]["file"].as_str().unwrap());
    let token = fs::read(&path).unwrap();
    let writer = shell.writer.lock().unwrap();
    assert!(writer.store.write_admitted_client(id, &token).is_err());
    assert!(fs::read(&path).unwrap() == token);
    let linked_id = uuid::Uuid::new_v4().to_string();
    let target = outside.path().join("untouched");
    let original = uuid::Uuid::new_v4().as_bytes().to_vec();
    fs::write(&target, &original).unwrap();
    std::os::unix::fs::symlink(&target, clients_path.join(format!("{linked_id}.jwt"))).unwrap();
    assert!(
        writer
            .store
            .write_admitted_client(&linked_id, &token)
            .is_err()
    );
    assert!(fs::read(target).unwrap() == original);
    drop(writer);

    for fault in [
        store::WriteFault::Write,
        store::WriteFault::FileSync,
        store::WriteFault::Rename,
        store::WriteFault::DirectorySync,
    ] {
        let temp = tempfile::tempdir().unwrap();
        let shell = established(temp.path());
        *shell.writer.lock().unwrap().store.fault.borrow_mut() = Some(fault);
        let reply = shell
            .submit(request(&shell, "admit-client.v1"), &MissingExecutor)
            .unwrap();
        if fault == store::WriteFault::DirectorySync {
            assert_succeeded_with_records(&shell, &reply, "admit-client.v1");
            assert_eq!(file_count(temp.path()), 1);
            assert_eq!(clients(&shell).as_array().unwrap().len(), 1);
            assert!(
                temp.path()
                    .join(reply["structuredContent"]["file"].as_str().unwrap())
                    .is_file()
            );
        } else {
            assert_eq!(file_count(temp.path()), 0);
            assert!(reply["_meta"][format!("{}outcome", shell.context.meta_prefix)] != "succeeded");
            assert_eq!(clients(&shell), json!([]));
        }
    }
}

fn assert_succeeded_with_records(shell: &Shell, reply: &Value, operation: &str) {
    assert!(reply["_meta"][format!("{}outcome", shell.context.meta_prefix)] == "succeeded");
    let invocation = &reply["_meta"][format!("{}invocation", shell.context.meta_prefix)];
    let state = shell.state().unwrap();
    let ending = state
        .records
        .iter()
        .rev()
        .find(|record| {
            record["type"] == "invocation-ended" && record["data"]["invocation"] == *invocation
        })
        .unwrap();
    assert!(ending["data"]["operation"] == format!("{}#{operation}", shell.context.core_package));
    assert!(ending["data"]["outcome"] == "succeeded");
    if let Some(client) = reply["structuredContent"].get("client") {
        assert!(ending["data"]["outputs"]["client"] == *client);
        assert!(ending["data"].get("inputs").is_none());
        assert!(ending["data"]["outputs"].get("file").is_none());
    }
}

#[test]
fn directory_sync_admission_keeps_its_file_and_repeat() {
    let temp = tempfile::tempdir().unwrap();
    let shell = established(temp.path());
    let mut input = request(&shell, "admit-client.v1");
    input["key"] = json!(uuid::Uuid::new_v4().to_string());
    *shell.writer.lock().unwrap().store.fault.borrow_mut() = Some(store::WriteFault::DirectorySync);
    let reply = shell.submit(input.clone(), &MissingExecutor).unwrap();
    assert_succeeded_with_records(&shell, &reply, "admit-client.v1");
    let admitted = clients(&shell);
    assert_eq!(admitted.as_array().unwrap().len(), 1);
    assert_eq!(file_count(temp.path()), 1);
    assert!(admitted[0]["id"] == reply["structuredContent"]["client"]["id"]);
    let path = temp
        .path()
        .join(reply["structuredContent"]["file"].as_str().unwrap());
    let bytes = fs::read(&path).unwrap();
    let repeat = shell.submit(input, &MissingExecutor).unwrap();
    assert!(repeat["structuredContent"] == reply["structuredContent"]);
    assert!(fs::read(&path).unwrap() == bytes);
    let context = shell.context.clone();
    let config = shell.config.clone();
    drop(shell);
    let reopened = Shell::open(temp.path(), context, config).unwrap();
    assert_eq!(clients(&reopened).as_array().unwrap().len(), 1);
    assert!(fs::read(path).unwrap() == bytes);
}

#[test]
fn directory_sync_client_removal_deletes_before_reply() {
    let temp = tempfile::tempdir().unwrap();
    let shell = established(temp.path());
    admit(&shell);
    *shell.writer.lock().unwrap().store.fault.borrow_mut() = Some(store::WriteFault::DirectorySync);
    let reply = shell
        .submit(request(&shell, "remove-client.v1"), &MissingExecutor)
        .unwrap();
    assert_succeeded_with_records(&shell, &reply, "remove-client.v1");
    assert_eq!(file_count(temp.path()), 0);
    assert_eq!(clients(&shell), json!([]));
}

fn secondary_with_client(shell: &Shell) -> Value {
    let api = &shell.context.templates["root"]["apiVersion"];
    let documents = json!([
        {"apiVersion":api,"kind":"Interface","metadata":{"name":"client-interface"},"spec":{"type":format!("{}#interface.v1",shell.context.core_package)}},
        {"apiVersion":api,"kind":"Interface","metadata":{"name":"secondary"},"from":"#client-interface"}
    ]);
    let registration = shell.submit(json!({"kind":"invoke","request":{"identity":{"kind":"object","id":root(shell)},"tool":"management.register.v1","arguments":{"documents":documents}}}), &MissingExecutor).unwrap();
    assert_succeeded_with_records(shell, &registration, "register.v1");
    let mut input = request(shell, "admit-client.v1");
    input["request"]["arguments"]["interface"] = json!("secondary");
    let admission = shell.submit(input, &MissingExecutor).unwrap();
    assert_succeeded_with_records(shell, &admission, "admit-client.v1");
    assert_eq!(file_count(&shell.directory), 1);
    admission["structuredContent"]["client"]["interface"]["id"].clone()
}

#[test]
fn changed_clients_invalidate_signed_interface_retirement() {
    let temp = tempfile::tempdir().unwrap();
    let shell = established(temp.path());
    let id = secondary_with_client(&shell);
    let input = signed_retirement(&shell, "secondary", &id);
    let proof = shell.retirement_proof.lock().unwrap().take().unwrap();
    let mut second = request(&shell, "admit-client.v1");
    second["request"]["arguments"] = json!({"interface":"secondary","name":"other"});
    let admission = shell.submit(second, &MissingExecutor).unwrap();
    assert_succeeded_with_records(&shell, &admission, "admit-client.v1");

    // Neither a stale proof nor the subsequent unsigned retry may remove either client.
    *shell.retirement_proof.lock().unwrap() = Some(proof);
    for _ in 0..2 {
        let reply = shell.submit(input.clone(), &MissingExecutor).unwrap();
        assert_eq!(
            reply["_meta"][format!("{}reason", shell.context.meta_prefix)],
            "unavailable"
        );
        assert_eq!(
            reply["structuredContent"]["diagnostics"][0]["ruleId"],
            "CNF-012"
        );
        assert_eq!(file_count(temp.path()), 2);
        assert!(shell.retirement_proof.lock().unwrap().is_none());
        assert!(
            shell
                .state()
                .unwrap()
                .objects
                .iter()
                .any(|o| o["id"] == id && o["_clients"].as_array().unwrap().len() == 2)
        );
    }
}

#[test]
fn directory_sync_interface_removal_deletes_before_reply() {
    let temp = tempfile::tempdir().unwrap();
    let shell = established(temp.path());
    let id = secondary_with_client(&shell);
    *shell.writer.lock().unwrap().store.fault.borrow_mut() = Some(store::WriteFault::DirectorySync);
    let reply = shell
        .submit(
            signed_retirement(&shell, "secondary", &id),
            &MissingExecutor,
        )
        .unwrap();
    assert_succeeded_with_records(&shell, &reply, "retire.v1");
    assert!(
        !shell
            .state()
            .unwrap()
            .objects
            .iter()
            .any(|object| object["id"] == id)
    );
    assert_eq!(file_count(temp.path()), 0);
}

#[test]
fn client_file_cleanup_retries_after_a_filesystem_error() {
    let temp = tempfile::tempdir().unwrap();
    let shell = established(temp.path());
    admit(&shell);
    let clients_path = temp.path().join("clients");
    let parked = temp.path().join("parked-clients");
    fs::rename(&clients_path, &parked).unwrap();
    std::os::unix::fs::symlink(&parked, &clients_path).unwrap();
    assert!(
        shell
            .submit(request(&shell, "remove-client.v1"), &MissingExecutor)
            .is_err()
    );
    assert_eq!(fs::read_dir(&parked).unwrap().count(), 1);
    fs::remove_file(&clients_path).unwrap();
    fs::rename(&parked, &clients_path).unwrap();
    assert_eq!(clients(&shell), json!([]));
    assert_eq!(file_count(temp.path()), 0);
}

#[test]
fn a_removal_whose_recovery_write_also_fails_deletes_before_reply() {
    let temp = tempfile::tempdir().unwrap();
    let shell = established(temp.path());
    admit(&shell);
    assert_eq!(file_count(temp.path()), 1);
    {
        let writer = shell.writer.lock().unwrap();
        let mut faults = writer.store.faults.borrow_mut();
        faults.push_back(store::WriteFault::DirectorySync);
        faults.push_back(store::WriteFault::DirectorySync);
    }
    let reply = shell
        .submit(request(&shell, "remove-client.v1"), &MissingExecutor)
        .unwrap();
    // CLT-003: no later commit may do the deletion this reply already reports.
    let files = file_count(temp.path());
    assert!(reply["_meta"][format!("{}outcome", shell.context.meta_prefix)] == "succeeded");
    assert_eq!(files, 0);
    assert_eq!(clients(&shell), json!([]));
}

#[test]
fn an_interface_removal_whose_recovery_write_also_fails_deletes_before_reply() {
    let temp = tempfile::tempdir().unwrap();
    let shell = established(temp.path());
    let id = secondary_with_client(&shell);
    {
        let writer = shell.writer.lock().unwrap();
        let mut faults = writer.store.faults.borrow_mut();
        faults.push_back(store::WriteFault::DirectorySync);
        faults.push_back(store::WriteFault::DirectorySync);
    }
    let reply = shell
        .submit(
            signed_retirement(&shell, "secondary", &id),
            &MissingExecutor,
        )
        .unwrap();
    let files = file_count(temp.path());
    assert!(reply["_meta"][format!("{}outcome", shell.context.meta_prefix)] == "succeeded");
    assert_eq!(files, 0);
}

// HTTP fixtures hold credentials only in memory, and assertions never format them.
struct ClientHttp {
    temp: tempfile::TempDir,
    shell: Arc<Shell>,
    executor: Arc<server::ServingExecutor>,
    stop: tokio_util::sync::CancellationToken,
    task: tokio::task::JoinHandle<Result<()>>,
}
impl ClientHttp {
    async fn start() -> Self {
        install_crypto_provider();
        let temp = tempfile::tempdir().unwrap();
        let shell = established(temp.path());
        let shell = Arc::new(shell);
        let executor = Arc::new(server::ServingExecutor::new(Arc::new(MissingExecutor)));
        let stop = tokio_util::sync::CancellationToken::new();
        let (ready, waiting) = tokio::sync::oneshot::channel();
        let task = tokio::spawn(server::serve_with_ready(
            shell.clone(),
            executor.clone(),
            stop.clone(),
            move || {
                let _ = ready.send(());
            },
        ));
        tokio::time::timeout(Duration::from_secs(15), waiting)
            .await
            .unwrap()
            .unwrap();
        Self {
            temp,
            shell,
            executor,
            stop,
            task,
        }
    }
    fn root_token(&self) -> String {
        self.shell
            .authority
            .token(&root(&self.shell), &self.shell.config.controller_url)
            .unwrap()
    }
    fn admit(&self, interface: &str) -> (Value, String) {
        let reply = self.call(
            "management.admit-client.v1",
            json!({"interface":interface,"name":"app"}),
        );
        let client = &reply["structuredContent"]["client"];
        let token = fs::read_to_string(
            self.temp
                .path()
                .join(reply["structuredContent"]["file"].as_str().unwrap()),
        )
        .unwrap();
        (json!({"id":client["id"],"name":client["name"]}), token)
    }
    fn call(&self, tool: &str, arguments: Value) -> Value {
        let reply = self.shell.submit(json!({"kind":"invoke","request":{"identity":{"kind":"object","id":root(&self.shell)},"tool":tool,"arguments":arguments}}), self.executor.as_ref()).unwrap();
        assert!(reply["isError"] == false, "fixture operation must succeed");
        reply
    }
    fn post(&self, token: &str, body: Value) -> reqwest::RequestBuilder {
        reqwest::Client::new()
            .post(&self.shell.config.controller_url)
            .bearer_auth(token)
            .header("accept", "application/json, text/event-stream")
            .header("mcp-protocol-version", "2025-06-18")
            .json(&body)
    }
    async fn initialize(&self, token: &str) -> String {
        let response = self.post(token, json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"client-test","version":"1"}}})).send().await.unwrap();
        assert_eq!(response.status(), 200);
        let session = response.headers()["mcp-session-id"]
            .to_str()
            .unwrap()
            .to_owned();
        let bytes = response.bytes().await.unwrap();
        let count = [
            token.as_bytes(),
            token.split('.').nth(2).unwrap().as_bytes(),
        ]
        .iter()
        .filter(|part| contains(&bytes, part))
        .count();
        assert_eq!(count, 0);
        let response = self
            .post(
                token,
                json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
            )
            .header("mcp-session-id", &session)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 202);
        session
    }
    async fn rpc(&self, token: &str, session: &str, body: Value) -> Value {
        let response = self
            .post(token, body)
            .header("mcp-session-id", session)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        let bytes = response.bytes().await.unwrap();
        if let Ok(value) = serde_json::from_slice(&bytes) {
            return value;
        }
        std::str::from_utf8(&bytes)
            .unwrap()
            .lines()
            .filter_map(|line| line.strip_prefix("data: "))
            .find_map(|line| serde_json::from_str(line).ok())
            .expect("one RPC reply")
    }
    async fn export(&self, token: &str) -> reqwest::Response {
        reqwest::Client::new()
            .get(self.shell.config.controller_url.replace("/mcp", "/records"))
            .bearer_auth(token)
            .send()
            .await
            .unwrap()
    }
    fn attributed(&self, since: usize, caller: &str, client: Option<&Value>) {
        let state = self.shell.state().unwrap();
        assert!(state.records.len() > since);
        for record in &state.records[since..] {
            assert_eq!(record["data"]["caller"], caller);
            assert_eq!(record["data"].get("client"), client);
        }
    }
    async fn finish(self) {
        self.stop.cancel();
        tokio::time::timeout(Duration::from_secs(15), self.task)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
    }
}
fn inspect_call() -> Value {
    json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"management.inspect.v1","arguments":{"object":{"kind":"Interface","name":"root"}}}})
}
fn list_call() -> Value {
    json!({"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}})
}
fn operator(http: &ClientHttp) -> String {
    let api = &http.shell.context.templates["root-management"]["apiVersion"];
    let core = &http.shell.context.core_package;
    http.call("management.register.v1", json!({"documents":[
        {"apiVersion":api,"kind":"Interface","metadata":{"name":"operator-template"},"spec":{"type":format!("{core}#interface.v1")}},
        {"apiVersion":api,"kind":"Interface","metadata":{"name":"operator"},"from":"operator-template"},
        {"apiVersion":api,"kind":"Conduit","metadata":{"name":"operator-grant"},"spec":{"protocol":"mcp","operations":[format!("{core}#list.v1")]}},
        {"apiVersion":api,"kind":"Conduit","metadata":{"name":"operator-management"},"from":"operator-grant","consumer":{"kind":"Interface","name":"operator"},"target":{"kind":"Resource","name":"management"}}
    ]}));
    http.call("access.open.v1", json!({"conduit":"operator-management"}));
    http.shell
        .state()
        .unwrap()
        .objects
        .iter()
        .find(|o| o["kind"] == "Interface" && o["name"] == "operator" && o.get("spec").is_none())
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .into()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_client_of_root_is_root_and_its_records_name_the_client() {
    let http = ClientHttp::start().await;
    let (client, token) = http.admit("root");
    let own = http.root_token();
    let session = http.initialize(&token).await;
    let root_session = http.initialize(&own).await;
    assert_eq!(
        http.rpc(&token, &session, list_call()).await["result"],
        http.rpc(&own, &root_session, list_call()).await["result"]
    );
    for (proof, binding, attribution) in [
        (&token, &session, Some(&client)),
        (&own, &root_session, None),
    ] {
        let since = http.shell.state().unwrap().records.len();
        let reply = http.rpc(proof, binding, inspect_call()).await;
        assert_eq!(reply["result"]["isError"], false);
        http.attributed(since, &root(&http.shell), attribution);
    }
    let since = http.shell.state().unwrap().records.len();
    let response = http
        .post(&token, inspect_call())
        .header("origin", "https://foreign.example")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 403);
    http.attributed(since, &root(&http.shell), Some(&client));
    for (proof, binding) in [(&token, &root_session), (&own, &session)] {
        assert_eq!(
            http.post(proof, inspect_call())
                .header("mcp-session-id", binding)
                .send()
                .await
                .unwrap()
                .status(),
            401
        );
    }
    let prefix = &http.shell.context.meta_prefix;
    let mut call = inspect_call();
    call["params"]["_meta"] =
        json!({format!("{prefix}idempotencyKey"):uuid::Uuid::new_v4().to_string()});
    let since = http.shell.state().unwrap().records.len();
    let response = http.post(&token, call).send().await.unwrap();
    let reply: Value = response.json().await.unwrap();
    assert_eq!(reply["error"]["code"], -32021);
    http.attributed(since, &root(&http.shell), Some(&client));
    let since = http.shell.state().unwrap().records.len();
    let response = http
        .post(&token, Value::Null)
        .body(vec![b' '; 4 * 1024 * 1024 + 1])
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 413);
    http.attributed(since, &root(&http.shell), Some(&client));
    let since = http.shell.state().unwrap().records.len();
    let response = http
        .post(
            &token,
            json!({"jsonrpc":"2.0","id":7,"method":"tools/call","params":{}}),
        )
        .header("mcp-session-id", &session)
        .send()
        .await
        .unwrap();
    let _ = response.bytes().await.unwrap();
    http.attributed(since, &root(&http.shell), Some(&client));
    let key = uuid::Uuid::new_v4().to_string();
    let call = json!({"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"management.admit-client.v1","arguments":{"interface":"root","name":"repeat-probe"},"_meta":{
        format!("{prefix}idempotencyKey"):key,"io.modelcontextprotocol/clientCapabilities":{"extensions":{format!("{prefix}implementation-interface"):{"revision":"v0"}}}
    }}});
    assert_eq!(
        http.rpc(&token, &session, call.clone()).await["result"]["isError"],
        false
    );
    let since = http.shell.state().unwrap().records.len();
    assert_eq!(
        http.rpc(&own, &root_session, call).await["result"]["isError"],
        false
    );
    http.attributed(since, &root(&http.shell), None);
    let since = http.shell.state().unwrap().records.len();
    let response = http.export(&token).await;
    assert_eq!(response.status(), 401);
    assert!(response.bytes().await.unwrap().is_empty());
    assert_eq!(http.shell.state().unwrap().records.len(), since);
    assert_eq!(http.export(&own).await.status(), 200);
    http.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_client_of_another_interface_reaches_only_its_conduits() {
    let http = ClientHttp::start().await;
    let id = operator(&http);
    let (client, token) = http.admit("operator");
    let session = http.initialize(&token).await;
    let reply = http.rpc(&token, &session, list_call()).await;
    let tools = reply["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 1);
    let tool = tools[0]["name"].as_str().unwrap();
    let since = http.shell.state().unwrap().records.len();
    let reply = http.rpc(&token, &session, json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":tool,"arguments":{}}})).await;
    assert_eq!(reply["result"]["isError"], false);
    http.attributed(since, &id, Some(&client));
    let since = http.shell.state().unwrap().records.len();
    let reply = http.rpc(&token, &session, json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"management.admit-client.v1","arguments":{"interface":"root","name":"other"}}})).await;
    assert_eq!(
        reply["error"]["data"][format!("{}reason", http.shell.context.meta_prefix)],
        "refused"
    );
    http.attributed(since, &id, Some(&client));
    assert_eq!(http.export(&token).await.status(), 401);
    let mismatched = http
        .shell
        .authority
        .admitted_client_token(
            &root(&http.shell),
            client["id"].as_str().unwrap(),
            &http.shell.config.controller_url,
        )
        .unwrap();
    assert_eq!(
        http.post(&mismatched, inspect_call())
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    assert!(
        http.shell.state().unwrap().records.last().unwrap()["data"]
            .get("caller")
            .is_none()
    );
    http.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_removed_client_is_refused_at_the_next_request() {
    let http = ClientHttp::start().await;
    let (client, token) = http.admit("root");
    let session = http.initialize(&token).await;
    let stream = reqwest::Client::new()
        .get(&http.shell.config.controller_url)
        .bearer_auth(&token)
        .header("accept", "text/event-stream")
        .header("mcp-session-id", &session)
        .header("mcp-protocol-version", "2025-06-18")
        .send()
        .await
        .unwrap();
    assert_eq!(stream.status(), 200);
    http.call(
        "management.remove-client.v1",
        json!({"interface":"root","name":"app"}),
    );
    assert!(http.shell.authority.is_client_token(&token));
    let _ = tokio::time::timeout(Duration::from_secs(5), stream.bytes())
        .await
        .expect("revoked stream ends");
    assert_eq!(
        http.post(&token, inspect_call())
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    assert!(
        http.shell.state().unwrap().records.last().unwrap()["data"]
            .get("caller")
            .is_none()
    );
    let reply = http.shell.submit(json!({"kind":"invoke","request":{"identity":{"kind":"object","id":root(&http.shell),"client":client},"tool":"management.inspect.v1","arguments":{"object":{"kind":"Interface","name":"root"}}}}), &MissingExecutor).unwrap();
    assert_eq!(
        reply["_meta"][format!("{}reason", http.shell.context.meta_prefix)],
        "refused"
    );
    let state = http.shell.state().unwrap();
    let record = &state.records.last().unwrap()["data"];
    assert_eq!(record["ruleId"], "IFC-022");
    assert!(record.get("caller").is_none());
    drop(state);
    let id = operator(&http);
    let (_, token) = http.admit("operator");
    let input = signed_retirement(&http.shell, "operator", &json!(id));
    let reply = http.shell.submit(input, http.executor.as_ref()).unwrap();
    assert!(reply["isError"] == false, "fixture operation must succeed");
    assert_succeeded_with_records(&http.shell, &reply, "retire.v1");
    assert_eq!(
        http.post(&token, inspect_call())
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    assert!(
        http.shell.state().unwrap().records.last().unwrap()["data"]
            .get("caller")
            .is_none()
    );
    http.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn loopback_refuses_another_audience_or_a_non_interface_client() {
    let http = ClientHttp::start().await;
    let (client, token) = http.admit("root");
    http.initialize(&token).await;
    let alternate = http
        .shell
        .authority
        .admitted_client_token(
            &root(&http.shell),
            client["id"].as_str().unwrap(),
            "https://other.example/mcp",
        )
        .unwrap();
    {
        let response = reqwest::Client::new()
            .post(&http.shell.config.controller_url)
            .bearer_auth(&alternate)
            .json(&inspect_call())
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 401);
    }
    // A valid signature and audience cannot turn another family into an Interface.
    let id = uuid::Uuid::new_v4().to_string();
    {
        let writer = http.shell.writer.lock().unwrap();
        let mut stored = writer.store.read().unwrap();
        stored
            .state
            .objects
            .push(json!({"id":id,"kind":"Agent","name":"subject-probe","_clients":[client]}));
        writer.store.write(&stored).unwrap();
    }
    let non_interface = http
        .shell
        .authority
        .admitted_client_token(
            &id,
            client["id"].as_str().unwrap(),
            &http.shell.config.controller_url,
        )
        .unwrap();
    assert_eq!(
        http.post(&non_interface, inspect_call())
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    http.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_client_admitted_through_roots_own_conduit_is_root() {
    let http = ClientHttp::start().await;
    {
        let writer = http.shell.writer.lock().unwrap();
        let mut stored = writer.store.read().unwrap();
        let conduit = stored
            .state
            .objects
            .iter_mut()
            .find(|o| o["kind"] == "Conduit" && o["local_name"] == "management")
            .unwrap();
        conduit["operations"].as_array_mut().unwrap().retain(|op| {
            !["admit-client.v1", "remove-client.v1"]
                .iter()
                .any(|name| op == &format!("{}#{name}", http.shell.context.core_package))
        });
        writer.store.write(&stored).unwrap();
    }
    let api = &http.shell.context.templates["root-management"]["apiVersion"];
    let core = &http.shell.context.core_package;
    http.call("management.register.v1", json!({"documents":[
        {"apiVersion":api,"kind":"Conduit","metadata":{"name":"client-operations"},"spec":{"protocol":"mcp","operations":[format!("{core}#admit-client.v1"),format!("{core}#remove-client.v1")]}},
        {"apiVersion":api,"kind":"Conduit","metadata":{"name":"clients"},"from":"client-operations","consumer":{"kind":"Interface","name":"root"},"target":{"kind":"Resource","name":"management"}}
    ]}));
    http.call("access.open.v1", json!({"conduit":"clients"}));
    let reply = http.call(
        "clients.admit-client.v1",
        json!({"interface":"root","name":"app"}),
    );
    let token = fs::read_to_string(
        http.temp
            .path()
            .join(reply["structuredContent"]["file"].as_str().unwrap()),
    )
    .unwrap();
    let admitted = &reply["structuredContent"]["client"];
    let client = json!({"id":admitted["id"],"name":admitted["name"]});
    let session = http.initialize(&token).await;
    let own = http.root_token();
    let root_session = http.initialize(&own).await;
    assert_eq!(
        http.rpc(&token, &session, list_call()).await["result"],
        http.rpc(&own, &root_session, list_call()).await["result"]
    );
    let since = http.shell.state().unwrap().records.len();
    http.rpc(&token, &session, inspect_call()).await;
    http.attributed(since, &root(&http.shell), Some(&client));
    http.call(
        "clients.remove-client.v1",
        json!({"interface":"root","name":"app"}),
    );
    assert_eq!(
        http.post(&token, inspect_call())
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    http.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_client_token_appears_in_no_reply_record_or_log() {
    let http = ClientHttp::start().await;
    let (client, token) = http.admit("root");
    let session = http.initialize(&token).await;
    let signature = token.split('.').nth(2).unwrap().as_bytes();
    let mut replies = vec![
        http.rpc(&token, &session, list_call())
            .await
            .to_string()
            .into_bytes(),
        http.rpc(&token, &session, inspect_call())
            .await
            .to_string()
            .into_bytes(),
    ];
    let response = http.export(&token).await;
    assert_eq!(response.status(), 401);
    replies.push(response.bytes().await.unwrap().to_vec());
    let token_path = http
        .temp
        .path()
        .join("clients")
        .join(format!("{}.jwt", client["id"].as_str().unwrap()));
    check_other_files(http.temp.path(), &token_path, token.as_bytes(), signature);
    http.call(
        "management.remove-client.v1",
        json!({"interface":"root","name":"app"}),
    );
    let response = http.post(&token, inspect_call()).send().await.unwrap();
    assert_eq!(response.status(), 401);
    replies.push(response.bytes().await.unwrap().to_vec());
    replies.push(serde_json::to_vec(&http.shell.state().unwrap().records).unwrap());
    let count = replies
        .iter()
        .filter(|bytes| contains(bytes, token.as_bytes()) || contains(bytes, signature))
        .count();
    assert_eq!(count, 0);
    check_other_files(http.temp.path(), &token_path, token.as_bytes(), signature);
    http.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn client_registration_attributes_every_record() {
    let http = ClientHttp::start().await;
    let (client, token) = http.admit("root");
    let helper = http.root_token();
    for (proof, attribution, name) in [
        (&token, Some(&client), "from-client"),
        (&helper, None, "from-helper"),
    ] {
        let session = http.initialize(proof).await;
        let since = http.shell.state().unwrap().records.len();
        let reply = http.rpc(proof, &session, json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{
            "name":"management.register.v1", "arguments":{"documents":[{
                "apiVersion":http.shell.context.templates["root-management"]["apiVersion"],
                "kind":"Interface","metadata":{"name":name},"spec":{"type":format!("{}#interface.v1",http.shell.context.core_package)}
            }]}
        }})).await;
        assert_eq!(reply["result"]["isError"], false);
        assert!(
            http.shell.state().unwrap().records[since..]
                .iter()
                .any(|r| r["type"] == "object-change")
        );
        http.attributed(since, &root(&http.shell), attribution);
    }
    http.finish().await;
}

fn pause_subscription(
    http: &ClientHttp,
) -> (
    tokio::sync::oneshot::Receiver<()>,
    tokio::sync::oneshot::Sender<()>,
) {
    let (arrived, waiting) = tokio::sync::oneshot::channel();
    let (resume, release) = tokio::sync::oneshot::channel();
    *http.executor.subscription_gate.lock().unwrap() = Some(server::SubscriptionGate {
        arrived,
        resume: release,
    });
    (waiting, resume)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn removal_between_authentication_and_initialize_subscription_is_observed() {
    let http = ClientHttp::start().await;
    let (_, token) = http.admit("root");
    let (waiting, resume) = pause_subscription(&http);
    let request = http.post(&token, json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
        "protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"client-test","version":"1"}
    }}));
    let response = tokio::spawn(async move { request.send().await.unwrap() });
    tokio::time::timeout(Duration::from_secs(10), waiting)
        .await
        .unwrap()
        .unwrap();
    http.call(
        "management.remove-client.v1",
        json!({"interface":"root","name":"app"}),
    );
    resume.send(()).unwrap();
    let bytes = response.await.unwrap().bytes().await.unwrap();
    let reply: Value = serde_json::from_slice(&bytes)
        .ok()
        .or_else(|| {
            std::str::from_utf8(&bytes)
                .unwrap()
                .lines()
                .filter_map(|line| line.strip_prefix("data: "))
                .find_map(|line| serde_json::from_str(line).ok())
        })
        .expect("one initialize reply");
    assert!(
        reply.get("error").is_some(),
        "revoked initialize must not open a session"
    );
    http.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn removal_between_authentication_and_listen_subscription_is_observed() {
    use rmcp::{
        ClientServiceExt,
        model::{ProtocolVersion, SubscriptionFilterBuilder},
        service::ClientLifecycleMode,
        transport::{
            StreamableHttpClientTransport,
            streamable_http_client::StreamableHttpClientTransportConfig,
        },
    };
    let http = ClientHttp::start().await;
    let (_, token) = http.admit("root");
    let client = ()
        .serve_with_lifecycle(
            StreamableHttpClientTransport::with_client(
                reqwest::Client::new(),
                StreamableHttpClientTransportConfig::with_uri(
                    http.shell.config.controller_url.clone(),
                )
                .auth_header(token),
            ),
            ClientLifecycleMode::Discover {
                preferred_versions: vec![ProtocolVersion::V_2026_07_28],
            },
        )
        .await
        .unwrap();
    let (waiting, resume) = pause_subscription(&http);
    let mut subscription = client
        .listen(
            SubscriptionFilterBuilder::default()
                .tools_list_changed()
                .build(),
        )
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(10), waiting)
        .await
        .unwrap()
        .unwrap();
    http.call(
        "management.remove-client.v1",
        json!({"interface":"root","name":"app"}),
    );
    resume.send(()).unwrap();
    let ended = tokio::time::timeout(Duration::from_secs(2), subscription.next()).await;
    assert!(
        matches!(ended, Ok(Ok(None))),
        "revoked listen must close without another notification"
    );
    client.cancel().await.unwrap();
    http.finish().await;
}
