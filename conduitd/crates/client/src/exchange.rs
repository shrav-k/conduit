//! Private inbox, evidence, export and secret exchanges.
use crate::{
    Client, Error, Reply,
    challenge::{Pending, Plan},
    operation::{ActionKind, DelayState, Id, Name, Object, Time, decode, object, present, valid},
    transport::Wire,
};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};
use std::sync::Arc;
use zeroize::{Zeroize, Zeroizing};

/// Caller-owned private text. Borrow only for the authorized interaction.
pub struct Private(Zeroizing<String>);
impl Private {
    pub fn new(value: String) -> Self {
        Self(Zeroizing::new(value))
    }
    pub fn expose(&self) -> &str {
        &self.0
    }
}
impl<'de> Deserialize<'de> for Private {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        String::deserialize(d).map(Self::new)
    }
}

pub(crate) fn body(value: &impl Serialize) -> Result<Zeroizing<Vec<u8>>, Error> {
    // Serialize straight into a bounded, zeroizing buffer. Vec growth could
    // otherwise free a previous partial copy of a secret before drop.
    let mut bytes = Zeroizing::new(vec![0; crate::transport::LIMIT]);
    let mut writer = std::io::Cursor::new(bytes.as_mut_slice());
    serde_json::to_writer(&mut writer, value).map_err(|_| Error::input("IFC-068 private body encoding failed or exceeds 1 MiB. Check the request size and format."))?;
    let length = writer.position() as usize;
    bytes.truncate(length);
    Ok(bytes)
}

// Keep parsed private fields under an owner even across early returns.
pub(crate) struct Protected(pub Value);
impl Drop for Protected {
    fn drop(&mut self) {
        wipe(&mut self.0);
    }
}

pub(crate) fn wipe(value: &mut Value) {
    match value {
        Value::String(s) => s.zeroize(),
        Value::Array(a) => a.iter_mut().for_each(wipe),
        Value::Object(o) => o.values_mut().for_each(wipe),
        _ => (),
    }
}

