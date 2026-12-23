//! IFC-064. The caller supplies a local route, never an HTTP path or control fields.
use crate::{
    Client, Error, Reply, request_key,
    transport::{LIMIT, Wire, encode},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use conduit_loader::{Syntax, formats, read_bytes};
use hyper::body::Bytes;
use jsonschema::Validator;
use serde::{Deserialize, Deserializer, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    num::NonZeroU64,
    str::FromStr,
    sync::{Arc, LazyLock, OnceLock},
};
use zeroize::Zeroizing;

static NAMES: LazyLock<Value> = LazyLock::new(|| {
    read_bytes(Syntax::Yaml, include_bytes!("../../../../spec/names.yaml")).expect("built-in names")
        [0]
    .to_json()
});

fn core(export: &str) -> String {
    format!(
        "{}#{export}",
        NAMES["corePackage"].as_str().expect("corePackage")
    )
}

// Use the loader's format and pattern semantics for the published scalar grammars.
static VALUES: LazyLock<BTreeMap<String, Validator>> = LazyLock::new(|| {
    read_bytes(
        Syntax::Yaml,
        include_bytes!("../../../../spec/schemas/values.yaml"),
    )
    .expect("built-in value schemas")
    .iter()
    .filter_map(|node| {
        let doc = node.to_json();
        let name = doc["metadata"]["name"].as_str()?;
        matches!(
            name,
            "name.v1"
                | "address.v1"
                | "contract-name.v1"
                | "qualified-reference.v1"
                | "version.v1"
                | "digest.v1"
                | "pointer.v1"
        )
        .then(|| {
            (
                name.to_owned(),
                validator(&doc["spec"]).expect("built-in scalar"),
            )
        })
    })
    .collect()
});

fn validator(schema: &Value) -> Result<Validator, Error> {
    formats::options().offline().build(schema).map_err(|_| {
        Error::input("IFC-064 invalid or unresolved schema. Supply a locally resolved JSON Schema.")
    })
}

pub(crate) fn valid(schema: &str, value: &str) -> bool {
    VALUES[schema].is_valid(&Value::String(value.into()))
}

fn nonempty(s: &str) -> bool {
    !s.is_empty()
}

macro_rules! scalar {
    ($name:ident, $check:expr) => {
        #[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(try_from = "String")]
        pub struct $name(String);
        impl $name {
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }
        impl TryFrom<String> for $name {
            type Error = Error;
            fn try_from(s: String) -> Result<Self, Error> {
                if ($check)(&s) {
                    Ok(Self(s))
                } else {
                    Err(Error::input(concat!(
                        "IFC-064 invalid ",
                        stringify!($name),
                        ". Check its required format."
                    )))
                }
            }
        }
        impl FromStr for $name {
            type Err = Error;
            fn from_str(s: &str) -> Result<Self, Error> {
                s.to_owned().try_into()
            }
        }
    };
}

scalar!(ActionKind, nonempty);
scalar!(Id, nonempty);
scalar!(InvocationId, nonempty);
scalar!(InterfaceId, nonempty);
scalar!(ConduitId, nonempty);
scalar!(TaskId, nonempty);
scalar!(Revision, nonempty);
scalar!(Name, |s: &str| valid("name.v1", s));
scalar!(Qualified, |s: &str| valid("qualified-reference.v1", s));
scalar!(Time, |s: &str| chrono::DateTime::parse_from_rfc3339(s)
    .is_ok());
scalar!(PublicPoint, |s: &str| s.len() == 87
    && B64.decode(s).is_ok_and(|b| b.len() == 65
        && b[0] == 4
        && p256::PublicKey::from_sec1_bytes(&b).is_ok()));

pub(crate) fn present<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

// An omitted member and an explicit null are different on this binding.
macro_rules! closed {
    ($name:ident { $($field:ident: $ty:ty),* $(; $($optional:ident: $opt:ty),+)? }) => {
        #[derive(Serialize, Deserialize)]
        #[serde(rename_all="camelCase",deny_unknown_fields)]
        pub struct $name {
            $(pub $field: $ty,)*
            $($(#[serde(default,skip_serializing_if="Option::is_none",deserialize_with="present")]
                pub $optional: Option<$opt>,)+)?
        }
    };
}

macro_rules! choices {
    ($name:ident { $($case:ident),+ }) => {
        #[derive(PartialEq, Eq, Serialize, Deserialize)]
        #[serde(rename_all="kebab-case")]
        pub enum $name { $($case),+ }
    }
}
choices!(DeviceKind { DeviceP256 });
choices!(State {
    Active,
    Frozen,
    Paused
});
choices!(KeyStatus {
    Active,
    Paused,
    Revoked
});
choices!(KeyClass {
    HardwareVerified,
    HardwareClaimed,
    Software
});
choices!(Reason {
    Routine,
    Loss,
    Compromise
});

#[derive(Serialize, Deserialize)]
pub enum InterfaceKind {
    Interface,
}

#[derive(Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum Interface {
    Name(Name),
    Named { kind: InterfaceKind, name: Name },
}
impl Interface {
    fn name(&self) -> &Name {
        match self {
            Self::Name(name) | Self::Named { name, .. } => name,
        }
    }
}
impl FromStr for Interface {
    type Err = Error;
    fn from_str(s: &str) -> Result<Self, Error> {
        Ok(Self::Name(s.parse()?))
    }
}

closed!(AdmitClient {
    interface: Interface,
    name: Name,
    device_kind: DeviceKind,
    public_key: PublicPoint,
    join: Id
});
closed!(RemoveClient { interface: Interface, name: Name, client_id: Id; revoke_key_id: Id });
closed!(ResolvedInterface {
    kind: InterfaceKind,
    name: Name,
    id: InterfaceId
});
closed!(Admission {
    id: Id,
    name: Name,
    interface: ResolvedInterface
});
closed!(Receipt { client: Admission });
closed!(FreezeClient {
    interface: Interface,
    client_id: Id
});
closed!(UnfreezeClient {
    interface: Interface,
    client_id: Id
});
closed!(ClientState {
    id: Id,
    state: State
});
closed!(SingleClient {
    clients: [ClientState; 1]
});
closed!(FreezeInterface {
    interface: Interface
});
closed!(ClientStates { clients: Vec<ClientState> });
closed!(ListClients {
    interface: Interface
});
closed!(ClientList { clients: Vec<ClientStatus> });

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ClientStatus {
    pub id: Id,
    pub name: Name,
    pub device_kind: DeviceKind,
    pub state: State,
    #[serde(deserialize_with = "Option::deserialize")]
    pub last_use: Option<Time>,
}

// Public inspection projections of PND-002 and PND-019. Codes and
// fingerprints have no representation here, even in an eligible answer.
#[derive(Serialize, Deserialize)]
pub enum ObjectKind {
    Interface,
    Agent,
    Resource,
    Pool,
    Fleet,
    Machine,
    Conduit,
}
closed!(Nested {
    object: Id,
    name: Name
});
closed!(Subject { kind: ObjectKind, name: Name, id: Id; nested: Nested });
choices!(DelayState {
    Pending,
    AwaitingEnrollment
});
choices!(AnswerState { AwaitingEnrollment });
choices!(EvidenceKind { Attestation, Fact });
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Evidence {
    pub kind: EvidenceKind,
    pub value: Value,
    #[serde(rename = "where")]
    pub source: String,
    pub proves: String,
}
closed!(Answer { value: String, at: Time; actor: Id, invocation: InvocationId });
closed!(PendingAction { id: Id, kind: String, subject: Vec<Subject>, evidence: Vec<Evidence>, expiry: Time;
    answer_state: AnswerState, answer: Answer });
closed!(DelayStatus { id: Id, kind: ActionKind, subject: Vec<Subject>, expiry: Time, state: DelayState });
#[derive(Serialize, Deserialize)]
#[serde(untagged)]
pub enum Pending {
    Action(PendingAction),
    Delay(DelayStatus),
}

pub(crate) fn projection<T: DeserializeOwned + Serialize>(value: &Value) -> Option<T> {
    let parsed = T::deserialize(value).ok()?;
    // Serde derives also permit positional arrays for nested structs.
    (serde_json::to_value(&parsed).ok()?.eq(value)).then_some(parsed)
}

fn valid_projection(operation: &str, result: &Value) -> bool {
    let view = if operation == core("inspect.v1") {
        // Only resolved declarations lack apiVersion. Registration writes the
        // same name twice, independently of the Conduit's local_name.
        if let Some(declared) = result.get("declared")
            && declared.get("apiVersion").is_none()
        {
            if declared["name"] != declared["metadata"]["name"] {
                return false;
            }
            // The inspection can also carry the assignment's opening outside
            // declared. Both must be requested openings (CON-039, ACC-044).
            if declared.get("assignment").is_some()
                && result
                    .get("provenance")
                    .is_some_and(|p| p.get("openedThrough").is_none())
            {
                return false;
            }
        }
        let Some(status) = result.get("status") else {
            return true;
        };
        if !status.is_object()
            || status
                .get("clients")
                .is_some_and(|v| projection::<Vec<ClientStatus>>(v).is_none())
            || status
                .get("confirmers")
                .is_some_and(|v| projection::<Vec<ConfirmerStatus>>(v).is_none())
            || status
                .get("steward")
                .is_some_and(|v| projection::<InterfaceId>(v).is_none())
        {
            return false;
        }
        status
    } else if operation == core("list.v1") {
        result
    } else {
        return true;
    };
    view.get("pending").is_none_or(|v| {
        projection::<Vec<Pending>>(v).is_some_and(|items| {
            items.iter().all(|item| match item {
                Pending::Action(a) => !a.subject.is_empty(),
                Pending::Delay(d) => !d.subject.is_empty(),
            })
        })
    })
}

closed!(ChangeSteward {
    interface: Interface,
    old_steward: Interface,
    new_steward: Interface
});
closed!(Steward {
    steward: InterfaceId
});
closed!(EnrollConfirmer { interface: Interface, name: Name, kind: DeviceKind, public_key: PublicPoint, join: Id; client_id: Id });
closed!(ConfirmerStatus {
    id: Id,
    name: Name,
    kind: DeviceKind,
    status: KeyStatus,
    class: KeyClass
});
closed!(Enrollment {
    interface: ResolvedInterface,
    confirmer: ConfirmerStatus
});
closed!(ListConfirmers {
    interface: Interface
});
closed!(ConfirmerList { confirmers: Vec<ConfirmerStatus>; reviews: Vec<Review> });
closed!(Review { key_id: Id, suspected_since: Time, paused_approvals: Vec<PausedApproval>,
    changes: Vec<Id>, closed_grants: Vec<ClosedGrant>, review_grants: Vec<GrantReview> });
closed!(PausedApproval {
    approval_id: Id,
    revision: Revision
});
closed!(GrantReview {
    id: Id,
    created_at: Time,
    approval_id: Id,
    revision: Revision,
    signed_at: Time
});
closed!(ClosedGrant {
    id: Id,
    created_at: Time,
    approval_id: Id,
    revision: Revision,
    signed_at: Time,
    enforcement_pending: bool
});
closed!(RevokeConfirmer { interface: Interface, key_id: Id, reason: Reason; suspected_since: Time });
closed!(Revocation {
    key_id: Id,
    revoked_at: Time
});
closed!(RenewCodes {});
closed!(TransferRoot { generation: Id, predecessor_clients: Vec<Id>, predecessor_keys: Vec<Id>,
    successor_client_joins: Vec<Id>, successor_key_joins: Vec<Id> });
closed!(Transfer {
    transfer_id: Id,
    generation: Id
});
closed!(ResumeApproval {
    approval_id: Id,
    revision: Revision
});
closed!(Approval { approval_id: Id });
closed!(Install { address: String, version: String, digest: String; fetch: String, confirm_client_ids: Vec<Id> });
closed!(Installation { diagnostics: Vec<Diagnostic>, destructive_operations: Vec<Qualified>; logins: Vec<Logins> });

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Logins {
    #[serde(rename = "type")]
    pub kind: Qualified,
    pub logins: Vec<Login>,
}

// Bundle the published contracts with the loader's own reference rules.
#[derive(Default)]
struct OperationSchemas {
    input: OnceLock<Arc<Validator>>,
    output: OnceLock<Arc<Validator>>,
    has_output: bool,
}
impl OperationSchemas {
    fn input(&self, export: &str) -> Arc<Validator> {
        self.input
            .get_or_init(|| Arc::new(schema(&format!("input.{export}"))))
            .clone()
    }
    fn output(&self, export: &str) -> Arc<Validator> {
        self.output
            .get_or_init(|| Arc::new(schema(&format!("output.{export}"))))
            .clone()
    }
}

