//! The server running over the stand-in document, to try with a real assistant.
//!
//!     cargo run --example demo --features stub            # prints the connection settings
//!     cargo run --example demo --features stub -- stdio PORT TOKEN
//!
//! The demo prints its token, which the app must never do with a stored one.

use std::sync::Arc;
use std::time::Duration;

use ai_bridge::secrets::{MemoryStore, access_token};
use ai_bridge::server::{DEFAULT_PORT, McpServer};
use ai_bridge::stub::StubDocument;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let [mode, port, token] = args.as_slice()
        && mode == "stdio"
    {
        return ai_bridge::stdio::run(port.parse()?, token.clone()).await;
    }

    let (handle, mut pump) = ai_bridge::host::channel(|| {});
    // Stands in for the app's UI thread.
    std::thread::spawn(move || {
        let mut document = StubDocument::new();
        loop {
            pump.pump(&mut document);
            std::thread::sleep(Duration::from_millis(10));
        }
    });

    let token = access_token(&MemoryStore::default())?;
    let server = McpServer::start(DEFAULT_PORT, &token, Arc::new(handle)).await?;
    println!(
        "claude mcp add --transport http kinwell-design {} --header \"Authorization: Bearer {token}\"",
        server.url()
    );
    std::future::pending::<()>().await;
    Ok(())
}
