//! IFC-069 console signing boundary. Only the controller builds the terms.
//!
//! Inputs come from the current console transaction, including the compared
//! public keys and their retained custody. Neither a signer nor a socket client
//! supplies the expected payload. A successful check establishes a signature
//! only. The writer must recheck the transaction and spend it with the change.

use crate::Result;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use chrono::{DateTime, Utc};
use conduit_controller::{Context, Input, State};
use p256::ecdsa::{Signature, VerifyingKey, signature::Verifier};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

#[cfg(test)]
pub(crate) mod tests;

/// CNF-004. Until attestation is supported a hardware claim stays a claim.
#[derive(Clone, Copy)]
pub enum Custody {
    Software,
    HardwareClaimed,
}

/// The key proved and compared at the console. During recovery this is the
/// provisional replacement key, including for the separate admission.
#[derive(Clone, Copy)]
pub struct RootKey<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub public_key: &'a str,
    pub custody: Custody,
}

/// The compared client, including the program identity measured at the join.
#[derive(Clone, Copy)]
pub struct Admission<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub public_key: &'a str,
    pub cdhash: [u8; 20],
}

pub enum Transaction<'a> {
    Founding {
        context: &'a Context,
        first_start: &'a Input,
        admission: Admission<'a>,
        generation: &'a str,
    },
    Recovery {
        generation: &'a str,
        freeze_clients: &'a BTreeSet<String>,
        revoke_keys: &'a BTreeSet<String>,
    },
    RecoveryAdmission(Admission<'a>),
}

pub struct Challenge<'a> {
    pub controller: &'a str,
    pub epoch: u64,
    pub root: &'a str,
    pub transaction_id: &'a str,
    pub transaction: Transaction<'a>,
    pub signer: RootKey<'a>,
    pub nonce: &'a str,
    pub expires: &'a str,
}

/// Display the complete terms, then send exactly these bytes to the signer.
pub struct Message {
    terms: Value,
    bytes: Vec<u8>,
}

impl Message {
    pub fn terms(&self) -> &Value {
        &self.terms
    }

    pub fn signing_bytes(&self) -> &[u8] {
        &self.bytes
    }
}

fn canonical(value: &Value) -> Result<Vec<u8>> {
    serde_json_canonicalizer::to_vec(value)
        .map_err(|_| "IFC-069: cannot encode the resolved console terms as canonical JSON".into())
}

pub(crate) fn device_key(encoded: &str) -> Result<VerifyingKey> {
    let invalid =
        "IFC-071: expected an uncompressed device-p256 public point in unpadded base64url";
    let mut point = [0; 65];
    if B64.decode_slice(encoded, &mut point).map_err(|_| invalid)? != point.len() || point[0] != 4 {
        return Err(invalid.into());
    }
    VerifyingKey::from_sec1_bytes(&point).map_err(|_| invalid.into())
}

