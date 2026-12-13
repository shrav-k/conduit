use anyhow::Result;
use rmcp::ServiceExt;
use secrets_keychain::KeychainServer;

#[tokio::main]
async fn main() -> Result<()> {
    KeychainServer
        .serve(rmcp::transport::stdio())
        .await?
        .waiting()
        .await?;
    Ok(())
}
