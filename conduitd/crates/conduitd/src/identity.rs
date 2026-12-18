//! Store-private ES256 authority and per-run files. No credential is a core input.
use crate::{
    Result,
    store::{Store, atomic_write, private_directory, private_read},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use conduit_controller::{Context, State, access::Identity};
use p256::{
    ecdsa::{
        Signature, SigningKey,
        signature::{Signer, Verifier},
    },
    pkcs8::DecodePrivateKey,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use uuid::Uuid;

pub(crate) fn random_text(length: usize) -> Result<String> {
    let mut result = String::new();
    const ALPHABET: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789";
    while result.len() < length {
        let mut bytes = [0u8; 32];
        getrandom::fill(&mut bytes).map_err(|_| "OS random generator unavailable")?;
        for byte in bytes {
            if byte < 252 && result.len() < length {
                result.push(ALPHABET[(byte % 36) as usize] as char);
            }
        }
    }
    Ok(result)
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct AuthorityFile {
    trust_domain: String,
    key: String,
    certificate: String,
}

pub(crate) struct Authority {
    data: AuthorityFile,
    key: SigningKey,
}

// IFC-060. Keep the canonical private file representation, including the LF.
// Never serialize a pin into provider input, diagnostics or a record.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Pin(String);

impl Pin {
    pub fn of(der: &[u8]) -> Self {
        use sha2::{Digest, Sha256};
        Self(format!("{:x}\n", Sha256::digest(der)))
    }
    pub fn parse(line: &str) -> Option<Self> {
        let hex = line.strip_suffix('\n')?;
        (hex.len() == 64 && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
            .then(|| Self(line.into()))
    }
    pub fn line(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for Pin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("[private]")
    }
}

/// Kept only at the executor boundary. Deliberately has no Debug/Serialize implementation.
pub struct RunIdentity {
    pub environment: BTreeMap<String, String>,
    pub directory: PathBuf,
    pub files: BTreeMap<String, String>,
    pub(crate) pin: Option<Pin>,
    ownership: RunDirectory,
}

// Until the built-in runner takes it, an identity directory belongs to its
// materialization/call. A provider call's inputs carry the files in memory once
// provider_call returns, and the provider makes its own copy (IFC-057).
struct RunDirectory(std::sync::Mutex<Option<crate::store::CleanupEntry>>);
impl Drop for RunDirectory {
    fn drop(&mut self) {
        if let Some(entry) = self.0.get_mut().unwrap().take()
            && let Err(error) = entry.remove()
        {
            eprintln!("cleanup runs: {error}");
        }
    }
}
impl RunIdentity {
    pub(crate) fn take_directory(&self) -> Option<crate::store::CleanupEntry> {
        self.ownership.0.lock().unwrap().take()
    }
}

impl Authority {
    pub fn open(store: &Store) -> Result<Self> {
        // DL2/DL13: use the state parsed at open to bind the signing authority.
        let path = store.directory.join("authority.json");
        let data: AuthorityFile = if path.try_exists().map_err(|e| e.to_string())? {
            serde_json::from_slice(&private_read(&path)?)
                .map_err(|_| "invalid signing authority")?
        } else {
            // Losing the authority of an established store must not silently rotate its identity.
            if store.snapshot()?.started {
                return Err("established store is missing its signing authority".into());
            }
            let key = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256)
                .map_err(|_| "key generation failed")?;
            // FST-007: UUID v4 supplies 122 random bits; two supply at least 128.
            let trust_domain = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
            let mut params = rcgen::CertificateParams::new(vec![trust_domain.clone()])
                .map_err(|_| "invalid root parameters")?;
            params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
            params.key_usages = vec![
                rcgen::KeyUsagePurpose::KeyCertSign,
                rcgen::KeyUsagePurpose::DigitalSignature,
            ];
            let certificate = params
                .self_signed(&key)
                .map_err(|_| "root signing failed")?
                .pem();
            let data = AuthorityFile {
                trust_domain,
                key: key.serialize_pem(),
                certificate,
            };
            atomic_write(
                &store.directory,
                "authority.json",
                &serde_json::to_vec(&data).map_err(|_| "authority encoding failed")?,
            )?;
            data
        };
        if !conduit_controller::valid_trust_domain(&data.trust_domain)
            || store.snapshot()?.objects.iter().any(|o| {
                o["name"] == "core"
                    && o["kind"] == "Pool"
                    && o["status"]["trustDomain"] != data.trust_domain
            })
        {
            return Err("trustDomain never changes (FST-007)".into());
        }
        atomic_write(
            &store.directory,
            "controller-id",
            format!("spiffe://{}/conduit/controller", data.trust_domain).as_bytes(),
        )?;
        let key = SigningKey::from_pkcs8_pem(&data.key).map_err(|_| "invalid signing key")?;
        Ok(Self { data, key })
    }
    pub fn trust_domain(&self) -> &str {
        &self.data.trust_domain
    }
    fn jwks(&self) -> Result<Value> {
        let point = self.key.verifying_key().to_encoded_point(false);
        Ok(
            json!({"keys":[{"kty":"EC","crv":"P-256","use":"sig","alg":"ES256","kid":"store",
            "x":B64.encode(point.x().ok_or("missing public x")?),"y":B64.encode(point.y().ok_or("missing public y")?)}]}),
        )
    }
    pub(crate) fn token(&self, object: &str, address: &str) -> Result<String> {
        self.signed_token(&self.object_id(object), address)
    }
    fn object_id(&self, object: &str) -> String {
        format!(
            "spiffe://{}/conduit/object/{object}",
            self.data.trust_domain
        )
    }
    pub(crate) fn admitted_client_token(
        &self,
        object: &str,
        client: &str,
        address: &str,
    ) -> Result<String> {
        self.sign_claims(&self.object_id(object), address, Some(client))
    }
    fn signed_token(&self, subject: &str, audience: &str) -> Result<String> {
        self.sign_claims(subject, audience, None)
    }
    fn sign_claims(&self, subject: &str, audience: &str, client: Option<&str>) -> Result<String> {
        let header = B64.encode(br#"{"alg":"ES256","typ":"JWT","kid":"store"}"#);
        let issued = chrono::Utc::now();
        let expires = issued
            .checked_add_months(chrono::Months::new(100 * 12))
            .ok_or("identity expiration out of range")?;
        let mut claims = json!({"sub":subject,"aud":[audience],"iat":issued.timestamp(),"exp":expires.timestamp(),"jti":Uuid::new_v4().to_string()});
        if let Some(client) = client {
            claims["client_id"] = json!(client);
        }
        let payload =
            B64.encode(serde_json::to_vec(&claims).map_err(|_| "claims encoding failed")?);
        let signed = format!("{header}.{payload}");
        let signature: Signature = self.key.sign(signed.as_bytes());
        Ok(format!("{signed}.{}", B64.encode(signature.to_bytes())))
    }
    pub fn materialize(
        &self,
        store: &Store,
        descriptor: &Value,
        address: &str,
        state: &State,
        context: &Context,
    ) -> Result<RunIdentity> {
        let object = descriptor["materializeFor"]
            .as_str()
            .ok_or("missing identity subject")?;
        if Uuid::parse_str(object).is_err() || !exists(state, object) {
            return Err("identity subject is not an established object".into());
        }
        let schema = context
            .core_environment
            .scopes
            .values()
            .flat_map(|s| s.contracts.values())
            .find(|v| v["kind"] == "Operation" && v["metadata"]["name"] == "run.v1")
            .ok_or("missing run contract")?["spec"]["inputSchema"]["properties"]["identity"]
            .clone();
        let env = &schema["properties"]["environment"]["required"];
        let files = &schema["properties"]["files"]["required"];
        if descriptor["environmentNames"] != *env || descriptor["fileNames"] != *files {
            return Err("identity descriptor differs from held run contract".into());
        }
        let env = env
            .as_array()
            .filter(|v| v.len() == 2)
            .ok_or("unsupported identity environment contract")?;
        let files = files
            .as_array()
            .filter(|v| v.len() == 4)
            .ok_or("unsupported identity files contract")?;
        let runs = store.directory.join("runs");
        private_directory(&runs)?;
        let directory = runs.join(Uuid::new_v4().to_string());
        let created = private_directory(&directory);
        let entry = match store.cleanup.entry("runs", directory.file_name().unwrap()) {
            Ok(entry) => entry,
            Err(error) => {
                eprintln!("cleanup runs: {error}");
                None
            }
        };
        let ownership = RunDirectory(std::sync::Mutex::new(entry));
        created?;
        let contents = [
            self.data.certificate.clone(),
            self.jwks()?.to_string(),
            format!("spiffe://{}/conduit/controller", self.data.trust_domain),
            self.token(object, address)?,
        ];
        let mut materialized = BTreeMap::new();
        for (name, content) in files.iter().zip(contents) {
            let name = name.as_str().ok_or("invalid identity file name")?;
            if Path::new(name).components().count() != 1 || name == "." || name == ".." {
                return Err("invalid identity file path".into());
            }
            atomic_write(&directory, name, content.as_bytes())?;
            materialized.insert(name.into(), content);
        }
        Ok(RunIdentity {
            pin: None,
            ownership,
            files: materialized,
            environment: BTreeMap::from([
                (
                    env[0].as_str().ok_or("invalid identity variable")?.into(),
                    address.into(),
                ),
                (
                    env[1].as_str().ok_or("invalid identity variable")?.into(),
                    directory.to_string_lossy().into_owned(),
                ),
            ]),
            directory,
        })
    }
    fn certificate(&self, subject: &str) -> Result<(rcgen::Certificate, String)> {
        use chrono::Datelike;
        let key = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256)
            .map_err(|_| "certificate key generation failed")?;
        let signing_key =
            rcgen::KeyPair::from_pem(&self.data.key).map_err(|_| "invalid root signing key")?;
        let issuer = rcgen::Issuer::from_ca_cert_pem(&self.data.certificate, signing_key)
            .map_err(|_| "invalid root certificate")?;
        let mut params = rcgen::CertificateParams::default();
        params.distinguished_name = rcgen::DistinguishedName::new();
        params.subject_alt_names = vec![rcgen::SanType::URI(
            subject.try_into().map_err(|_| "invalid certificate URI")?,
        )];
        params.is_ca = rcgen::IsCa::ExplicitNoCa;
        params.key_usages = vec![rcgen::KeyUsagePurpose::DigitalSignature];
        params.extended_key_usages = vec![
            rcgen::ExtendedKeyUsagePurpose::ServerAuth,
            rcgen::ExtendedKeyUsagePurpose::ClientAuth,
        ];
        params.use_authority_key_identifier_extension = true;
        // Later than the token's hundred-calendar-year lifetime, including leap days.
        params.not_after = rcgen::date_time_ymd(chrono::Utc::now().year() + 101, 1, 1);
        let certificate = params
            .signed_by(&key, &issuer)
            .map_err(|_| "certificate signing failed")?;
        Ok((certificate, key.serialize_pem()))
    }
    pub(crate) fn add_run_certificate(
        &self,
        identity: &mut RunIdentity,
        object: &str,
        context: &Context,
    ) -> Result<()> {
        let schema = &context
            .core_environment
            .scopes
            .values()
            .flat_map(|s| s.contracts.values())
            .find(|v| v["kind"] == "Operation" && v["metadata"]["name"] == "run.v1")
            .ok_or("missing run contract")?["spec"]["inputSchema"]["properties"]["identity"]["properties"]
            ["files"];
        let names = certificate_names();
        for name in names {
            if schema["properties"].get(name).is_none()
                || schema["required"]
                    .as_array()
                    .is_some_and(|a| a.iter().any(|v| v == name))
            {
                return Err("certificate names differ from held run contract".into());
            }
        }
        let (cert, key) = self.certificate(&self.object_id(object))?;
        identity.pin = Some(Pin::of(cert.der()));
        identity.files.insert(names[0].clone(), cert.pem());
        identity.files.insert(names[1].clone(), key);
        Ok(())
    }
    /// Directly encode independent recipients. No legacy directory or address is created.
    pub(crate) fn guest_identity(&self, object: &str) -> Result<(Value, Pin)> {
        let controller = format!("spiffe://{}/conduit/controller", self.data.trust_domain);
        let subject = self.object_id(object);
        let (cert, key) = self.certificate(&subject)?;
        let public = self.jwks()?.to_string();
        let pin = Pin::of(cert.der());
        Ok((
            json!({
                "workload":{"ca.crt":self.data.certificate,"jwks.json":public,"controller-id":controller,"token":self.signed_token(&subject,&controller)?},
                "gate":{"objectUri":subject,"controller-id":controller,"jwks.json":public,"tls.crt":cert.pem(),"tls.key":key}
            }),
            pin,
        ))
    }
    pub(crate) fn bridge_files(&self, object: &str) -> Result<BTreeMap<String, String>> {
        let controller = format!("spiffe://{}/conduit/controller", self.data.trust_domain);
        let subject = self.object_id(object);
        let (cert, key) = self.certificate(&controller)?;
        Ok(BTreeMap::from([
            ("root.pem".into(), self.data.certificate.clone()),
            ("peer-id".into(), subject.clone()),
            ("bearer".into(), self.signed_token(&controller, &subject)?),
            ("client.pem".into(), cert.pem()),
            ("client.key".into(), key),
        ]))
    }
    pub fn verify(&self, token: Option<&str>, address: &str, state: &State) -> Identity {
        let Some(token) = token else {
            return Identity::None;
        };
        self.verified_object(token, address, state)
            .unwrap_or(Identity::Unreadable)
    }
    fn signed_claims(&self, token: &str) -> Option<Value> {
        let mut parts = token.split('.');
        let (header, payload, signature) = (parts.next()?, parts.next()?, parts.next()?);
        if parts.next().is_some() {
            return None;
        }
        let header_value: Value = serde_json::from_slice(&B64.decode(header).ok()?).ok()?;
        if header_value["alg"] != "ES256" || header_value.get("crit").is_some() {
            return None;
        }
        let signature = Signature::from_slice(&B64.decode(signature).ok()?).ok()?;
        self.key
            .verifying_key()
            .verify(format!("{header}.{payload}").as_bytes(), &signature)
            .ok()?;
        serde_json::from_slice(&B64.decode(payload).ok()?).ok()
    }
    pub(crate) fn is_client_token(&self, value: &str) -> bool {
        self.signed_claims(value.trim())
            .is_some_and(|claims| claims.get("client_id").is_some())
    }
    #[cfg(test)]
    pub(crate) fn client_token_for_audience(
        &self,
        object: &str,
        client: &str,
        address: &str,
    ) -> Result<String> {
        self.sign_claims(&self.object_id(object), address, Some(client))
    }
    fn verified_object(&self, token: &str, address: &str, state: &State) -> Option<Identity> {
        let claims = self.signed_claims(token)?;
        if !claims["aud"].as_array()?.iter().any(|aud| aud == address)
            || claims["iat"].as_i64().is_none()
            || claims["exp"].as_i64()? <= chrono::Utc::now().timestamp()
            || Uuid::parse_str(claims["jti"].as_str()?).is_err()
        {
            return None;
        }
        let prefix = format!("spiffe://{}/conduit/object/", self.data.trust_domain);
        let object_id = claims["sub"].as_str()?.strip_prefix(&prefix)?;
        let id = Uuid::parse_str(object_id).ok()?;
        if id.to_string() != object_id || !exists(state, object_id) {
            return None;
        }
        // IFC-061. A console-founded installation has no loopback client
        // audience, even when a restored document contains legacy admissions.
        if !matches!(state.trust, conduit_controller::authority::Trust::Empty)
            && (claims.get("client_id").is_some()
                || state
                    .objects
                    .iter()
                    .any(|o| o["id"] == object_id && o["kind"] == "Interface"))
        {
            return None;
        }
        let client = if let Some(client) = claims.get("client_id") {
            if !address.starts_with("http://") {
                return None;
            }
            let interface = state.objects.iter().find(|object| {
                object["id"] == object_id
                    && object["kind"] == "Interface"
                    && object.get("spec").is_none()
            })?;
            let admitted = interface["_clients"].as_array()?.iter().find(|held| {
                held["id"]
                    .as_str()
                    .is_some_and(|id| Some(id) == client.as_str())
            })?;
            Some(conduit_controller::access::Client {
                id: admitted["id"].as_str()?.into(),
                name: admitted["name"].as_str()?.into(),
            })
        } else {
            None
        };
        Some(Identity::Object {
            id: object_id.into(),
            client,
        })
    }
}

fn exists(state: &State, id: &str) -> bool {
    state.objects.iter().any(|v| {
        v["id"] == id
            && v.get("spec").is_none()
            && ["Agent", "Interface", "Resource", "Pool"]
                .iter()
                .any(|kind| v["kind"] == *kind)
    })
}

fn certificate_names() -> &'static [String; 2] {
    static NAMES: std::sync::OnceLock<[String; 2]> = std::sync::OnceLock::new();
    NAMES.get_or_init(|| {
        let names = conduit_loader::read_bytes(
            conduit_loader::Syntax::Yaml,
            include_bytes!("../../../../spec/names.yaml"),
        )
        .expect("built-in names")[0]
            .to_json();
        ["certificateFile", "keyFile"].map(|key| {
            names[key]
                .as_str()
                .expect("assigned certificate name")
                .into()
        })
    })
}

#[cfg(test)]
mod certificate_tests {
    use super::*;
    use rustls::pki_types::{CertificateDer, UnixTime, pem::PemObject};
    #[test]
    fn provider_credentials_chain_match_keys_and_outlive_tokens_and_gate_proof_is_controller_only()
    {
        let temp = tempfile::tempdir().unwrap();
        let repository = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let shell = crate::Shell::open(
            &temp.path().join("store"),
            crate::boundary::context(&repository).unwrap(),
            crate::Config {
                controller_https_url: Some("https://controller.test/mcp".into()),
                ..crate::Config::default()
            },
        )
        .unwrap();
        shell.submit(json!({"kind":"first-start","machine":crate::local_machine(BTreeMap::new()).unwrap()}), &crate::MissingExecutor).unwrap();
        let state = shell.state().unwrap();
        let object = state
            .objects
            .iter()
            .find(|o| o["kind"] == "Resource" && o.get("spec").is_none())
            .unwrap()["id"]
            .as_str()
            .unwrap();
        let schema = &shell.context.core_environment.scopes["core"].contracts["run.v1"]["spec"]["inputSchema"]
            ["properties"]["identity"]["properties"];
        let desc = json!({"materializeFor":object,"environmentNames":schema["environment"]["required"],"fileNames":schema["files"]["required"]});
        let own = shell.materialize_identity(&desc).unwrap();
        assert!(
            certificate_names()
                .iter()
                .all(|n| !own.files.contains_key(n) && !own.directory.join(n).exists())
        );
        let identity = shell.materialize_provider_identity(&desc).unwrap().unwrap();
        let names = certificate_names();
        assert_eq!(identity.files.len(), 6);
        assert!(names.iter().all(|n| !identity.directory.join(n).exists()));
        let cert_der =
            CertificateDer::from_pem_slice(identity.files[&names[0]].as_bytes()).unwrap();
        assert!(identity.pin == Some(Pin::of(&cert_der)));
        let next = shell.materialize_provider_identity(&desc).unwrap().unwrap();
        assert!(identity.pin != next.pin);
        assert!(
            names
                .iter()
                .all(|name| identity.files[name] != next.files[name])
        );
        let (_, cert) = x509_parser::parse_x509_certificate(cert_der.as_ref()).unwrap();
        assert!(!cert.is_ca());
        let san = cert.subject_alternative_name().unwrap().unwrap();
        assert!(
            matches!(san.value.general_names.as_slice(), [x509_parser::extensions::GeneralName::URI(uri)] if *uri == shell.authority.object_id(object))
        );
        let usage = cert.key_usage().unwrap().unwrap();
        assert!(usage.value.digital_signature());
        let eku = cert.extended_key_usage().unwrap().unwrap();
        assert!(eku.value.server_auth && eku.value.client_auth);
        let key = rcgen::KeyPair::from_pem(&identity.files[&names[1]]).unwrap();
        assert!(cert.public_key().subject_public_key.data.as_ref() == key.public_key_raw());
        let token = &identity.files[desc["fileNames"][3].as_str().unwrap()];
        let claims: Value =
            serde_json::from_slice(&B64.decode(token.split('.').nth(1).unwrap()).unwrap()).unwrap();
        assert!(cert.validity().not_after.timestamp() >= claims["exp"].as_i64().unwrap());
        let root =
            CertificateDer::from_pem_slice(shell.authority.data.certificate.as_bytes()).unwrap();
        let (_, root_cert) = x509_parser::parse_x509_certificate(root.as_ref()).unwrap();
        assert_eq!(cert.issuer(), root_cert.subject());
        let mut roots = rustls::RootCertStore::empty();
        roots.add(root).unwrap();
        rustls::client::verify_server_cert_signed_by_trust_anchor(
            &rustls::server::ParsedCertificate::try_from(&cert_der).unwrap(),
            &roots,
            &[],
            UnixTime::now(),
            rustls::crypto::ring::default_provider()
                .signature_verification_algorithms
                .all,
        )
        .unwrap();
        let files = shell.authority.bridge_files(object).unwrap();
        let token = &files["bearer"];
        let parts = token.split('.').collect::<Vec<_>>();
        let claims: Value = serde_json::from_slice(&B64.decode(parts[1]).unwrap()).unwrap();
        assert!(
            claims["sub"]
                == format!(
                    "spiffe://{}/conduit/controller",
                    shell.authority.trust_domain()
                )
        );
        assert!(claims["aud"] == json!([shell.authority.object_id(object)]));
        let signature = Signature::from_slice(&B64.decode(parts[2]).unwrap()).unwrap();
        shell
            .authority
            .key
            .verifying_key()
            .verify(format!("{}.{}", parts[0], parts[1]).as_bytes(), &signature)
            .unwrap();
        for address in [
            &shell.config.controller_url,
            shell.config.controller_https_url.as_ref().unwrap(),
            &shell.authority.object_id(object),
        ] {
            assert!(matches!(
                shell.authority.verify(Some(token), address, &state),
                Identity::Unreadable
            ));
        }
        let cert_der = CertificateDer::from_pem_slice(files["client.pem"].as_bytes()).unwrap();
        let (_, cert) = x509_parser::parse_x509_certificate(cert_der.as_ref()).unwrap();
        assert!(
            matches!(cert.subject_alternative_name().unwrap().unwrap().value.general_names.as_slice(), [x509_parser::extensions::GeneralName::URI(uri)] if *uri == claims["sub"].as_str().unwrap())
        );
    }
}
