//! Console-only CNF-002/008 transactions. No client request can construct
//! the console writer. Only verification material crosses the durable boundary.
use super::*;
use conduit_controller::{Context, Input, step_owned};
use p256::elliptic_curve::subtle::ConstantTimeEq;

const REFUSED: &str =
    "CNF-001: recovery needs an unused code and the compared replacement key at this console";
const ATTEMPTS: u8 = 5;

pub struct ConsoleDevice {
    challenge: Value,
    program: [u8; 20],
}

/// The fields are private. The only constructor verifies the fresh local
/// challenge and the independent comparison before accepting the device.
pub struct Compared {
    controller: String,
    subject: String,
    purpose: Purpose,
    device: Device,
    expires: String,
}

impl ConsoleDevice {
    pub fn begin(
        controller: &str,
        root: &str,
        purpose: Purpose,
        peer: Peer,
        now: Time,
    ) -> Result<Self> {
        Self::begin_with(controller, root, purpose, peer, now, &mut Draws::Live)
    }

    pub(super) fn begin_with(
        controller: &str,
        root: &str,
        purpose: Purpose,
        peer: Peer,
        now: Time,
        draws: &mut Draws,
    ) -> Result<Self> {
        let r = Reservation {
            nonce: draws.nonce()?,
            program: peer.program,
            client_id: (purpose == Purpose::EnrollClient)
                .then(|| draws.id())
                .transpose()?,
            expires: timestamp(now + Duration::seconds(60)),
        };
        Ok(Self {
            challenge: join::challenge(controller, purpose, root, &r),
            program: peer.program,
        })
    }

    pub fn challenge(&self) -> &Value {
        &self.challenge
    }

    pub fn compare(
        self,
        name: &str,
        response: Possession,
        fingerprint: Comparison,
        now: Time,
    ) -> Result<Compared> {
        self.compare_with(name, response, fingerprint, now, &mut Draws::Live)
    }

    pub(super) fn compare_with(
        self,
        name: &str,
        response: Possession,
        fingerprint: Comparison,
        now: Time,
        draws: &mut Draws,
    ) -> Result<Compared> {
        let (public_key, class, mut possession) = response.verify(self.challenge.clone(), now)?;
        if !fingerprint.matches(&public_key) || !conduit_controller::valid_machine_name(name) {
            return Err(
                "CLT-010: a valid name and matching device-p256 fingerprint are required".into(),
            );
        }
        let id = self.challenge["clientId"]
            .as_str()
            .map(str::to_owned)
            .map_or_else(|| draws.id(), Ok)?;
        possession["program"] = json!(self.program);
        let device = Device {
            id,
            name: name.into(),
            public_key,
            program: self.program,
            class,
            possession,
        };
        Ok(Compared {
            controller: response.proof.controller,
            subject: response.proof.subject,
            purpose: response.proof.purpose,
            expires: response.proof.expires,
            device,
        })
    }
}

pub struct Display {
    pub transaction: String,
    pub completion: console::Message,
    pub admission: Option<console::Message>,
}

pub struct ConsoleSignatures<'a> {
    pub display: &'a Display,
    pub completion: &'a str,
    pub admission: Option<&'a str>,
}

/// Non-clonable, non-serializable, and returned only by a successful commit.
/// A lost result leaves the generation unconfirmed, never reprintable.
pub struct PrivateCodes {
    generation: String,
    values: Vec<String>,
}

impl PrivateCodes {
    /// Preparing a response is not an acknowledgment of receipt. A lost
    /// socket response leaves this generation unconfirmed and unreplayable.
    pub(super) fn into_response(self, receipt: &mut Value) {
        receipt["codes"] = json!(self.values);
    }
}

fn verifier(controller: &str, generation: &str, value: &str) -> Result<String> {
    Ok(digest(canonical(&(
        "recovery-code",
        controller,
        generation,
        value,
    ))?))
}

