//! Local HTTP possession (IFC-061/062/066). V-18e owns the verified connection.
//! No transport, general-purpose signing or access to the confirmer here.
#[cfg(all(target_os = "macos", not(test)))]
mod macos;
#[cfg(test)]
mod tests;

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use chrono::{DateTime, Utc};
use p256::ecdsa::{Signature, VerifyingKey, signature::Verifier};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

/// Explicit, installation-local selection. The adapter must persist the returned
/// public binding with the admission and never rediscover a key by display name.
#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Selection {
    pub controller: String,
    pub client: String,
    pub interface: String,
    pub reference: String,
}

#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Credential {
    selection: Selection,
    public_key: String,
    // Digest of the creation ACL entry's opaque data. Only Security evaluates
    // the caller's code against trusted applications when the key signs.
    creation_entry: [u8; 32],
    key_class: KeyClass,
}

#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum KeyClass {
    Software,
}

impl Credential {
    pub fn selection(&self) -> &Selection {
        &self.selection
    }
    pub fn public_key(&self) -> &str {
        &self.public_key
    }
    pub fn key_class(&self) -> &str {
        match self.key_class {
            KeyClass::Software => "software",
        }
    }
}

/// A single connection challenge and the exact request prepared by the client.
/// Header names are lowercase Conduit names. Values and body bytes are on-wire bytes.
pub struct Request<'a> {
    pub controller: &'a str,
    pub client: &'a str,
    pub interface: &'a str,
    pub nonce: &'a str,
    pub expires: &'a str,
    pub method: &'a str,
    pub path: &'a str,
    pub headers: &'a BTreeMap<String, String>,
    pub body: &'a [u8],
}

pub struct Authorization {
    value: String,
    reference: String,
}
impl Authorization {
    pub fn into_header(self) -> (String, String) {
        (self.value, self.reference)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unavailable {
    Platform,
    Peer,
    Binding,
    Expired,
    Missing,
    Exists,
    Protection,
    Denied,
    NoSession,
    Uncertain,
    Signature,
}
impl std::fmt::Display for Unavailable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let reason = match self {
            Self::Platform => "IFC-062 requires a supported protected store. Use the Mac client.",
            Self::Peer => {
                "Peer or connection no longer verified. Verify the local socket and both peers."
            }
            Self::Binding => {
                "IFC-062/066 request or admission mismatch. Check the selected client and request."
            }
            Self::Expired => "IFC-066 connection challenge expired. Obtain a new challenge.",
            Self::Missing => {
                "IFC-062 request key missing. Check the selected admission and login Keychain."
            }
            Self::Exists => "IFC-062 request key already exists. Reconcile the existing admission.",
            Self::Protection => {
                "IFC-062 key protection unavailable. Check the unlocked login Keychain and client access list."
            }
            Self::NoSession => {
                "IFC-062 Keychain interaction unavailable. Return to an interactive login session."
            }
            Self::Denied => {
                "IFC-062 Keychain use was denied or cancelled. Check the approved client build."
            }
            Self::Uncertain => {
                "IFC-062 key creation outcome uncertain. Reconcile the login Keychain before continuing."
            }
            Self::Signature => {
                "IFC-066 signature verification failed. Check the enrolled public key."
            }
        };
        write!(
            f,
            "IFC-061 local access unavailable. {reason} No request proof released."
        )
    }
}
impl std::error::Error for Unavailable {}
type Result<T> = std::result::Result<T, Unavailable>;

pub trait RequestKey {
    fn authenticate(&self, request: Request<'_>) -> Result<Authorization>;
}

pub struct Local<'a> {
    credential: &'a Credential,
    current: &'a dyn Fn() -> bool,
}

// Only the Mac adapter gets a native key reference. Tests replace this boundary,
// keeping selection, expiry, custody, canonicalization and verification intact.
struct Material {
    public: Vec<u8>,
    creation_entry: [u8; 32],
}

struct Inspection {
    public: Vec<u8>,
    // One list per Sign or Any ACL. None denotes unrestricted access.
    signing_lists: Vec<Option<Vec<[u8; 32]>>>,
}

