# The assistant

## A chat page

`ChatShell` is a complete chat view: streaming replies, cards for the tools the model uses with Allow and Decline, attachments, the model's reasoning, usage, and saved conversations.

```rust
use orba::chat::ChatShell;
use orba::kit::*;

fn assistant(window: &mut Window, cx: &mut App) -> AnyView {
    cx.new(|cx| ChatShell::new(window, cx)).into()
}
```

It talks to whichever model the user chose on the settings page, so the app needs `Orba::local_data(...)` (where the choice and the key are kept) and `AppShell::with_settings()` (where the user makes it). See [Getting started](getting-started.md).

An app shapes each chat around what the user is doing:

```rust
use orba::chat::ChatShell;
use orba::data::ChatStore;
use orba::kit::*;

fn project_chat(project: &std::path::Path, window: &mut Window, cx: &mut App) -> Entity<ChatShell> {
    // This project's conversations, apart from the others'.
    let store = ChatStore::open(project.join("chats")).ok();
    cx.new(|cx| {
        let mut chat = ChatShell::with_history(store, window, cx);
        // Sent with every message, after the model's own instructions.
        chat.set_system(Some("You help with the files of this project. Prefer reading before changing.".into()));
        // Buttons while the conversation is empty.
        chat.set_suggestions(vec!["What does this project do?".into(), "What changed last?".into()], cx);
        chat
    })
}
```

`set_system` can change at any time (another file open, another persona) and applies from the next message; agents that take whole turns themselves, such as Claude Code, take no instructions from it. `send_text` sends a prompt as though typed, and `markdown()` gives the conversation as Markdown (turns under headings, tool calls in `<details>` with what they returned) to save or share. `Agent::system(..)` does the same for an agent run without the view.

## Tools the model can call

A tool is a function. Its doc comment is what the model reads to decide when to call it, so write it for the model. Its arguments are checked before the function runs.

```rust
use orba::ai::tool;
use orba::{Plugin, Registry};

/// Look up an order by its number. Call this whenever the user asks
/// about a specific order.
#[tool]
async fn find_order(
    /// The order number, digits only.
    number: u64,
) -> anyhow::Result<String> {
    Ok(format!("Order {number}: shipped"))
}

/// Cancel an order. This cannot be undone.
#[tool(requires_approval)]
async fn cancel_order(number: u64) -> anyhow::Result<String> {
    Ok(format!("Order {number} cancelled"))
}

struct ShopTools;

impl Plugin for ShopTools {
    fn id(&self) -> &'static str {
        "shop.tools"
    }

    fn register(&self, registry: &mut Registry) {
        // `#[tool]` on `find_order` makes `find_order_tool()`.
        registry.tool(find_order_tool());
        registry.tool(cancel_order_tool());
    }
}
```

Register the plugin with `Orba::new(...).plugin(ShopTools)`. Every chat page then has the tools.

### A tool that uses the app's data

A `#[tool]` function is a plain function, so it reaches the app's store through something set once at startup:

```rust
use std::sync::OnceLock;

use orba::ai::tool;
use orba::data::Database;

/// The app's database, set in `main` before the app runs.
static STORE: OnceLock<Database> = OnceLock::new();

pub fn set_store(db: Database) {
    let _ = STORE.set(db);
}

/// How many of an item are in stock. Call this when the user asks
/// about stock levels.
#[tool]
fn stock_of(
    /// The item's name.
    name: String,
) -> anyhow::Result<String> {
    let db = STORE.get().ok_or_else(|| anyhow::anyhow!("the store is not open"))?;
    let quantity: Option<i64> = db.with(|connection| {
        use orba::data::rusqlite::OptionalExtension as _;
        Ok(connection.query_row("SELECT qty FROM items WHERE name = ?1", [&name], |row| row.get(0)).optional()?)
    })?;
    Ok(match quantity {
        Some(quantity) => format!("{quantity} of {name} in stock"),
        None => format!("there is no item called {name}"),
    })
}
```