struct Contracts {
    library: conduit_loader::Specification,
    operations: BTreeMap<String, OperationSchemas>,
    controller: BTreeSet<String>,
}

// LIF-013 returns the resolved object. A turn grant and its consumer have
// controller fields that an author cannot supply in document.v1.
fn inspection_declaration(docs: &[conduit_loader::Document]) -> Value {
    let objects = docs
        .iter()
        .map(|doc| &doc.root)
        .find(|root| {
            root.get("metadata")
                .and_then(|m| m.get("name"))
                .and_then(|n| n.as_str())
                == Some("object-document.v1")
        })
        .expect("object-document.v1")
        .to_json();
    let turn = &objects["spec"]["$defs"]["conduit"];
    let resolved = |schema: &str| json!({"$ref":core(schema),"type":"object","required":["id"]});
    let metadata = json!({"$ref":core("object-metadata.v1"),"required":["name"]});
    json!({"anyOf":[
        {"$ref":core("document.v1")},
        {
            "type":"object","additionalProperties":false,
            "required":["kind","name","metadata","from","consumer","target","assignment","local_name","protocol","operations"],
            "properties":{
                "kind":{"const":"Conduit"},
                "name":{"$ref":core("name.v1")},
                "metadata":metadata,
                "from":turn["dependentSchemas"]["assignment"]["properties"]["from"],
                "consumer":resolved("interface-reference.v1"),
                "target":resolved("agent-reference.v1"),
                "assignment":turn["properties"]["assignment"],
                "local_name":{"$ref":core("name.v1")},
                "protocol":{"const":"mcp"},
                "operations":{"const":["example.org/conduit/agent#turn.v1"]},
                "requirements":{"type":"null"},
                "provenance":{"$ref":core("provenance.v1"),"required":["openedThrough"]}
            }
        },
        {
            "type":"object","additionalProperties":false,
            "required":["kind","name","metadata","from","type","config"],
            "properties":{
                "kind":{"const":"Interface"},
                "name":{"$ref":core("name.v1")},
                "metadata":metadata,
                "from":resolved("interface-reference.v1"),
                "type":{"const":core("interface.v1")},
                "config":{"const":{}}
            }
        }
    ]})
}

static CONTRACTS: LazyLock<Contracts> = LazyLock::new(|| {
    use conduit_loader::{Document, Names, Specification};
    let names = Names::from_node(
        &read_bytes(Syntax::Yaml, include_bytes!("../../../../spec/names.yaml")).unwrap()[0],
    )
    .unwrap();
    let mut docs = Vec::new();
    for source in [
        include_bytes!("../../../../spec/schemas/contracts.yaml").as_slice(),
        include_bytes!("../../../../spec/schemas/document.yaml"),
        include_bytes!("../../../../spec/schemas/envelope.yaml"),
        include_bytes!("../../../../spec/schemas/manifest.yaml"),
        include_bytes!("../../../../spec/schemas/objects.yaml"),
        include_bytes!("../../../../spec/schemas/schema.yaml"),
        include_bytes!("../../../../spec/schemas/sectioned.yaml"),
        include_bytes!("../../../../spec/schemas/templates.yaml"),
        include_bytes!("../../../../spec/schemas/values.yaml"),
        include_bytes!("../../../../spec/core/references.yaml"),
        include_bytes!("../../../../spec/core/results.yaml"),
    ] {
        for (i, root) in read_bytes(Syntax::Yaml, source)
            .expect("core schemas")
            .into_iter()
            .enumerate()
        {
            docs.push(Document {
                file: "core".into(),
                index: i + 1,
                root,
            });
        }
    }
    let mut operations = BTreeMap::new();
    for op in read_bytes(
        Syntax::Yaml,
        include_bytes!("../../../../spec/core/operations.yaml"),
    )
    .expect("operations")
    {
        let op = op.to_json();
        let name = op["metadata"]["name"].as_str().unwrap();
        let spec = &op["spec"];
        for (direction, field) in [("input", "inputSchema"), ("output", "outputSchema")] {
            let mut contract = spec
                .get(field)
                .cloned()
                .unwrap_or_else(|| json!({"type":"object","maxProperties":0}));
            if direction == "output" {
                close_output(&mut contract);
                if name == "inspect.v1" {
                    contract["properties"]["declared"] = inspection_declaration(&docs);
                    // IFC-064 and CLT-005 supersede the temporary id/name-only items.
                    *contract
                        .pointer_mut("/properties/status/properties/clients/items")
                        .expect("inspect.v1 client items") =
                        json!({"$ref":core("client-status.v1")});
                }
            }
            let document = json!({"kind":"Schema","metadata":{"name":format!("{direction}.{name}")},"spec":contract});
            let root = read_bytes(Syntax::Json, &serde_json::to_vec(&document).unwrap())
                .unwrap()
                .remove(0);
            docs.push(Document {
                file: "operations".into(),
                index: docs.len() + 1,
                root,
            });
        }
        operations.insert(
            core(name),
            OperationSchemas {
                has_output: spec.get("outputSchema").is_some(),
                ..Default::default()
            },
        );
    }
    let manifest = read_bytes(
        Syntax::Yaml,
        include_bytes!("../../../../spec/core/conduit.yaml"),
    )
    .expect("core manifest")[0]
        .to_json();
    let mut controller: BTreeSet<String> =
        serde_json::from_value(manifest["implementations"]["controller"]["implements"].clone())
            .unwrap();
    controller.extend(TYPED_EXPORTS.iter().map(|s| core(s)));
    controller.extend([core("admit-machine.v1"), core("refuse-machine.v1")]);
    Contracts {
        library: Specification::from_documents(names, &docs).expect("bundled core contracts"),
        operations,
        controller,
    }
});

fn schema(name: &str) -> Validator {
    CONTRACTS
        .library
        .contract_validator(name)
        .expect("core contract")
}
static LOGIN: LazyLock<Validator> = LazyLock::new(|| schema("sign-in-login.v1"));
static DIAGNOSTIC: LazyLock<Validator> = LazyLock::new(|| schema("diagnostic.v1"));
static REFUSAL: LazyLock<Validator> = LazyLock::new(|| schema("refusal.v1"));
pub(crate) static EVIDENCE: LazyLock<Validator> = LazyLock::new(|| schema("evidence-item.v1"));

macro_rules! checked {
    ($name:ident, $schema:ident $(, $extra:expr)?) => {
        #[derive(Serialize, Deserialize)]
        #[serde(try_from = "Value")]
        pub struct $name(Value);
        impl TryFrom<Value> for $name {
            type Error = Error;
            fn try_from(value: Value) -> Result<Self, Error> {
                ($schema.is_valid(&value) $(&& ($extra)(&value))?)
                    .then_some(Self(value))
                    .ok_or(Error::input(concat!("IFC-064 invalid ",stringify!($name),". Check its schema.")))
            }
        }
        impl $name {
            pub fn value(&self) -> &Value {
                &self.0
            }
        }
    };
}
checked!(Login, LOGIN);
checked!(Diagnostic, DIAGNOSTIC, |v: &Value| v
    .pointer("/properties/refusal")
    .is_none_or(|r| REFUSAL.is_valid(r)));

pub struct RecoveryCode(Zeroizing<String>);
impl RecoveryCode {
    pub fn expose(&self) -> &str {
        &self.0
    }
}
impl<'de> Deserialize<'de> for RecoveryCode {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let value = Zeroizing::new(String::deserialize(d)?);
        if value.is_empty() {
            return Err(serde::de::Error::custom("CNF-007 empty code"));
        }
        Ok(Self(value))
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Renewal {
    pub generation: Id,
    #[serde(default, deserialize_with = "present")]
    pub codes: Option<Vec<RecoveryCode>>,
}

fn distinct<T: Ord>(items: &[T]) -> bool {
    items.iter().collect::<BTreeSet<_>>().len() == items.len()
}
fn renewal(body: &[u8]) -> Option<Renewal> {
    if !object(body) {
        return None;
    }
    let result: Renewal = serde_json::from_slice(body).ok()?;
    if let Some(codes) = &result.codes {
        let mut seen = BTreeSet::new();
        if codes.is_empty() || codes.iter().any(|c| !seen.insert(c.expose())) {
            return None;
        }
    }
    Some(result)
}

fn install_input(input: &Install) -> bool {
    valid("address.v1", &input.address)
        && valid("version.v1", &input.version)
        && valid("digest.v1", &input.digest)
        && input.fetch.as_ref().is_none_or(|s| {
            !s.chars().any(|c| c.is_whitespace() || c.is_control())
                && url::Url::parse(s)
                    .is_ok_and(|u| u.username().is_empty() && u.password().is_none())
                && !s.split_once("://").is_some_and(|(_, rest)| {
                    rest.split(['/', '?', '#'])
                        .next()
                        .unwrap_or_default()
                        .contains('@')
                })
        })
}

fn installation(body: &[u8]) -> Option<Installation> {
    let v: Installation = decode(body)?;
    (distinct(&v.destructive_operations) && v.logins.iter().flatten().all(|l| !l.logins.is_empty()))
        .then_some(v)
}

fn transfer(input: &TransferRoot) -> bool {
    distinct(&input.predecessor_clients)
        && [
            &input.predecessor_keys,
            &input.successor_client_joins,
            &input.successor_key_joins,
        ]
        .into_iter()
        .all(|ids| !ids.is_empty() && distinct(ids))
}

pub(crate) fn object(bytes: &[u8]) -> bool {
    bytes.len() <= LIMIT && bytes.iter().find(|b| !b.is_ascii_whitespace()) == Some(&b'{')
}

/// The loader rejects duplicate members at any depth before conversion to a map.
pub(crate) fn strict(bytes: &[u8]) -> Option<Value> {
    if !object(bytes) {
        return None;
    }
    let mut docs = read_bytes(Syntax::Json, bytes).ok()?;
    let [doc] = docs.as_mut_slice() else {
        return None;
    };
    // Move strings out of the strict parse tree. In particular, don't leave
    // another copy of an evidence value or a rejected extension in the tree.
    fn take(node: &mut conduit_loader::Node) -> Value {
        use conduit_loader::Value as Raw;
        match &mut node.value {
            Raw::String(s) => Value::String(std::mem::take(s)),
            Raw::Array(items) => Value::Array(items.iter_mut().map(take).collect()),
            Raw::Object(map) => Value::Object(
                map.iter_mut()
                    .map(|(k, v)| (std::mem::take(k), take(v)))
                    .collect(),
            ),
            _ => node.to_json(),
        }
    }
    Some(take(doc))
}

fn normalized(key: &str) -> String {
    key.to_ascii_lowercase().replace(['-', '_'], "")
}

// IFC-065 reserves transport metadata at the boundary. Package members
// and authored names below it are governed by their own schemas.
fn public_object(v: &Value, rejection_reason: bool) -> bool {
    v.as_object().is_some_and(|m| {
        !m.keys().any(|key| {
            // PRP-007's reason is application data on a rejection and its status.
            if rejection_reason && key == "reason" {
                return false;
            }
            let lower = key.to_ascii_lowercase();
            lower == "_meta"
                || lower.starts_with(NAMES["metaPrefix"].as_str().expect("metaPrefix"))
                || lower.starts_with("conduit-")
                || lower.starts_with("conduit_")
                || matches!(
                    normalized(key).as_str(),
                    "caller"
                        | "filters"
                        | "reason"
                        | "outcome"
                        | "correlation"
                        | "idempotencykey"
                        | "restriction"
                        | "challengeid"
                        | "requesttoken"
                        | "clientcapabilities"
                        | "route"
                )
        })
    }) && no_private_evidence(v)
}

fn no_private_evidence(v: &Value) -> bool {
    match v {
        Value::Array(a) => a.iter().all(no_private_evidence),
        Value::Object(m) => {
            !(matches!(
                m.get("kind").and_then(Value::as_str),
                Some("code" | "fingerprint")
            ) && m.contains_key("value"))
                && m.values().all(no_private_evidence)
        }
        _ => true,
    }
}

pub(crate) fn ordinary(v: &Value) -> bool {
    public_object(v, false) && safe_fields(v, Fields::Ordinary)
}

fn public_result(operation: &str, v: &Value) -> bool {
    let rejection = v["state"] == "rejected" && operation == core("propose-creation.v1");
    if !public_object(v, rejection) {
        return false;
    }
    if !CONTRACTS.controller.contains(operation) {
        return true;
    }
    let fields = if operation == core("inspect.v1") {
        Fields::Inspection
    } else if operation == core("approve-creation.v1") {
        Fields::Review
    } else {
        Fields::Ordinary
    };
    safe_fields(v, fields)
}

#[derive(Clone, Copy)]
enum Fields {
    Ordinary,
    Inspection,
    Review,
    Difference,
}

// The bundled schema leaves each review row open. Only the six fields
// emitted for a proposed Interface can accompany public invitation terms.
fn interface_terms(v: &Value) -> bool {
    closed!(InterfaceTerms {
        local: Id,
        lifetime: String,
        steward: Id,
        commitment: Id,
        installation: Id,
        invitation: Value
    });
    projection::<InterfaceTerms>(v).is_some_and(|row| {
        matches!(row.lifetime.as_str(), "shared" | "fleet-scoped")
            && invitation_terms(&row.invitation)
    })
}

// PRP-006 exposes the request for an invitation, never the redeemable material.
fn invitation_terms(v: &Value) -> bool {
    v["purpose"] == "client"
        && projection::<Time>(&v["expiry"]).is_some()
        && v.get("peer")
            .is_none_or(|peer| projection::<Id>(peer).is_some())
        && v.as_object().is_some_and(|m| {
            m.keys()
                .all(|k| matches!(k.as_str(), "purpose" | "expiry" | "peer"))
        })
}

// Only controller results and private exchanges have reserved delivery
// fields. The inspected declaration has already passed its own closed schema.
fn safe_fields(v: &Value, fields: Fields) -> bool {
    match v {
        Value::Array(values) => values.iter().all(|child| safe_fields(child, fields)),
        Value::Object(m) => m.iter().all(|(k, child)| {
            match (fields, k.as_str()) {
                (Fields::Inspection, "declared") => return true,
                (Fields::Review, "effectiveDifference") => {
                    return safe_fields(child, Fields::Difference);
                }
                (Fields::Difference, "interfaces") => {
                    return child
                        .as_array()
                        .is_some_and(|rows| rows.iter().all(interface_terms));
                }
                _ => {}
            }
            let lower = k.to_ascii_lowercase();
            !matches!(
                normalized(k).as_str(),
                "requesttoken"
                    | "requeststate"
                    | "matchnumber"
                    | "codes"
                    | "recoverycode"
                    | "recoverycodes"
                    | "usercode"
                    | "devicecode"
                    | "invitation"
                    | "secret"
                    | "secretvalue"
                    | "signinreturn"
                    | "privatekey"
                    | "signature"
                    | "proof"
                    | "token"
            ) && (lower != "authorization" || LOGIN.is_valid(v))
                && lower != "_meta"
                && !lower.starts_with(NAMES["metaPrefix"].as_str().expect("metaPrefix"))
                && !lower.starts_with("conduit-")
                && !lower.starts_with("conduit_")
                && safe_fields(child, Fields::Ordinary)
        }),
        _ => true,
    }
}

pub(crate) fn decode<T: DeserializeOwned + Serialize>(body: &[u8]) -> Option<T> {
    let json = crate::exchange::Protected(strict(body)?);
    if !ordinary(&json.0) {
        return None;
    }
    projection(&json.0)
}

pub(crate) type Decoder<T> = Arc<dyn Fn(&[u8]) -> Option<T> + Send + Sync>;

/// A prepared operation is consumed by one send. Save its opaque references first.
pub struct Call<T> {
    pub(crate) wire: Wire,
    pub(crate) operation: String,
    pub(crate) idempotency: Option<String>,
    pub(crate) decode: Decoder<T>,
}

#[cfg(feature = "test-hooks")]
impl Call<Value> {
    /// Exercise the prepared decoder against a test controller's success body.
    pub fn decode_for_test(&self, body: &[u8]) -> Option<Value> {
        (self.decode)(body)
    }
}

impl<T> Call<T> {
    fn prepare(
        operation: String,
        route: &str,
        body: Bytes,
        decode: Decoder<T>,
    ) -> Result<Self, Error> {
        let (_, export) = operation.split_once('#').ok_or(Error::input(
            "IFC-064 missing qualified export. Supply a package and major version.",
        ))?;
        if !valid("name.v1", route) {
            return Err(Error::input(
                "IFC-065 invalid route. Supply a local Conduit name.",
            ));
        }
        if body.len() > LIMIT {
            return Err(Error::input(
                "IFC-064 request body exceeds 1 MiB. Reduce the arguments.",
            ));
        }
        let mut correlation = [0u8; 16];
        getrandom::fill(&mut correlation).map_err(|_| {
            Error::input(
                "IFC-080 correlation randomness unavailable. Restore the system random source.",
            )
        })?;
        let wire = Wire {
            path: format!("/operations/{export}"),
            read_only: false,
            headers: BTreeMap::from([("conduit-route".into(), encode(route)?)]),
            body,
            correlation: Some(B64.encode(correlation)),
        };
        Ok(Self {
            wire,
            operation,
            idempotency: None,
            decode,
        })
    }