pub(super) fn issue(
    controller: &str,
    generation: &str,
    draws: &mut Draws,
) -> Result<(Codes, PrivateCodes)> {
    let mut verifiers = BTreeSet::new();
    let mut values = vec![];
    for _ in 0..8 {
        let code = draws.nonce()?;
        if !verifiers.insert(verifier(controller, generation, &code)?) {
            return Err("CNF-007: new codes must be distinct".into());
        }
        values.push(code);
    }
    Ok((
        Codes {
            generation: generation.into(),
            verifiers,
            delivery: Delivery::Unconfirmed,
        },
        PrivateCodes {
            generation: generation.into(),
            values,
        },
    ))
}

impl PrivateCodes {
    pub fn generation(&self) -> &str {
        &self.generation
    }
}

fn prepare(
    state: &mut State,
    controller: &str,
    root: &str,
    key: Compared,
    client: Option<Compared>,
    now: Time,
    draws: &mut Draws,
) -> Result<Ceremony> {
    for (item, purpose) in std::iter::once((&key, Purpose::EnrollConfirmer))
        .chain(client.as_ref().map(|c| (c, Purpose::EnrollClient)))
    {
        if item.controller != controller
            || item.subject != root
            || item.purpose != purpose
            || now >= instant(&item.expires)?
            || !state.allocated_ids.insert(item.device.id.clone())
        {
            return Err(REFUSED.into());
        }
    }
    if key.device.class != Class::HardwareClaimed
        || client
            .as_ref()
            .is_some_and(|c| c.device.public_key == key.device.public_key)
    {
        return Err(
            "CNF-001: compare a hardware-held root key distinct from the client key".into(),
        );
    }
    Ok(Ceremony {
        id: draws.fresh(state)?,
        generation: draws.fresh(state)?,
        controller: controller.into(),
        root: root.into(),
        enrollment: key.device,
        admission: client.map(|c| c.device),
        expires: timestamp(now + Duration::minutes(5)),
        nonce: draws.nonce()?,
        admission_nonce: draws.nonce()?,
    })
}

fn current(state: &State) -> Result<&Ceremony> {
    match &state.trust {
        Trust::Founding { ceremony, .. } => Ok(ceremony),
        Trust::Active(a) => a.recovery.as_ref().ok_or_else(|| REFUSED.into()),
        Trust::Empty => Err(REFUSED.into()),
    }
}

fn admission(d: &Device) -> console::Admission<'_> {
    console::Admission {
        id: &d.id,
        name: &d.name,
        public_key: &d.public_key,
        cdhash: d.program,
    }
}

fn first(input: &Value) -> Result<Input> {
    serde_json::from_value(input.clone())
        .map_err(|_| "CNF-002: incomplete first-start input".into())
}

fn previous(a: &Authority) -> (BTreeSet<String>, BTreeSet<String>) {
    (
        a.clients
            .iter()
            .filter(|(_, c)| c.interface == a.root && !c.removed)
            .map(|(id, _)| id.clone())
            .collect(),
        a.keys
            .iter()
            .filter(|(_, k)| k.interface == a.root && k.revoked.is_none())
            .map(|(id, _)| id.clone())
            .collect(),
    )
}