impl Challenge<'_> {
    fn admission(&self, client: Admission<'_>) -> Result<Value> {
        device_key(client.public_key)?;
        if client.public_key == self.signer.public_key {
            return Err(
                "IFC-062: the client needs a request key distinct from the signing key".into(),
            );
        }
        if client.id.is_empty() || client.name.is_empty() {
            return Err("CLT-001: the compared client needs a reserved ID and a name".into());
        }
        Ok(json!({
            "interface": self.root, "clientId": client.id, "name": client.name,
            "deviceKind": "device-p256", "publicKey": client.public_key,
            "cdhash": client.cdhash.iter().map(|b| format!("{b:02x}")).collect::<String>(),
        }))
    }

    fn enrollment(&self) -> Value {
        json!({
            "interface": self.root, "keyId": self.signer.id, "name": self.signer.name,
            "kind": "device-p256", "publicKey": self.signer.public_key, "class": "hardware-claimed",
        })
    }

    fn resolve(&self) -> Result<(&'static str, Value)> {
        match self.transaction {
            Transaction::Founding {
                context,
                first_start,
                admission,
                generation,
            } => {
                let (objects, grants) = founding_set(context, first_start, self.root, self.epoch)?;
                Ok((
                    "founding",
                    json!({
                        "objects": objects, "grants": grants, "enrollment": self.enrollment(),
                        "admission": self.admission(admission)?, "generation": generation_id(generation)?,
                    }),
                ))
            }
            Transaction::Recovery {
                generation,
                freeze_clients,
                revoke_keys,
            } => {
                if revoke_keys.contains(self.signer.id) || revoke_keys.is_empty() {
                    return Err(
                        "CNF-008: recovery needs a new key distinct from all old root keys".into(),
                    );
                }
                Ok((
                    "recovery",
                    json!({
                        "transactionId": self.transaction_id, "enrollment": self.enrollment(),
                        "generation": generation_id(generation)?, "freezeClients": freeze_clients,
                        "revokeKeys": revoke_keys, "reason": "loss", "invalidateApprovals": true,
                    }),
                ))
            }
            Transaction::RecoveryAdmission(client) => Ok((
                "recovery-admission",
                json!({
                    "transactionId": self.transaction_id, "admission": self.admission(client)?,
                }),
            )),
        }
    }

    fn build(&self, now: DateTime<Utc>) -> Result<(Message, VerifyingKey)> {
        if !matches!(self.signer.custody, Custody::HardwareClaimed) {
            return Err(
                "CNF-001: this console transaction requires a hardware-held root key (CNF-004)"
                    .into(),
            );
        }
        let key = device_key(self.signer.public_key)?;
        if [
            self.controller,
            self.root,
            self.transaction_id,
            self.signer.id,
            self.signer.name,
            self.nonce,
        ]
        .contains(&"")
            || !(1..=9_007_199_254_740_991).contains(&self.epoch)
        {
            return Err("IFC-069: incomplete console identity, nonce or inexact epoch".into());
        }
        let expires = DateTime::parse_from_rfc3339(self.expires)
            .map_err(|_| "IFC-069: the console challenge needs an RFC 3339 expiry")?;
        if now >= expires {
            return Err(
                "CNF-001: the console challenge has expired. Obtain a fresh challenge.".into(),
            );
        }
        let (transaction, terms) = self.resolve()?;
        let hash = Sha256::digest(canonical(&terms)?);
        let bytes = canonical(&json!(["console-v1", {
            "controller": self.controller, "epoch": self.epoch, "transaction": transaction,
            "transactionId": self.transaction_id, "keyId": self.signer.id,
            "publicKey": self.signer.public_key, "termsHash": format!("{hash:x}"),
            "nonce": self.nonce, "expires": self.expires,
        }]))?;
        Ok((Message { terms, bytes }, key))
    }

    pub fn message(&self, now: DateTime<Utc>) -> Result<Message> {
        self.build(now).map(|(message, _)| message)
    }

    /// Rebuild from current facts at commit. A byte comparison also rejects
    /// duplicate fields, additional members and any noncanonical encoding.
    pub fn verify(&self, now: DateTime<Utc>, signed: &[u8], signature: &str) -> Result<()> {
        let (expected, key) = self.build(now)?;
        if signed != expected.signing_bytes() {
            return Err("CNF-001: the signed bytes do not match this console transaction and its current terms".into());
        }
        key.verify(signed, &der_signature(signature)?)
            .map_err(|_| "CNF-001: the compared root key did not sign these console terms".into())
    }
}

pub(crate) fn der_signature(signature: &str) -> Result<Signature> {
    let mut der = [0; 72];
    let encoding = "IFC-071: expected an unpadded base64url DER signature for device-p256";
    let len = B64
        .decode_slice(signature, &mut der)
        .map_err(|_| encoding)?;
    let proof = Signature::from_der(&der[..len]).map_err(|_| encoding)?;
    if proof.to_der().as_bytes() != &der[..len] {
        return Err(encoding.into());
    }
    Ok(proof)
}

fn generation_id(generation: &str) -> Result<&str> {
    if generation.is_empty() {
        return Err("CNF-007: the new recovery code set needs a generation ID".into());
    }
    Ok(generation)
}

/// Resolve the same supplied draws and templates as the first commit. Do not
/// maintain a second list of the operations or accept a caller's object list.
fn founding_set(
    context: &Context,
    input: &Input,
    root: &str,
    epoch: u64,
) -> Result<(Vec<Value>, Vec<Value>)> {
    if !matches!(input, Input::FirstStart { epoch: initial, .. } if *initial == epoch) {
        return Err("CNF-002: founding requires this installation's first-start epoch".into());
    }
    let proposal = conduit_controller::step_owned(State::default(), input.clone(), context)
        .map_err(|why| format!("CNF-002: cannot resolve the founding set. {why}"))?;
    let mut objects = Vec::new();
    let mut grants = Vec::new();
    for mut item in proposal.state.objects {
        let map = item
            .as_object_mut()
            .ok_or("CNF-002: malformed founding object")?;
        for (internal, member) in [("first_start", "firstStart"), ("local_name", "localName")] {
            if let Some(value) = map.remove(internal) {
                map.insert(member.into(), value);
            }
        }
        if item["kind"] == "Conduit" {
            grants.push(item);
        } else {
            objects.push(item);
        }
    }
    if objects.len() != 6
        || !objects
            .iter()
            .any(|o| o["kind"] == "Interface" && o["name"] == "root" && o["id"] == root)
        || grants.len() != 4
        || grants
            .iter()
            .any(|g| g["consumer"] != root || g["open"] != true)
    {
        return Err("CNF-002: the founding set needs the six first-start objects and four open root grants (FST-001, FST-002)".into());
    }
    let management = grants
        .iter()
        .find(|g| g["localName"] == "management")
        .ok_or("CNF-002: the founding set is missing root's management grant (FST-002)")?;
    for name in [
        "admit-machine.v1",
        "refuse-machine.v1",
        "propose-creation.v1",
        "approve-creation.v1",
    ] {
        if !conduit_controller::grants::includes(
            management,
            &format!("{}#{name}", context.core_package),
        ) {
            return Err(format!(
                "CNF-002: the founding management grant is missing {name} (FST-002)"
            ));
        }
    }
    Ok((objects, grants))
}
