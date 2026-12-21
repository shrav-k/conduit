//! IFC-078. A subscription carries only a hint for the named Fleet read.
//! rmcp acknowledges before listen(), so narrow the filter after HTTP
//! authentication and before passing the request to the protocol adapter.
use super::*;
use crate::client_api::feed::{self, Agent};

#[derive(Clone, Default)]
pub(super) struct Delivery {
    reader: Arc<Mutex<Option<Agent>>>,
    pub(super) gate: Option<crate::client_api::AgentGate>,
}
impl Delivery {
    pub(super) fn hint_end(&self) -> Option<Value> {
        let reader = self.reader.lock().ok()?;
        let cursor = reader.as_ref()?.hint_end()?;
        Some(json!({"ruleId":"IFC-078","cursor":cursor,
            "detail":"Subscription event limit reached. Read history from your committed cursor and subscribe again."}))
    }

    pub(super) fn track_hint(&self, bytes: axum::body::Bytes) -> Option<axum::body::Bytes> {
        self.reader.lock().ok()?.as_ref()?.track_hint(bytes).ok()
    }

    fn from_request(ctx: &RequestContext<RoleServer>) -> std::result::Result<Self, ErrorData> {
        ctx.extensions
            .get::<Parts>()
            .and_then(|p| p.extensions.get::<Self>())
            .cloned()
            .ok_or_else(|| internal("IFC-078: missing delivery fence"))
    }
    pub(super) fn authorize(&self, shell: &Arc<Shell>) -> bool {
        let Ok(reader) = self.reader.lock() else {
            return false;
        };
        let current = reader.clone();
        drop(reader);
        let Some(reader) = current else {
            return true;
        };
        if !self
            .gate
            .as_ref()
            .is_some_and(|gate| gate.protect(shell, &self.reader))
        {
            return false;
        }
        let Ok(locked) = shell.writer.lock() else {
            return false;
        };
        !shell.outcome_unknown.is_cancelled()
            && locked.held_records.is_empty()
            && locked
                .store
                .snapshot()
                .is_ok_and(|s| reader.check(&s, &shell.context).is_ok())
    }
    pub(super) fn subscribe(&self, shell: &Shell, actor: &str, value: &mut Value) -> bool {
        if value["method"] != "subscriptions/listen" {
            return false;
        }
        let Some(list) = value["params"]["notifications"]["resourceSubscriptions"].as_array_mut()
        else {
            return false;
        };
        let requested = std::mem::take(list);
        for uri in requested.into_iter().take(8) {
            let Some((fleet, local)) = uri
                .as_str()
                .and_then(|s| s.strip_prefix("conduit://journal/"))
                .and_then(|s| s.split_once('/'))
            else {
                continue;
            };
            if let Ok(reader) = Agent::open(shell, actor, local, &json!({"fleet":fleet}), true) {
                *self.reader.lock().unwrap() = Some(reader);
                list.push(uri);
                break;
            }
        }
        true
    }
}
pub(super) async fn hints(
    handler: &Handler,
    context: &SubscriptionContext,
) -> std::result::Result<(), ErrorData> {
    let Some(uri) = context
        .accepted()
        .resource_subscriptions
        .as_ref()
        .and_then(|r| r.first())
    else {
        return std::future::pending().await;
    };
    let delivery = Delivery::from_request(context.request_context())?;
    let Some(mut reader) = delivery.reader.lock().unwrap().clone() else {
        return Ok(());
    };
    loop {
        let Ok(page) = reader.read(&handler.shell, true).await else {
            return Ok(());
        };
        if page["events"][0].is_object() {
            *delivery.reader.lock().unwrap() = Some(reader.clone());
            if !delivery.authorize(&handler.shell) {
                return Ok(());
            }
            if context
                .sink()
                .notify_resource_updated(uri.clone())
                .await
                .is_err()
            {
                return Ok(());
            }
            if reader.hint_end().is_some() {
                // rmcp supplies the complete result. The HTTP adapter attaches
                // the reason and hint position to that result's metadata.
                return Ok(());
            }
        }
    }
}

// A package's identically suffixed history export stays on invoke. Only
// the controller operation on a Fleet can select this private reader.
pub(super) fn route(shell: &Shell, actor: &str, tool: &str) -> Option<String> {
    let local = tool.strip_suffix(".history.v1")?;
    let op = format!("{}#history.v1", shell.context.core_package);
    let s = shell.state().ok()?;
    s.objects
        .iter()
        .any(|o| {
            o["kind"] == "Conduit"
                && o["local_name"] == local
                && reference(&o["consumer"]) == actor
                && conduit_controller::grants::includes(o, &op)
                && s.objects
                    .iter()
                    .any(|f| f["kind"] == "Fleet" && &f["id"] == reference(&o["target"]))
        })
        .then(|| local.into())
}

pub(super) async fn call(
    handler: &Handler,
    ctx: &RequestContext<RoleServer>,
    actor: &str,
    local: &str,
    input: Value,
) -> std::result::Result<CallToolResponse, ErrorData> {
    let delivery = Delivery::from_request(ctx)?;
    let error = |problem: feed::Problem| {
        let (rule, reason) = problem.classification();
        let mut data = json!({format!("{}reason",handler.shell.context.meta_prefix):reason,
             "diagnostics":[{"ruleId":rule,"level":"error","message":{"text":problem.message}}]});
        if let Some(range) = problem.gap {
            data["gap"] = range;
        }
        ErrorData::invalid_params(problem.message, Some(data))
    };
    let mut reader = Agent::open(&handler.shell, actor, local, &input, false).map_err(error)?;
    let reply = reader.read(&handler.shell, false).await;
    if reply.is_ok() || matches!(&reply, Err(problem) if problem.message == feed::TOO_LARGE) {
        *delivery.reader.lock().unwrap() = Some(reader);
    }
    let page = reply.map_err(error)?;
    let mut result = CallToolResult::structured(page);
    result.content.clear();
    Ok(result.into())
}