// Reconstruct the challenge from the writer's current snapshot both when
// displaying terms and when committing. A changed active set breaks the proof.
fn resolve(
    state: &State,
    context: &Context,
    epoch: u64,
    now: Time,
    proof: Option<&ConsoleSignatures<'_>>,
) -> Result<Display> {
    let c = current(state)?;
    join::check_devices(c)?;
    let key = &c.enrollment;
    let start;
    let (clients, keys);
    let transaction = match &state.trust {
        Trust::Founding { first_start, .. } => {
            start = first(first_start)?;
            console::Transaction::Founding {
                context,
                first_start: &start,
                admission: admission(c.admission.as_ref().ok_or(REFUSED)?),
                generation: &c.generation,
            }
        }
        Trust::Active(a) => {
            (clients, keys) = previous(a);
            if a.bound(&key.public_key)
                || c.admission.as_ref().is_some_and(|d| {
                    a.bound(&d.public_key)
                        || a.clients.values().any(|old| {
                            old.interface == a.root && !old.removed && old.name == d.name
                        })
                })
            {
                return Err(
                    "CNF-008: replacement needs fresh public keys and an unused client name".into(),
                );
            }
            console::Transaction::Recovery {
                generation: &c.generation,
                freeze_clients: &clients,
                revoke_keys: &keys,
            }
        }
        Trust::Empty => return Err(REFUSED.into()),
    };
    let challenge = console::Challenge {
        controller: &c.controller,
        root: &c.root,
        epoch,
        transaction_id: &c.id,
        transaction,
        signer: console::RootKey {
            id: &key.id,
            name: &key.name,
            public_key: &key.public_key,
            custody: match key.class {
                Class::HardwareClaimed => console::Custody::HardwareClaimed,
                Class::Software => console::Custody::Software,
            },
        },
        nonce: &c.nonce,
        expires: &c.expires,
    };
    let completion = challenge.message(now)?;
    if let Some(s) = proof {
        if s.display.transaction != c.id {
            return Err(REFUSED.into());
        }
        challenge.verify(now, s.display.completion.signing_bytes(), s.completion)?;
    }
    let separate = matches!(state.trust, Trust::Active(_)) && c.admission.is_some();
    let extra = if separate {
        let another = console::Challenge {
            transaction: console::Transaction::RecoveryAdmission(admission(
                c.admission.as_ref().ok_or(REFUSED)?,
            )),
            nonce: &c.admission_nonce,
            ..challenge
        };
        if let Some(s) = proof {
            let bytes = s.display.admission.as_ref().ok_or(REFUSED)?.signing_bytes();
            another.verify(now, bytes, s.admission.ok_or(REFUSED)?)?;
        }
        Some(another.message(now)?)
    } else {
        if proof.is_some_and(|s| s.admission.is_some() || s.display.admission.is_some()) {
            return Err(REFUSED.into());
        }
        None
    };
    Ok(Display {
        transaction: c.id.clone(),
        completion,
        admission: extra,
    })
}