fn private_plan<T: 'static>(
    client: &Client,
    exchange: &str,
    request: Zeroizing<Vec<u8>>,
    parse: fn(&[u8]) -> Option<T>,
) -> Plan<T> {
    Plan {
        client: client.clone(),
        wire: Wire::private(exchange, request),
        valid: Arc::new(|| true),
        finish: Box::new(move |wire, reply| reply.interpret(&wire, parse)),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Secret {
    pub value: Private,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Replacement {
    pub message: ActionKind,
    pub instances: Vec<Id>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Change<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    exchange: Option<&'a str>,
    secret_ref: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    value: Option<&'a str>,
}
impl Client {
    async fn secret<T: 'static>(
        &self,
        exchange: &str,
        name: Name,
        value: Option<&str>,
        parse: fn(&[u8]) -> Option<T>,
    ) -> Result<Reply<Pending<T>>, Error> {
        let mut input = Change {
            exchange: Some(exchange),
            secret_ref: json!({"kind":"Resource","name":name}),
            value,
        };
        let ask = Wire::private("challenge", body(&input)?);
        input.exchange = None;
        private_plan(self, exchange, body(&input)?, parse)
            .challenge(ask)
            .await
    }
    pub async fn secret_read(&self, name: Name) -> Result<Reply<Pending<Secret>>, Error> {
        self.secret("secret-read", name, None, |b| {
            if object(b) {
                serde_json::from_slice(b).ok()
            } else {
                None
            }
        })
        .await
    }
    pub async fn secret_write(
        &self,
        name: Name,
        value: Private,
    ) -> Result<Reply<Pending<Replacement>>, Error> {
        self.secret("secret-write", name, Some(value.expose()), decode)
            .await
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Inbox {
    pub actions: Vec<Id>,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Choice {
    pub operation: String,
    pub route: Name,
    pub allowed_answers: Vec<String>,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Review {
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub question: Option<ActionKind>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub requested_schema: Option<Object>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub url: Option<String>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub proposed_terms: Option<Object>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub effective_difference: Option<Object>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Detail {
    pub id: Id,
    pub kind: ActionKind,
    pub expiry: Time,
    pub state: DelayState,
    pub answers: Vec<Choice>,
    pub review: Review,
}

#[derive(Serialize, Deserialize, Clone, Copy)]
#[serde(rename_all = "lowercase")]
pub enum Scope {
    Filtered,
    Full,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Gap {
    pub source: String,
    pub ids: Vec<Id>,
    pub cause: ActionKind,
}
#[derive(Serialize, Deserialize)]
pub struct Record {
    pub specversion: String,
    pub source: String,
    pub id: Id,
    pub time: Time,
    #[serde(rename = "type")]
    pub kind: ActionKind,
    pub data: Object,
    #[serde(flatten)]
    pub attributes: Object,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Page {
    pub records: Vec<Record>,
    pub gaps: Vec<Gap>,
    pub complete: bool,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    next: Option<Id>,
}
pub struct Export {
    pub page: Page,
    scope: Scope,
    controller: String,
    interface: String,
}
impl Export {
    pub fn has_next(&self) -> bool {
        self.page.next.is_some()
    }
    pub async fn next(self, client: &Client) -> Result<Reply<Export>, Error> {
        if client.interface() != self.interface || client.selection().controller != self.controller
        {
            return Err(Error::input(
                "IFC-068 export belongs to a different installation or Interface. Select the original client.",
            ));
        }
        client
            .export_page(
                self.scope,
                Some(self.page.next.ok_or(Error::input(
                    "IFC-068 no next page. Stop paging this export.",
                ))?),
            )
            .await
    }
}

pub enum EvidenceFor {
    Action(Id),
    Enrollment(Id),
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Evidence {
    pub items: Vec<Item>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Item {
    pub current: bool,
    pub item: Fact,
    #[serde(default, deserialize_with = "present")]
    pub issuance_id: Option<Id>,
    #[serde(default, deserialize_with = "present")]
    pub verification_page: Option<Private>,
}
#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Code,
    Fingerprint,
    Attestation,
    Fact,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fact {
    pub kind: Kind,
    #[serde(rename = "where")]
    pub source: String,
    pub proves: String,
    value: Value,
}
impl Fact {
    pub fn value(&self) -> &Value {
        &self.value
    }
}
impl Drop for Fact {
    fn drop(&mut self) {
        wipe(&mut self.value)
    }
}

impl Client {
    async fn read<T>(
        &self,
        path: &str,
        args: Value,
        decode: impl FnOnce(&[u8]) -> Option<T>,
    ) -> Result<Reply<T>, Error> {
        let (wire, reply) = self.send_once(Wire::private(path, body(&args)?)).await?;
        reply.interpret(&wire, decode)
    }
    pub async fn inbox(&self) -> Result<Reply<Inbox>, Error> {
        self.read("inbox", json!({}), decode).await
    }
    pub async fn detail(&self, id: &Id) -> Result<Reply<Detail>, Error> {
        self.read("inbox", json!({"action":id}), |bytes| {
            let detail: Detail = decode(bytes)?;
            (detail.id == *id
                && detail
                    .answers
                    .iter()
                    .all(|a| valid("contract-name.v1", &a.operation))
                && detail
                    .review
                    .url
                    .as_ref()
                    .is_none_or(|s| url::Url::parse(s).is_ok()))
            .then_some(detail)
        })
        .await
    }
    pub async fn evidence(
        &self,
        subject: EvidenceFor,
        issuance: Option<Id>,
    ) -> Result<Reply<Evidence>, Error> {
        let mut args = match subject {
            EvidenceFor::Action(id) => json!({"action":id}),
            EvidenceFor::Enrollment(id) => json!({"enrollment":id}),
        };
        if let Some(ref id) = issuance {
            args["issuanceId"] = json!(id)
        }
        self.read("evidence", args, |bytes| {
            let parsed = Protected(crate::operation::strict(bytes)?);
            // Both the wrapper and the evidence item require named fields.
            for wrapper in parsed.0.get("items")?.as_array()? {
                if !crate::operation::EVIDENCE.is_valid(wrapper.get("item")?) {
                    return None;
                }
            }
            let value = Evidence::deserialize(&parsed.0).ok()?;
            for item in &value.items {
                if issuance.is_some() && item.issuance_id != issuance {
                    return None;
                }
                if item.item.kind == Kind::Code
                    && (item.issuance_id.is_none() || !item.item.value.is_string())
                {
                    return None;
                }
                if item.item.value.get("invitation").is_some() {
                    return None;
                }
            }
            Some(value)
        })
        .await
    }
    pub async fn export(&self, scope: Scope) -> Result<Reply<Export>, Error> {
        self.export_page(scope, None).await
    }
    async fn export_page(&self, scope: Scope, after: Option<Id>) -> Result<Reply<Export>, Error> {
        let mut args = json!({"scope":scope});
        if let Some(id) = after {
            args["after"] = json!(id)
        }
        self.read("export", args, |bytes| {
            let page: Page = decode(bytes)?;
            if page.complete && (page.next.is_some() || !page.gaps.is_empty())
                || page
                    .records
                    .iter()
                    .any(|r| r.specversion != "1.0" || r.source.is_empty())
            {
                return None;
            }
            Some(Export {
                page,
                scope,
                controller: self.selection().controller.clone(),
                interface: self.interface().to_owned(),
            })
        })
        .await
    }
}
