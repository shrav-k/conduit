//! Disposable integration installations. The signer derives only public test
//! material and never uses a platform signer or a login service.
use super::*;
use crate::{Shell, boundary, daemon, daemon_config::Configuration};
use p256::ecdsa::{Signature, SigningKey, signature::Signer};
use std::path::Path;

fn signer(label: &str) -> SigningKey {
    SigningKey::from_bytes(&Sha256::digest(format!("conduit/client/test/{label}"))).unwrap()
}
fn point(label: &str) -> String {
    B64.encode(
        signer(label)
            .verifying_key()
            .to_encoded_point(false)
            .as_bytes(),
    )
}
fn sign(label: &str, bytes: &[u8]) -> String {
    let signature: Signature = signer(label).sign(bytes);
    B64.encode(signature.to_der().as_bytes())
}
fn fingerprint(label: &str) -> Comparison {
    Comparison(Sha256::digest(B64.decode(point(label)).unwrap()).into())
}
fn possession(challenge: &Value, label: &str, hardware: bool) -> Possession {
    let mut payload = challenge.clone();
    payload.as_object_mut().unwrap().remove("clientId");
    payload["publicKey"] = json!(point(label));
    let sig = sign(label, &canonical(&json!(["enroll-v1", payload])).unwrap());
    payload["signature"] = json!(sig);
    let mut request = json!({"proof":payload});
    if hardware {
        request["custody"] = json!("hardware")
    }
    serde_json::from_value(request).unwrap()
}

// Only the disposable store-checks harness can simulate an admitted build.
// The listener still obtains the user ID from the connected Unix socket.
#[cfg(target_os = "linux")]
pub(crate) fn synthetic_peer() -> Peer {
    Peer {
        program: [0x51; 20],
    }
}

#[cfg(target_os = "linux")]
fn program(_: &Path) -> Result<Peer> {
    Ok(synthetic_peer())
}

#[cfg(not(target_os = "linux"))]
fn program(directory: &Path) -> Result<Peer> {
    use std::os::unix::net::{UnixListener, UnixStream};
    let socket = directory
        .parent()
        .ok_or("expected fixture parent")?
        .join(format!("p{}", std::process::id()));
    let listener = UnixListener::bind(&socket).map_err(|e| e.to_string())?;
    let _client = UnixStream::connect(&socket).map_err(|e| e.to_string())?;
    std::fs::remove_file(&socket).map_err(|e| e.to_string())?;
    Peer::read(
        &listener.accept().map_err(|e| e.to_string())?.0,
        rustix::process::geteuid().as_raw(),
    )
}

pub fn initialize(file: &Path) -> Result<()> {
    let mut config = Configuration::read(file)?;
    let context = boundary::context(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))?;
    let machine = config.machine_report(&context)?;
    let dir = &config.store_directory;
    daemon::new_store(dir)?;
    daemon::secrets(&config.secrets_directory, true)?;
    if let Some(local) = config.listen {
        config.runtime.controller_url = local;
    }
    let shell = Shell::open(dir, context, config.runtime)?;
    let domain = shell.authority.trust_domain();
    let epoch = shell.epoch()?;
    let peer = program(dir)?;
    let mut locked = shell
        .writer
        .lock()
        .map_err(|_| "fixture writer unavailable")?;
    let (proposal, input) = shell.transition_input(
        (State::default(), Default::default()),
        &locked.store,
        json!({"kind":"first-start","machine":machine}),
        &locked.held_records,
    )?;
    let root = daemon::object_id(&proposal.state, "root")?;
    let now = Utc::now();
    let device = |label: &str, purpose| {
        let check = ConsoleDevice::begin(domain, &root, purpose, peer, now)?;
        // Model the required confirmer custody claim with the same deterministic
        // software double as the console tests. No hardware or Keychain is involved.
        let proof = possession(
            check.challenge(),
            label,
            purpose == Purpose::EnrollConfirmer,
        );
        check.compare(label, proof, fingerprint(label), now)
    };
    let mut w = Writer::new(&mut locked, Publisher::Shell(&shell));
    let display = w.begin_founding(
        &shell.context,
        input,
        device("first", Purpose::EnrollConfirmer)?,
        device("primary", Purpose::EnrollClient)?,
        now,
    )?;
    let completion = sign("first", display.completion.signing_bytes());
    let codes = w.complete_at_console(
        &shell.context,
        ConsoleSignatures {
            display: &display,
            completion: &completion,
            admission: None,
        },
        now,
    )?;
    w.deliver(codes, |values| {
        assert_eq!(values.iter().collect::<BTreeSet<_>>().len(), 8);
        Ok(())
    })?;
    let state = w.store.snapshot()?;
    let active = state.trust.active()?;
    let ids = json!({"controller":domain,"interface":root,"client":active.clients.keys().next().unwrap(),
        "key":active.keys.keys().next().unwrap()});
    crate::store::atomic_write(dir, "fixture.json", &canonical(&ids)?)?;
    println!("{}", proposal.reply);
    println!(
        "{}",
        json!({"initialized":{"store":dir,"identity":format!("spiffe://{domain}/conduit/controller"),"epoch":epoch}})
    );
    Ok(())
}
fn answer(issue: &Value, key: &str, label: &str, choice: &str) -> Value {
    let mut fields = issue["challenge"].clone();
    for k in ["prompt", "destroysData", "requiredKeyClass"] {
        fields.as_object_mut().unwrap().remove(k);
    }
    fields["decision"] = json!(choice);
    fields["client"] = fields["requester"].clone();
    fields["keyId"] = json!(key);
    signature(&mut fields, label, "answer-v1");
    fields
}
fn signature(fields: &mut Value, label: &str, purpose: &str) {
    fields.as_object_mut().unwrap().remove("signature");
    fields["signature"] = json!(sign(label, &canonical(&json!([purpose, fields])).unwrap()));
}

