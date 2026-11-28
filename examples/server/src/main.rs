//! An Orba backend that keeps the model API key off the desktop, records
//! what each caller uses, and caps it.
//!
//! ```sh
//! ORBA_SERVER_TOKEN=secret ANTHROPIC_API_KEY=... cargo run -p server
//! ORBA_SERVER_URL=http://127.0.0.1:8787 ORBA_SERVER_TOKEN=secret cargo run -p chat
//! curl -H 'authorization: Bearer secret' http://127.0.0.1:8787/v1/usage
//! ```
//!
//! Without `ANTHROPIC_API_KEY` the server offers an offline mock model.
//!
//! Anthropic's and OpenAI's SDKs can use the server too. Point them at it
//! and give them the server token as their API key:
//!
//! ```python
//! anthropic.Anthropic(api_key="secret", base_url="http://127.0.0.1:8787")
//! openai.OpenAI(api_key="secret", base_url="http://127.0.0.1:8787/v1")  # Responses API
//! ```
//!
//! Optional settings:
//! - `ORBA_SERVER_ADDR`: where to listen, `127.0.0.1:8787` unless set.
//! - `ORBA_TLS_CERT` and `ORBA_TLS_KEY`: PEM files; serves HTTPS when both are set.
//! - `ORBA_SYNC_DB`: the SQLite file synced documents are kept in, `orba-sync.db` unless set.
//! - `ORBA_USAGE_DB`: the SQLite file usage is kept in, `orba-usage.db` unless set.
//! - `ORBA_TOKENS_PER_DAY`: each caller's daily token limit, 2,000,000 unless set.

use anyhow::Context as _;
use orba_ai::{Anthropic, MockModel};
use orba_data::Database;
use orba_server::{Limits, Server, SqliteUsage};
use orba_sync::{SyncEndpoint, SyncHub};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let setting = |name: &str| std::env::var(name).ok().filter(|value| !value.is_empty());
    let token = setting("ORBA_SERVER_TOKEN").context("set ORBA_SERVER_TOKEN to the token apps must present")?;
    let address = setting("ORBA_SERVER_ADDR").unwrap_or_else(|| "127.0.0.1:8787".to_owned());
    let tokens_per_day = match setting("ORBA_TOKENS_PER_DAY") {
        Some(limit) => limit.parse().context("ORBA_TOKENS_PER_DAY must be a whole number")?,
        None => 2_000_000,
    };
    let usage_db = setting("ORBA_USAGE_DB").unwrap_or_else(|| "orba-usage.db".to_owned());

    // Keeps each caller's synced documents, for apps that work offline.
    let hub = SyncHub::new(Database::open(setting("ORBA_SYNC_DB").unwrap_or_else(|| "orba-sync.db".to_owned()))?)?;
    let mut server = Server::new()
        .endpoint::<SyncEndpoint, _, _>(move |caller, request| {
            let hub = hub.clone();
            async move { hub.exchange(&caller.id, request) }
        })
        .bearer_tokens([("example-app", token)])
        .usage_store(SqliteUsage::new(Database::open(&usage_db)?)?)
        .limits(Limits { requests_per_minute: Some(120), tokens_per_day: Some(tokens_per_day), ..Limits::default() });
    server = match Anthropic::from_env() {
        Ok(claude) => server.model(claude),
        Err(_) => server.model(MockModel::default()),
    };
    let scheme = match (setting("ORBA_TLS_CERT"), setting("ORBA_TLS_KEY")) {
        (Some(certificate), Some(key)) => {
            server = server.tls(certificate, key);
            "https"
        }
        (None, None) => "http",
        _ => anyhow::bail!("set both ORBA_TLS_CERT and ORBA_TLS_KEY, or neither"),
    };

    println!("Orba server listening on {scheme}://{address}, usage in {usage_db}");
    server.serve(&address).await
}