#[cfg(any(target_os = "macos", test))]
fn signing_failure(status: i64) -> Unavailable {
    match status {
        -128 | -25293 => Unavailable::Denied, // errSecUserCanceled / errSecAuthFailed
        -25308 => Unavailable::NoSession,     // errSecInteractionNotAllowed
        _ => Unavailable::Protection,
    }
}

#[cfg(any(target_os = "macos", test))]
fn require_software_key(
    extractable: Option<bool>,
    can_sign: Option<bool>,
    token: bool,
) -> Result<()> {
    match (extractable, can_sign, token) {
        (Some(false), Some(true), false) => Ok(()),
        _ => Err(Unavailable::Protection),
    }
}

trait Store {
    type Key;
    fn generate(&self, tag: &[u8]) -> Result<Material>;
    fn open(&self, tag: &[u8]) -> Result<Self::Key>;
    fn inspect(&self, key: &Self::Key) -> Result<Inspection>;
    fn sign(&self, key: &Self::Key, message: &[u8]) -> Result<Vec<u8>>;
}

struct Platform;
#[cfg(any(not(target_os = "macos"), test))]
impl Store for Platform {
    type Key = ();
    fn generate(&self, _: &[u8]) -> Result<Material> {
        Err(Unavailable::Platform)
    }
    fn open(&self, _: &[u8]) -> Result<()> {
        Err(Unavailable::Platform)
    }
    fn inspect(&self, _: &()) -> Result<Inspection> {
        Err(Unavailable::Platform)
    }
    fn sign(&self, _: &(), _: &[u8]) -> Result<Vec<u8>> {
        Err(Unavailable::Platform)
    }
}

fn canonical(value: &impl Serialize) -> Result<Vec<u8>> {
    serde_json_canonicalizer::to_vec(value).map_err(|_| Unavailable::Binding)
}
fn id(s: &str) -> bool {
    !s.is_empty() && s.len() <= 512 && !s.chars().any(|c| c.is_control() || c.is_whitespace())
}
impl Selection {
    fn tag(&self) -> Result<[u8; 32]> {
        if ![
            &self.controller,
            &self.client,
            &self.interface,
            &self.reference,
        ]
        .iter()
        .all(|s| id(s))
        {
            return Err(Unavailable::Binding);
        }
        Ok(Sha256::digest(canonical(&("conduit-http-request-key", self))?).into())
    }

    /// Explicit provisioning only. Authentication never creates or replaces a key.
    pub fn create(self) -> Result<Credential> {
        self.provision(&Platform)
    }

    fn provision(self, store: &impl Store) -> Result<Credential> {
        let tag = self.tag()?;
        let generated = store.generate(&tag)?;
        let credential = Credential {
            selection: self,
            public_key: B64.encode(generated.public),
            creation_entry: generated.creation_entry,
            key_class: KeyClass::Software,
        };
        // Require a fresh, unique lookup of the protected item before handing
        // out the public key. A lost or ambiguous write never triggers a retry.
        store
            .open(&tag)
            .and_then(|key| {
                let inspection = store.inspect(&key)?;
                // Provision only a single trusted application. Later use
                // allows the user's persistent re-approval of a rebuild.
                if inspection
                    .signing_lists
                    .iter()
                    .flatten()
                    .any(|apps| apps.len() != 1)
                {
                    return Err(Unavailable::Protection);
                }
                credential.check(inspection)
            })
            .map_err(|_| Unavailable::Uncertain)?;
        Ok(credential)
    }
}

impl Credential {
    fn check(&self, material: Inspection) -> Result<VerifyingKey> {
        // SecACLCopyContents (SecACL.h) lists prompt-free applications.
        // Always Allow adds a trusted app. Require the creation entry in
        // every signing ACL, independent of order and count. Never use that
        // path as caller authorization or grant trust by rewriting the ACL.
        if material.signing_lists.is_empty()
            || material.signing_lists.iter().any(|list| {
                list.as_ref()
                    .is_none_or(|entries| !entries.contains(&self.creation_entry))
            })
            || material.public.len() != 65
            || material.public.first() != Some(&4)
            || self.public_key != B64.encode(&material.public)
        {
            return Err(Unavailable::Protection);
        }
        VerifyingKey::from_sec1_bytes(&material.public).map_err(|_| Unavailable::Protection)
    }
}

