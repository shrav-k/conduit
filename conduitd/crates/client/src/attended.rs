//! Owner-only disposable ceremony with test keys. No live controller or admission.
//! The working directory is the fixed disposable installation (see procedure).
use crate::confirmer_key::{
    Challenge, Client, Decision, Enrollment, Error, Identity, Pending, Proof, Receipt,
    RequiredKeyClass,
};
use crate::request_key::{Credential, Local, Request, RequestKey, Selection, Unavailable};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use chrono::{SecondsFormat, TimeDelta, Utc};
use p256::ecdsa::{Signature, VerifyingKey, signature::Verifier};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs::OpenOptions;
use std::io::{IsTerminal, Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;

type Result<T> = std::result::Result<T, Error>;
const PENDING: &str = "disposable-enrollment";
const KEY: &str = "key-a";

fn fresh() -> Result<String> {
    let mut n = [0; 16];
    getrandom::fill(&mut n).map_err(|_| Error::Unavailable)?;
    Ok(format!("{:032x}", u128::from_be_bytes(n)))
}
fn expiry() -> String {
    (Utc::now() + TimeDelta::minutes(2)).to_rfc3339_opts(SecondsFormat::Secs, true)
}
// These fixed fixtures have only ASCII member names, strings and small
// integers. Encode independently in sorted order, outside the signer client.
fn encode(value: Value) -> Vec<u8> {
    serde_json::to_vec(&value).expect("fixed synthetic JSON")
}
fn verify(proof: Proof, expected: &str, message: &[u8], wrong: Option<&[u8]>) -> Result<()> {
    let (fields, key, original) = proof.evidence();
    if key != expected || original != message {
        return Err(Error::Binding);
    }
    let decode = |s: &str| B64.decode(s).map_err(|_| Error::Reply);
    let vk = VerifyingKey::from_sec1_bytes(&decode(key)?).map_err(|_| Error::Reply)?;
    let sig = Signature::from_der(&decode(fields["signature"].as_str().ok_or(Error::Reply)?)?)
        .map_err(|_| Error::Reply)?;
    vk.verify(message, &sig).map_err(|_| Error::Reply)?;
    if wrong.is_some_and(|b| vk.verify(b, &sig).is_ok()) {
        return Err(Error::Binding);
    }
    Ok(())
}

fn enroll(client: &Client, who: &Identity) -> Result<()> {
    let candidate = client.create(PENDING, &|| true)?;
    let e = Enrollment {
        controller: who.controller.clone(),
        purpose: "enroll-confirmer".into(),
        subject: who.interface.clone(),
        public_key: candidate.public_key().into(),
        kind: candidate.kind().into(),
        nonce: fresh()?,
        expires: expiry(),
    };
    println!(
        "Prove possession for the disposable root Interface. Expires {}.",
        e.expires
    );
    let proof = client.possess(PENDING, &encode(json!(e)), &e, &|| true)?;
    verify(
        proof,
        candidate.public_key(),
        &encode(json!(["enroll-v1", e])),
        None,
    )?;
    client.bind(Receipt {
        identity: who,
        pending: PENDING,
        public_key: candidate.public_key(),
        kind: candidate.kind(),
        key_id: KEY,
        class: "hardware-claimed",
    })?;
    println!("Disposable possession and fixture enrollment passed. Restart for the reviews.");
    Ok(())
}

fn act(id: &str) -> Value {
    let mut a: Value =
        serde_json::from_str(include_str!("../../../../conduitd/vectors/client/act.json")).unwrap();
    a[1]["inputs"]["clientId"] = json!(id);
    a[1]["effects"][0] = json!(format!("End admission for sample ({id}) on root"));
    a
}
fn digest(a: &Value) -> String {
    format!("{:x}", Sha256::digest(encode(a.clone())))
}
fn answer(c: &Challenge, hash: String) -> Vec<u8> {
    encode(
        json!(["answer-v1",{"challengeId":c.challenge_id,"actHash":hash,
        "requester":c.requester,"expires":c.expires,"nonce":c.nonce,"promptRef":c.prompt_ref,
        "decision":"approve","client":"client","keyId":KEY}]),
    )
}

fn review(client: &Client, who: &Identity) -> Result<()> {
    let enrolled = client.enrolled(KEY)?;
    for (target, method) in [
        ("target-a", "Touch ID"),
        ("target-b", "login password"),
        ("target-c", "cancel"),
    ] {
        let terms = act(target);
        let c = Challenge {
            challenge_id: fresh()?,
            act_hash: digest(&terms),
            requester: who.client.clone(),
            expires: expiry(),
            nonce: fresh()?,
            prompt_ref: fresh()?,
            destroys_data: false,
            required_key_class: RequiredKeyClass::Any,
            prompt: format!("Disposable act to remove sample ({target})."),
        };
        let p = Pending {
            identity: who,
            challenge: &c,
            key_id: KEY,
            public_key: enrolled.public_key(),
            resolved: Some(&terms[1]),
        };
        let result = client.confirm(
            &p,
            &encode(json!(c)),
            |d| {
                println!(
                    "Interface {}. {} Destroys data {}. Required key class {}. No live effect. Expires {}. In the next dialog use {method}.",
                    d.interface, d.prompt, d.destroys_data, match d.required_key_class { RequiredKeyClass::Any => "any", RequiredKeyClass::Hardware => "hardware" }, d.expires
                );
                Some(Decision::Approve)
            },
            &|| true,
        );
        if method == "cancel" {
            if !matches!(result, Err(Error::Cancelled)) {
                return Err(Error::Binding);
            }
            println!("Cancellation returned no answer.");
        } else {
            let wrong = if target == "target-a" {
                "target-b"
            } else {
                "target-a"
            };
            verify(
                result?,
                enrolled.public_key(),
                &answer(&c, c.act_hash.clone()),
                Some(&answer(&c, digest(&act(wrong)))),
            )?;
            println!("Reloaded key and matching act passed. Changed target rejected.");
        }
    }
    Ok(())
}

// Two distinct owner-built images exercise the login Keychain's OS consent
// boundary independently of the controller's peer check. No credential input
// or network destination is accepted. Only public binding metadata is shared.
fn request_check(root: &Path, other: bool) -> std::result::Result<(), Unavailable> {
    use Unavailable::{Binding, Protection, Uncertain};
    let selection = Selection {
        controller: "disposable-installation".into(),
        client: "disposable-client".into(),
        interface: "disposable-interface".into(),
        reference: "disposable-request".into(),
    };
    let path = root.join("request-binding.json");
    let credential = if other {
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)
            .map_err(|_| Protection)?;
        let m = file.metadata().map_err(|_| Protection)?;
        if !m.is_file()
            || m.uid() != rustix::process::geteuid().as_raw()
            || m.nlink() != 1
            || m.mode() & 0o7777 != 0o600
            || m.len() > 4096
        {
            return Err(Protection);
        }
        let c: Credential = serde_json::from_reader(file.take(4097)).map_err(|_| Binding)?;
        if c.selection() != &selection || c.key_class() != "software" {
            return Err(Binding);
        }
        println!("Deny the other program's request in the Keychain consent dialog.");
        c
    } else {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)
            .map_err(|_| Protection)?;
        let c = selection.create()?;
        let data = serde_json::to_vec(&c).map_err(|_| Uncertain)?;
        file.write_all(&data)
            .and_then(|_| file.sync_all())
            .map_err(|_| Uncertain)?;
        c
    };
    let who = credential.selection();
    let headers = BTreeMap::from([
        (
            "conduit-client".into(),
            B64.encode(encode(json!(who.client))),
        ),
        (
            "conduit-interface".into(),
            B64.encode(encode(json!(who.interface))),
        ),
    ]);
    let nonce = fresh().map_err(|_| Protection)?;
    let expires = expiry();
    let request = Request {
        controller: &who.controller,
        client: &who.client,
        interface: &who.interface,
        nonce: &nonce,
        expires: &expires,
        method: "POST",
        path: "/client/inbox",
        headers: &headers,
        body: b"{}",
    };
    let result = Local::new(&credential, &|| true).authenticate(request);
    if other {
        return match result {
            Err(Unavailable::Denied) => {
                println!(
                    "Denied. Confirm that you saw and denied the Keychain dialog for the other program."
                );
                Ok(())
            }
            Err(e) => {
                eprintln!("Inconclusive consent check ({e:?}). No denial established.");
                Err(e)
            }
            Ok(_) => {
                eprintln!("IFC-062 check failed. The other program obtained a proof.");
                Err(Protection)
            }
        };
    }
    // Independent, in-memory receiver for this one synthetic request.
    let (value, reference) = result?.into_header();
    let decode = |s: &str| B64.decode(s).map_err(|_| Binding);
    let proof: Value =
        serde_json::from_slice(&decode(value.strip_prefix("Conduit ").ok_or(Binding)?)?)
            .map_err(|_| Binding)?;
    let signature = Signature::from_der(&decode(proof["signature"].as_str().ok_or(Binding)?)?)
        .map_err(|_| Binding)?;
    let mut fields = json!({"controller":who.controller,"client":who.client,"interface":who.interface,
        "nonce":nonce,"expires":expires});
    let mut received = proof;
    received.as_object_mut().ok_or(Binding)?.remove("signature");
    if fields != received || reference != who.reference {
        return Err(Binding);
    }
    fields["method"] = json!("POST");
    fields["path"] = json!("/client/inbox");
    fields["headers"] = json!(headers);
    fields["bodyHash"] = json!(format!("{:x}", Sha256::digest(b"{}")));
    VerifyingKey::from_sec1_bytes(&decode(credential.public_key())?)
        .map_err(|_| Binding)?
        .verify(&encode(json!(["request-v1", fields])), &signature)
        .map_err(|_| Unavailable::Signature)?;
    println!("One disposable request verified with the enrolled software key.");
    Ok(())
}