mod request;
pub(crate) use request::enabled;
pub(crate) use request::send;
pub use request::setup;
pub use request::{RESPONSE, activate, call, local, via_program};
pub use request::{export, history, private_read, review_guest};

/// Frame the entire project for the fixture client's proposal and signed approval.
pub fn project_arguments(project: conduit_controller::packages::Project) -> Value {
    let mut arguments = json!({"documents":project.documents});
    if let Some(manifest) = project.manifest {
        arguments["manifest"] = manifest;
    }
    arguments
}

/// S1 exceeds the IFC-070 prompt limit as one act. Approve the templates
/// and owners first, then the Resources, Agents and their Conduits. The
/// fixture client proposes and signs each submission on the management route.
pub fn create_s1(shell: &Shell, project: conduit_controller::packages::Project) -> Result<()> {
    let (owners, workloads): (Vec<_>, Vec<_>) = project.documents.into_iter().partition(|doc| {
        doc.get("from").is_none()
            || matches!(doc["kind"].as_str(), Some("Pool" | "Fleet"))
            || doc["target"]["kind"] == "Pool"
    });
    for documents in [owners, workloads] {
        let arguments = project_arguments(conduit_controller::packages::Project {
            documents,
            manifest: project.manifest.clone(),
            directory: None,
        });
        let reply = local(shell, "management.register.v1", arguments)?;
        assert_eq!(reply["isError"], false, "{reply}");
        assert_eq!(reply["structuredContent"]["state"], "applied", "{reply}");
    }
    Ok(())
}

pub async fn current() -> Result<(std::path::PathBuf, crate::user_config::ControllerContext)> {
    use crate::user_config::{self, ClientEndpoint, ControllerContext};
    let file = user_config::directory()
        .map_err(|e| format!("cannot locate context.json: {e}"))?
        .join("context.json");
    let endpoint = ClientEndpoint::read().map_err(|e| format!("{file:?}: {e}"))?;
    let store = endpoint
        .socket
        .parent()
        .ok_or("invalid context.json")?
        .to_owned();
    let error = |cause: String| {
        format!(
            "{file:?}: store {store:?}: {}",
            user_config::escape_line_breaks(&cause)
        )
    };
    let url = crate::Config::for_context(&store)
        .map_err(error)?
        .controller_url;
    if endpoint.socket != store.join("client.sock")
        || request::ids(&store).map_err(error)?["controller"] != endpoint.controller
    {
        return Err(error("controller pin mismatch".into()));
    }
    call(&store, Some("management.list.v1"), json!({}), None)
        .await
        .and_then(|v| crate::author::ensure_success(&v, "signed fixture probe"))
        .map_err(|e| error(format!("{url}: {e}")))?;
    Ok((
        file,
        ControllerContext {
            store,
            url,
            version: endpoint.version,
        },
    ))
}

/// An Instance stand-in stays on its MCP audience. Never materialize a
/// helper file, and never issue a bearer for an Interface.
pub fn instance(shell: &Shell, id: &str) -> Result<String> {
    let state = shell.state()?;
    state.trust.active()?;
    if !state.objects.iter().any(|o| {
        o["id"] == id
            && o.get("spec").is_none()
            && matches!(o["kind"].as_str(), Some("Agent" | "Pool" | "Resource"))
    }) {
        return Err("IFC-061: expected a fixture Instance".into());
    }
    shell.authority.token(id, &shell.config.controller_url)
}

/// CLT-002 negative controls confined to a disposable installation. The
/// retired format names a nonexistent client. The scalar is a public seed.
pub fn blocked_markers(shell: &Shell) -> Result<[String; 2]> {
    let state = shell.state()?;
    let active = state.trust.active()?;
    if !shell.directory.join("fixture.json").is_file()
        || !active
            .clients
            .values()
            .any(|client| client.public_key == point("primary"))
    {
        return Err("requires the synthetic installation".into());
    }
    Ok([
        shell.authority.admitted_client_token(
            &active.root,
            "retired",
            &shell.config.controller_url,
        )?,
        B64.encode(signer("primary").to_bytes()),
    ])
}
