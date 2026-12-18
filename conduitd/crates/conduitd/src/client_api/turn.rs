//! IFC-073. Input is held by the writer. A reader gets a new one-use
//! reference, never the implementation's retry state or another client's input.
use super::*;
use conduit_controller::{Context, InputRequired};

const INVALID: &str = "IFC-073: the input does not match this task and client";
const CONFLICT: &str =
    "OPS-032: that input expired or was consumed or superseded. Get fresh input.";

struct Binding {
    client: String,
    interface: String,
    invocation: String,
    attempt: u64,
    generation: u64,
    revision: String,
    admission: u64,
    expires: Time,
    spent: bool,
}

pub(super) struct Prompt {
    revision: String,
    request: InputRequired,
}

#[derive(Default)]
pub(crate) struct Turns {
    offers: BTreeMap<String, Prompt>,
    issued: BTreeMap<String, Binding>,
}

impl Turns {
    /// Observe a transition even if two successive prompts share the same
    /// displayed state. This stamp never leaves the writer and socket.
    pub(super) fn revision(&self, v: &Value, now: Time) -> Value {
        json!([
            v["attempt"],
            v["client_task"]["generation"],
            v["state"],
            self.prompt(v, now).map(|p| &p.revision)
        ])
    }

    /// Publish only committed implementation output. A second request from
    /// the implementation, even with the same text, is a different revision.
    pub(crate) fn observe(&mut self, state: &State, requests: &[InputRequired]) {
        for r in requests {
            if state.invocations.iter().any(|v| {
                v["id"] == r.invocation
                    && v["client_task"]["id"] == r.invocation
                    && v["attempt"] == r.attempt
                    && v["state"] == "in-progress"
            }) {
                self.offers.insert(
                    r.invocation.clone(),
                    Prompt {
                        revision: uuid::Uuid::new_v4().to_string(),
                        request: r.clone(),
                    },
                );
            }
        }
        self.offers.retain(|id, r| {
            state.invocations.iter().any(|v| {
                v["id"] == *id && v["state"] == "in-progress" && v["attempt"] == r.request.attempt
            })
        });
        self.issued.retain(|_, b| {
            state
                .invocations
                .iter()
                .any(|v| v["id"] == b.invocation && v["state"] == "in-progress")
        });
    }

    pub(super) fn prompt(&self, v: &Value, now: Time) -> Option<&Prompt> {
        self.offers.get(v["id"].as_str()?).filter(|p| {
            v["state"] == "in-progress"
                && v["attempt"] == p.request.attempt
                && instant(&p.request.expires).is_ok_and(|end| now < end)
        })
    }

    pub(super) fn present(
        &mut self,
        state: &State,
        ctx: &Context,
        who: &Principal,
        v: &Value,
        now: Time,
        view: &mut task::View,
    ) -> Result<()> {
        let Some(p) = self.prompt(v, now) else {
            return Ok(());
        };
        let params = &p.request.request["params"];
        let message = params["message"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or(INVALID)?;
        let url = params["url"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or(INVALID)?;
        let login = &p.request.meta[format!("{}signInLogin", ctx.meta_prefix)];
        if params["mode"] != "url" || !login.is_object() {
            return Err(INVALID.into());
        }
        let token = random()?;
        let binding = Binding {
            client: who.client().into(),
            interface: who.interface().into(),
            admission: state.trust.active()?.clients[who.client()].generation,
            invocation: p.request.invocation.clone(),
            attempt: p.request.attempt,
            revision: p.revision.clone(),
            generation: v["client_task"]["generation"].as_u64().ok_or(INVALID)?,
            expires: instant(&p.request.expires)?.with_timezone(&Utc),
            spent: false,
        };
        view.body["state"] = json!("input");
        view.body["input"] = json!({"message":message,"url":url});
        view.login = Some(login.clone());
        self.issued.insert(digest(&token), binding);
        view.body["requestState"] = json!(token);
        Ok(())
    }

    pub(super) fn check(
        &self,
        state: &State,
        who: &Principal,
        v: &Value,
        now: Time,
        input: &Value,
    ) -> Result<String> {
        let key = digest(input["requestState"].as_str().ok_or(INVALID)?);
        let binding = self.issued.get(&key).ok_or(INVALID)?;
        if binding.client != who.client()
            || binding.interface != who.interface()
            || binding.invocation != v["id"]
        {
            return Err(INVALID.into());
        }
        let p = self.offers.get(&binding.invocation).ok_or(CONFLICT)?;
        if binding.spent
            || now >= binding.expires
            || p.revision != binding.revision
            || state.trust.active()?.clients[who.client()].generation != binding.admission
            || v["client_task"]["generation"] != binding.generation
            || v["attempt"] != binding.attempt
        {
            return Err(CONFLICT.into());
        }
        Ok(key)
    }

    pub(super) fn consume(
        &mut self,
        state: &State,
        ctx: &Context,
        who: &Principal,
        v: &Value,
        now: Time,
        input: &Value,
    ) -> Result<Value> {
        let key = self.check(state, who, v, now, input)?;
        let binding = self.issued.get_mut(&key).ok_or(INVALID)?;
        let p = self.offers.get(&binding.invocation).ok_or(CONFLICT)?;
        // Once the retry is properly bound, rejecting its contents still
        // consumes this token. Only acceptance invalidates its competitors.
        binding.spent = true;
        let reply = &input["response"];
        let action = reply["action"].as_str().ok_or(INVALID)?;
        if !matches!(action, "accept" | "decline" | "cancel")
            || reply.as_object().is_none_or(|m| m.len() != 1)
        {
            return Err(INVALID.into());
        }
        let login = &p.request.meta[format!("{}signInLogin", ctx.meta_prefix)];
        if action == "accept" && login["acceptsReturn"] != false {
            return Err("IFC-049: this login needs a carried return".into());
        }
        Ok(json!({"url":{"action":action}}))
    }

    pub(super) fn finish(&mut self, id: &str) {
        self.offers.remove(id);
    }
}
