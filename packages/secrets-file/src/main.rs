use anyhow::Result;
use rmcp::ServiceExt;
use secrets_file::FileServer;

#[tokio::main]
async fn main() -> Result<()> {
    FileServer
        .serve(rmcp::transport::stdio())
        .await?
        .waiting()
        .await?;
    Ok(())
}
