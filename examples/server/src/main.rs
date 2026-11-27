//! A Forge backend that keeps the model API key off the desktop.
//!
//! ```sh
//! FORGE_SERVER_TOKEN=secret ANTHROPIC_API_KEY=... cargo run -p server
//! FORGE_SERVER_URL=http://127.0.0.1:8787 FORGE_SERVER_TOKEN=secret cargo run -p chat
//! ```
//!
//! Without `ANTHROPIC_API_KEY` the server offers an offline mock model.

use anyhow::Context as _;
use forge_ai::{Anthropic, MockModel};
use forge_server::Server;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let token = std::env::var("FORGE_SERVER_TOKEN")
        .ok()
        .filter(|token| !token.is_empty())
        .context("set FORGE_SERVER_TOKEN to the token apps must present")?;
    let address = std::env::var("FORGE_SERVER_ADDR").unwrap_or_else(|_| "127.0.0.1:8787".to_owned());

    let server = Server::new().bearer_tokens([("example-app", token)]);
    let server = match Anthropic::from_env() {
        Ok(claude) => server.model(claude),
        Err(_) => server.model(MockModel::default()),
    };

    println!("Forge server listening on http://{address}");
    server.serve(&address).await
}
