//! IFC-069 through IFC-071. Transport tokens and match numbers stay with the
//! requesting process. The client adapter supplies the protected snapshot.
use super::*;
use chrono::DateTime;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

pub(super) fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
pub(super) fn canonical<T: Serialize>(value: &T) -> Result<Vec<u8>> {
    serde_json_canonicalizer::to_vec(value).map_err(|_| Error::Challenge)
}
pub(super) fn id(s: &str) -> bool {
    !s.is_empty() && s.len() <= 512 && !s.chars().any(|c| c.is_control() || c.is_whitespace())
}

fn expiry(nonce: &str, expires: &str) -> Result<i64> {
    if !id(nonce) || nonce.len() < 16 || expires.len() > 40 {
        return Err(Error::Challenge);
    }
    DateTime::parse_from_rfc3339(expires)
        .ok()
        .filter(|t| t.timestamp_subsec_nanos() < 1_000_000_000)
        .map(|t| t.timestamp_millis())
        .ok_or(Error::Challenge)
}

fn decode<T: serde::de::DeserializeOwned>(raw: &[u8]) -> Result<T> {
    if raw.len() > 32768 || raw.first() != Some(&b'{') {
        return Err(Error::Challenge);
    }
    serde_json::from_slice(raw).map_err(|_| Error::Challenge)
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Enrollment {
    pub controller: String,
    pub purpose: String,
    pub subject: String,
    pub public_key: String,
    pub kind: String,
    pub nonce: String,
    pub expires: String,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Challenge {
    pub challenge_id: String,
    pub act_hash: String,
    pub requester: String,
    pub expires: String,
    pub nonce: String,
    pub prompt_ref: String,
    pub prompt: String,
}

/// Captured as one unit from the verified connection. Never reconstruct from
/// terminal text. The protected reference binds the prompt even for opaque acts.
pub struct Pending<'a> {
    pub identity: &'a Identity,
    pub challenge: &'a Challenge,
    pub key_id: &'a str,
    pub public_key: &'a str,
    pub effects: &'a [&'a str],
    /// When supplied, the complete validated CNF-013 object, before hashing.
    /// Secret writes carry only the controller's opaque reference.
    pub resolved: Option<&'a Value>,
}

pub struct Display<'a> {
    pub interface: &'a str,
    pub prompt: &'a str,
    pub effects: &'a [&'a str],
    pub expires: &'a str,
}
#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Decision {
    Approve,
    Deny,
}

pub(super) struct Message {
    pub bytes: Vec<u8>,
    pub expires: i64,
    payload: Value,
}
impl Message {
    fn new(tag: &str, payload: Value, expires: i64) -> Result<Self> {
        let bytes = canonical(&(tag, &payload))?;
        if bytes.len() > 32768 {
            return Err(Error::Challenge);
        }
        Ok(Self {
            bytes,
            expires,
            payload,
        })
    }
    pub fn enrollment(
        raw: &[u8],
        expected: &Enrollment,
        identity: &Identity,
        key: &str,
    ) -> Result<Self> {
        let e: Enrollment = decode(raw)?;
        if &e != expected
            || e.controller != identity.controller
            || e.subject != identity.interface
            || e.purpose != "enroll-confirmer"
            || e.kind != "device-key"
            || e.public_key != key
        {
            return Err(Error::Binding);
        }
        Self::new("enroll-v1", json!(e), expiry(&e.nonce, &e.expires)?)
    }
    pub fn proof(mut self, signature: String, public_key: String) -> Proof {
        self.payload["signature"] = Value::String(signature);
        Proof {
            fields: self.payload,
            public_key,
            canonical: self.bytes,
        }
    }
}

// Input is a typed value from the strict client decoder. Reject integers that
// would change on the RFC 8785 binary64 conversion. Reject unverified floats.
fn lossless(value: &Value, depth: u8) -> bool {
    if depth > 64 {
        return false;
    }
    match value {
        Value::Number(n) => n
            .as_i64()
            .is_some_and(|i| i.unsigned_abs() <= 9_007_199_254_740_991),
        Value::Array(a) => a.iter().all(|v| lossless(v, depth + 1)),
        Value::Object(o) => o.values().all(|v| lossless(v, depth + 1)),
        _ => true,
    }
}

impl Pending<'_> {
    pub(super) fn check(&self, raw: &[u8], who: &Identity) -> Result<i64> {
        let c: Challenge = decode(raw)?;
        if &c != self.challenge
            || self.identity != who
            || c.requester != who.client
            || ![&*c.challenge_id, &c.requester, &c.prompt_ref, self.key_id]
                .into_iter()
                .all(id)
            || c.prompt.trim().is_empty()
            || self.effects.is_empty()
            || self.effects.iter().any(|s| s.trim().is_empty())
            || self.effects.iter().map(|s| s.len()).sum::<usize>() > 32768
            || c.act_hash.len() != 64
            || !c
                .act_hash
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        {
            return Err(Error::Binding);
        }
        if let Some(act) = self.resolved
            && (act["installation"] != who.controller
                || act["interface"] != who.interface
                || act["client"] != who.client
                || act["effects"] != json!(self.effects)
                || !lossless(act, 0)
                || hash(&canonical(&("act-v1", act))?) != c.act_hash)
        {
            return Err(Error::Binding);
        }
        expiry(&c.nonce, &c.expires)
    }

    pub(super) fn display(&self) -> Display<'_> {
        Display {
            interface: &self.identity.interface,
            prompt: &self.challenge.prompt,
            effects: self.effects,
            expires: &self.challenge.expires,
        }
    }

    pub(super) fn answer(&self, decision: Decision, expires: i64) -> Result<Message> {
        let c = self.challenge;
        Message::new(
            "answer-v1",
            json!({
                "challengeId":c.challenge_id,"actHash":c.act_hash,"requester":c.requester,
                "expires":c.expires,"nonce":c.nonce,"promptRef":c.prompt_ref,
                "decision":decision,"client":self.identity.client,"keyId":self.key_id
            }),
            expires,
        )
    }
}