pub(super) fn complete(
    state: &mut State,
    batch: &mut Batch,
    context: &Context,
    epoch: u64,
    proof: ConsoleSignatures<'_>,
    now: Time,
    draws: &mut Draws,
) -> Result<PrivateCodes> {
    let display = resolve(state, context, epoch, now, Some(&proof))?;
    let c = current(state)?.clone();
    let (codes, private) = issue(&c.controller, &c.generation, draws)?;
    let founding = matches!(&state.trust, Trust::Founding { .. });
    let mut grants = BTreeMap::new();
    match &state.trust {
        Trust::Founding { first_start, .. } => {
            let first = step_owned(State::default(), first(first_start)?, context)?;
            let mut initial = first.state;
            *batch = first.feed;
            if !initial.allocated_ids.is_disjoint(&state.allocated_ids) {
                return Err(REFUSED.into());
            }
            initial.allocated_ids.append(&mut state.allocated_ids);
            *state = initial;
            for grant in state.objects.iter().filter(|o| o["kind"] == "Conduit") {
                grants.insert(grant["id"].as_str().ok_or(REFUSED)?.into(), timestamp(now));
            }
            state.trust = Trust::Active(Box::new(Authority {
                record_source: context.record_source.clone(),
                controller: c.controller.clone(),
                root: c.root.clone(),
                fence: 0,
                clients: BTreeMap::new(),
                keys: BTreeMap::new(),
                approvals: BTreeMap::new(),
                evidence: BTreeMap::new(),
                protected: BTreeMap::new(),
                invitations: BTreeMap::new(),
                pending: BTreeMap::new(),
                codes,
                recovery: None,
                attempts: 0,
                unfinished: BTreeMap::new(),
                notices: vec![],
            }));
        }
        Trust::Active(a) => {
            let (clients, keys) = previous(a);
            let a = state.trust.active_mut()?;
            for id in clients {
                a.cut_client(&id, false)?
            }
            for id in keys {
                a.revoke(
                    &id,
                    Revocation {
                        at: timestamp(now),
                        reason: "loss".into(),
                        suspected_since: None,
                    },
                )?
            }
            a.unfinished.clear();
            a.codes = codes;
            a.recovery = None;
        }
        Trust::Empty => return Err(REFUSED.into()),
    }
    let record = draws.fresh(state)?;
    let extra = display
        .admission
        .as_ref()
        .map(|_| draws.fresh(state))
        .transpose()?;
    let a = state.trust.active_mut()?;
    let key = c.enrollment;
    let approval = Approval {
        revision: digest(display.completion.signing_bytes()),
        signer: key.id.clone(),
        signed_at: timestamp(now),
        paused: false,
        founding,
        changes: vec![record.clone()],
        grants,
    };
    if let (Some(id), Some(message)) = (&extra, &display.admission) {
        a.approvals.insert(
            id.clone(),
            Approval {
                revision: digest(message.signing_bytes()),
                ..approval.clone()
            },
        );
    }
    a.approvals.insert(c.id.clone(), approval);
    let mut notice = json!({
        "id":record, "rule":if founding {"CNF-002"} else {"CNF-008"},
        "channel":"console", "transaction":c.id, "interface":a.root,
        "keyId":key.id, "class":key.class, "time":timestamp(now),
        "generation":c.generation, "step":"device-p256-fingerprint"
    });
    if let Some(d) = c.admission {
        notice["client"] = json!(d.id);
        a.evidence.insert(d.id.clone(), d.possession);
        a.clients.insert(
            d.id.clone(),
            Client {
                evidence: d.id,
                interface: a.root.clone(),
                name: d.name,
                public_key: d.public_key,
                program: d.program,
                admission: extra.unwrap_or_else(|| c.id.clone()),
                frozen: false,
                removed: false,
                generation: a.fence,
                last_use: None,
            },
        );
    }
    a.evidence.insert(key.id.clone(), key.possession);
    a.keys.insert(
        key.id.clone(),
        Key {
            evidence: key.id,
            enrolled_at: timestamp(now),
            interface: a.root.clone(),
            name: key.name,
            public_key: key.public_key,
            class: key.class,
            owner: None,
            enrollment: c.id,
            revoked: None,
        },
    );
    notice["onlyRootKey"] = json!(a.valid_roots() == 1);
    a.notices.push(notice);
    Ok(private)
}

pub(super) fn begin(
    state: &mut State,
    context: &Context,
    input: Value,
    (key, client): (Compared, Compared),
    epoch: u64,
    now: Time,
    draws: &mut Draws,
) -> Result<Display> {
    let proposal = step_owned(State::default(), first(&input)?, context)?.state;
    let controller = input["trustDomain"].as_str().ok_or(REFUSED)?;
    let root = proposal
        .objects
        .iter()
        .find(|o| o["kind"] == "Interface" && o["name"] == "root")
        .and_then(|o| o["id"].as_str())
        .ok_or(REFUSED)?;
    let c = prepare(state, controller, root, key, Some(client), now, draws)?;
    if !proposal.allocated_ids.is_disjoint(&state.allocated_ids) {
        return Err(REFUSED.into());
    }
    state.trust = Trust::Founding {
        first_start: input,
        ceremony: Box::new(c),
    };
    resolve(state, context, epoch, now, None)
}

