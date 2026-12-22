//! In-memory client protocol for conformance. No Store, file, transport or
//! platform signer. The caller publishes a complete step or discards it.
use super::*;
use conduit_controller::{
    Context, Input, access,
    confirmation::{self, Effect, Requirement, Resolved, Review},
    step_reviewed,
};
use p256::ecdsa::{Signature, SigningKey, signature::Signer};
use zeroize::Zeroizing;

const INVALID: &str = "CLT-010: the case needs a fresh invitation and matching device evidence";
const ROOT: &str = "CNF-002: found the case from an empty installation first";
const CLIENT: &str = "IFC-032: the case has no active request signer for this client";

fn string(v: &Value) -> Result<&str> {
    v.as_str().ok_or_else(|| INVALID.into())
}

struct Device {
    peer: Peer,
    signer: SigningKey,
}

impl Device {
    fn new(role: &str, reservation: &str) -> Result<Self> {
        let seed = Sha256::digest(format!("conduit/case/{role}/{reservation}"));
        Ok(Self {
            signer: SigningKey::from_bytes(&seed).map_err(|_| INVALID)?,
            peer: Peer {
                program: Sha256::digest(seed)[..20].try_into().unwrap(),
            },
        })
    }

    fn point(&self) -> String {
        B64.encode(
            self.signer
                .verifying_key()
                .to_encoded_point(false)
                .as_bytes(),
        )
    }

    fn fingerprint(&self) -> Comparison {
        Comparison(
            Sha256::digest(
                self.signer
                    .verifying_key()
                    .to_encoded_point(false)
                    .as_bytes(),
            )
            .into(),
        )
    }

    fn sign(&self, bytes: &[u8]) -> String {
        let sig: Signature = self.signer.sign(bytes);
        B64.encode(sig.to_der().as_bytes())
    }

    fn signed(&self, domain: &str, mut payload: Value) -> Result<Value> {
        payload["signature"] = json!(self.sign(&canonical(&json!([domain, payload]))?));
        Ok(payload)
    }

    fn compared(&self, evidence: &Value, subject: &str, reserved: &str) -> Result<String> {
        let facts = &evidence["items"][0]["item"]["value"];
        let point = self.point();
        if *facts
            != json!({"interfaceId":subject,"clientId":reserved,"kind":"device-p256","publicKey":point})
            || evidence["items"][1]["item"]["value"] != hex_prefix(self.fingerprint())
        {
            return Err(INVALID.into());
        }
        Ok(point)
    }

    fn prove(&self, challenge: &Value, hardware: bool) -> Result<Possession> {
        let mut payload = challenge.clone();
        payload.as_object_mut().ok_or(INVALID)?.remove("clientId");
        payload["publicKey"] = json!(self.point());
        let mut body = json!({"proof":self.signed("enroll-v1",payload)?});
        if hardware {
            body["custody"] = json!("hardware");
        }
        serde_json::from_value(body).map_err(|_| INVALID.into())
    }
}

/// The signers and private invitation deliveries belong to one case only.
/// No serializable value handed to a case contains either.
#[derive(Default)]
pub struct Clients {
    controller: String,
    root: String,
    primary: String,
    confirmer: Option<(String, Device)>,
    devices: BTreeMap<String, Device>,
    invitations: BTreeMap<String, Zeroizing<String>>,
}

pub struct Exchange<'a> {
    clients: &'a mut Clients,
    context: &'a Context,
    now: Time,
    draws: Draws,
}

impl Clients {
    fn pin(&self, controller: Option<&str>) -> Result<()> {
        if controller != Some(&self.controller) {
            return Err(INVALID.into());
        }
        Ok(())
    }

    #[cfg(test)]
    pub(super) fn fixture(ids: &Value, peer: Peer, primary: SigningKey, key: SigningKey) -> Self {
        let request = ids["client"].as_str().unwrap().to_owned();
        Self {
            controller: ids["controller"].as_str().unwrap().into(),
            root: ids["interface"].as_str().unwrap().into(),
            primary: request.clone(),
            devices: BTreeMap::from([(
                request,
                Device {
                    peer,
                    signer: primary,
                },
            )]),
            confirmer: Some((
                ids["key"].as_str().unwrap().into(),
                Device { peer, signer: key },
            )),
            invitations: BTreeMap::new(),
        }
    }

