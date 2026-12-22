//! The same management resolution is used for the prompt, the decision, and
//! the final operation. Only named Interface references enter from the wire.
use super::*;
use conduit_controller::{Context, confirmation::Requirement, packages::bytes_digest};

const INVALID: &str = "OPS-023: expected the closed inputs of this management operation";
const GRANT: &str = "ACC-033: a current management grant listing this operation is required";

#[derive(Clone, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Operation {
    pub operation: String,
    pub route: String,
    pub inputs: Value,
}

pub(super) struct Plan<'a, 'input> {
    pub management: Management<'a>,
    pub change: Option<Change<'input>>,
    pub qualified: String,
    pub arguments: Value,
    pub grant: &'a Value,
    pub target: &'a Value,
    pub subject: &'a Value,
    pub contract: &'a Value,
    pub digest: String,
    pub requirement: Requirement,
}

fn id(value: &Value) -> &Value {
    value.get("id").unwrap_or(value)
}

impl Operation {
    pub(super) fn guest(&self) -> bool {
        matches!(
            self.operation.as_str(),
            "admit-machine.v1" | "refuse-machine.v1"
        )
    }

    pub(super) fn identity(&self) -> bool {
        matches!(
            self.operation.as_str(),
            "admit-client.v1"
                | "invite-client.v1"
                | "remove-client.v1"
                | "freeze-client.v1"
                | "unfreeze-client.v1"
                | "freeze-interface.v1"
                | "list-clients.v1"
                | "enroll-confirmer.v1"
                | "list-confirmers.v1"
                | "revoke-confirmer.v1"
                | "renew-codes.v1"
                | "change-steward.v1"
                | "transfer-root.v1"
                | "resume-approval.v1"
        )
    }

    fn change(&self, issued_at: Time) -> Result<Option<Change<'_>>> {
        let arg = |name: &str| self.inputs[name].as_str().ok_or(INVALID);
        let optional = |name: &str| self.inputs.get(name).map(|_| arg(name)).transpose();
        Ok(Some(match self.operation.as_str() {
            "invite-client.v1" => Change::Invite {
                expires: issued_at
                    .checked_add_signed(Duration::seconds(
                        self.inputs.get("lifetimeSeconds").map_or(Ok(300), |v| {
                            v.as_i64().filter(|n| (1..=600).contains(n)).ok_or(INVALID)
                        })?,
                    ))
                    .ok_or(INVALID)?,
            },
            "admit-client.v1" if arg("deviceKind")? == "device-p256" => Change::Admit {
                join: arg("join")?,
                name: arg("name")?,
                public_key: arg("publicKey")?,
            },
            "enroll-confirmer.v1" if arg("kind")? == "device-p256" => Change::Enroll {
                join: arg("join")?,
                name: arg("name")?,
                public_key: arg("publicKey")?,
                owner: optional("clientId")?,
            },
            "remove-client.v1" => Change::Remove {
                client: arg("clientId")?,
                name: arg("name")?,
                revoke: optional("revokeKeyId")?,
            },
            "freeze-client.v1" => Change::Freeze(arg("clientId")?),
            "unfreeze-client.v1" => Change::Thaw(arg("clientId")?),
            "freeze-interface.v1" => Change::FreezeInterface,
            "revoke-confirmer.v1" => Change::Revoke {
                key: arg("keyId")?,
                reason: arg("reason")?,
                since: optional("suspectedSince")?,
            },
            "renew-codes.v1" => Change::Renew,
            "list-clients.v1" | "list-confirmers.v1" => return Ok(None),
            "change-steward.v1" | "transfer-root.v1" | "resume-approval.v1" => {
                return Err(format!(
                    "IFC-064: {} has no implementation yet. Nothing was dispatched.",
                    self.operation
                ));
            }
            _ => return Err(INVALID.into()),
        }))
    }

    fn validate(&self, ctx: &Context, contract: &Value) -> Result<()> {
        let schema = &contract["spec"]["inputSchema"];
        if !ctx
            .core_environment
            .valid("core", schema, &self.inputs, &ctx.core_package)?
        {
            return Err(INVALID.into());
        }
        Ok(())
    }

    pub(super) fn plan<'a, 'input>(
        &'input self,
        state: &'a State,
        ctx: &'a Context,
        who: &'a Principal,
        now: Time,
    ) -> Result<Plan<'a, 'input>> {
        self.plan_at(state, ctx, who, now, now)
    }

    pub(super) fn plan_at<'a, 'input>(
        &'input self,
        state: &'a State,
        ctx: &'a Context,
        who: &'a Principal,
        now: Time,
        issued_at: Time,
    ) -> Result<Plan<'a, 'input>> {
        if state.stop.is_some() {
            return Err("OPS-037: the controller is stopping".into());
        }
        who.recheck(state)?;
        let a = state.trust.active()?;
        let op = self.operation.as_str();
        let contract = ctx
            .core_environment
            .scopes
            .get("core")
            .and_then(|s| s.contracts.get(op))
            .ok_or(INVALID)?;
        let requirement = Requirement::controller(ctx, op)?;
        self.validate(ctx, contract)?;
        let grant = state
            .objects
            .iter()
            .find(|o| {
                o["kind"] == "Conduit"
                    && id(&o["consumer"]) == who.interface()
                    && o["local_name"] == self.route
                    && o["open"] == true
                    && o["state"] == "ready"
            })
            .ok_or(GRANT)?;
        if let Some(expiry) = grant.get("expires")
            && now >= instant(expiry.as_str().ok_or(GRANT)?)?
        {
            return Err(GRANT.into());
        }
        let target = state
            .objects
            .iter()
            .find(|o| o["id"] == *id(&grant["target"]))
            .ok_or(GRANT)?;
        let mut arguments = self.inputs.clone();
        let interface = if let Some(reference) = self.inputs.get("interface") {
            let name = reference
                .as_str()
                .or_else(|| reference["name"].as_str())
                .ok_or(INVALID)?;
            state
                .objects
                .iter()
                .find(|o| o["kind"] == "Interface" && o["name"] == name && o["state"] != "retired")
                .and_then(|o| o["id"].as_str())
                .ok_or(GRANT)?
        } else {
            &a.root
        };
        let subject = state
            .objects
            .iter()
            .find(|o| o["id"] == interface)
            .ok_or(GRANT)?;
        let management = Management {
            who,
            subject: interface,
            grant: grant["id"].as_str().ok_or(GRANT)?,
        };
        management.check(state, op)?;
        let change = self.change(issued_at)?;
        if let Some(Change::Invite { .. }) = &change {
            arguments
                .as_object_mut()
                .ok_or(INVALID)?
                .entry("lifetimeSeconds")
                .or_insert(json!(300));
        }
        let qualified = format!("{}#{op}", ctx.core_package);
        let digest = bytes_digest(&canonical(
            &json!({"operation":qualified,"arguments":arguments}),
        )?);
        if self.inputs.get("interface").is_some() {
            arguments["interface"] = json!({"kind":"Interface","id":interface});
        }
        Ok(Plan {
            management,
            change,
            qualified,
            arguments,
            grant,
            target,
            subject,
            contract,
            digest,
            requirement,
        })
    }
}

