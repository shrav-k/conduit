//! Unix-only, stateless file secret store. Never format a read buffer or decoding error.
#[cfg(not(unix))]
compile_error!("secrets-file requires Unix");

use rmcp::{ErrorData, RoleServer, ServerHandler, model::*, service::RequestContext};
mod store;
use serde_json::{Value, json};
use std::fs::File;
use zeroize::Zeroizing;

pub const BINARY: &str = "secrets-file";
pub const EXTENSION: &str = "io.github.shrav-k.conduit/implementation-interface";
pub const PREFIX: &str = "io.github.shrav-k.conduit/";
pub const OPERATION: &str = "github.com/shrav-k/conduit/core#get-secret.v1";
pub const SET: &str = "github.com/shrav-k/conduit/core#set-secret.v1";
pub const OUTCOME: &str = "io.github.shrav-k.conduit/outcome";
pub const REASON: &str = "io.github.shrav-k.conduit/reason";
pub const RESTRICTION: &str = "io.github.shrav-k.conduit/restriction";
pub const MAX_VALUE_BYTES: usize = 65536;

pub fn output_schema() -> Value {
    serde_json::from_str(include_str!("output-schema.json")).unwrap()
}

fn answer(result: Result<Option<String>, &'static str>) -> CallToolResponse {
    let mut wire = match &result {
        Ok(_) => json!({"content":[],"isError":false,"_meta":{OUTCOME:"succeeded"}}),
        Err(message) => {
            json!({"content":[{"type":"text","text":message}],"isError":true,"_meta":{OUTCOME:"failed"}})
        }
    };
    if let Ok(Some(value)) = result {
        wire["structuredContent"]["value"] = Value::String(value);
    }
    serde_json::from_value::<CallToolResult>(wire)
        .unwrap()
        .into()
}

pub struct FileServer(pub Option<File>);

impl ServerHandler for FileServer {
    fn get_info(&self) -> ServerConfig {
        serde_json::from_value(json!({"protocolVersion":"2026-07-28","serverInfo":{"name":BINARY,"version":env!("CARGO_PKG_VERSION")},"capabilities":{"tools":{},"extensions":{EXTENSION:{"revision":"v0"}}}})).unwrap()
    }

    async fn discover(&self, _: RequestContext<RoleServer>) -> Result<DiscoverResult, ErrorData> {
        Ok(DiscoverResult::from_server_info(
            self.supported_protocol_versions().into_owned(),
            self.get_info(),
        )
        .with_cache_scope(CacheScope::Private))
    }

    async fn list_tools(
        &self,
        _: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult::with_all_items(vec![
            serde_json::from_value(json!({"name":"get-secret.v1","inputSchema":{"type":"object","additionalProperties":false},"outputSchema":output_schema()})).unwrap(),
            serde_json::from_value(json!({"name":"set-secret.v1","inputSchema":output_schema()})).unwrap()
        ]))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let mut args = request.arguments.unwrap_or_default();
        let value = args.remove("value").map(|v| match v {
            Value::String(s) => Some(Zeroizing::new(s)),
            _ => None,
        });
        let meta = serde_json::to_value(context.meta).unwrap_or(Value::Null);
        if meta["io.modelcontextprotocol/clientCapabilities"]["extensions"][EXTENSION]["revision"]
            != "v0"
        {
            return Err(serde_json::from_value(json!({"code":-32021,"message":"Missing required client capability; performed nothing","data":{"requiredCapabilities":{"extensions":{EXTENSION:{"revision":"v0"}}}}})).unwrap());
        }
        let Some(filters) = meta[format!("{PREFIX}filters")].as_array() else {
            return Ok(answer(Err("request metadata filters must be a list")));
        };
        if let Some(restriction) = filters.first() {
            return Ok(serde_json::from_value::<CallToolResult>(json!({"content":[{"type":"text","text":"file store cannot apply the requested filter; performed nothing"}],"isError":true,"_meta":{REASON:"unavailable",RESTRICTION:restriction}})).unwrap().into());
        }
        let operation = &meta[format!("{PREFIX}operation")];
        let set = match request.name.as_ref() {
            "get-secret.v1" if operation == OPERATION => false,
            "set-secret.v1" if operation == SET => true,
            _ => return Ok(answer(Err("SEC-006: unknown file store operation"))),
        };
        let conduit = meta.get(format!("{PREFIX}conduit"));
        if conduit.is_some_and(|id| set || id.as_str().is_none_or(str::is_empty))
            || ["object", "invocation", "caller", "revision"]
                .iter()
                .any(|key| {
                    meta[format!("{PREFIX}{key}")]
                        .as_str()
                        .is_none_or(str::is_empty)
                })
        {
            return Ok(answer(Err("IFC-006: missing or invalid request metadata")));
        }
        if !args.is_empty()
            || request.input_responses.is_some()
            || request.request_state.is_some()
            || set != value.is_some()
            || matches!(value, Some(None))
        {
            return Ok(answer(Err(
                "SEC-005: read takes no arguments and replacement takes only value",
            )));
        }
        let config = &meta[format!("{PREFIX}config")];
        let Some(entry) = config["entry"]
            .as_str()
            .filter(|s| store::valid(s) && config.as_object().is_some_and(|m| m.len() == 1))
        else {
            return Ok(answer(Err(
                "SEC-006: configuration requires one lowercase entry name",
            )));
        };
        let Some(dir) = self.0.as_ref().filter(|dir| store::directory(dir).is_ok()) else {
            return Ok(answer(Err(
                "SEC-006: private directory unavailable. Check secretsDirectory",
            )));
        };
        match value.flatten() {
            None=> Ok(answer(store::read(dir,entry).map(Some))),
            Some(input)=>match store::replace(dir,entry,&input, |_|Ok(())) {
                store::Replacement::Done=> Ok(answer(Ok(None))),
                store::Replacement::Failed(e)=>Ok(answer(Err(e))),
                store::Replacement::Unknown=>Ok(serde_json::from_value::<CallToolResult>(json!({
                    "content":[{"type":"text","text":"SEC-006: replacement durability is unknown. Verify before writing again."}],
                    "isError":true,"_meta":{OUTCOME:"unknown"}})).unwrap().into())
            }
        }
    }
}
