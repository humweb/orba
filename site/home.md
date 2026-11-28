<!-- The front page of the website. Not one of the guides: it is not copied
     into apps. The Rust below is compiled with the tests, like the guides. -->
<div class="orba-home">
<div class="orba-hero">
<div class="orba-mark" role="img" aria-label="Orba">
<div class="orba-tile o"><div class="orba-mark">
<div class="orba-tile o"><span>O</span></div>
<div class="orba-tile r"><span>R</span></div>
<div class="orba-tile b"><span>B</span></div>
<div class="orba-tile a"><span>A</span></div>
</div></div>
<div class="orba-tile r"><span>R</span></div>
<div class="orba-tile b"><span>B</span></div>
<div class="orba-tile a"><span>A</span></div>
</div>
<div>
<p class="orba-expansion"><b>O</b>rba: <b>R</b>ust <b>B</b>locks for <b>A</b>pps</p>
<h1>Desktop apps in Rust, with AI built in.</h1>
<p class="orba-lead">An Orba app is a native program on the user's own machine. It keeps its data locally and talks to model providers with the user's own key. A server is optional.</p>
<div class="orba-actions">
<a class="orba-button primary" href="getting-started.html">Get started</a>
<a class="orba-button" href="guides.html">Read the guides</a>
<a class="orba-button" href="https://github.com/humweb/orba">GitHub</a>
</div>
</div>
</div>

## Start an app

Orba needs Rust 1.100 or later. It is not on crates.io yet, so the `orba` command is run from the repository:

```sh
git clone https://github.com/humweb/orba.git && cd orba
cargo run -p orba-cli -- new my-app       # run this in the folder to create the app in
cd my-app && cargo run
```

The new app has pages, an assistant, a tool the assistant can call, and a settings page. It also has a `CLAUDE.md`, these guides and skills for Claude Code, so an AI coding agent opened in it knows the framework.

## The blocks

<div class="orba-blocks">
<a class="orba-block" href="views.html"><strong>Views</strong><span>Screens in Rust: layout, state, events and background work, with GPUI Kit components.</span></a>
<a class="orba-block" href="app-shell.html"><strong>App shell</strong><span>Pages, a command palette, menus, settings, notifications, themes and every Lucide icon.</span></a>
<a class="orba-block" href="data-grid.html"><strong>Data grid</strong><span>Fast at 200,000 rows. Search, sort, typed editors in the cell, undo, keyboard editing.</span></a>
<a class="orba-block" href="assistant.html"><strong>Assistant</strong><span>A complete chat view: streaming, tools with approval, attachments, saved conversations.</span></a>
<a class="orba-block" href="assistant.html"><strong>Models</strong><span>Anthropic, OpenAI, Gemini, Ollama and more, chosen in the app. Keys stay in the system keychain.</span></a>
<a class="orba-block" href="agents-and-mcp.html"><strong>Agents and MCP</strong><span>Claude Code, Codex and other coding agents behind a chat; MCP servers and their skills.</span></a>
<a class="orba-block" href="data.html"><strong>Local data</strong><span>SQLite with migrations, settings, credentials, and documents that sync when back online.</span></a>
<a class="orba-block" href="data.html"><strong>Databases</strong><span>SQLite, PostgreSQL, MySQL and SQL Server behind one interface, with bound parameters.</span></a>
<a class="orba-block" href="testing.html"><strong>Testing</strong><span>Tests that open a real window, click, type and read it, without showing it.</span></a>
</div>

## A whole app

This is everything in the app above: a tool the model can call, a page, and a shell with an assistant and settings.

```rust,no_run
use orba::ai::tool;
use orba::chat::ChatShell;
use orba::icons::Lucide;
use orba::kit::*;
use orba::shell::AppShell;
use orba::ui::StyledExt as _;
use orba::{Orba, Plugin, Registry};

/// Get the current date and time. Call this whenever the user asks what
/// the time or date is.
#[tool]
fn current_time() -> anyhow::Result<String> {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?;
    Ok(format!("{} seconds since the Unix epoch (UTC)", now.as_secs()))
}

struct Tools;

impl Plugin for Tools {
    fn id(&self) -> &'static str {
        "app.tools"
    }

    fn register(&self, registry: &mut Registry) {
        registry.tool(current_time_tool());
    }
}

struct Home;

impl Render for Home {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().v_flex().size_full().p_6().child("Welcome")
    }
}

fn main() -> anyhow::Result<()> {
    Orba::new("My App").local_data("my-app")?.plugin(Tools).run(|window, cx| {
        AppShell::new("My App", window, cx)
            .page("home", "Home", |_, cx| cx.new(|_| Home).into())
            .icon(Lucide::House)
            .page("assistant", "Assistant", |window, cx| cx.new(|cx| ChatShell::new(window, cx)).into())
            .icon(Lucide::Bot)
            .with_settings()
    });
    Ok(())
}
```

## Where it stands

Orba is early. It is developed and run on macOS. Its tests also pass on Linux, and all but one on Windows, but no app has been run on either. [`PLAN.md`](https://github.com/humweb/orba/blob/main/PLAN.md) lists what is built and the known limits of every part.

</div>