pub fn run() -> std::process::ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let path = std::env::current_dir().ok();
    let Some(root) = path.filter(|p| {
        p.ends_with("conduit-confirmer-check")
            && args.len() == 1
            && std::io::stdin().is_terminal()
            && std::io::stdout().is_terminal()
            && std::io::stderr().is_terminal()
    }) else {
        eprintln!(
            "D-41 requires the owner's terminal in the disposable check directory with one ceremony step."
        );
        return std::process::ExitCode::FAILURE;
    };
    let who = Identity {
        controller: "installation".into(),
        interface: "interface-0001".into(),
        client: "client".into(),
    };
    let step = args[0].to_str();
    if matches!(step, Some("--owner-request" | "--owner-other")) {
        if let Err(error) = Client::open(&root, who) {
            eprintln!("D-41 requires a protected disposable installation. {error}");
            return std::process::ExitCode::FAILURE;
        }
        if let Err(e) = request_check(&root, step == Some("--owner-other")) {
            eprintln!(
                "Disposable request check failed. {e} Check consent and clean up the disposable key."
            );
            return std::process::ExitCode::FAILURE;
        }
        return std::process::ExitCode::SUCCESS;
    }
    let result = Client::open(&root, who.clone()).and_then(|client| match step {
        Some("--owner-enroll") => enroll(&client, &who),
        Some("--owner-review") => review(&client, &who),
        _ => Err(Error::Binding),
    });
    if let Err(error) = result {
        eprintln!("Disposable check failed. {error} Clean up the disposable installation.");
        std::process::ExitCode::FAILURE
    } else {
        std::process::ExitCode::SUCCESS
    }
}
