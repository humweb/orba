//! An app with an assistant. It runs on its own: the user picks a model
//! provider and enters its key in Settings, and nothing needs a server.
//!
//! Where to go from here:
//! - Add a page: another `.page(...)` below, returning any view.
//! - Add a tool the assistant can call: another `#[tool]` function,
//!   registered in `Tools::register`.
//! - Add a model provider: `registry.provider(...)` in a plugin.

use forge::ai::tool;
use forge::chat::ChatShell;
use forge::icons::Lucide;
use forge::kit::*;
use forge::shell::AppShell;
use forge::ui::{ActiveTheme as _, StyledExt as _};
use forge::{Forge, Plugin, Registry};

const APP_NAME: &str = "Template App";
/// Names the folder the app keeps its data in, and its keychain entries.
/// Do not change it once the app has users: they would lose their data.
const APP_ID: &str = "template-app";

/// Get the current date and time. Call this whenever the user asks what
/// the time or date is, or asks about something relative to now.
#[tool]
fn current_time() -> anyhow::Result<String> {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?;
    Ok(format!("{} seconds since the Unix epoch (UTC)", now.as_secs()))
}

/// What this app adds to Forge: its tools, commands and providers.
struct Tools;

impl Plugin for Tools {
    fn id(&self) -> &'static str {
        "app.tools"
    }

    fn register(&self, registry: &mut Registry) {
        registry.tool(current_time_tool());
    }
}

/// A page of the app's own. Replace it with what the app is for.
struct Home;

impl Render for Home {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .v_flex()
            .size_full()
            .gap_2()
            .p_6()
            .child(div().text_xl().font_semibold().child(APP_NAME))
            .child(div().text_color(cx.theme().muted_foreground).child("Open Settings to choose a model, then try the assistant."))
    }
}

fn main() -> anyhow::Result<()> {
    Forge::new(APP_NAME).local_data(APP_ID)?.plugin(Tools).run(|window, cx| {
        AppShell::new(APP_NAME, window, cx)
            .page("home", "Home", |_, cx| cx.new(|_| Home).into())
            .icon(Lucide::House)
            .page("assistant", "Assistant", |window, cx| cx.new(|cx| ChatShell::new(window, cx)).into())
            .icon(Lucide::Bot)
            .with_settings()
    });
    Ok(())
}