    pub fn operation(&self) -> &str {
        &self.operation
    }
    /// Save this random 128-bit reference before sending. Use `correlate` to supply your own.
    pub fn correlation(&self) -> Option<&str> {
        self.wire.correlation.as_deref()
    }
    pub fn idempotency_key(&self) -> Option<&str> {
        self.idempotency.as_deref()
    }

    pub fn correlate(mut self, value: &str) -> Result<Self, Error> {
        if value.is_empty() {
            return Err(Error::input(
                "IFC-065 empty correlation. Supply a nonempty reference.",
            ));
        }
        self.wire.correlation = Some(value.to_owned());
        Ok(self)
    }
    pub fn idempotent(mut self, value: &str) -> Result<Self, Error> {
        if self.idempotency.is_some() {
            return Err(Error::input(
                "IFC-023 duplicate idempotency key. Set it once.",
            ));
        }
        self.wire
            .headers
            .insert("conduit-idempotency-key".into(), encode(value)?);
        self.idempotency = Some(value.to_owned());
        Ok(self)
    }
    /// Select a declared login. The selection travels on challenge and final request.
    pub fn with_login(mut self, name: Name) -> Result<Self, Error> {
        if self.operation != core("sign-in.v1")
            || self.wire.headers.contains_key("conduit-sign-in-login")
        {
            return Err(Error::input(
                "IFC-049 login selection requires sign-in.v1 and may be given only once.",
            ));
        }
        let selection = request_key::login(&name);
        self.wire
            .headers
            .insert("conduit-sign-in-login".into(), selection);
        Ok(self.with_url_elicitation())
    }

    /// Declare IFC-049 support only when the caller can handle the private URL step.
    pub fn with_url_elicitation(mut self) -> Self {
        self.wire.headers.insert(
            "conduit-client-capabilities".into(),
            request_key::capabilities(),
        );
        self
    }
}

impl Client {
    pub async fn call<T>(&self, call: Call<T>) -> Result<Reply<T>, Error> {
        let (wire, response) = self.send_once(call.wire).await?;
        response.operation(&wire, call.operation, call.idempotency, call.decode)
    }
}

macro_rules! operations {
    ($($input:ident, $export:literal => $output:ident, $decode:ident $(, $validate:expr)? $(=> $matches:expr)?;)+) => {
        pub const TYPED_EXPORTS: &[&str] = &[$($export),+];

        // A lookup can recover a public result from any typed operation.
        // Apply the same closed decoder after excluding private fields.
        fn valid_replay(operation: &str, value: &Value) -> bool {
            let Some((package, export)) = operation.split_once('#') else { return false };
            if controller_only(export) {return false;}
            if package != NAMES["corePackage"] { return true; }
            match export {
                $($export => {
                    let read: fn(&[u8]) -> Option<$output> = $decode;
                    serde_json::to_vec(value).is_ok_and(|bytes| read(&bytes).is_some())
                },)+
                _ => {
                    let declared = match CONTRACTS.operations.get(operation) {
                        None => true,
                        Some(pair) => pair.has_output && pair.output(export).is_valid(value),
                    };
                    declared && valid_projection(operation, value)
                },
            }
        }
        $(impl $input {
            pub fn prepare(self, route: &str) -> Result<Call<$output>,Error> {
                $(if !($validate)(&self) { return Err(Error::input(concat!("IFC-064 invalid ",$export," input. Check its required fields and constraints."))); })?
                let body = serde_json::to_vec(&self).map_err(|_| Error::input("IFC-064 request encoding failed. Check the operation input."))?;
                // The target may differ from the acting Interface. Only compare
                // identifiers present on both sides of this particular operation.
                Call::prepare(core($export),route,body.into(),Arc::new(move |bytes| {
                    let result: $output = $decode(bytes)?;
                    $(if !($matches)(&self, &result) {return None;})?
                    Some(result)
                }))
            }
        })+
    };
}
operations! {
    AdmitClient, "admit-client.v1" => Receipt, decode
        => |a: &AdmitClient, r: &Receipt| r.client.name == a.name && &r.client.interface.name == a.interface.name();
    RemoveClient, "remove-client.v1" => Receipt, decode
        => |a: &RemoveClient, r: &Receipt| r.client.id == a.client_id &&
            r.client.name == a.name && &r.client.interface.name == a.interface.name();
    FreezeClient, "freeze-client.v1" => SingleClient, decode
        => |a: &FreezeClient, r: &SingleClient| r.clients[0].id == a.client_id;
    UnfreezeClient, "unfreeze-client.v1" => SingleClient, decode
        => |a: &UnfreezeClient, r: &SingleClient| r.clients[0].id == a.client_id;
    FreezeInterface, "freeze-interface.v1" => ClientStates, decode;
    ListClients, "list-clients.v1" => ClientList, decode;
    ChangeSteward, "change-steward.v1" => Steward, decode;
    EnrollConfirmer, "enroll-confirmer.v1" => Enrollment, decode
        => |a: &EnrollConfirmer, r: &Enrollment| r.confirmer.name == a.name && &r.interface.name == a.interface.name();
    ListConfirmers, "list-confirmers.v1" => ConfirmerList, decode;
    RevokeConfirmer, "revoke-confirmer.v1" => Revocation, decode, |r: &RevokeConfirmer|
        r.reason==Reason::Compromise || r.suspected_since.is_none()
        => |a: &RevokeConfirmer, r: &Revocation| r.key_id == a.key_id;
    RenewCodes, "renew-codes.v1" => Renewal, renewal;
    TransferRoot, "transfer-root.v1" => Transfer, decode, transfer;
    ResumeApproval, "resume-approval.v1" => Approval, decode;
    Install, "install.v1" => Installation, installation, install_input;
}

// The HTTP path contains the export alone, regardless of the qualified prefix.
fn controller_only(export: &str) -> bool {
    matches!(export, "get-secret.v1" | "set-secret.v1")
}

fn close_output(output: &mut Value) {
    if let Some(schema) = output.as_object_mut()
        && !schema.contains_key("const")
        && !schema.contains_key("enum")
    {
        schema
            .entry("unevaluatedProperties")
            .or_insert(Value::Bool(false));
    }
}

/// A versioned export with resolved schemas. Resolution is entirely local.
pub struct Descriptor {
    operation: String,
    input: Vec<Arc<Validator>>,
    output: Vec<Arc<Validator>>,
}

impl Descriptor {
    /// Use the bundled contracts for an export such as `register.v1`.
    /// IFC-064 operations with dedicated Rust types use their typed constructors.
    pub fn core(export: &str) -> Result<Self, Error> {
        let operation = core(export);
        if !CONTRACTS.operations.contains_key(&operation) {
            return Err(Error::input(
                "IFC-064 unknown core export. Check its name and major version.",
            ));
        }
        Self::resolved(&operation)
    }

    /// Supply a package's resolved contracts. The result defaults to
    /// `unevaluatedProperties: false` at the top level. Explicitly declare
    /// additional properties if the package returns an open object.
    /// Bundled core contracts still apply when the label names a core operation.
    ///
    /// HTTP carries only the export. A package label on a management route
    /// cannot establish the effective operation or provide typed receipt checks.
    /// Use the dedicated request types for management and check
    /// `LookupResult.authority.operation` for the verified operation.
    pub fn new(operation: &str, input: &Value, output: &Value) -> Result<Self, Error> {
        let mut descriptor = Self::resolved(operation)?;
        let mut output = output.clone();
        close_output(&mut output);
        descriptor.input.push(Arc::new(validator(input)?));
        descriptor.output.push(Arc::new(validator(&output)?));
        Ok(descriptor)
    }