    #[cfg(test)]
    pub(super) fn delivery(&mut self, subject: &str) -> Zeroizing<String> {
        self.invitations.remove(subject).unwrap()
    }

    pub fn exchange<'a>(
        &'a mut self,
        context: &'a Context,
        time: &str,
        step: usize,
        ids: Vec<String>,
    ) -> Result<Exchange<'a>> {
        Ok(Exchange {
            clients: self,
            context,
            now: instant(time)?.with_timezone(&Utc),
            draws: Draws::Case {
                ids: ids.into_iter(),
                step,
                next: 0,
            },
        })
    }
}

struct Answered {
    issued: act::Issued,
    challenge: String,
    token: String,
}

impl Answered {
    fn proof(&self) -> Proof<'_> {
        Proof {
            challenge: &self.challenge,
            token: &self.token,
        }
    }
}

impl Exchange<'_> {
    // State-only steps have no document commit. Their proposals stay local.
    // A returned Transition carries its approval facts ahead of dispatch.
    fn record(&mut self, state: &mut State, batch: &mut Batch, start: usize) -> Result<()> {
        audit::notices_with(state, batch, start, &mut self.draws, || self.now)
    }

    /// Complete the same console transaction as the writer. The ordinary
    /// first-start proposal supplies the resolved root, never an admission.
    pub fn found(&mut self, input: Value, proposal: &State) -> Result<State> {
        let controller = input["trustDomain"].as_str().ok_or(ROOT)?;
        let root = interface(proposal, "root")?;
        let key = Device::new("confirmer", controller)?;
        let primary = Device::new("founding-client", controller)?;
        let mut compare = |device: &Device, name, purpose| {
            let check = ConsoleDevice::begin_with(
                controller,
                root,
                purpose,
                device.peer,
                self.now,
                &mut self.draws,
            )?;
            let proof = device.prove(check.challenge(), purpose == Purpose::EnrollConfirmer)?;
            check.compare_with(name, proof, device.fingerprint(), self.now, &mut self.draws)
        };
        let devices = (
            compare(&key, "confirmer", Purpose::EnrollConfirmer)?,
            compare(&primary, "primary", Purpose::EnrollClient)?,
        );
        let mut state = State::default();
        let display = recovery::begin(
            &mut state,
            self.context,
            input.clone(),
            devices,
            1,
            self.now,
            &mut self.draws,
        )?;
        let completion = key.sign(display.completion.signing_bytes());
        let mut batch = Batch::default();
        recovery::complete(
            &mut state,
            &mut batch,
            self.context,
            1,
            ConsoleSignatures {
                display: &display,
                completion: &completion,
                admission: None,
            },
            self.now,
            &mut self.draws,
        )?;
        self.record(&mut state, &mut batch, 0)?;
        validate(&state)?;
        let a = state.trust.active()?;
        self.clients.controller = controller.into();
        self.clients.root = root.into();
        self.clients.primary = a.clients.keys().next().ok_or(ROOT)?.clone();
        self.clients.confirmer = Some((a.keys.keys().next().ok_or(ROOT)?.clone(), key));
        self.clients
            .devices
            .insert(self.clients.primary.clone(), primary);
        Ok(state)
    }

    // Sign the actual method, route, key, body and challenge headers on
    // a fresh connection. Only Connection::verify can return the Principal.
    fn request(
        &mut self,
        state: &State,
        client: &str,
        path: &str,
        body: &Value,
        metadata: &[(&str, &str)],
    ) -> Result<Principal> {
        let device = self.clients.devices.get(client).ok_or(CLIENT)?;
        let a = state.trust.active()?;
        let interface = &a.clients.get(client).ok_or(CLIENT)?.interface;
        let mut connection = Connection::admitted(device.peer, state)?;
        let challenge = connection.challenge_with(state, self.now, &mut self.draws)?;
        let mut fields = challenge.split('"').skip(1).step_by(2);
        self.clients.pin(fields.next())?;
        let mut envelope = json!({"controller":self.clients.controller, "client":client, "interface":interface,
            "nonce":fields.next().ok_or(CLIENT)?, "expires":fields.next().ok_or(CLIENT)?});
        let body = canonical(body)?;
        let mut headers = BTreeMap::new();
        for (name, value) in [
            ("conduit-interface", interface.as_str()),
            ("conduit-client", client),
        ]
        .into_iter()
        .chain(metadata.iter().copied())
        {
            headers.insert(name.to_owned(), B64.encode(canonical(&value)?));
        }
        let mut payload = envelope.clone();
        payload["method"] = json!("POST");
        payload["path"] = json!(path);
        payload["headers"] = json!(headers);
        payload["bodyHash"] = json!(digest(&body));
        envelope["signature"] = json!(device.sign(&canonical(&json!(["request-v1", payload]))?));
        connection.verify(
            state,
            self.now,
            Request {
                method: "POST",
                path,
                headers: &headers.into_iter().collect::<Vec<_>>(),
                body: &body,
                authorization: &format!("Conduit {}", B64.encode(canonical(&envelope)?)),
            },
        )
    }

    fn approve(
        &mut self,
        state: &mut State,
        client: &str,
        op: &Operation,
        key: Option<&str>,
        plan: &Resolved,
    ) -> Result<Answered> {
        let body = json!({"operation":op.operation,"route":op.route,"inputs":op.inputs});
        let headers = key.map(|k| ("conduit-idempotency-key", k));
        let who = self.request(
            state,
            client,
            "/client/challenge",
            &body,
            headers.as_slice(),
        )?;
        let request = Confirmation {
            context: self.context,
            who: &who,
            operation: op,
            key,
        };
        let (mut issued, response) = Pending::default().issue(
            state,
            &request,
            plan,
            self.now,
            dispatch::Call::default(),
            &mut self.draws,
        )?;
        let challenge = &response["challenge"];
        let (id, signer) = self.clients.confirmer.as_ref().ok_or(ROOT)?;
        let mut answer = challenge.clone();
        for field in ["prompt", "requiredKeyClass", "destroysData"] {
            answer.as_object_mut().ok_or(INVALID)?.remove(field);
        }
        let primary = self.clients.primary.clone();
        answer["client"] = json!(primary);
        answer["keyId"] = json!(id);
        answer["decision"] = json!("approve");
        let answer = signer.signed("answer-v1", answer)?;
        let root = self.request(state, &primary, "/client/answer", &answer, &[])?;
        issued.approve(state, self.context, &root, plan, answer, self.now)?;
        Ok(Answered {
            issued,
            challenge: string(&challenge["challengeId"])?.into(),
            token: string(&response["requestToken"])?.into(),
        })
    }

    fn operation(
        &mut self,
        state: &State,
        client: &str,
        op: &Operation,
        key: Option<&str>,
        answer: Option<&Answered>,
    ) -> Result<Principal> {
        let mut headers = vec![("conduit-route", op.route.as_str())];
        if let Some(k) = key {
            headers.push(("conduit-idempotency-key", k));
        }
        if let Some(a) = answer {
            headers.push(("conduit-challenge-id", &a.challenge));
            headers.push(("conduit-request-token", &a.token));
        }
        self.request(
            state,
            client,
            &format!("/operations/{}", op.operation),
            &op.inputs,
            &headers,
        )
    }

    fn management(
        &mut self,
        state: &mut State,
        batch: &mut Batch,
        client: &str,
        op: Operation,
    ) -> Result<(Execution, Option<invitation::Handoff>)> {
        let who = self.operation(state, client, &op, None, None)?;
        let plan = op.plan(state, self.context, &who, self.now)?;
        let (requirement, terms) = plan.resolve(state, None, self.now)?;
        let start = state.trust.active()?.notices.len();
        let answer = self.approve(state, client, &op, None, &Resolved { requirement, terms })?;
        self.record(state, batch, start)?;
        let who = self.operation(state, client, &op, None, Some(&answer))?;
        let request = Confirmation {
            context: self.context,
            who: &who,
            operation: &op,
            key: None,
        };
        let (result, _, delivery) = request.execute(
            (state, batch),
            Some(&answer.proof()),
            Some(&answer.issued),
            None,
            self.now,
            &mut self.draws,
        )?;
        Ok((result, delivery))
    }

    fn creation<'a, 'b>(
        &self,
        before: &'a State,
        invocations: &'b [Value],
    ) -> Result<(&'b Value, &'a Value)> {
        let registration = invocations
            .last()
            .filter(|v| {
                v["boundary"] == "register-project"
                    && v["state"] == "succeeded"
                    && v["caller"] == self.clients.root
                    && v["sender"] == self.clients.root
                    && v["operation"] == format!("{}#register.v1", self.context.core_package)
                    && !before.invocations.iter().any(|old| old["id"] == v["id"])
            })
            .ok_or(INVALID)?;
        let grant = before
            .objects
            .iter()
            .find(|o| {
                o["id"] == registration["conduit"]
                    && access::current_management_grant(
                        before,
                        &self.clients.root,
                        o["id"].as_str().unwrap_or_default(),
                        "register.v1",
                    )
                    && access::unexpired(o, &timestamp(self.now))
            })
            .ok_or(INVALID)?;
        Ok((registration, grant))
    }

    /// Until the durable proposal boundary lands, the portable registration
    /// transition is the unpublished creation trial. Bind its exact digest,
    /// resolved IDs and invitation commitments in one signed act.
    pub fn created(&mut self, before: &State, state: &mut State) -> Result<()> {
        let start = state.trust.active()?.notices.len();
        self.activate(before, state)?;
        self.record(state, &mut Batch::default(), start)
    }

    // A store writer projects the same notices at commit.
    pub(super) fn activate(&mut self, before: &State, state: &mut State) -> Result<()> {
        let new: Vec<_> = state
            .objects
            .iter()
            .filter(|o| {
                o["kind"] == "Interface"
                    && o.get("spec").is_none()
                    && !before
                        .allocated_ids
                        .contains(o["id"].as_str().unwrap_or_default())
            })
            .map(|o|json!({"kind":"Interface","name":o["name"],"id":o["id"],"revision":o["revision"]}))
            .collect();
        if new.is_empty() {
            return Ok(());
        }
        let root = self.clients.root.clone();
        let primary = self.clients.primary.clone();
        let (registration, grant) = self.creation(before, &state.invocations)?;
        let invocation = registration["id"].clone();
        let expires = self.now + Duration::minutes(5);
        let mut deliveries = vec![];
        let mut commitments = vec![];
        for object in &new {
            let subject = string(&object["id"])?;
            let code = Zeroizing::new(self.draws.nonce()?);
            commitments.push(json!({"installation":self.clients.controller, "interfaceId":subject,
                "purpose":Purpose::EnrollClient,"expires":timestamp(expires),"verifier":digest(code.as_bytes())}));
            deliveries.push((subject, code));
        }
        let op = Operation {
            operation: "register.v1".into(),
            route: string(&grant["local_name"])?.into(),
            inputs: json!({"digest":registration["digest"],"invitations":commitments}),
        };
        let plan = Resolved {
            requirement: Requirement::controller(self.context, &op.operation)?
                .with(Effect::Signed)?,
            terms: json!({"installation":self.clients.controller,"interface":root,"caller":root,"client":primary,
                "operation":registration["operation"],"inputs":op.inputs,"targets":new,
                "conduits":[{"id":grant["id"],"revision":grant["revision"],"terms":grant}],
                "constraints":{"registration":invocation},"effects":["Register the project and activate its invitations"],
                "destroysData":false, "requiredKeyClass":"any"}),
        };
        let answer = self.approve(state, &primary, &op, None, &plan)?;
        let who = self.operation(state, &primary, &op, None, Some(&answer))?;
        let verified = answer.issued.at_dispatch(state, &who, &plan, self.now)?;
        let approval = verified.id.clone();
        confirmation::spend(state, &plan, verified, &invocation, &timestamp(self.now))?;
        for (subject, code) in deliveries {
            let id = self.draws.fresh(state)?;
            let a = state.trust.active_mut()?;
            a.invitations.insert(
                digest(code.as_bytes()),
                Invitation {
                    subject: subject.into(),
                    purpose: Purpose::EnrollClient,
                    expires: timestamp(expires),
                    challenge: None,
                    issuance: Some(Issuance {
                        id,
                        installation: a.controller.clone(),
                        requester: primary.clone(),
                        generation: a.clients[&primary].generation,
                        grant: string(&grant["id"])?.into(),
                        approval: approval.clone(),
                        delivered: true,
                    }),
                },
            );
            self.clients.invitations.insert(subject.into(), code);
        }
        Ok(())
    }

    pub(super) fn issuer(&self, state: &State, subject: &str) -> Result<(String, String)> {
        // IFC-064 row 14. Even root cannot issue on behalf of an existing
        // Interface. The requesting device must be able to claim delivery.
        let a = state.trust.active()?;
        let requester = a
            .clients
            .iter()
            .find(|(id, c)| {
                c.interface == subject
                    && a.client_status(c) == "active"
                    && self.clients.devices.contains_key(*id)
            })
            .ok_or(CLIENT)?
            .0
            .clone();
        let route = state
            .objects
            .iter()
            .find(|g| {
                g["kind"] == "Conduit"
                    && access::current_management_grant(
                        state,
                        subject,
                        g["id"].as_str().unwrap_or_default(),
                        "invite-client.v1",
                    )
                    && access::unexpired(g, &timestamp(self.now))
            })
            .ok_or(CLIENT)?;
        Ok((requester, string(&route["local_name"])?.into()))
    }

    fn invitation(
        &mut self,
        state: &mut State,
        batch: &mut Batch,
        subject: &str,
        name: &str,
    ) -> Result<Zeroizing<String>> {
        if let Some(code) = self.clients.invitations.remove(subject) {
            return Ok(code);
        }
        let (requester, route) = self.issuer(state, subject)?;
        let op = Operation {
            operation: "invite-client.v1".into(),
            route,
            inputs: json!({"interface":name}),
        };
        let (result, delivery) = self.management(state, batch, &requester, op)?;
        let who = self.request(
            state,
            &requester,
            "/client/evidence",
            &json!({"invitationId":result.output["invitationId"]}),
            &[],
        )?;
        let start = state.trust.active()?.notices.len();
        let code = delivery.ok_or(INVALID)?.take(state, &who, self.now)?;
        self.record(state, batch, start)?;
        Ok(code)
    }

    pub fn admit(&mut self, state: &mut State, interface_name: &str, name: &str) -> Result<Value> {
        let subject = interface(state, interface_name)?.to_owned();
        let mut batch = Batch::default();
        let code = self.invitation(state, &mut batch, &subject, interface_name)?;
        let contact: FirstContact =
            serde_json::from_value(json!({"invitation":*code,"subject":subject,
            "purpose":Purpose::EnrollClient,"kind":"device-p256"}))
            .map_err(|_| INVALID)?;
        let peer = Peer { program: [3; 20] };
        let start = state.trust.active()?.notices.len();
        let challenge = join::redeem(state, peer, contact, self.now, &mut self.draws)??;
        self.clients.pin(challenge["controller"].as_str())?;
        let reserved = string(&challenge["clientId"])?;
        let device = Device {
            peer,
            ..Device::new("joining-client", reserved)?
        };
        let proof = device.prove(&challenge, false)?;
        let pending = join::prove(state, peer, proof, self.now, &mut self.draws)??;
        let join = string(&pending["join"])?;
        let primary = self.clients.primary.clone();
        let root = self.request(
            state,
            &primary,
            "/client/evidence",
            &json!({"enrollment":join}),
            &[],
        )?;
        let evidence = invitation::pending_evidence(state, &root, join, self.now)?;
        let a = state.trust.active_mut()?;
        invitation::read_record(a, &root, self.now, "succeeded");
        a.notices.last_mut().ok_or(INVALID)?["enrollment"] = json!(join);
        self.record(state, &mut batch, start)?;
        let point = device.compared(&evidence, &subject, reserved)?;
        let op = Operation {
            operation: "admit-client.v1".into(),
            route: "management".into(),
            inputs: json!({"interface":interface_name,"name":name,"deviceKind":"device-p256","publicKey":point,"join":join}),
        };
        let (receipt, _) = self.management(state, &mut batch, &primary, op)?;
        validate(state)?;
        self.clients.devices.insert(reserved.into(), device);
        Ok(receipt.output)
    }

    pub fn machine_evidence(&mut self, trial: &mut Transition, action: &str) -> Result<Value> {
        let state = &mut trial.state;
        let client = self.clients.primary.clone();
        let body = json!({"action":action});
        let who = self.request(state, &client, "/client/evidence", &body, &[])?;
        let start = state.trust.active()?.notices.len();
        let value = invitation::read_action(state, &mut trial.feed, &who, action, None, self.now)??;
        self.record(state, &mut trial.feed, start)?;
        Ok(value)
    }

    pub fn invoke(&mut self, state: State, input: Input) -> Result<Transition> {
        self.invoke_with_reading(state, input, None)
    }

    pub fn invoke_with_reading(
        &mut self,
        mut state: State,
        mut input: Input,
        mut reading: Option<conduit_controller::admission::RuntimeReading>,
    ) -> Result<Transition> {
        let Input::Invoke { request, key, .. } = &mut input else {
            return Err(CLIENT.into());
        };
        let access::Identity::Object { id, client } = &request.identity else {
            return conduit_controller::step_owned(state, input, self.context);
        };
        let signer = match client {
            Some(c) if request.identity.is_current(&state) => c.id.clone(),
            None if id == &self.clients.root => self.clients.primary.clone(),
            _ => return conduit_controller::step_owned(state, input, self.context),
        };
        let (route, operation) = request.tool.split_once('.').ok_or(CLIENT)?;
        let op = Operation {
            route: route.into(),
            operation: operation.into(),
            inputs: request.arguments.clone(),
        };
        let key = key.clone();
        let who = self.operation(&state, &signer, &op, key.as_deref(), None)?;
        request.identity = dispatch::identity(&state, &who)?;
        if signer != self.clients.primary {
            return conduit_controller::step_owned(state, input, self.context);
        }
        // Only a plan actually presented by the controller can be signed.
        // Discard the preview when a root grant opening needs approval.
        let mut plan = None;
        let preview = step_reviewed(
            state.clone(),
            input.clone(),
            self.context,
            Some(Review {
                verify: &mut |_, resolved| {
                    plan = Some(resolved.clone());
                    Ok(None)
                },
            }),
        )?;
        let Some(plan) = plan else { return Ok(preview) };
        let first = state.records.len();
        let start = state.trust.active()?.notices.len();
        let answer = self.approve(&mut state, &signer, &op, key.as_deref(), &plan)?;
        let mut batch = Batch::default();
        self.record(&mut state, &mut batch, start)?;
        let notices = state.records[first..].to_vec();
        let who = self.operation(&state, &signer, &op, key.as_deref(), Some(&answer))?;
        let mut t = step_reviewed(
            state,
            input,
            self.context,
            Some(Review {
                verify: &mut |s, resolved| {
                    let mut verified = answer.issued.at_dispatch(s, &who, resolved, self.now)?;
                    if let Some(reading) = reading.take()
                        && let Some(id) = resolved.terms["inputs"]["action"].as_str()
                        && let Some(challenge) =
                            HostChallenge::for_dispatch(s, id, &timestamp(self.now))
                    {
                        verified.live = Some(challenge.bind(reading));
                    }
                    Ok(Some(verified))
                },
            }),
        )?;
        t.records.splice(..0, notices);
        t.feed.prepend(batch);
        Ok(t)
    }
}