impl Plan<'_, '_> {
    pub fn lookup<'s>(&self, state: &'s State, key: &str) -> Option<&'s Value> {
        let caller = json!(self.management.who.interface());
        let index = conduit_controller::requests::invocation_index(
            state,
            &caller,
            &caller,
            &self.target["id"],
            key,
        )?;
        state.invocations.get(index)
    }

    pub fn prior<'s>(&self, state: &'s State, key: Option<&str>) -> Result<Option<&'s Value>> {
        let Some(key) = key else { return Ok(None) };
        if key.is_empty() {
            return Err(INVALID.into());
        }
        let old = self.lookup(state, key);
        if let Some(i) = old {
            if i["digest"] != self.digest {
                return Err("OPS-010: idempotency key in use for different inputs".into());
            }
            if i["conduit"] != self.management.grant {
                return Err("ACC-001: the dispatch grant is no longer current".into());
            }
            if i["state"] == "succeeded" && i["retained"].get("outputs").is_none() {
                return Err("OPS-034: retained outputs are no longer available".into());
            }
            if i["state"] != "succeeded" {
                return Err("OPS-032: resolve the previous invocation before retrying".into());
            }
        }
        Ok(old)
    }

    pub fn resolve(
        &self,
        state: &State,
        key: Option<&str>,
        now: Time,
    ) -> Result<(Requirement, Value)> {
        let m = &self.management;
        let change = self
            .change
            .as_ref()
            .ok_or("CNF-001: no signed effect to approve")?;
        let terms = m.terms(state, change, now)?;
        let mut requirement = self.requirement;
        requirement.include(m.requirement(state, change)?);
        let a = state.trust.active()?;
        // A use timestamp changes on every authenticated request and grants no
        // authority. Bind the actual admissions and their fences instead.
        let clients: Vec<_> = a
            .clients
            .iter()
            .filter(|(_, c)| c.interface == m.subject && !c.removed)
            .map(|(id, c)| {
                json!({"id":id,"name":c.name,"admission":c.admission,
                "generation":c.generation,"state":a.client_status(c)})
            })
            .collect();
        let keys = a.confirmers(m.subject);
        // Bind membership changes without granting an unrelated list read.
        let membership = digest(canonical(&json!([clients, keys]))?);
        let rev = |obj: &Value| json!({"id":obj["id"],"kind":obj["kind"],"name":obj["name"],"revision":obj["revision"]});
        let mut act = json!({
            "installation":a.controller,"caller":m.who.interface(),"interface":m.who.interface(),
            "client":m.who.client(),"operation":self.qualified,"inputs":self.arguments,
            "conduits":[{"id":m.grant,"revision":self.grant["revision"],"terms":self.grant}],
            "targets":[rev(self.target),rev(self.subject)],
            "constraints":{"identity":terms,"membershipRevision":membership,"contract":digest(canonical(self.contract)?)},
            "effects":[self.contract["spec"]["effect"]],
            "destroysData":requirement.destroys_data(),"requiredKeyClass":requirement.required_class()
        });
        if matches!(change, Change::Invite { .. }) {
            let root = invitation::root_grant(state, m, now)?;
            if root["id"] != m.grant {
                act["conduits"]
                    .as_array_mut()
                    .ok_or(GRANT)?
                    .push(json!({"id":root["id"],"revision":root["revision"],"terms":root}));
            }
        }
        if let Some(k) = key {
            act["idempotencyKey"] = json!(k);
        }
        Ok((requirement, act))
    }
}