    fn resolved(operation: &str) -> Result<Self, Error> {
        let (_, export) = operation.split_once('#').ok_or(Error::input(
            "IFC-064 missing package qualifier. Supply address#export.v1.",
        ))?;
        if !valid("qualified-reference.v1", operation)
            || !valid("contract-name.v1", export)
            || operation.contains(['\r', '\n'])
        {
            return Err(Error::input(
                "IFC-064 invalid qualified export. Check the package, name and major version.",
            ));
        }
        if controller_only(export)
            || export == "renew-codes.v1"
            || operation == core(export) && TYPED_EXPORTS.contains(&export)
        {
            return Err(Error::input(
                "IFC-064 reserved export. Use its typed operation or private exchange.",
            ));
        }
        let mut input = vec![];
        let mut output = vec![];
        if let Some(pair) = CONTRACTS.operations.get(operation) {
            input.push(pair.input(export));
            output.push(pair.output(export));
        }
        Ok(Self {
            operation: operation.into(),
            input,
            output,
        })
    }

    pub fn prepare(&self, route: &str, arguments: &[u8]) -> Result<Call<Value>, Error> {
        if arguments.len() > LIMIT {
            return Err(Error::input(
                "IFC-064 request body exceeds 1 MiB. Reduce the arguments.",
            ));
        }
        let parsed = crate::exchange::Protected(strict(arguments).ok_or(Error::input(
            "IFC-065 invalid JSON object. Check depth, numbers and duplicate members.",
        ))?);
        let args = &parsed.0;
        let fields = args.as_object().ok_or(Error::input(
            "IFC-064 expected an argument object. Supply a JSON object.",
        ))?;
        let rejection = args["action"] == "reject" && self.operation == core("approve-creation.v1");
        if !public_object(args, rejection)
            || fields.keys().any(|key| {
                let k = normalized(key);
                matches!(
                    k.as_str(),
                    "conduitclient"
                        | "conduitinterface"
                        | "conduitroute"
                        | "conduitreason"
                        | "conduitoutcome"
                        | "conduitinvocation"
                        | "conduitcorrelation"
                        | "conduitidempotencykey"
                        | "conduitcaller"
                        | "conduitfilters"
                ) || k == "invocation"
                    && (key != "invocation" || self.operation != core("reconcile.v1"))
            })
        {
            return Err(Error::input(
                "IFC-065 reserved metadata or private evidence. Remove it from the arguments.",
            ));
        }
        for schema in &self.input {
            if let Some(first) = schema.iter_errors(args).next() {
                return Err(Error::Input {
                    check: "IFC-064 arguments violate the input schema. Correct the indicated field.",
                    path: Some(first.instance_path().as_str().to_owned()),
                });
            }
        }

        let output = self.output.clone();
        let operation = self.operation.clone();
        let result = move |bytes: &[u8]| {
            let mut parsed = crate::exchange::Protected(strict(bytes)?);
            let v = &parsed.0;
            (output.iter().all(|s| s.is_valid(v))
                && public_result(&operation, v)
                && valid_projection(&operation, v))
            .then(|| parsed.0.take())
        };
        Call::prepare(
            self.operation.clone(),
            route,
            Bytes::from_owner(Zeroizing::new(arguments.to_vec())),
            Arc::new(result),
        )
    }
}

pub enum Lookup {
    Correlation(String),
    Idempotency { target: Id, idempotency_key: String },
}

closed!(Authority {
    interface: InterfaceId,
    target: Id,
    conduit: ConduitId,
    operation: Qualified
});
choices!(Outcome {
    Succeeded,
    Failed,
    Unknown
});
pub type Object = serde_json::Map<String, Value>;
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields, bound(deserialize = "T: Deserialize<'de>"))]
pub struct Completion<T = Object> {
    pub outcome: Outcome,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub outputs: Option<T>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub content: Option<Vec<Object>>,
}
closed!(LookupResult { invocation: InvocationId, attempt: NonZeroU64, authority: Authority; task_id: TaskId, result: Completion });

// IFC-080 and OPS-009 retain structured outputs and plain MCP content
// independently. A task reply alone carries no operation declaration.
impl Completion {
    pub(crate) fn valid(&self, operation: Option<&str>) -> bool {
        if self.outcome != Outcome::Succeeded {
            return self.outputs.is_none() && self.content.is_none();
        }
        if let Some(outputs) = &self.outputs {
            let v = Value::Object(outputs.clone());
            if !operation.map_or_else(
                || ordinary(&v),
                |op| valid_replay(op, &v) && public_result(op, &v),
            ) {
                return false;
            }
        }
        self.content.as_ref().is_none_or(|blocks| {
            !operation.is_some_and(|op| CONTRACTS.controller.contains(op))
                && blocks.iter().all(content_block)
        })
    }
}

fn content_block(block: &Object) -> bool {
    use base64::engine::general_purpose::STANDARD;
    let v = Value::Object(block.clone());
    // The model validates the tagged alternatives and their required fields.
    // Check encoded data, URI and annotation constraints it represents as scalars.
    if !ordinary(&v)
        || rmcp::model::ContentBlock::deserialize(&v).is_err()
        || v.get("annotations").is_some_and(|a| !a.is_object())
        || v.pointer("/annotations/priority")
            .is_some_and(|p| p.as_f64().is_none_or(|n| !(0.0..=1.0).contains(&n)))
        || v.pointer("/annotations/lastModified").is_some_and(|t| {
            t.as_str()
                .is_none_or(|s| chrono::DateTime::parse_from_rfc3339(s).is_err())
        })
    {
        return false;
    }
    let encoded = |data: &Value| data.as_str().is_some_and(|s| STANDARD.decode(s).is_ok());
    let uri = |resource: &Value| {
        resource["uri"]
            .as_str()
            .is_some_and(|s| url::Url::parse(s).is_ok())
    };
    match v["type"].as_str() {
        Some("text") => v["text"].is_string(),
        Some("audio" | "image") => {
            encoded(&v["data"]) && v["mimeType"].as_str().is_some_and(nonempty)
        }
        Some("resource_link") => uri(&v),
        Some("resource") => {
            let r = &v["resource"];
            r.is_object()
                && uri(r)
                && match (r.get("text"), r.get("blob")) {
                    (Some(text), None) => text.is_string(),
                    (None, Some(blob)) => encoded(blob),
                    _ => false,
                }
        }
        _ => false,
    }
}

impl Lookup {
    fn wire(&self) -> Result<Wire, Error> {
        let value = match self {
            Self::Correlation(id) if !id.is_empty() => json!({"correlation":id}),
            Self::Idempotency {
                target,
                idempotency_key,
            } if !idempotency_key.is_empty() => {
                json!({"target":target,"idempotencyKey":idempotency_key})
            }
            _ => {
                return Err(Error::input(
                    "IFC-080 empty lookup reference. Supply the saved correlation or idempotency key.",
                ));
            }
        };
        Ok(Wire::private("lookup", crate::exchange::body(&value)?))
    }

    fn result(&self, interface: &str, body: &[u8]) -> Option<LookupResult> {
        // The closed envelope identifies the operation that governs outputs.
        let parsed = crate::exchange::Protected(strict(body)?);
        let result: LookupResult = projection(&parsed.0)?;
        if result.authority.interface.as_str() != interface
            || matches!(self,Self::Idempotency{target,..} if target!=&result.authority.target)
        {
            return None;
        }
        let op = result.authority.operation.as_str();
        let (_, export) = op.split_once('#')?;
        if controller_only(export)
            || !valid("contract-name.v1", export)
            || result
                .result
                .as_ref()
                .is_some_and(|end| !end.valid(Some(op)))
        {
            return None;
        }
        Some(result)
    }
}