fn interface<'a>(state: &'a State, name: &str) -> Result<&'a str> {
    state
        .objects
        .iter()
        .find(|o| {
            o["kind"] == "Interface"
                && o["name"] == name
                && o.get("spec").is_none()
                && o["state"] != "retired"
        })
        .and_then(|o| o["id"].as_str())
        .ok_or_else(|| INVALID.into())
}

fn hex_prefix(comparison: Comparison) -> String {
    comparison.0[..4]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn founded_client_checks_pin_draws_and_private_comparison() {
        let clients = Clients {
            controller: "installation".into(),
            ..Default::default()
        };
        clients.pin(Some("installation")).unwrap();
        assert!(clients.pin(Some("other")).is_err());
        let mut draws = Draws::Case {
            ids: vec!["one".into(), "one".into()].into_iter(),
            step: 0,
            next: 0,
        };
        let mut state = State::default();
        draws.fresh(&mut state).unwrap();
        assert!(draws.fresh(&mut state).is_err());
        assert!(draws.id().is_err());
        assert_ne!(draws.nonce().unwrap(), draws.nonce().unwrap());

        let device = Device::new("joining-client", "reserved").unwrap();
        let evidence = json!({"items":[
            {"item":{"value":{"interfaceId":"subject","clientId":"reserved",
                "kind":"device-p256","publicKey":device.point()}}},
            {"item":{"value":hex_prefix(device.fingerprint())}}]});
        let compare = |e: &Value| device.compared(e, "subject", "reserved");
        assert_eq!(compare(&evidence).unwrap(), device.point());
        for field in ["interfaceId", "clientId", "kind", "publicKey"] {
            let mut wrong = evidence.clone();
            wrong["items"][0]["item"]["value"][field] = json!("other");
            assert!(compare(&wrong).is_err(), "{field}");
        }
        let mut wrong = evidence;
        wrong["items"][1]["item"]["value"] = json!("other");
        assert!(compare(&wrong).is_err());
    }

    #[test]
    fn founded_client_creation_requires_a_new_root_registration_and_current_grant() {
        let ctx = console::tests::context();
        let mut before =
            conduit_controller::step(&State::default(), console::tests::first_start(), &ctx)
                .unwrap()
                .state;
        let mut clients = Clients {
            root: interface(&before, "root").unwrap().into(),
            ..Default::default()
        };
        let registration = json!({"id":"new","boundary":"register-project","state":"succeeded",
            "caller":clients.root,"sender":clients.root,"operation":format!("{}#register.v1",ctx.core_package),
            "conduit":"id-6"});
        let mut exchange = clients
            .exchange(&ctx, "2030-01-01T00:00:00Z", 1, vec![])
            .unwrap();
        // Re-registering the same objects must not activate a new invitation.
        exchange.activate(&before, &mut before.clone()).unwrap();
        let valid =
            |before: &State, v: &Value| exchange.creation(before, std::slice::from_ref(v)).is_ok();
        assert!(valid(&before, &registration));
        for field in [
            "boundary",
            "state",
            "caller",
            "sender",
            "operation",
            "conduit",
        ] {
            let mut wrong = registration.clone();
            wrong[field] = json!("other");
            assert!(!valid(&before, &wrong), "{field}");
        }
        before.invocations.push(registration.clone());
        assert!(!valid(&before, &registration), "repeat");
        before.invocations.pop();
        let grant = before
            .objects
            .iter()
            .position(|o| o["id"] == "id-6")
            .unwrap();
        before.objects[grant]["expires"] = json!("2030-01-01T00:00:00Z");
        assert!(!valid(&before, &registration), "expired");
        before.objects[grant]
            .as_object_mut()
            .unwrap()
            .remove("expires");
        before.objects[grant]["open"] = json!(false);
        assert!(!valid(&before, &registration), "closed");
    }
}
