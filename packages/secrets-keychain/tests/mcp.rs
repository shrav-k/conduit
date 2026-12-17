mod common;
#[allow(clippy::duplicate_mod)] // The standalone support module also loads this helper.
mod wait_support;

use common::Client;
#[cfg(not(target_os = "macos"))]
use common::{failed, request};
use secrets_keychain::EXTENSION;
#[cfg(not(target_os = "macos"))]
use serde_json::json;

// The production binary is started only for discovery, listing and a clean shutdown.
// Every request that could reach a lookup runs against the doubled in-process server
// in tests/keychain/mod.rs, so isolation never depends on the checks under test (D-40).
#[tokio::test]
async fn discovery_lists_the_read_and_shuts_down_cleanly() {
    let client = Client::start().await;
    let discovery = wait_support::future(
        "MCP discovery reply",
        wait_support::HANG,
        client.service().discover(
            serde_json::from_value(serde_json::json!({
                "io.modelcontextprotocol/protocolVersion":"2026-07-28",
                "io.modelcontextprotocol/clientCapabilities":{}
            }))
            .unwrap(),
        ),
    )
    .await
    .unwrap_or_else(|_| panic!("discovery failed"));
    let info = serde_json::to_value(discovery).unwrap();
    assert_eq!(
        info["capabilities"]["extensions"][EXTENSION]["revision"],
        "v0"
    );
    let tools = wait_support::future(
        "MCP tool listing reply",
        wait_support::HANG,
        client.service().list_all_tools(),
    )
    .await
    .unwrap_or_else(|_| panic!("tool listing failed"));
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0].name, "get-secret.v1");
    let tool = serde_json::to_value(&tools[0]).unwrap();
    assert!(tool["outputSchema"] == secrets_keychain::output_schema());
    client.stop().await;
}

#[cfg(not(target_os = "macos"))]
#[tokio::test]
async fn a_well_formed_read_requires_macos() {
    let client = Client::start().await;
    let absolute = std::env::temp_dir().join("conduit-nonexistent-keychain");
    failed(
        &client
            .call(request(
                json!({"keychain":absolute,"service":"store","account":"test"}),
            ))
            .await,
        "keychain store could not be read: the store runs only on macOS",
    );
    client.stop().await;
}
