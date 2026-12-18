//! IFC-062 and IFC-066. Nonces exist only on this connection and are
//! removed under the exclusive borrow, before the caller can dispatch.
use super::*;

pub struct Connection {
    pub(super) peer: Peer,
    pub(super) join_only: bool,
    controller: String,
    pub(super) issued: BTreeMap<String, (Time, u64)>,
}

pub struct Request<'a> {
    pub method: &'a str,
    pub path: &'a str,
    pub headers: &'a [(String, String)],
    pub body: &'a [u8],
    pub authorization: &'a str,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    controller: String,
    client: String,
    interface: String,
    nonce: String,
    expires: String,
    signature: String,
}

#[derive(Clone)]
pub struct Principal {
    pub(super) client: String,
    pub(super) interface: String,
    controller: String,
    generation: u64,
    peer: Peer,
}

const INVALID: &str = "IFC-032: invalid client proof. Obtain a fresh connection challenge.";

impl Principal {
    pub fn client(&self) -> &str {
        &self.client
    }
    pub fn interface(&self) -> &str {
        &self.interface
    }

    pub fn recheck(&self, state: &State) -> Result<()> {
        let a = state.trust.active()?;
        let client = a.clients.get(&self.client).ok_or(INVALID)?;
        if self.controller != a.controller
            || self.interface != client.interface
            || client.removed
            || !live_interface(state, &self.interface)
        {
            return Err(INVALID.into());
        }
        self.peer.require(&client.program)?;
        match a.client_status(client) {
            "paused" => Err("CNF-006: admission paused pending root's review. Only root may resume it with resume-approval.v1.".into()),
            "frozen" => Err("CLT-004: client frozen. Another active client of its Interface or root may thaw it with the required signature.".into()),
            "active" if self.generation == client.generation => Ok(()),
            _ => Err(INVALID.into()),
        }
    }
}

impl Connection {
    /// Only the first-contact handler may use an unrecognized program.
    pub fn admitted(peer: Peer, state: &State) -> Result<Self> {
        let a = state.trust.active()?;
        if !a
            .clients
            .values()
            .any(|c| !c.removed && c.program == peer.program && live_interface(state, &c.interface))
        {
            return Err("IFC-061: no admission for this program. Re-admission is required.".into());
        }
        Ok(Self {
            peer,
            join_only: false,
            controller: a.controller.clone(),
            issued: BTreeMap::new(),
        })
    }

    pub fn first_contact(peer: Peer, state: &State) -> Result<Self> {
        let a = state.trust.active()?;
        Ok(Self {
            peer,
            join_only: true,
            controller: a.controller.clone(),
            issued: BTreeMap::new(),
        })
    }

    pub fn challenge(&mut self, state: &State, now: Time) -> Result<String> {
        self.challenge_with(state, now, &mut Draws::Live)
    }

    pub(super) fn challenge_with(
        &mut self,
        state: &State,
        now: Time,
        draws: &mut Draws,
    ) -> Result<String> {
        let a = state.trust.active()?;
        if self.controller != a.controller
            || self
                .controller
                .bytes()
                .any(|b| !b.is_ascii_graphic() || matches!(b, b'"' | b'\\'))
        {
            return Err(INVALID.into());
        }
        self.issued.retain(|_, (expires, _)| now < *expires);
        let nonce = draws.nonce()?;
        let expires = now + Duration::seconds(60);
        self.issued.insert(nonce.clone(), (expires, a.fence));
        Ok(format!(
            r#"Conduit controller="{}", nonce="{nonce}", expires="{}""#,
            self.controller,
            timestamp(expires)
        ))
    }

    pub(super) fn verify(
        &mut self,
        state: &State,
        now: Time,
        req: Request<'_>,
    ) -> Result<Principal> {
        if self.join_only {
            return Err(INVALID.into());
        }
        let encoded = req.authorization.strip_prefix("Conduit ").ok_or(INVALID)?;
        let bytes = B64.decode(encoded).map_err(|_| INVALID)?;
        let e: Envelope = serde_json::from_slice(&bytes).map_err(|_| INVALID)?;
        if canonical(&e)? != bytes || e.controller != self.controller {
            return Err(INVALID.into());
        }
        let (expiry, fence) = self.issued.remove(&e.nonce).ok_or(INVALID)?;
        if now >= expiry || e.expires != timestamp(expiry) {
            return Err(INVALID.into());
        }
        let mut headers = BTreeMap::new();
        for (name, value) in req.headers {
            let name = name.to_ascii_lowercase();
            if !name.starts_with("conduit-") {
                continue;
            }
            if headers.insert(name, value).is_some() {
                return Err("IFC-065: repeated Conduit metadata".into());
            }
        }
        for (header, id) in [
            ("conduit-client", &e.client),
            ("conduit-interface", &e.interface),
        ] {
            if headers.get(header).copied() != Some(&B64.encode(canonical(id)?)) {
                return Err(INVALID.into());
            }
        }
        let signed = canonical(&json!(["request-v1", {
            "controller":e.controller,"client":e.client,"interface":e.interface,
            "nonce":e.nonce,"expires":e.expires,"method":req.method,"path":req.path,
            "headers":headers,"bodyHash":digest(req.body)
        }]))?;
        let client = state
            .trust
            .active()?
            .clients
            .get(&e.client)
            .ok_or(INVALID)?;
        verify(&client.public_key, &signed, &e.signature).map_err(|_| INVALID)?;
        let who = Principal {
            client: e.client,
            interface: e.interface,
            controller: e.controller,
            generation: client.generation,
            peer: self.peer,
        };
        who.recheck(state)?;
        if client.generation > fence {
            return Err(INVALID.into());
        }
        Ok(who)
    }
}

impl Writer<'_> {
    pub fn authenticate(
        &mut self,
        connection: &mut Connection,
        now: Time,
        req: Request<'_>,
    ) -> Result<Principal> {
        self.update(|state| {
            let who = connection.verify(state, now, req)?;
            let a = state.trust.active_mut()?;
            a.clients.get_mut(who.client()).ok_or(INVALID)?.last_use = Some(timestamp(now));
            Ok(who)
        })
    }
}

/// CLT-002. Compare a decoded public point with held admissions. The
/// encoding alone never classifies an unrelated value as a client key.
pub(crate) fn client_material(state: &State, text: &str) -> bool {
    use p256::{
        SecretKey,
        elliptic_curve::{sec1::ToEncodedPoint, zeroize::Zeroizing},
        pkcs8::DecodePrivateKey,
    };
    let Ok(a) = state.trust.active() else {
        return false;
    };
    let text = text.trim();
    let candidate = if text.starts_with("-----BEGIN ") {
        SecretKey::from_pkcs8_pem(text)
            .ok()
            .or_else(|| SecretKey::from_sec1_pem(text).ok())
    } else {
        let Some(bytes) = B64
            .decode(text)
            .ok()
            .or_else(|| base64::engine::general_purpose::STANDARD.decode(text).ok())
        else {
            return false;
        };
        let bytes = Zeroizing::new(bytes);
        if bytes.len() == 32 {
            SecretKey::from_slice(&bytes).ok()
        } else {
            SecretKey::from_pkcs8_der(&bytes)
                .ok()
                .or_else(|| SecretKey::from_sec1_der(&bytes).ok())
        }
    };
    candidate.is_some_and(|key| {
        let point = B64.encode(key.public_key().to_encoded_point(false).as_bytes());
        a.clients.values().any(|c| c.public_key == point)
    })
}