impl Writer<'_> {
    pub fn begin_founding(
        &mut self,
        context: &Context,
        input: Value,
        key: Compared,
        client: Compared,
        now: Time,
    ) -> Result<Display> {
        if self.store.has_commit()? {
            return Err(
                "CNF-002: a store exists. Only an unfinished initialization can resume.".into(),
            );
        }
        let epoch = self.store.epoch();
        self.update(|state| {
            begin(
                state,
                context,
                input,
                (key, client),
                epoch,
                now,
                &mut Draws::Live,
            )
        })
    }

    pub fn begin_recovery(
        &mut self,
        context: &Context,
        code: &str,
        key: Compared,
        client: Option<Compared>,
        now: Time,
    ) -> Result<Display> {
        let epoch = self.store.epoch();
        self.update(|state| {
            let a = state.trust.active_mut()?;
            if a.recovery.is_some() || a.attempts >= ATTEMPTS {
                return Err(REFUSED.into());
            }
            let check = verifier(&a.controller, &a.codes.generation, code)?;
            let mut spent = false;
            a.codes.verifiers.retain(|v| {
                let matched = bool::from(v.as_bytes().ct_eq(check.as_bytes()));
                spent |= matched;
                !matched
            });
            if !spent {
                a.attempts += 1;
                return Ok(Err(REFUSED.into()));
            }
            let (controller, root) = (a.controller.clone(), a.root.clone());
            let ceremony = prepare(
                state,
                &controller,
                &root,
                key,
                client,
                now,
                &mut Draws::Live,
            )?;
            let a = state.trust.active_mut()?;
            a.attempts = 0;
            a.recovery = Some(ceremony);
            Ok(Ok(resolve(state, context, epoch, now, None)?))
        })?
    }

    pub fn clear_attempts_at_console(&mut self) -> Result<()> {
        self.update(|state| {
            state.trust.active_mut()?.attempts = 0;
            Ok(())
        })
    }

    pub fn abandon_at_console(&mut self, id: &str) -> Result<()> {
        self.update(|state| {
            let a = state.trust.active_mut()?;
            if a.recovery.as_ref().is_none_or(|r| r.id != id) {
                return Err(REFUSED.into());
            }
            a.recovery = None;
            Ok(())
        })
    }

    pub fn resume_at_console(&mut self, context: &Context, now: Time) -> Result<Display> {
        let epoch = self.store.epoch();
        self.update(|state| {
            let c = match &mut state.trust {
                Trust::Founding { ceremony, .. } => ceremony.as_mut(),
                Trust::Active(a) => a.recovery.as_mut().ok_or(REFUSED)?,
                Trust::Empty => return Err(REFUSED.into()),
            };
            c.expires = timestamp(now + Duration::minutes(5));
            c.nonce = random()?;
            c.admission_nonce = random()?;
            resolve(state, context, epoch, now, None)
        })
    }

    pub fn complete_at_console(
        &mut self,
        context: &Context,
        proof: ConsoleSignatures<'_>,
        now: Time,
    ) -> Result<PrivateCodes> {
        let epoch = self.store.epoch();
        self.update_with_feed(|state, batch| {
            complete(state, batch, context, epoch, proof, now, &mut Draws::Live)
        })
    }

    pub fn deliver(
        &mut self,
        codes: PrivateCodes,
        output: impl FnOnce(&[String]) -> Result<()>,
    ) -> Result<()> {
        let state = self.store.snapshot()?;
        let current = &state.trust.active()?.codes;
        if current.generation != codes.generation || current.delivery != Delivery::Unconfirmed {
            return Err(
                "CNF-007: this generation is no longer available for private delivery".into(),
            );
        }
        drop(state);
        let ok = output(&codes.values).is_ok();
        self.update(|state| {
            let a = state.trust.active_mut()?;
            a.codes.delivery = if ok {
                Delivery::Delivered
            } else {
                Delivery::Interrupted
            };
            a.notices.push(json!({
                "rule":"CNF-007","generation":a.codes.generation,
                "delivery":a.codes.delivery
            }));
            Ok(())
        })?;
        if !ok {
            return Err("CNF-007: private delivery interrupted. Sign a fresh code renewal.".into());
        }
        Ok(())
    }
}