impl Client {
    /// IFC-080 continuation read. A failed or inconclusive read grants no permission to retry.
    pub async fn lookup(&self, lookup: Lookup) -> Result<Reply<LookupResult>, Error> {
        let (wire, response) = self.send_once(lookup.wire()?).await?;
        response.interpret(&wire, |body| lookup.result(self.interface(), body))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::request_key::tests::synthetic;

    fn check<T>(call: Call<T>, export: &str, input: &Value, mut output: Value) {
        assert_eq!(call.operation(), core(export));
        assert_eq!(call.wire.path, format!("/operations/{export}"));
        assert_eq!(
            call.wire.headers["conduit-route"],
            encode("management").unwrap()
        );
        assert!(strict(&call.wire.body).as_ref() == Some(input));
        let accepts = |v: &Value| (call.decode)(&serde_json::to_vec(v).unwrap()).is_some();
        assert!(accepts(&output), "{export} direct");
        // IFC-080 omits outputs when the operation declares none.
        let mut result = json!({"outcome":"succeeded"});
        if CONTRACTS.operations[call.operation()].has_output {
            assert_ne!(output, json!({}), "{export}");
            let schema = CONTRACTS
                .library
                .contract(&format!("output.{export}"))
                .unwrap();
            // Object and Instance inspections have distinct required members.
            let required = if export == "inspect.v1" && input.get("object").is_some() {
                schema["oneOf"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find_map(|branch| branch["required"].as_array())
            } else {
                schema["required"].as_array()
            }
            .unwrap_or_else(|| panic!("{export} lacks required output members"));
            assert!(!required.is_empty(), "{export} needs a missing-member case");
            for member in required {
                let member = member.as_str().unwrap();
                let mut missing = output.clone();
                assert!(missing.as_object_mut().unwrap().remove(member).is_some());
                assert!(!accepts(&missing), "{export} missing {member}");
                assert!(
                    !retained(
                        call.operation(),
                        json!({"outcome":"succeeded","outputs":missing})
                    ),
                    "{export} missing {member} on lookup"
                );
            }
            result["outputs"] = output.clone();
        }
        assert!(retained(call.operation(), result), "{export} lookup");
        output["extra"] = json!(true);
        assert!(!accepts(&output), "{export} extra field");
        assert!(
            !retained(
                call.operation(),
                json!({"outcome":"succeeded","outputs":output})
            ),
            "{export} extra field on lookup"
        );
    }

    fn check_descriptor(export: &str, args: Value, output: Value) {
        let call = Descriptor::core(export)
            .unwrap()
            .prepare("management", &serde_json::to_vec(&args).unwrap())
            .unwrap_or_else(|e| panic!("{export} {e}"));
        assert!((call.decode)(br#"{"extra":true}"#).is_none());
        check(call, export, &args, output);
    }

    #[test]
    fn typed_inventory() {
        let mut tested = BTreeSet::new();
        macro_rules! row {
            ($input:ident,$name:literal,$args:expr,$output:expr) => {{
                let args = $args;
                let call = serde_json::from_value::<$input>(args.clone())
                    .unwrap()
                    .prepare("management")
                    .unwrap();
                check(call, $name, &args, $output);
                assert!(tested.insert($name));
            }};
        }
        let point = synthetic().public_key().to_owned();
        let named = json!({"kind":"Interface","name":"viewer"});
        let resolved = json!({"kind":"Interface","name":"viewer","id":"actor"});
        let receipt = json!({"client":{"interface":resolved,"name":"test","id":"client"}});
        let actor = json!({"interface":"viewer"});
        let client = json!({"interface":"viewer","clientId":"client"});
        let confirmer = json!({"id":"key","name":"test","kind":"device-p256","status":"active","class":"software"});
        let time = "2026-01-01T00:00:00Z";
        let grant = json!({"id":"grant","createdAt":time,"approvalId":"approval","revision":"one","signedAt":time});
        let mut closed = grant.clone();
        closed["enforcementPending"] = json!(false);
        row!(
            AdmitClient,
            "admit-client.v1",
            json!({"interface":named,"name":"test","deviceKind":"device-p256","publicKey":point,"join":"ref"}),
            receipt.clone()
        );
        row!(
            RemoveClient,
            "remove-client.v1",
            json!({"interface":"viewer","name":"test","clientId":"client","revokeKeyId":"key"}),
            receipt
        );
        row!(
            FreezeClient,
            "freeze-client.v1",
            client.clone(),
            json!({"clients":[{"id":"client","state":"frozen"}]})
        );
        row!(
            UnfreezeClient,
            "unfreeze-client.v1",
            client,
            json!({"clients":[{"id":"client","state":"active"}]})
        );
        row!(
            FreezeInterface,
            "freeze-interface.v1",
            actor.clone(),
            json!({"clients":[{"id":"client","state":"frozen"},{"id":"other","state":"paused"}]})
        );
        row!(
            ListClients,
            "list-clients.v1",
            actor.clone(),
            json!({"clients":[{"id":"client","name":"test","deviceKind":"device-p256","state":"paused","lastUse":null}]})
        );
        row!(
            ChangeSteward,
            "change-steward.v1",
            json!({"interface":named,"oldSteward":"previous","newSteward":"next"}),
            json!({"steward":"new"})
        );
        row!(
            EnrollConfirmer,
            "enroll-confirmer.v1",
            json!({"interface":named,"name":"test","kind":"device-p256","join":"ref","publicKey":point,"clientId":"client"}),
            json!({"interface":resolved,"confirmer":confirmer})
        );
        row!(
            ListConfirmers,
            "list-confirmers.v1",
            actor,
            json!({"confirmers":[confirmer],"reviews":[{"keyId":"key","suspectedSince":time,"pausedApprovals":[{"approvalId":"approval","revision":"one"}],"changes":["change"],"closedGrants":[closed],"reviewGrants":[grant]}]})
        );
        row!(
            RevokeConfirmer,
            "revoke-confirmer.v1",
            json!({"interface":named,"keyId":"key","reason":"compromise","suspectedSince":time}),
            json!({"keyId":"key","revokedAt":time})
        );
        row!(
            RenewCodes,
            "renew-codes.v1",
            json!({}),
            json!({"generation":"next"})
        );
        row!(
            TransferRoot,
            "transfer-root.v1",
            json!({"generation":"current","predecessorClients":[],"predecessorKeys":["key"],"successorClientJoins":["client"],"successorKeyJoins":["next"]}),
            json!({"transferId":"transfer","generation":"new"})
        );
        row!(
            ResumeApproval,
            "resume-approval.v1",
            json!({"approvalId":"approval","revision":"one"}),
            json!({"approvalId":"new"})
        );
        row!(
            Install,
            "install.v1",
            json!({"address":"example.org/files","version":"1.2.3","digest":format!("sha256:{}","a".repeat(64)),"fetch":"https://example.org/files","confirmClientIds":["public"]}),
            json!({"diagnostics":[{"message":{"text":"installed"}}],"destructiveOperations":["example.org/files#remove.v1"],"logins":[{"type":"example.org/files#reader","logins":[{"name":"read","return":"device","authorization":"https://example.org/start","clientId":"public"}]}]})
        );
        assert_eq!(tested, TYPED_EXPORTS.iter().copied().collect());
    }

    #[test]
    fn remaining_exports_and_guest_reservations() {
        let manifest = read_bytes(
            Syntax::Yaml,
            include_bytes!("../../../../spec/core/conduit.yaml"),
        )
        .unwrap()[0]
            .to_json();
        let mut inventory: BTreeSet<_> = manifest["implementations"]["controller"]["implements"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_owned())
            .collect();
        inventory.extend(TYPED_EXPORTS.iter().map(|s| core(s)));
        inventory.extend([core("admit-machine.v1"), core("refuse-machine.v1")]);
        let mut covered: BTreeSet<_> = TYPED_EXPORTS.iter().map(|s| core(s)).collect();
        let reference = json!({"object":{"kind":"Interface","name":"viewer"}});
        let route = json!({"conduit":"access"});
        let empty = json!({});
        let time = "2026-01-01T00:00:00Z";
        let viewer = json!({"kind":"Interface","name":"viewer","id":"actor"});
        let declared = json!({"apiVersion":NAMES["apiVersion"],"kind":"Interface",
            "metadata":{"name":"viewer"},"from":"console"});
        let diagnostics = json!([{"message":{"text":"Template checked"}}]);
        let package = json!({"address":"example.org/files","version":"1.2.3",
            "digest":format!("sha256:{}", "a".repeat(64))});
        let tombstone = json!({"id":"past","object":{"kind":"Interface","name":"old","id":"former"},
            "cause":{"invocation":"prior"},"time":time});
        let pending = json!([{"id":"ask","kind":"access","subject":[viewer],
            "expiry":time,"state":"pending"}]);
        let fixtures = [
            (
                "register",
                json!({"documents":[declared]}),
                json!({"objects":[{"kind":"Interface","name":"viewer","id":"actor","revision":"one"}],
                    "diagnostics":diagnostics}),
            ),
            (
                "propose-creation",
                json!({"action":"propose","documents":[declared],
                    "interfaces":[{"document":0,"steward":"root","lifetime":"shared",
                        "invitation":{"purpose":"client","expiry":time}}]}),
                json!({"proposalId":"draft","revision":"one","expiry":time,"state":"pending"}),
            ),
            (
                "approve-creation",
                json!({"action":"approve","proposalId":"draft","revision":"one"}),
                json!({"proposalId":"draft","revision":"one","state":"applied",
                    "objects":[{"kind":"Interface","name":"viewer","id":"actor","revision":"one"},
                        {"kind":"Conduit","name":"read","id":"grant","revision":"two"}],
                    "grants":[{"id":"grant","state":"ready","expires":time}],
                    "invitations":[{"interface":"actor","reference":"invite","expiry":time}]}),
            ),
            (
                "replace",
                json!({"template":git_mirror(),"revision":"one"}),
                json!({"revision":"two","diagnostics":diagnostics}),
            ),
            (
                "unregister",
                json!({"object":{"kind":"Interface","name":"viewer"},"revision":"one"}),
                empty.clone(),
            ),
            (
                "inspect",
                reference.clone(),
                json!({"id":"actor","revision":"one","packages":[package],"records":[],
                    "recordGaps":[],"recordsComplete":true,
                    "declared":declared,
                    "status":{"state":"ready","pending":pending,"steward":"root",
                        "clients":[{"id":"client","name":"test","deviceKind":"device-p256",
                            "state":"active","lastUse":time}],
                        "confirmers":[{"id":"key","name":"test","kind":"device-p256",
                            "status":"active","class":"software"}]}}),
            ),
            (
                "set-up",
                reference.clone(),
                json!({"objects":[{"kind":"Interface","name":"viewer","id":"actor",
                    "revision":"one","state":"ready"}]}),
            ),
            ("retire", reference.clone(), empty.clone()),
            (
                "reconcile",
                json!({"invocation":"prior","occurred":true,"checked":"receipt"}),
                empty.clone(),
            ),
            ("declare-lost", json!({"machine":"worker"}), empty.clone()),
            (
                "purge",
                json!({"before":"2026-01-01T00:00:00Z"}),
                empty.clone(),
            ),
            ("open", route.clone(), empty.clone()),
            ("close", route, empty.clone()),
            (
                "list",
                empty.clone(),
                json!({"objects":[{"kind":"Interface","name":"viewer","id":"actor",
                    "template":false,"state":"ready","revision":"one"}],
                    "packages":[package],"tombstones":[tombstone],"pending":pending}),
            ),
            (
                "lift",
                json!({"id":"old"}),
                json!({"remaining":[tombstone]}),
            ),
            (
                "request-access",
                json!({"operation":"list.v1"}),
                json!({"state":"raised","action":"ask","expiry":time,"tools":["list.v1"],
                    "diagnostics":[{"message":{"text":"Access requested"}}]}),
            ),
            (
                "withdraw-access-request",
                json!({"action":"ask"}),
                empty.clone(),
            ),
            (
                "answer",
                json!({"action":"ask","answer":"no"}),
                empty.clone(),
            ),
            (
                "sign-in",
                json!({"object":{"kind":"Agent","name":"worker"}}),
                json!({"modelAccount":"sample"}),
            ),
            (
                "store-size",
                empty.clone(),
                json!({"stateBytes":2048,"warningAtBytes":1024,"warning":true,
                    "message":"Store exceeds the warning threshold"}),
            ),
            ("admit-machine", json!({"action":"ask"}), empty.clone()),
            (
                "invite-client",
                json!({"interface":"viewer","lifetimeSeconds":300}),
                json!({"invitationId":"invite","interfaceId":"actor","expires":time}),
            ),
            ("refuse-machine", json!({"action":"ask"}), empty),
        ];
        for (name, args, result) in fixtures {
            let export = format!("{name}.v1");
            check_descriptor(&export, args, result);
            assert!(covered.insert(core(&export)));
        }
        assert_eq!(covered, inventory);
    }

    #[test]
    fn propose_creation_decodes_rejected_status() {
        check_descriptor(
            "propose-creation.v1",
            json!({"action":"status","proposalId":"draft","revision":"one"}),
            json!({"proposalId":"draft","revision":"one","expiry":"2026-12-08T12:00:00Z",
                "state":"rejected","reason":"Change the location"}),
        );
    }

    fn creation_review() -> (Value, Value) {
        let expiry = "2026-12-08T12:00:00Z";
        let args = json!({"action":"review","proposalId":"draft","revision":"one"});
        let review = json!({"proposalId":"draft","revision":"one","state":"pending",
            "proposedTerms":{"proposalId":"draft","revision":"one","expiry":expiry,
                "proposer":{"kind":"Interface","name":"root","id":"actor"},
                "sponsor":{"kind":"Resource","name":"management","id":"management"},
                "cause":"request","route":"path","documents":[{"apiVersion":NAMES["apiVersion"],
                    "kind":"Interface","metadata":{"name":"viewer"},"from":"console"}]},
            "effectiveDifference":{"members":[{"local":"local-1","kind":"Interface","name":"viewer",
                "template":false,"resolved":{"name":"viewer"},"approvalRoute":"path"}],
                "references":[],"defaults":[],"openings":[],"interfaces":[{"local":"local-1",
                    "lifetime":"shared","steward":"actor","commitment":"ref","installation":"controller",
                    "invitation":{"purpose":"client","expiry":expiry}}]}});
        (args, review)
    }

    #[test]
    fn creation_review_refuses_invitation_code_beside_public_terms() {
        let (args, mut review) = creation_review();
        let call = Descriptor::core("approve-creation.v1")
            .unwrap()
            .prepare("management", &serde_json::to_vec(&args).unwrap())
            .unwrap();
        let accepted = |output: &Value| {
            let direct = (call.decode)(&serde_json::to_vec(output).unwrap()).is_some();
            let lookup = retained(
                call.operation(),
                json!({"outcome":"succeeded","outputs":output}),
            );
            (direct, lookup)
        };
        assert_eq!(accepted(&review), (true, true));
        review["effectiveDifference"]["interfaces"][0]["invitationCode"] = json!("synthetic");
        assert_eq!(accepted(&review), (false, false), "(direct, lookup)");
    }

    #[test]
    fn approve_creation_decodes_review_and_rejection() {
        let (args, mut review) = creation_review();
        let export = "approve-creation.v1";
        check_descriptor(export, args.clone(), review.clone());
        let descriptor = Descriptor::core(export).unwrap();
        let call = descriptor
            .prepare("management", &serde_json::to_vec(&args).unwrap())
            .unwrap();
        review["effectiveDifference"]["interfaces"][0]["invitation"]["code"] = json!("private");
        assert!((call.decode)(&serde_json::to_vec(&review).unwrap()).is_none());
        assert!(!retained(
            call.operation(),
            json!({"outcome":"succeeded","outputs":review})
        ));

        let mut reject = json!({"action":"reject","proposalId":"draft","revision":"one","reason":"Change the location"});
        check_descriptor(
            export,
            reject.clone(),
            json!({"proposalId":"draft","revision":"one","state":"rejected"}),
        );
        reject["reason"] = json!("  ");
        assert!(
            descriptor
                .prepare("management", &serde_json::to_vec(&reject).unwrap())
                .is_err()
        );
    }

    fn check_creation_problem(export: &str, args: &Value, status: u16, rule: &str, cause: &str) {
        use crate::Observation;

        let call = Descriptor::core(export)
            .unwrap()
            .prepare("management", &serde_json::to_vec(args).unwrap())
            .unwrap();
        let (reason, title) = match status {
            400 => ("invalid", "Invalid request"),
            401 | 403 => ("refused", "Request refused"),
            409 => ("conflict", "Request conflict"),
            _ => unreachable!(),
        };
        let mut headers = hyper::HeaderMap::new();
        headers.insert("content-type", "application/problem+json".parse().unwrap());
        headers.insert("conduit-reason", reason.parse().unwrap());
        if status != 401 {
            headers.insert(
                "conduit-interface",
                encode("actor").unwrap().parse().unwrap(),
            );
        }
        let mut diagnostic = json!({"ruleId":rule,"level":"error","message":{"text":cause}});
        if reason == "refused" {
            let named = json!({"tool":format!("management.{export}"),"conduit":"management"});
            let refusal = match rule {
                "CLT-004" => json!({"tier":1,"operation":core(export),"cause":cause,
                    "named":{"tool":call.wire.path}}),
                "CNF-001" => json!({"tier":2,"operation":core(export),"cause":cause,"named":named,
                    "exists":true,"target":{"kind":"Resource","name":"management","id":"management"},
                    "conduits":[{"name":"management","as":"management","state":"open","protocol":"mcp",
                        "operations":[core(export)]}]}),
                _ => json!({"tier":1,"operation":core(export),"cause":cause,"named":named}),
            };
            diagnostic["properties"] = json!({"refusal":refusal});
        }
        let body = json!({"type":format!("/problems/{reason}"),"title":title,"status":status,
            "detail":cause,"diagnostic":diagnostic});
        let response = crate::transport::Response {
            status,
            headers,
            body: Zeroizing::new(serde_json::to_vec(&body).unwrap()),
        };
        let reply = response
            .operation(&call.wire, call.operation, call.idempotency, call.decode)
            .unwrap();
        assert_eq!(reply.operation, Some(core(export)));
        let problem = match (status, reply.observation) {
            (400, Observation::Invalid(p))
            | (401, Observation::Frozen(p))
            | (403, Observation::Refused(p))
            | (409, Observation::Conflict(p)) => p,
            _ => panic!("unexpected observation for {export} under {rule}"),
        };
        assert_eq!(problem.diagnostic().value(), &diagnostic);
    }

    #[test]
    fn propose_creation_decodes_refusal() {
        check_creation_problem(
            "propose-creation.v1",
            &json!({"action":"withdraw","proposalId":"draft","revision":"one"}),
            403,
            "PRP-002",
            "Propose as an Agent or Interface. Change only your own proposal.",
        );
        check_creation_problem(
            "propose-creation.v1",
            &json!({"action":"propose","documents":[{"apiVersion":NAMES["apiVersion"],
                "kind":"Interface","metadata":{"name":"viewer"},"from":"console"}]}),
            400,
            "PRP-006",
            "Each new Interface needs a steward, lifetime and invitation.",
        );
        // The private value needs its own confirmation before a proposal can be raised.
        check_creation_problem(
            "propose-creation.v1",
            &json!({"action":"propose","documents":[{"apiVersion":NAMES["apiVersion"],
                "kind":"Resource","metadata":{"name":"setting"},"from":core("value"),
                "owner":"core","arguments":{"value":47}}]}),
            403,
            "CNF-001",
            "Obtain a current signature for these terms from the required Interface.",
        );
    }

    #[test]
    fn approve_creation_decodes_refusals_and_conflicts() {
        let args = json!({"action":"approve","proposalId":"draft","revision":"one"});
        for (status, rule, cause) in [
            (
                403,
                "PRP-004",
                "Only an Interface acting for itself reviews or decides creation. Select a proposal available to it.",
            ),
            (
                403,
                "CNF-001",
                "Obtain a current signature for these terms from the required Interface.",
            ),
            (
                401,
                "CLT-004",
                "This client is frozen. Keep its key and seek a signed thaw (IFC-062).",
            ),
            (
                409,
                "PRP-003",
                "The resolved effects have changed. Submit a fresh proposal.",
            ),
            (
                409,
                "PRP-007",
                "This revision is no longer pending. Refresh the proposal.",
            ),
        ] {
            check_creation_problem("approve-creation.v1", &args, status, rule, cause);
        }
    }

    #[test]
    fn provider_and_hook_outputs() {
        let labels = json!({"kubernetes.io/hostname":"worker","kubernetes.io/os":"linux",
            "kubernetes.io/arch":"amd64"});
        let machine = json!({"hostname":"worker","labels":labels});
        let target = json!({"object":"reader","machine":machine});
        let digest = format!("sha256:{}", "a".repeat(64));
        let url = "https://example.org/reader";
        let time = "2026-01-01T00:00:00Z";
        let mut run = target.clone();
        run["item"] = json!({"implements":["#read.v1"],"command":["bin/reader"]});
        run["identity"] = json!({
            "environment":{"CONDUIT_URL":"https://example.org","CONDUIT_IDENTITY_DIR":"fixture"},
            "files":{"ca.crt":"stub","jwks.json":"stub","controller-id":"stub","token":"stub"}
        });
        let mut installed = run.clone();
        installed["program"] = json!("bin/reader");
        installed["archive"] = json!({"digest":digest,"size":123,"urls":["file:///fixture.tar"]});
        let instance = json!({"instance":"first","object":"reader","machine":"worker",
            "runtimeIdentity":"runtime"});
        let mut start = instance.clone();
        start["item"] = installed["item"].clone();
        start["program"] = installed["program"].clone();
        start["archive"] = installed["archive"].clone();
        start["identity"] = json!({
            "workload":run["identity"]["files"],
            "gate":{"objectUri":"urn:example:reader","controller-id":"stub","jwks.json":"stub",
                "tls.crt":"stub","tls.key":"stub"}
        });
        let fixtures = [
            ("setup-hook.v1", json!({}), json!({})),
            ("retire-hook.v1", json!({}), json!({})),
            (
                "start-instance.v1",
                start,
                json!({"instance":"first","state":"running","existing":false,"url":url}),
            ),
            (
                "inspect-instance.v1",
                instance.clone(),
                json!({"instance":"first","state":"running","source":"provider","observedAt":time,"url":url}),
            ),
            (
                "stop-instance.v1",
                instance,
                json!({"instance":"first","state":"stopped"}),
            ),
            (
                "list-machines.v1",
                json!({}),
                json!({"machines":[{"hostname":"worker","labels":labels,"state":"reachable"}]}),
            ),
            (
                "fetch-package.v1",
                json!({"address":"example.org/files","version":"1.2.3","digest":digest,
                    "fetch":"https://example.org/files"}),
                json!({"archive":"YWJj"}),
            ),
            ("sign-in-hook.v1", json!({}), json!({})),
            (
                "model-account-hook.v1",
                json!({}),
                json!({"modelAccount":"sample"}),
            ),
            ("sign-out-hook.v1", json!({}), json!({})),
            (
                "guard-hook.v1",
                json!({"levers":{},"limits":{"state":"unknown","windows":[]},"previous":null}),
                json!({"guard":{"allow":false,"reason":"cannot-tell","window":null,
                    "lever":{"pointer":"/unknown","value":false},"cannotTell":"never-observed",
                    "paidUsage":{"possible":null,"inUse":null,"resetsAt":null},
                    "lifts":"newer-report","observedAt":null,"source":{"client":null,"method":"read"},
                    "validForSeconds":30,"singleUse":false}}),
            ),
            (
                "enroll-machine.v1",
                json!({"expires":time,"labels":labels}),
                json!({"enrollment":"join","pendingAction":"ask"}),
            ),
            (
                "enroll.v1",
                json!({"enrollment":"join","labels":labels,"expires":time,
                    "require":["attestation"],"headless":false}),
                json!({"action":{"byOs":{"linux":{"url":"https://example.org/join"}}},
                    "message":"Review enrollment","carriesSecret":false,
                    "expires":time,"evidence":["attestation"]}),
            ),
            (
                "accept-machine.v1",
                json!({"id":"worker","enrollment":"join"}),
                json!({}),
            ),
            ("remove-machine.v1", json!({"id":"worker"}), json!({})),
        ];
        let mut covered = CONTRACTS.controller.clone();
        for (export, args, result) in fixtures {
            check_descriptor(export, args, result);
            assert!(covered.insert(core(export)));
        }
        assert!(!retained(
            &core("invite-client.v1"),
            json!({"outcome":"succeeded","outputs":{"invitationId":"invite","interfaceId":"actor"}})
        ));
        // The controller alone can read this output. Never expose it through a descriptor.
        let private = json!({"value":"fixture"});
        assert!(schema("output.get-secret.v1").is_valid(&private));
        assert!(!schema("output.get-secret.v1").is_valid(&json!({})));
        assert!(Descriptor::core("get-secret.v1").is_err());
        assert!(!retained(
            &core("get-secret.v1"),
            json!({"outcome":"succeeded","outputs":private})
        ));
        assert!(covered.insert(core("get-secret.v1")));
        // SEC-026 reserves replacement for the controller's private route.
        let input = schema("input.set-secret.v1");
        assert!(input.is_valid(&private));
        for invalid in [
            json!({}),
            json!({"value":1}),
            json!({"value":"fixture","extra":true}),
        ] {
            assert!(!input.is_valid(&invalid));
        }
        assert!(schema("output.set-secret.v1").is_valid(&json!({})));
        assert!(!schema("output.set-secret.v1").is_valid(&private));
        assert!(Descriptor::core("set-secret.v1").is_err());
        assert!(!retained(
            &core("set-secret.v1"),
            json!({"outcome":"succeeded","outputs":{}})
        ));
        assert!(covered.insert(core("set-secret.v1")));
        assert_eq!(covered, CONTRACTS.operations.keys().cloned().collect());
    }

    #[test]
    fn generic_results_respect_the_resolved_schema() {
        let schema =
            json!({"type":"object","properties":{"label":{"type":"string"}},"required":["label"]});
        let descriptor = Descriptor::new(
            "example.org/files#report.v2",
            &json!({"type":"object"}),
            &schema,
        )
        .unwrap();
        let decode = |body: &[u8]| (descriptor.prepare("reports", b"{}").unwrap().decode)(body);
        assert!(decode(br#"{"label":"sample"}"#).is_some());
        for body in [
            r#"{"label":7}"#,
            r#"{"label":"a","extra":1}"#,
            r#"{"label":"a","label":"b"}"#,
        ] {
            assert!(decode(body.as_bytes()).is_none());
        }
    }

    #[test]
    fn instance_reply_has_no_record_completeness() {
        let call = Descriptor::core("inspect.v1")
            .unwrap()
            .prepare("management", br#"{"instance":"run"}"#)
            .unwrap();
        let reads = |v: &Value| {
            (
                (call.decode)(&serde_json::to_vec(v).unwrap()).is_some(),
                retained(call.operation(), json!({"outcome":"succeeded","outputs":v})),
            )
        };
        let row = json!({"id":"run","label":"worker@lab","machine":"lab","object":"worker",
            "startedAt":"2026-12-01T00:00:00Z","state":"running","isolation":"isolated"});
        assert_eq!(reads(&row), (true, true));
        let mut bad = row.clone();
        bad["unexpected"] = json!(true);
        assert_eq!(reads(&bad), (false, false));
        let mut bad = row.clone();
        bad["recordsComplete"] = json!(true);
        let flag_only = reads(&bad);
        bad["recordGaps"] =
            json!([{"cause":"unreadable","records":[{"source":"urn:test","id":"prior"}]}]);
        let claims_complete = reads(&bad);
        bad.as_object_mut().unwrap().remove("recordsComplete");
        let gaps_only = reads(&bad);
        let mut bad = row.clone();
        bad["recordsComplete"] = json!(false);
        bad["recordGaps"] = json!([]);
        let claims_incomplete = reads(&bad);
        let results = [flag_only, claims_complete, gaps_only, claims_incomplete];
        println!(
            "flag only, gap + true, gaps only, empty + false: {:?}",
            results
        );
        assert_eq!(results, [(false, false); 4]);
    }

    #[test]
    fn instance_projection_on_both_descriptors() {
        let mut row = json!({"id":"run","label":"worker@lab","machine":"lab","object":"worker",
            "startedAt":"2026-12-01T00:00:00Z","state":"running","isolation":"isolated"});
        let check = |op: &str, args: Value, value: Value| {
            let call = Descriptor::core(op)
                .unwrap()
                .prepare("management", &serde_json::to_vec(&args).unwrap())
                .unwrap();
            (call.decode)(&serde_json::to_vec(&value).unwrap()).is_some()
        };
        // Only an ended Instance can carry exit facts.
        for valid in [true, false] {
            if !valid {
                row["exitCode"] = json!(0);
            }
            assert_eq!(
                check("inspect.v1", json!({"instance":"run"}), row.clone()),
                valid
            );
            assert_eq!(
                check(
                    "list.v1",
                    json!({}),
                    json!({"objects":[{"kind":"Agent","name":"worker","id":"worker","state":"ready","template":false,"instance":row}],"packages":[],"tombstones":[]})
                ),
                valid
            );
        }
        assert!(
            Descriptor::core("inspect.v1")
                .unwrap()
                .prepare(
                    "management",
                    br#"{"instance":"run","object":{"kind":"Agent","name":"worker"}}"#
                )
                .is_err()
        );
    }

    // Prepare once so a malformed reply never changes the request under test.
    fn inspection(declared: Value) -> (Value, impl Fn(&Value) -> (bool, bool)) {
        let args = json!({"object":{"kind":declared["kind"],"name":"sample"}});
        let call = Descriptor::core("inspect.v1")
            .unwrap()
            .prepare("management", &serde_json::to_vec(&args).unwrap())
            .unwrap();
        let output = json!({"id":"object","revision":"one","packages":[],"declared":declared,
            "records":[],"recordGaps":[],"recordsComplete":true});
        let reads = move |v: &Value| {
            let direct = (call.decode)(&serde_json::to_vec(v).unwrap()).is_some();
            let saved = retained(call.operation(), json!({"outcome":"succeeded","outputs":v}));
            (direct, saved)
        };
        assert_eq!(reads(&output), (true, true));
        (output, reads)
    }

    #[test]
    fn inspect_gap_requires_a_location() {
        // An authored object can omit metadata, including the generated name.
        let (mut output, reads) = inspection(json!({
            "apiVersion":NAMES["apiVersion"],"kind":"Interface","from":"console"
        }));
        output["recordsComplete"] = json!(false);
        output["recordGaps"] =
            json!([{"cause":"unreadable","records":[{"source":"urn:test","id":"prior"}]}]);
        assert_eq!(reads(&output), (true, true));
        output["recordGaps"][0]["records"] = json!([]);
        assert_eq!(reads(&output), (false, false));
    }

    fn resolved_turn() -> Value {
        json!({
            "kind":"Conduit","name":"sample","metadata":{"name":"sample"},"local_name":"alias",
            "from":"example.org/conduit/agent#turn","protocol":"mcp",
            "operations":["example.org/conduit/agent#turn.v1"],
            "consumer":{"kind":"Interface","id":"dispatch"},"target":{"kind":"Agent","id":"worker"},
            "assignment":{"name":"job","turns":1,"deadline":"2099-01-01T00:00:00Z"}
        })
    }

    #[test]
    fn inspect_resolved_names_must_match() {
        let interface = json!({
            "kind":"Interface","name":"sample","metadata":{"name":"sample"},
            "from":{"kind":"Interface","id":"console"},"type":core("interface.v1"),"config":{}
        });
        for declared in [resolved_turn(), interface] {
            let (mut output, reads) = inspection(declared);
            for metadata in [json!({}), json!({"name":"other"})] {
                output["declared"]["metadata"] = metadata;
                assert_eq!(reads(&output), (false, false), "{}", output["declared"]);
            }
        }
    }

    #[test]
    fn inspect_resolved_turn_requires_requested_provenance_when_present() {
        let (mut output, reads) = inspection(resolved_turn());
        let opening =
            json!({"actor":"root","sentBy":"root","invocation":"open","openedThrough":["grant"]});
        output["declared"]["provenance"] = opening.clone();
        output["provenance"] = opening;
        assert_eq!(reads(&output), (true, true));
        for cause in ["first-start", "default"] {
            let made = json!({"cause":cause});
            assert!(schema("provenance.v1").is_valid(&made));
            for path in ["/declared/provenance", "/provenance"] {
                let mut invalid = output.clone();
                *invalid.pointer_mut(path).unwrap() = made.clone();
                assert_eq!(reads(&invalid), (false, false), "{path} {cause}");
            }
        }
    }

    #[test]
    fn rc2_core_inspect_admissions() {
        let op = core("inspect.v1");
        let doc = json!({
            "apiVersion":NAMES["apiVersion"], "kind":"Interface",
            "metadata":{"name":"operator"}, "from":"console"
        });
        let row = json!({
            "id":"client", "name":"test", "deviceKind":"device-p256",
            "state":"paused", "lastUse":null
        });
        assert!(schema("document.v1").is_valid(&doc));
        assert!(schema("client-status.v1").is_valid(&row));
        let args = json!({"object":{"kind":"Interface","name":"operator"}});
        let mut output = json!({
            "id":"actor", "revision":"one", "packages":[], "declared":doc, "records":[],
            "recordGaps":[{"cause":"unreadable","records":[{"source":"urn:test","id":"prior"}]}],
            "recordsComplete":false,
            "status":{"state":"ready","clients":[],"confirmers":[],"steward":"root"}
        });
        let check = |v: &Value| {
            let d = Descriptor::core("inspect.v1").unwrap();
            let call = d
                .prepare("management", &serde_json::to_vec(&args).unwrap())
                .unwrap();
            (call.decode)(&serde_json::to_vec(v).unwrap()).is_some()
        };
        assert!(retained(
            &op,
            json!({"outcome":"succeeded","outputs":output})
        ));
        assert!(check(&output));
        output["recordGaps"] = json!([]);
        output["recordsComplete"] = json!(true);
        assert!(check(&output));
        for key in ["recordGaps", "recordsComplete"] {
            let mut missing = output.clone();
            missing.as_object_mut().unwrap().remove(key);
            assert!(!check(&missing));
            assert!(!retained(
                &op,
                json!({"outcome":"succeeded","outputs":missing})
            ));
        }
        for (key, bad) in [
            ("recordGaps", json!({})),
            (
                "recordGaps",
                json!([{"cause":"unreadable","records":[{"source":"urn:test","id":"prior"}]}]),
            ),
            ("recordsComplete", json!("true")),
            ("recordsComplete", json!(false)),
            ("unexpected", json!([])),
        ] {
            let mut invalid = output.clone();
            invalid[key] = bad;
            assert!(!check(&invalid));
            assert!(!retained(
                &op,
                json!({"outcome":"succeeded","outputs":invalid})
            ));
        }
        output["status"]["clients"] = json!([row]);
        assert!(valid_projection(&op, &output));
        assert_eq!(
            (
                check(&output),
                retained(&op, json!({"outcome":"succeeded","outputs":output}))
            ),
            (true, true)
        );
    }

    #[test]
    fn inspect_client_items_match_list_clients() {
        let op = core("inspect.v1");
        let args = br#"{"object":{"kind":"Interface","name":"viewer"}}"#;
        let row = json!({"id":"client","name":"test","deviceKind":"device-p256",
            "state":"active","lastUse":"2026-01-01T00:00:00Z"});
        let list = schema("output.list-clients.v1");
        let inspect = schema("output.inspect.v1");
        let call = Descriptor::core("inspect.v1")
            .unwrap()
            .prepare("management", args)
            .unwrap();
        let check = |item: Value, expected: bool| {
            let clients = json!([item]);
            let output = json!({"id":"actor","revision":"one","packages":[],"records":[],
                "recordGaps":[],"recordsComplete":true,
                "declared":{"apiVersion":NAMES["apiVersion"],"kind":"Interface",
                    "metadata":{"name":"viewer"},"from":"console"},
                "status":{"state":"ready","clients":clients,"confirmers":[],"steward":"root"}});
            assert_eq!(list.is_valid(&json!({"clients":clients})), expected);
            assert_eq!(inspect.is_valid(&output), expected);
            let exact = Descriptor::new(&op, &json!({}), &json!({"const":output}))
                .unwrap()
                .prepare("management", args)
                .unwrap();
            let bytes = serde_json::to_vec(&output).unwrap();
            assert_eq!((call.decode)(&bytes).is_some(), expected);
            assert_eq!((exact.decode)(&bytes).is_some(), expected);
            assert_eq!(
                retained(&op, json!({"outcome":"succeeded","outputs":output})),
                expected
            );
        };
        check(row.clone(), true);
        for field in row.as_object().unwrap().keys() {
            let mut incomplete = row.clone();
            incomplete.as_object_mut().unwrap().remove(field);
            check(incomplete, false);
        }
        check(json!({"id":"client","name":"test"}), false);
        for (field, bad) in [
            ("lastUse", json!("invalid")),
            ("state", json!("unknown")),
            ("extra", json!(true)),
        ] {
            let mut malformed = row.clone();
            malformed[field] = bad;
            check(malformed, false);
        }
    }

    #[test]
    fn inspection_projection_is_safe_and_closed() {
        let op = core("list.v1");
        let item = json!({"kind":"ask","id":"ask","subject":[{"kind":"Interface","name":"test","id":"actor"}],"expiry":"2026-01-01T00:00:00Z"});
        let mut action = item.clone();
        action["answerState"] = json!("awaiting-enrollment");
        action["evidence"] = json!([]);
        let mut delay = item;
        delay["state"] = json!("pending");
        assert!(valid_projection(&op, &json!({"pending":[action,delay]})));
        delay["evidence"] = json!([]);
        assert!(!valid_projection(&op, &json!({"pending":[delay]})));
        action["evidence"] =
            json!([{"kind":"code","value":"marker","where":"test","proves":"example"}]);
        assert!(!valid_projection(&op, &json!({"pending":[action]})));
        assert!(!valid_projection(
            &core("inspect.v1"),
            &json!({"status":{"clients":[{"id":"old"}]}})
        ));
    }

    #[test]
    fn lookup_requires_the_original_authority_and_a_closed_result() {
        let read = Lookup::Idempotency {
            target: "original".parse().unwrap(),
            idempotency_key: "once".into(),
        };
        let mut v = json!({"invocation":"run","attempt":1,"authority":{"interface":"actor","conduit":"route","target":"original","operation":core("store-size.v1")}});
        let parse = |v: &Value| read.result("actor", &serde_json::to_vec(v).unwrap());
        assert!(parse(&v).unwrap().result.is_none());
        v["result"] = json!({"outcome":"unknown"});
        assert!(parse(&v).unwrap().result.unwrap().outcome == Outcome::Unknown);
        for (pointer, bad) in [
            ("/authority/interface", json!("other")),
            ("/authority/target", json!("other")),
            ("/authority/operation", json!("missing")),
            ("/attempt", json!(0)),
            ("/result", json!(null)),
            ("/result", json!({"outcome":"failed","outputs":{}})),
            (
                "/result",
                json!({"outcome":"succeeded","content":[],"outputs":{}}),
            ),
            (
                "/result",
                json!({"outcome":"succeeded","outputs":{"codes":["private"]}}),
            ),
        ] {
            let mut copy = v.clone();
            *copy.pointer_mut(pointer).unwrap() = bad;
            assert!(parse(&copy).is_none());
        }
        v["authority"]["operation"] = json!(core("list-clients.v1"));
        v["result"] = json!({"outcome":"succeeded","outputs":{"extra":[],"clients":[]}});
        assert!(parse(&v).is_none());
        v["result"] = json!({"outcome":"succeeded","outputs":{"clients":[]}});
        assert!(parse(&v).is_some());
        v["extra"] = json!(1);
        assert!(parse(&v).is_none());
        assert!(Lookup::Correlation(String::new()).wire().is_err());
    }

    #[test]
    fn private_delivery_and_closed_shapes() {
        let first = renewal(br#"{"generation":"new","codes":["sample"]}"#).unwrap();
        assert!(first.codes.unwrap()[0].expose() == "sample");
        for text in [
            r#"{"generation":"g","codes":[]}"#,
            r#"{"generation":"g","codes":null}"#,
            r#"{"generation":"g","codes":[""]}"#,
            r#"{"generation":"g","codes":["a","a"]}"#,
            r#"{"generation":"g","generation":"h"}"#,
            r#"["g",["a"]]"#,
        ] {
            assert!(renewal(text.as_bytes()).is_none());
        }
        assert!(decode::<SingleClient>(br#"{"clients":[]}"#).is_none());
        assert!(decode::<ClientList>(br#"{"clients":[{"id":"a","name":"test","deviceKind":"device-p256","state":"active"}]}"#).is_none());
        assert!(decode::<ConfirmerList>(br#"{"confirmers":[],"reviews":null}"#).is_none());
        assert!(decode::<ClientStates>(br#"{"clients":[["a","active"]]}"#).is_none());
        assert!(installation(br#"{"diagnostics":[]}"#).is_none());
        assert!(installation(br#"{"diagnostics":[],"destructiveOperations":["example.org/files#a.v1","example.org/files#a.v1"]}"#).is_none());
        assert!(installation(br#"{"diagnostics":[],"destructiveOperations":[],"logins":[{"type":"example.org/files#reader","logins":[]}]}"#).is_none());
        let revoke:RevokeConfirmer=serde_json::from_value(json!({"interface":"viewer","keyId":"key","reason":"loss","suspectedSince":"2026-01-01T00:00:00Z"})).unwrap();
        assert!(revoke.prepare("management").is_err());
        let root:TransferRoot=serde_json::from_value(json!({"generation":"g","predecessorClients":[],"predecessorKeys":["a","a"],"successorClientJoins":["c"],"successorKeyJoins":["k"]})).unwrap();
        assert!(root.prepare("management").is_err());
        assert!("bad".parse::<PublicPoint>().is_err());
        assert!(
            serde_json::from_value::<Interface>(json!({"kind":"Interface","id":"actor"})).is_err()
        );
    }

    fn retained(operation: &str, result: Value) -> bool {
        let body = json!({"invocation":"prior","attempt":1,"authority":{"interface":"actor",
            "conduit":"reports","target":"id","operation":operation},"result":result});
        Lookup::Correlation("saved".into())
            .result("actor", &serde_json::to_vec(&body).unwrap())
            .is_some()
    }

    #[test]
    fn secret_descriptor() {
        let input = json!({"type":"object"});
        let result =
            json!({"type":"object","properties":{"value":{"type":"string"}},"required":["value"]});
        for export in ["get-secret.v1", "set-secret.v1"] {
            for op in [core(export), format!("example.org/other#{export}")] {
                assert!(Descriptor::new(&op, &input, &result).is_err());
                for outcome in [
                    json!({"outcome":"succeeded","outputs":{"value":"private-marker"}}),
                    json!({"outcome":"unknown"}),
                ] {
                    assert!(!retained(&op, outcome));
                }
            }
        }
        assert!(Descriptor::new("example.org/other#get-secret.v2", &input, &result).is_ok());
    }

    #[test]
    fn independent_retained_output_and_plain_content() {
        let op = "example.org/reports#report.v1";
        for block in [
            json!({"type":"text","text":"done"}),
            json!({"type":"image","mimeType":"image/png","data":"YQ=="}),
            json!({"type":"audio","mimeType":"audio/wav","data":"YQ=="}),
            json!({"type":"resource","resource":{"uri":"file:///example","text":"sample"}}),
            json!({"type":"resource","resource":{"uri":"file:///example","blob":"YQ=="}}),
            json!({"type":"resource_link","uri":"file:///example","name":"report"}),
        ] {
            assert!(retained(
                op,
                json!({"outcome":"succeeded","outputs":{"count":1},"content":[block]})
            ));
            assert!(retained(
                op,
                json!({"outcome":"succeeded","content":[block]})
            ));
        }
        assert!(retained(op, json!({"outcome":"succeeded"})));
        assert!(retained(op, json!({"outcome":"unknown"})));
    }

    #[test]
    fn lookup_typed_content() {
        assert!(!retained(
            &core("unregister.v1"),
            json!({"outcome":"succeeded","outputs":{}})
        ));
        assert!(!retained(
            &core("store-size.v1"),
            json!({"outcome":"succeeded","outputs":{"warning":"no"}})
        ));
        assert!(retained(
            &core("store-size.v1"),
            json!({"outcome":"succeeded","outputs":{"stateBytes":1,"warningAtBytes":2,"warning":false}})
        ));
        for op in [
            core("list-clients.v1"),
            core("register.v1"),
            core("admit-machine.v1"),
        ] {
            assert!(!retained(
                &op,
                json!({"outcome":"succeeded","content":[{"type":"text","text":"ok"}]})
            ));
            assert!(retained(&op, json!({"outcome":"succeeded"})));
        }
    }

    #[test]
    fn lookup_block() {
        let op = "example.org/reports#report.v1";
        for block in [
            json!({"type":"text"}),
            json!({"type":"text","text":1}),
            json!({"type":"text","text":"ok","annotations":{"priority":2}}),
            json!({"type":"image","mimeType":"image/png"}),
            json!({"type":"audio","mimeType":"audio/wav","data":"!"}),
            json!({"type":"resource","resource":{"uri":"file:///example"}}),
            json!({"type":"resource","resource":{"uri":"file:///example","blob":"YQ==","text":"ok"}}),
            json!({"type":"resource_link","uri":"file:///example"}),
            json!({"type":"unknown","text":"ok"}),
        ] {
            assert!(!retained(
                op,
                json!({"outcome":"succeeded","content":[block]})
            ));
        }
        for state in ["failed", "unknown"] {
            assert!(!retained(
                op,
                json!({"outcome":state,"content":[{"type":"text","text":"ok"}]})
            ));
        }
    }

    fn git_mirror() -> Value {
        read_bytes(
            Syntax::Yaml,
            include_bytes!("../../../../spec/schemas/examples/valid/project/templates.yaml"),
        )
        .unwrap()
        .into_iter()
        .map(|doc| doc.to_json())
        .find(|doc| doc["metadata"]["name"] == "git-mirror")
        .unwrap()
    }

    #[test]
    fn probe_register_valid_template_with_token_input() {
        let args = json!({"documents":[git_mirror()]});
        let d = Descriptor::new(&core("register.v1"), &json!({"const":args}), &json!({})).unwrap();
        d.prepare("management", &serde_json::to_vec(&args).unwrap())
            .unwrap();
    }

    #[test]
    fn probe_inspect_declared_template_with_token_input() {
        let output = json!({"id":"target","revision":"one","packages":[],"declared":git_mirror(),
            "records":[],"recordGaps":[],"recordsComplete":true});
        let op = core("inspect.v1");
        let d = Descriptor::new(&op, &json!({}), &json!({"const":output})).unwrap();
        let call = d
            .prepare(
                "management",
                br#"{"object":{"kind":"Resource","name":"git-mirror"}}"#,
            )
            .unwrap();
        assert_eq!(
            (call.decode)(&serde_json::to_vec(&output).unwrap()),
            Some(output.clone())
        );
        assert!(retained(
            &op,
            json!({"outcome":"succeeded","outputs":output})
        ));
    }

    #[test]
    fn probe_package_output_with_signature_field() {
        let output = json!({"report":{"signature":"sample"}});
        let op = "example.org/reports#read.v1";
        let d = Descriptor::new(op, &json!({}), &json!({"const":output})).unwrap();
        let call = d.prepare("reports", b"{}").unwrap();
        assert_eq!(
            (call.decode)(&serde_json::to_vec(&output).unwrap()),
            Some(output.clone())
        );
        assert!(retained(
            op,
            json!({"outcome":"succeeded","outputs":output})
        ));
    }

    #[test]
    fn bundled_contracts_apply_even_to_permissive_descriptors() {
        let any = json!({"type":"object","additionalProperties":true});
        let register = Descriptor::new(&core("register.v1"), &any, &any).unwrap();
        for (body, pointer) in [
            (json!({"documents":[{"kind":"Resource"}]}), "/documents/0"),
            (json!({"documents":[],"manifest":false}), "/manifest"),
        ] {
            let err = register
                .prepare("management", &serde_json::to_vec(&body).unwrap())
                .err()
                .unwrap();
            assert!(
                matches!(err, Error::Input {path:Some(ref p),..} if p==pointer),
                "{err}"
            );
        }
        let call = register
            .prepare("management", br#"{"documents":[]}"#)
            .unwrap();
        assert!((call.decode)(br#"{"extra":true}"#).is_none());
        assert!(!retained(
            &core("inspect.v1"),
            json!({"outcome":"succeeded","outputs":{
            "id":"target","revision":"one","packages":[],"declared":{"kind":"Resource"},
            "records":[],"recordGaps":[],"recordsComplete":true}})
        ));
        assert!(Descriptor::core("made-up.v1").is_err());
        assert!(Descriptor::core("admit-client.v1").is_err());
        let call = Descriptor::core("replace.v1").unwrap();
        assert!(
            call.prepare("management", br#"{"template":{},"revision":"one"}"#)
                .is_err()
        );
    }

    #[test]
    fn register_named_reference() {
        let mut doc = json!({"apiVersion":NAMES["apiVersion"],"kind":"Resource","metadata":{"name":"allowed"},
            "from":"repository","owner":"sample-pool","machine":"local",
            "arguments":{"token":{"kind":"Resource","name":"token"}}});
        let args = json!({"documents":[doc]});
        let object = json!({"type":"object"});
        let d = Descriptor::new(&core("register.v1"), &json!({"const":args}), &object).unwrap();
        assert!(
            d.prepare("management", &serde_json::to_vec(&args).unwrap())
                .is_ok()
        );
        let inspect = core("inspect.v1");
        let result = json!({"id":"target","revision":"one","packages":[],"declared":doc,
            "records":[],"recordGaps":[],"recordsComplete":true});
        let read = Descriptor::new(&inspect, &object, &json!({"const":result})).unwrap();
        assert!(
            (read
                .prepare(
                    "management",
                    br#"{"object":{"kind":"Resource","name":"allowed"}}"#
                )
                .unwrap()
                .decode)(&serde_json::to_vec(&result).unwrap())
            .is_some()
        );
        assert!(retained(
            &inspect,
            json!({"outcome":"succeeded","outputs":result})
        ));
        let mut resolved = result;
        resolved["declared"]["arguments"]["token"] = json!({"kind":"Resource","id":"resolved"});
        assert!(retained(
            &inspect,
            json!({"outcome":"succeeded","outputs":resolved})
        ));
        // Resource.arguments is open in document.v1. The resolved Template
        // places a named secret reference here, regardless of the input name.
        let mut named =
            CONTRACTS.library.contract("secret-reference.v1").unwrap()["anyOf"][0].clone();
        named["properties"]["name"] = CONTRACTS.library.contract("name.v1").unwrap().clone();
        let registration = json!({"properties":{"documents":{"items":{"properties":{
            "arguments":{"properties":{"token":named}}
        }}}}});
        let resolved_registration =
            Descriptor::new(&core("register.v1"), &registration, &object).unwrap();
        assert!(
            resolved_registration
                .prepare("management", &serde_json::to_vec(&args).unwrap())
                .is_ok()
        );
        for bad in [
            json!("private-marker"),
            json!({"kind":"Resource","id":"resolved"}),
            json!({"kind":"Resource","name":"token","value":"private-marker"}),
            json!({"kind":"Agent","name":"token"}),
            json!({"kind":"Resource","name":"Bad"}),
        ] {
            doc["arguments"]["token"] = bad;
            assert!(
                resolved_registration
                    .prepare(
                        "management",
                        &serde_json::to_vec(&json!({"documents":[doc]})).unwrap()
                    )
                    .is_err()
            );
        }
    }

    #[test]
    fn other_receipts_match_the_requested_identity() {
        let point = synthetic().public_key().to_owned();
        let named = json!({"kind":"Interface","name":"viewer"});
        let target = json!({"kind":"Interface","name":"viewer","id":"target"});
        let admit = json!({"interface":named,"name":"sample","deviceKind":"device-p256","join":"j","publicKey":point});
        let enroll = json!({"interface":"viewer","name":"sample","kind":"device-p256","join":"j","publicKey":point});
        let freeze = json!({"interface":"viewer","clientId":"target"});
        let wrong = json!({"clients":[{"id":"other","state":"active"}]});
        macro_rules! reject {
            ($ty:ty,$input:expr,$out:expr) => {{
                let call = serde_json::from_value::<$ty>($input)
                    .unwrap()
                    .prepare("management")
                    .unwrap();
                assert!((call.decode)(&serde_json::to_vec(&$out).unwrap()).is_none());
            }};
        }
        for (interface, name) in [
            (target, "other"),
            (
                json!({"kind":"Interface","name":"other","id":"target"}),
                "sample",
            ),
        ] {
            reject!(
                AdmitClient,
                admit.clone(),
                json!({"client":{"id":"target","name":name,"interface":interface}})
            );
            reject!(
                EnrollConfirmer,
                enroll.clone(),
                json!({"interface":interface,"confirmer":{"id":"id","name":name,"kind":"device-p256","status":"active","class":"software"}})
            );
        }
        reject!(FreezeClient, freeze.clone(), wrong);
        reject!(UnfreezeClient, freeze, wrong);
        reject!(
            RevokeConfirmer,
            json!({"interface":"viewer","keyId":"key","reason":"loss"}),
            json!({"keyId":"other","revokedAt":"2026-12-14T00:00:00Z"})
        );
    }
}
