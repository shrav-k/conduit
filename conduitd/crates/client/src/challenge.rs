//! A pending confirmation owns the exact final request.
//! Reviewing, answering and spending each consume the previous state.
use crate::{
    Client, Error, Reply, confirmer_key as signer,
    exchange::{Private, body},
    operation::{Call, Id, decode, object},
    transport::{Live, Response, Wire, encode},
};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

type Finish<T> = Box<dyn FnOnce(Wire, Response) -> Result<Reply<T>, Error> + Send>;
pub(crate) struct Plan<T> {
    pub client: Client,
    pub wire: Wire,
    pub valid: Live,
    pub finish: Finish<T>,
}

impl<T> Plan<T> {
    pub async fn execute(self) -> Result<Reply<T>, Error> {
        let (wire, reply) = self.client.send_checked(self.wire, self.valid).await?;
        (self.finish)(wire, reply)
    }
    pub async fn challenge(self, request: Wire) -> Result<Reply<Pending<T>>, Error> {
        let (wire, reply) = self
            .client
            .send_checked(request, self.valid.clone())
            .await?;
        reply.interpret(&wire, move |raw| Pending::capture(self, raw))
    }
}

impl Client {
    pub async fn challenge<T: 'static>(&self, call: Call<T>) -> Result<Reply<Pending<T>>, Error> {
        #[derive(Serialize)]
        struct Ask<'a> {
            operation: &'a str,
            route: &'a str,
            inputs: &'a RawValue,
        }
        let route = call.wire.route()?;
        let ask = Ask {
            operation: call.wire.path.trim_start_matches("/operations/"),
            route: &route,
            inputs: serde_json::from_slice(&call.wire.body).map_err(|_| {
                Error::input("IFC-070 malformed inputs. Prepare the operation again.")
            })?,
        };
        let mut request = Wire::private("challenge", body(&ask)?);
        for key in [
            "conduit-idempotency-key",
            "conduit-client-capabilities",
            "conduit-sign-in-login",
        ] {
            if let Some(v) = call.wire.headers.get(key) {
                request.headers.insert(key.into(), v.clone());
            }
        }
        Plan {
            client: self.clone(),
            wire: call.wire,
            valid: Arc::new(|| true),
            finish: Box::new(move |wire, reply| {
                reply.operation(&wire, call.operation, call.idempotency, call.decode)
            }),
        }
        .challenge(request)
        .await
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Issued<'a> {
    #[serde(borrow)]
    challenge: &'a RawValue,
    request_token: Private,
    match_number: Private,
}

pub struct Pending<T> {
    plan: Plan<T>,
    raw: Zeroizing<Vec<u8>>,
    terms: signer::Challenge,
    token: Private,
    number: Private,
}

impl<T> Pending<T> {
    fn capture(mut plan: Plan<T>, bytes: &[u8]) -> Option<Self> {
        if !object(bytes) {
            return None;
        }
        let issued: Issued = serde_json::from_slice(bytes).ok()?;
        let raw = Zeroizing::new(issued.challenge.get().as_bytes().to_vec());
        let terms: signer::Challenge = serde_json::from_slice(&raw).ok()?;
        if terms.requester != plan.client.selection().client
            || issued.request_token.expose().is_empty()
            || issued.number_invalid()
            || raw.len() > 32768
            || !object(&raw)
            || terms.prompt.trim().is_empty()
            || terms.prompt_ref.is_empty()
            || terms.challenge_id.is_empty()
            || terms.nonce.len() < 16
            || terms.act_hash.len() != 64
            || !terms
                .act_hash
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            || (terms.destroys_data || plan.wire.path == "/client/secret-write")
                && terms.required_key_class != signer::RequiredKeyClass::Hardware
        {
            return None;
        }
        let end = chrono::DateTime::parse_from_rfc3339(&terms.expires)
            .ok()?
            .timestamp_millis();
        let budget = end.checked_sub(Utc::now().timestamp_millis())?;
        let until = Instant::now().checked_add(Duration::from_millis(budget.try_into().ok()?))?;
        let valid = plan.valid;
        plan.valid = Arc::new(move || {
            valid() && Instant::now() < until && Utc::now().timestamp_millis() < end
        });
        if !(plan.valid)() {
            return None;
        }
        Some(Self {
            plan,
            raw,
            terms,
            token: issued.request_token,
            number: issued.match_number,
        })
    }

    pub fn match_number(&self) -> &str {
        self.number.expose()
    }
    pub fn requester(&self) -> &str {
        &self.terms.requester
    }
    pub fn challenge_id(&self) -> &str {
        &self.terms.challenge_id
    }

    /// Blocking signer step. The adapter keeps the complete display visible
    /// and invalidates current on cancellation or loss of the selected key.
    pub fn review(
        self,
        signer: &signer::Client,
        key_id: &Id,
        show: impl FnOnce(signer::Display<'_>) -> Option<signer::Decision>,
        current: &dyn Fn() -> bool,
    ) -> Result<Signed<T>, Error> {
        if !(self.plan.valid)() || !current() {
            return Err(Error::Stale);
        }
        // Store::active verifies the committed enrollment class (currently
        // hardware-claimed only) here and again at every signing check.
        let key = signer
            .enrolled(key_id.as_str())
            .map_err(Error::Confirmation)?;
        let selected = self.plan.client.selection();
        let identity = signer::Identity {
            controller: selected.controller.clone(),
            interface: selected.interface.clone(),
            client: selected.client.clone(),
        };
        let expected = signer::Pending {
            identity: &identity,
            challenge: &self.terms,
            key_id: key_id.as_str(),
            public_key: key.public_key(),
            resolved: None,
        };
        let proof = signer
            .confirm(&expected, &self.raw, show, &|| {
                current() && (self.plan.valid)()
            })
            .map_err(Error::Confirmation)?;
        let (fields, _, _) = proof.evidence();
        let approve = fields["decision"] == "approve";
        let request = body(fields);
        Ok(Signed {
            pending: self,
            approve,
            answer: request?,
        })
    }
}
impl Issued<'_> {
    fn number_invalid(&self) -> bool {
        self.match_number.expose().is_empty()
            || !self
                .match_number
                .expose()
                .bytes()
                .all(|b| b.is_ascii_digit())
    }
}
pub struct Signed<T> {
    pending: Pending<T>,
    approve: bool,
    answer: Zeroizing<Vec<u8>>,
}
pub enum Acknowledged<T> {
    Denied,
    Approved(Approved<T>),
}
pub struct Approved<T>(Plan<T>);
impl<T> Approved<T> {
    pub async fn send(self) -> Result<Reply<T>, Error> {
        self.0.execute().await
    }
}

impl<T> Signed<T> {
    pub async fn answer(self) -> Result<Reply<Acknowledged<T>>, Error> {
        #[derive(Serialize, Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Ack {
            acknowledged: bool,
        }
        let Pending {
            mut plan,
            terms,
            token,
            ..
        } = self.pending;
        let request = Wire::private("answer", self.answer);
        let (wire, reply) = plan
            .client
            .send_checked(request, plan.valid.clone())
            .await?;
        reply.interpret(&wire, move |raw| {
            if !decode::<Ack>(raw)?.acknowledged || !(plan.valid)() {
                return None;
            }
            if !self.approve {
                return Some(Acknowledged::Denied);
            }
            plan.wire.headers.insert(
                "conduit-challenge-id".into(),
                encode(&terms.challenge_id).ok()?,
            );
            plan.wire
                .headers
                .insert("conduit-request-token".into(), encode(token.expose()).ok()?);
            Some(Acknowledged::Approved(Approved(plan)))
        })
    }
}
