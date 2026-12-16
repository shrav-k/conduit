//! Only public admission metadata is kept here. A reference cannot be a path.
use crate::{
    confirmer_key::Store,
    request_key::{Credential, Selection, Unavailable},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use sha2::{Digest, Sha256};
use std::path::Path;

fn filename(reference: &str) -> String {
    format!("request-{:x}", Sha256::digest(reference.as_bytes()))
}

impl Credential {
    pub(crate) fn validate(&self) -> Result<(), Unavailable> {
        self.selection().tag()?;
        let point = B64
            .decode(self.public_key())
            .map_err(|_| Unavailable::Binding)?;
        if point.len() != 65 || point[0] != 4 || p256::PublicKey::from_sec1_bytes(&point).is_err() {
            return Err(Unavailable::Binding);
        }
        Ok(())
    }

    /// Publish once, without following links or replacing an earlier admission.
    pub fn save(&self, directory: &Path) -> Result<(), Unavailable> {
        self.validate()?;
        let root =
            crate::transport::private_directory(directory).map_err(|_| Unavailable::Protection)?;
        Store::publish_metadata(
            &root,
            directory,
            &filename(&self.selection().reference),
            self,
        )
        .map_err(|e| match e {
            crate::confirmer_key::Error::Exists => Unavailable::Exists,
            _ => Unavailable::Uncertain,
        })
    }

    pub fn load(directory: &Path, expected: &Selection) -> Result<Self, Unavailable> {
        expected.tag()?;
        let root =
            crate::transport::private_directory(directory).map_err(|_| Unavailable::Protection)?;
        let found: Self = Store::read_metadata(&root, directory, &filename(&expected.reference))
            .map_err(|e| match e {
                crate::confirmer_key::Error::Missing => Unavailable::Missing,
                _ => Unavailable::Protection,
            })?;
        if found.selection() != expected {
            return Err(Unavailable::Binding);
        }
        found.validate()?;
        Ok(found)
    }
}

use crate::{
    Error, Reply, confirmer_key as signer,
    exchange::{Private, body},
    operation::{Id, decode, present},
    transport::{Contact, nonce_chars},
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::sync::Arc;
use zeroize::Zeroizing;

#[derive(Serialize, PartialEq, Clone, Copy)]
#[serde(rename_all = "kebab-case")]
pub enum Purpose {
    EnrollClient,
    EnrollConfirmer,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct ReservationFields {
    pub controller: String,
    pub subject: String,
    pub purpose: String,
    pub kind: String,
    pub nonce: String,
    pub expires: String,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub client_id: Option<String>,
}
impl ReservationFields {
    pub(crate) fn deadline(&self) -> Option<i64> {
        let end = DateTime::parse_from_rfc3339(&self.expires).ok()?;
        (self.expires.len() <= 40
            && end.timestamp_subsec_nanos() < 1_000_000_000
            && end > Utc::now())
        .then(|| end.timestamp_millis())
    }
    pub(crate) fn enrollment(&self, public_key: &str) -> signer::Enrollment {
        signer::Enrollment {
            controller: self.controller.clone(),
            subject: self.subject.clone(),
            purpose: self.purpose.clone(),
            kind: self.kind.clone(),
            nonce: self.nonce.clone(),
            expires: self.expires.clone(),
            public_key: public_key.into(),
        }
    }
}

pub struct Reservation {
    endpoint: Arc<Contact>,
    fields: ReservationFields,
    purpose: Purpose,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Reference {
    join: Id,
}

/// Only a pending reference for comparison. Admission is a separate act.
pub struct Joined {
    pub join: Id,
    pub public_key: String,
    pub credential: Option<Credential>,
}

#[derive(Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Custody {
    Hardware,
    Software,
}

impl Reservation {
    pub async fn redeem(
        path: &Path,
        controller: Id,
        subject: Id,
        purpose: Purpose,
        invitation: Private,
    ) -> Result<Reply<Self>, Error> {
        if invitation.expose().is_empty() {
            return Err(Error::input(
                "CLT-010 empty invitation. Supply the invitation for this join.",
            ));
        }
        let endpoint = Arc::new(Contact::new(path, controller.as_str())?);
        #[derive(Serialize)]
        struct Redeem<'a> {
            invitation: &'a str,
            purpose: Purpose,
            subject: &'a Id,
            kind: &'static str,
        }
        let bytes = body(&Redeem {
            invitation: invitation.expose(),
            purpose,
            subject: &subject,
            kind: "device-p256",
        })?;
        drop(invitation);
        let (wire, response) = endpoint.post(bytes, None).await?;
        response
            .interpret(&wire, move |bytes| {
                let f: ReservationFields = decode(bytes)?;
                if f.controller != controller.as_str()
                    || f.subject != subject.as_str()
                    || f.kind != "device-p256"
                    || json!(purpose) != f.purpose
                    || f.client_id.is_some() != (purpose == Purpose::EnrollClient)
                    || f.client_id.as_ref().is_some_and(String::is_empty)
                    || !nonce_chars(&f.nonce)
                    || f.deadline().is_none()
                {
                    return None;
                }
                Some(Self {
                    fields: f,
                    endpoint,
                    purpose,
                })
            })
            .map_err(|_| Error::JoinUncertain)
    }

    pub fn client_id(&self) -> Option<&str> {
        self.fields.client_id.as_deref()
    }

    /// The reservation supplies the client ID. Only the local reference is caller-selected.
    pub async fn prove_client(self, reference: String) -> Result<Reply<Joined>, Error> {
        let selection = Selection {
            controller: self.fields.controller.clone(),
            interface: self.fields.subject.clone(),
            client: self.fields.client_id.clone().ok_or(Error::input(
                "CLT-010 no client ID reserved. Redeem a client invitation first.",
            ))?,
            reference,
        };
        let (reservation, credential, proof) = tokio::task::spawn_blocking(move || {
            let (credential, proof) =
                crate::request_key::reserve_key(selection, &self.fields, &|| {
                    self.endpoint.current()
                })?;
            Ok::<_, Unavailable>((self, credential, proof))
        })
        .await
        .map_err(|_| Error::JoinUncertain)?
        .map_err(Error::Proof)?;
        reservation
            .finish(proof, credential.public_key().to_owned(), Some(credential))
            .await
    }

    /// Blocking step for the pinned confirmer. Only a candidate for this subject may sign.
    pub fn prove_confirmer(
        self,
        signer: &signer::Client,
        pending: &str,
        custody: Option<Custody>,
        attestation: Option<Private>,
        current: &dyn Fn() -> bool,
    ) -> Result<ConfirmerProof, Error> {
        if self.purpose != Purpose::EnrollConfirmer
            || !self.endpoint.current()
            || self.fields.deadline().is_none()
        {
            return Err(Error::Stale);
        }
        if attestation
            .as_ref()
            .is_some_and(|s| s.expose().is_empty() || B64.decode(s.expose()).is_err())
        {
            return Err(Error::input(
                "CLT-010 invalid attestation. Supply nonempty unpadded base64url.",
            ));
        }
        let candidate = signer.pending(pending).map_err(Error::Confirmation)?;
        let enrollment = self.fields.enrollment(candidate.public_key());
        let proof = signer
            .possess(pending, &body(&enrollment)?, &enrollment, &|| {
                current() && self.endpoint.current()
            })
            .map_err(Error::Confirmation)?;
        let (fields, point, _) = proof.evidence();
        #[derive(Serialize)]
        struct Claim<'a> {
            proof: &'a serde_json::Value,
            #[serde(skip_serializing_if = "Option::is_none")]
            custody: Option<Custody>,
            #[serde(skip_serializing_if = "Option::is_none")]
            attestation: Option<&'a str>,
        }
        let request = body(&Claim {
            proof: fields,
            custody,
            attestation: attestation.as_ref().map(Private::expose),
        });
        Ok(ConfirmerProof(self, request?, point.to_owned()))
    }
    async fn finish(
        self,
        request: Zeroizing<Vec<u8>>,
        public_key: String,
        credential: Option<Credential>,
    ) -> Result<Reply<Joined>, Error> {
        let (wire, reply) = self
            .endpoint
            .post(request, Some(self.fields.deadline().ok_or(Error::Stale)?))
            .await?;
        reply.interpret(&wire, move |bytes| {
            Some(Joined {
                join: decode::<Reference>(bytes)?.join,
                public_key,
                credential,
            })
        })
    }
}
pub struct ConfirmerProof(Reservation, Zeroizing<Vec<u8>>, String);
impl ConfirmerProof {
    pub async fn submit(self) -> Result<Reply<Joined>, Error> {
        self.0.finish(self.1, self.2, None).await
    }
}