impl Request<'_> {
    fn validate(&self, selection: &Selection) -> Result<i64> {
        let matches = |name: &str, value: &str| -> Result<bool> {
            Ok(self.headers.get(name) == Some(&B64.encode(canonical(&value)?)))
        };
        let endpoint = self
            .path
            .strip_prefix("/operations/")
            .or_else(|| self.path.strip_prefix("/client/"));
        if self.controller != selection.controller
            || self.client != selection.client
            || self.interface != selection.interface
            || self.method != "POST"
            || endpoint.is_none_or(|s| {
                !id(s) || !s.is_ascii() || s.contains(['/', '?', '#']) || matches!(s, "." | "..")
            })
            || !id(self.nonce)
            || self.nonce.len() < 16
            || self.expires.len() > 40
            || !matches("conduit-client", self.client)?
            || !matches("conduit-interface", self.interface)?
            || self.headers.contains_key("conduit-challenge-id")
                != self.headers.contains_key("conduit-request-token")
            || self.headers.iter().any(|(name, v)| {
                !matches!(
                    name.as_str(),
                    "conduit-client"
                        | "conduit-interface"
                        | "conduit-route"
                        | "conduit-idempotency-key"
                        | "conduit-challenge-id"
                        | "conduit-request-token"
                ) || !header_value(v)
            })
        {
            return Err(Unavailable::Binding);
        }
        DateTime::parse_from_rfc3339(self.expires)
            .ok()
            .filter(|t| t.timestamp_subsec_nanos() < 1_000_000_000)
            .map(|t| t.timestamp_millis())
            .ok_or(Unavailable::Binding)
    }
}

// IFC-065 request metadata consists of canonical JSON strings, without
// padding, mixed field values or alternative escape encodings.
fn header_value(value: &str) -> bool {
    let Ok(bytes) = B64.decode(value) else {
        return false;
    };
    let Ok(text) = serde_json::from_slice::<String>(&bytes) else {
        return false;
    };
    !text.is_empty() && canonical(&text).is_ok_and(|v| v == bytes)
}

impl<'a> Local<'a> {
    /// The trusted transport revalidates both the peer and the connection's
    /// single-use challenge here. The controller independently consumes it.
    pub fn new(credential: &'a Credential, current: &'a dyn Fn() -> bool) -> Self {
        Self {
            credential,
            current,
        }
    }

    fn prove(
        &self,
        r: Request<'_>,
        store: &impl Store,
        now: impl Fn() -> i64,
    ) -> Result<Authorization> {
        let selection = self.credential.selection();
        let expires = r.validate(selection)?;
        let live = || {
            if !(self.current)() {
                return Err(Unavailable::Peer);
            }
            if now() >= expires {
                return Err(Unavailable::Expired);
            }
            Ok(())
        };
        live()?;
        let key = store.open(&selection.tag()?)?;
        let verifier = self.credential.check(store.inspect(&key)?)?;
        let mut proof = json!({"controller":r.controller,"client":r.client,"interface":r.interface,"expires":r.expires,"nonce":r.nonce});
        let mut payload = proof.clone();
        payload["method"] = json!(r.method);
        payload["path"] = json!(r.path);
        payload["headers"] = json!(r.headers);
        payload["bodyHash"] = json!(format!("{:x}", Sha256::digest(r.body)));
        let message = canonical(&("request-v1", payload))?;
        live()?;
        let der = store.sign(&key, &message)?;
        let signature = Signature::from_der(&der).map_err(|_| Unavailable::Signature)?;
        if signature.to_der().as_bytes() != der || verifier.verify(&message, &signature).is_err() {
            return Err(Unavailable::Signature);
        }
        self.credential.check(store.inspect(&key)?)?;
        proof["signature"] = json!(B64.encode(der));
        let value = format!("Conduit {}", B64.encode(canonical(&proof)?));
        live()?;
        Ok(Authorization {
            value,
            reference: selection.reference.clone(),
        })
    }
}
impl RequestKey for Local<'_> {
    fn authenticate(&self, request: Request<'_>) -> Result<Authorization> {
        self.prove(request, &Platform, || Utc::now().timestamp_millis())
    }
}