A tool runs off the UI thread and cannot touch a view. When a tool changes data that a page is showing, the page finds out by checking: keep a counter in the store that every write bumps, and have the page look at it now and then.

```rust
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use orba::kit::*;

struct Stock {
    /// Bumped by every write to the store, from anywhere.
    writes: Arc<AtomicU64>,
    seen: u64,
}

impl Stock {
    fn new(writes: Arc<AtomicU64>, cx: &mut Context<Self>) -> Self {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(500)).await;
                // Stops when the page is gone.
                let alive = this.update(cx, |this, cx| {
                    let now = this.writes.load(Ordering::Relaxed);
                    if now != this.seen {
                        this.seen = now;
                        this.reload(cx);
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
        Self { writes, seen: 0 }
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        // Read the rows again and put them in the grid.
        cx.notify();
    }
}
```

- Return text the model can use. An `Err` is shown to the model as a failure, and it can try something else.
- `#[tool(requires_approval)]` makes the chat ask the user before each call. Use it for anything that changes or sends something.
- Keep what a tool returns short: it is paid for again on every later turn.
- Without the macro: `orba::ai::Tool::new("name", "description", |args: MyArgs| async move { Ok(String::new()) })`, where `MyArgs` derives `serde::Deserialize` and `schemars::JsonSchema`. That form can capture a store in its closure, but the app must then add `serde` (with the `derive` feature) and `schemars` to its `Cargo.toml`. `#[tool]` needs neither.

## Model providers

The settings page offers Anthropic, OpenAI, xAI, Gemini, Mistral, DeepSeek, Groq, OpenRouter, Ollama (local), coding agents (see [Agents and MCP](agents-and-mcp.md)), an Orba server, and an offline stand-in. Keys are kept in the system keychain.

Adding one that speaks the OpenAI protocol is a line in a plugin:

```rust
use orba::models::ProviderSpec;
use orba::Registry;

fn register(registry: &mut Registry) {
    registry.provider(ProviderSpec::openai_compatible("acme", "Acme AI", "https://api.acme.example/v1"));
}
```

To fix the model in code rather than let the user choose, register it: `registry.model(orba::ai::Anthropic::new(key).model("claude-opus-5-5"))`.

## Using a model directly

Outside a chat page, run the agent loop yourself:

```rust
use std::sync::Arc;

use orba::ai::{Agent, AgentEvent, ChatMessage, ChatModel};
use futures::StreamExt as _;

async fn ask(model: Arc<dyn ChatModel>, question: &str) -> anyhow::Result<String> {
    let mut events = Agent::new(model).run(vec![ChatMessage::user(question)]);
    let mut answer = String::new();
    while let Some(event) = events.next().await {
        if let AgentEvent::Text(text) = event? {
            answer.push_str(&text);
        }
    }
    Ok(answer)
}
```

The model the user chose is `cx.global::<orba::models::ActiveModel>().0.clone()`.

For an answer in a fixed shape, describe the shape as a type:

```rust
use orba::ai::{ChatMessage, ChatModel, Request};

#[derive(serde::Deserialize, schemars::JsonSchema)]
struct Contact {
    name: String,
    email: Option<String>,
}

async fn contact_in(model: &dyn ChatModel, text: &str) -> anyhow::Result<Contact> {
    orba::ai::extract(model, Request { messages: vec![ChatMessage::user(text)], ..Request::default() }).await
}
```

## Letting the model search your documents

This needs Orba's `retrieval` feature.

```rust
use std::sync::Arc;

use orba::ai::WordEmbedder;
use orba::data::Database;
use orba::retrieval::Index;

async fn index(db: Database) -> anyhow::Result<orba::ai::Tool> {
    // WordEmbedder works offline and matches on shared words. For matching
    // on meaning, use orba::ai::OpenAiEmbeddings.
    let index = Index::new(db, Arc::new(WordEmbedder::default()), "handbook")?;
    index.add_text("returns-policy", "Items can be returned within 30 days.").await?;
    // A tool the model calls to search the index.
    Ok(index.tool())
}
```

Register the tool like any other.
