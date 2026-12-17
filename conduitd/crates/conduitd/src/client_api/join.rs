//! Invitation redemption reserves an identity, never permission. Only the
//! second exchange can create a pending join. The invitation is never evidence.
use super::*;

pub(super) const AGAIN: &str = "CLT-010: invalid or expired join. Obtain a fresh invitation, prove possession with device-p256 and compare the fingerprint.";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FirstContact {
    invitation: String,
    purpose: Purpose,
    subject: String,
    kind: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
enum Custody {
    Software,
    Hardware,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct Proof {
    pub(super) controller: String,
    pub(super) purpose: Purpose,
    pub(super) subject: String,
    pub(super) kind: String,
    pub(super) nonce: String,
    pub(super) expires: String,
    pub(super) public_key: String,
    pub(super) signature: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Possession {
    pub(super) proof: Proof,
    // A root client may present its distinct hardware proof in this same
    // exchange. No code or separate invitation is issued for the signer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) confirmer: Option<Box<Possession>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    custody: Option<Custody>,
    #[serde(skip_serializing_if = "Option::is_none")]
    attestation: Option<String>,
}

pub(super) fn challenge(
    controller: &str,
    purpose: Purpose,
    subject: &str,
    reservation: &Reservation,
) -> Value {
    let mut value = json!({
                "controller":controller,
                "purpose":purpose,
                "subject":subject,
                "kind":"device-p256",
        "nonce":reservation.nonce,"expires":reservation.expires});
    if let Some(id) = &reservation.client_id {
        value["clientId"] = json!(id)
    }
    value
}

impl Possession {
    pub(super) fn verify(&self, challenge: Value, now: Time) -> Result<(String, Class, Value)> {
        let p = &self.proof;
        let mut payload = challenge.clone();
        payload.as_object_mut().ok_or(AGAIN)?.remove("clientId");
        payload["publicKey"] = json!(p.public_key);
        let mut received = json!(p);
        received.as_object_mut().ok_or(AGAIN)?.remove("signature");
        if self.confirmer.is_some()
            || received != payload
            || p.kind != "device-p256"
            || now >= instant(&p.expires)?
            || p.purpose == Purpose::EnrollClient
                && (self.custody.is_some() || self.attestation.is_some())
            || self
                .attestation
                .as_ref()
                .is_some_and(|s| s.is_empty() || B64.decode(s).is_err())
        {
            return Err(AGAIN.into());
        }
        device_key(&p.public_key)?;
        let bytes = canonical(&json!(["enroll-v1", payload]))?;
        verify(&p.public_key, &bytes, &p.signature).map_err(|_| AGAIN)?;
        let class = if matches!(self.custody, Some(Custody::Hardware)) {
            Class::HardwareClaimed
        } else {
            Class::Software
        };
        let mut evidence = json!(self);
        evidence["challenge"] = challenge;
        evidence["verifiedAt"] = json!(timestamp(now));
        Ok((p.public_key.clone(), class, evidence))
    }
}

/// Comparison input comes from the trusted comparison step. Retain only
/// its result, never the typed fingerprint.
pub struct Comparison(pub [u8; 32]);

impl Comparison {
    pub(super) fn matches(&self, point: &str) -> bool {
        B64.decode(point)
            .is_ok_and(|bytes| Sha256::digest(bytes)[..] == self.0)
    }
}

impl Writer<'_> {
    // Only controlled tests can seed a join without signed issuance.
    #[cfg(test)]
    pub(super) fn invite(
        &mut self,
        subject: &str,
        purpose: Purpose,
        now: Time,
        expires: Time,
    ) -> Result<String> {
        self.update(|state| {
            if !live_interface(state, subject) || expires <= now {
                return Err(AGAIN.into());
            }
            let invitation = random()?;
            let a = state.trust.active_mut()?;
            a.invitations.insert(
                digest(&invitation),
                Invitation {
                    issuance: None,
                    subject: subject.into(),
                    purpose,
                    expires: timestamp(expires),
                    challenge: None,
                },
            );
            Ok(invitation)
        })
    }

    pub fn redeem(&mut self, peer: Peer, contact: FirstContact, now: Time) -> Result<Value> {
        self.update(|state| {
            let hash = digest(&contact.invitation);
            let a = state.trust.active_mut()?;
            let Some(invitation) = a.invitations.remove(&hash) else {
                return Err(AGAIN.into());
            };
            if invitation.challenge.is_some() {
                return Err(AGAIN.into());
            }
            if invitation
                .issuance
                .as_ref()
                .is_some_and(|i| !i.delivered || !invitation::current(a, i))
                || contact.kind != "device-p256"
                || contact.subject != invitation.subject
                || contact.purpose != invitation.purpose
                || now >= instant(&invitation.expires)?
                || !live_interface(state, &contact.subject)
            {
                return Ok(Err(AGAIN.into()));
            }
            let id = if contact.purpose == Purpose::EnrollClient {
                Some(fresh(state)?)
            } else {
                None
            };
            let a = state.trust.active_mut()?;
            let end = instant(&invitation.expires)?
                .with_timezone(&Utc)
                .min(now + Duration::seconds(60));
            let reservation = Reservation {
                nonce: random()?,
                program: peer.program,
                client_id: id,
                expires: timestamp(end),
            };
            let response = challenge(
                &a.controller,
                contact.purpose,
                &contact.subject,
                &reservation,
            );
            // Erase the code verifier at the client's first step. A confirmer
            // invitation remains bound to its one challenge until verified.
            let index = if let Some(id) = &reservation.client_id {
                a.notices.push(json!({
                    "rule":"CLT-010", "action":"redeemed", "subject":contact.subject,
                    "client":id, "time":timestamp(now)
                }));
                reservation.nonce.clone()
            } else {
                hash
            };
            a.invitations.insert(
                index,
                Invitation {
                    challenge: Some(reservation),
                    ..invitation
                },
            );
            Ok(Ok(response))
        })?
    }

    pub fn prove(&mut self, peer: Peer, mut response: Possession, now: Time) -> Result<Value> {
        self.update(|state| {
            let a = state.trust.active_mut()?;
            let index = a
                .invitations
                .iter()
                .find(|(_, i)| {
                    i.challenge
                        .as_ref()
                        .is_some_and(|r| r.nonce == response.proof.nonce)
                })
                .map(|(k, _)| k.clone())
                .ok_or(AGAIN)?;
            let i = a.invitations.remove(&index).ok_or(AGAIN)?;
            let r = i.challenge.ok_or(AGAIN)?;
            let paired = response.confirmer.take();
            let root = i.subject == a.root;
            let mut challenge = challenge(&a.controller, i.purpose, &i.subject, &r);
            // A bad proof ends this reservation, even across a restart.
            if i.issuance
                .as_ref()
                .is_some_and(|origin| !invitation::current(a, origin))
                || peer.require(&r.program).is_err()
                || !live_interface(state, &i.subject)
            {
                return Ok(Err(AGAIN.into()));
            }
            let (point, class, mut evidence) = match response.verify(challenge.clone(), now) {
                Ok(v) => v,
                Err(why) => return Ok(Err(why)),
            };
            evidence["program"] = json!(peer.program);
            let confirmer = if let Some(proof) = paired {
                if !root || i.purpose != Purpose::EnrollClient {
                    return Ok(Err(AGAIN.into()));
                }
                challenge.as_object_mut().ok_or(AGAIN)?.remove("clientId");
                challenge["purpose"] = json!(Purpose::EnrollConfirmer);
                let Ok((public_key, Class::HardwareClaimed, mut evidence)) =
                    proof.verify(challenge, now)
                else {
                    return Ok(Err(AGAIN.into()));
                };
                if public_key == point || state.trust.active()?.bound(&public_key) {
                    return Ok(Err(AGAIN.into()));
                }
                evidence["program"] = json!(peer.program);
                Some(JoinedKey { id: fresh(state)?, public_key, evidence })
            } else {
                None
            };
            let id = match r.client_id {
                Some(id) => id,
                None => fresh(state)?,
            };
            let join = fresh(state)?;
            let a = state.trust.active_mut()?;
            if a.bound(&point) {
                return Ok(Err("CNF-003: this public key is already bound".into()));
            }
            if i.purpose == Purpose::EnrollConfirmer {
                a.notices.push(json!({
                    "rule":"CLT-010", "action":"redeemed", "subject":i.subject,
                    "join":join, "time":timestamp(now)
                }));
            }
            a.notices.push(json!({"rule":"CLT-010","action":"verified","subject":i.subject,"time":timestamp(now)}));
            a.pending.insert(
                join.clone(),
                Join {
                    confirmer,
                    invitation: i.issuance,
                    readers: BTreeMap::new(),
                    subject: i.subject,
                    purpose: i.purpose,
                    expires: i.expires,
                    program: peer.program,
                    public_key: point,
                    id,
                    class,
                    evidence,
                    compared: false,
                },
            );
            Ok(Ok(json!({"join":join})))
        })?
    }

    pub fn compare(
        &mut self,
        root: &Principal,
        join: &str,
        comparison: Comparison,
        now: Time,
    ) -> Result<()> {
        self.update(|state| {
            root.recheck(state)?;
            let a = state.trust.active_mut()?;
            if root.interface != a.root {
                return Err(AGAIN.into());
            }
            let j = a.pending.get_mut(join).ok_or(AGAIN)?;
            if !comparison.matches(&j.public_key) || now >= instant(&j.expires)? {
                a.pending.remove(join);
                return Ok(Err(AGAIN.into()));
            }
            j.compared = true;
            Ok(Ok(()))
        })?
    }

    pub fn evidence(&self, who: &Principal, enrollment: &str) -> Result<Value> {
        let state = self.store.snapshot()?;
        who.recheck(&state)?;
        let a = state.trust.active()?;
        let denied = "CLT-012: enrollment evidence requires an active root client";
        let held = a
            .evidence
            .get(enrollment)
            .filter(|_| who.interface == a.root)
            .ok_or(denied)?;
        Ok(
            json!({"items":[{"current":false,"item":{"kind":"fact","where":"enrollment","proves":enrollment,
            "value":{"challenge":held["challenge"],"proof":held["proof"]}}}]}),
        )
    }
}

/// A retained response is checked at its original verification instant. It
/// cannot be used for a fresh join. Only spent challenges omit a live expiry
/// check. The caller still checks the pending join's own deadline at use.
pub(super) struct Binding<'a> {
    pub controller: &'a str,
    pub subject: &'a str,
    pub client: Option<&'a str>,
    pub program: Option<&'a [u8; 20]>,
    pub point: &'a str,
    pub class: Class,
}

impl Binding<'_> {
    pub fn check(&self, held: &Value) -> Result<()> {
        let invalid = "ACC-037: the retained proof does not match the enrolled device";
        let mut evidence = held.clone();
        let fields = evidence.as_object_mut().ok_or(invalid)?;
        let challenge = fields.remove("challenge").ok_or(invalid)?;
        let verified: Time = fields
            .remove("verifiedAt")
            .and_then(|v| v.as_str()?.parse().ok())
            .ok_or(invalid)?;
        let program = fields.remove("program").ok_or(invalid)?;
        let response: Possession = serde_json::from_value(evidence).map_err(|_| invalid)?;
        let expected = if self.client.is_some() {
            Purpose::EnrollClient
        } else {
            Purpose::EnrollConfirmer
        };
        if response.proof.controller != self.controller
            || response.proof.subject != self.subject
            || response.proof.purpose != expected
            || challenge.get("clientId").and_then(Value::as_str) != self.client
            || self.program.is_some_and(|p| json!(p) != program)
        {
            return Err(invalid.into());
        }
        let (point, class, _) = response.verify(challenge, verified).map_err(|_| invalid)?;
        if point != self.point || class != self.class {
            return Err(invalid.into());
        }
        Ok(())
    }
}

pub(super) fn check_devices(c: &Ceremony) -> Result<()> {
    for (device, client) in std::iter::once((&c.enrollment, None))
        .chain(c.admission.as_ref().map(|d| (d, Some(d.id.as_str()))))
    {
        Binding {
            controller: &c.controller,
            subject: &c.root,
            client,
            program: Some(&device.program),
            point: &device.public_key,
            class: device.class,
        }
        .check(&device.possession)?;
    }
    Ok(())
}
