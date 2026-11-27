//! A standalone app: it needs no server and no environment variables.
//!
//! ```sh
//! cargo run -p studio
//! ```
//!
//! Open Settings to pick a model provider and enter its key, which is kept
//! in the system's credential store. Chat talks to that provider directly.
//! Notes are saved on this computer and work offline.
//!
//! Notes can also be kept in step with other copies of the app through a
//! Forge server. That part is optional:
//!
//! ```sh
//! FORGE_SERVER_TOKEN=secret cargo run -p server
//! FORGE_SYNC_URL=http://127.0.0.1:8787 FORGE_SYNC_TOKEN=secret cargo run -p studio
//! ```

use std::time::Duration;

use forge::chat::ChatShell;
use forge::data::{Database, SyncStore, app_data_dir};
use forge::kit::component::button::{Button, ButtonVariants as _};
use forge::kit::component::input::{Input, InputEvent, InputState};
use forge::kit::component::{ActiveTheme as _, Sizable as _, StyledExt as _};
use forge::kit::*;
use forge::net::{CallError, Client};
use forge::shell::AppShell;
use forge::sync::Syncer;
use forge::{Forge, Plugin, Registry};
use serde::{Deserialize, Serialize};

const APP: &str = "forge-studio";

#[derive(Clone, Serialize, Deserialize)]
struct Note {
    text: String,
}

/// A page of notes kept on this computer, synced when a server is set.
struct Notes {
    store: SyncStore,
    syncer: Option<Syncer>,
    notes: Vec<(String, Note)>,
    input: Entity<InputState>,
    status: SharedString,
    _subscription: Subscription,
}

impl Notes {
    fn new(store: SyncStore, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Write a note and press Enter\u{2026}"));
        let subscription = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.add(window, cx);
            }
        });
        let syncer = match (std::env::var("FORGE_SYNC_URL"), std::env::var("FORGE_SYNC_TOKEN")) {
            (Ok(url), Ok(token)) => Some(Syncer::new(store.clone(), Client::new(url).token(token))),
            _ => None,
        };
        let status = if syncer.is_some() { "Not synced yet" } else { "Saved on this computer only" };
        let mut this = Self { store, syncer, notes: Vec::new(), input, status: status.into(), _subscription: subscription };
        this.reload();
        // Catch up now, then every half minute for as long as the page lives.
        cx.spawn(async move |this, cx| {
            loop {
                if this.update(cx, |this, cx| this.sync(cx)).is_err() {
                    return;
                }
                cx.background_executor().timer(Duration::from_secs(30)).await;
            }
        })
        .detach();
        this
    }

    fn reload(&mut self) {
        self.notes = self.store.list("notes").unwrap_or_default();
    }

    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.input.read(cx).value().trim().to_string();
        if text.is_empty() {
            return;
        }
        // Ids made on different computers must not collide, so each carries
        // the time and this copy's own name.
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|now| now.as_nanos()).unwrap_or(0);
        let id = format!("{nanos:032x}-{}", self.store.device().unwrap_or_default());
        if let Err(error) = self.store.put("notes", &id, &Note { text }) {
            self.status = format!("Could not save: {error:#}").into();
        }
        self.input.update(cx, |input, cx| input.set_value("", window, cx));
        self.reload();
        self.sync(cx);
        cx.notify();
    }

    fn remove(&mut self, id: &str, cx: &mut Context<Self>) {
        let _ = self.store.delete("notes", id);
        self.reload();
        self.sync(cx);
        cx.notify();
    }

    fn sync(&mut self, cx: &mut Context<Self>) {
        let Some(syncer) = self.syncer.clone() else { return };
        cx.spawn(async move |this, cx| {
            let outcome = syncer.sync().await;
            let _ = this.update(cx, |this, cx| {
                this.status = match outcome {
                    Ok(_) => "Synced".into(),
                    Err(CallError::Transport(_)) => "Offline. Changes are saved here and will sync later.".into(),
                    Err(CallError::Api(error)) => format!("Sync refused: {}", error.message).into(),
                };
                this.reload();
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for Notes {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        div()
            .id("notes")
            .size_full()
            .overflow_y_scroll()
            .p_6()
            .child(
                div()
                    .v_flex()
                    .gap_4()
                    .max_w(px(640.))
                    .child(div().text_xl().font_semibold().child("Notes"))
                    .child(Input::new(&self.input))
                    .child(div().text_xs().text_color(muted).child(self.status.clone()))
                    .children(self.notes.iter().enumerate().map(|(index, (id, note))| {
                        let id = id.clone();
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap_3()
                            .p_3()
                            .rounded(cx.theme().radius)
                            .border_1()
                            .border_color(cx.theme().border)
                            .child(div().text_sm().child(SharedString::from(note.text.clone())))
                            .child(
                                Button::new(("delete-note", index as u64))
                                    .ghost()
                                    .xsmall()
                                    .label("Delete")
                                    .on_click(cx.listener(move |this, _, _, cx| this.remove(&id, cx))),
                            )
                    })),
            )
    }
}

/// Offers one provider Forge does not ship with, to show how it is done.
/// Any service that speaks the OpenAI protocol is added the same way.
struct MoreProviders;

impl Plugin for MoreProviders {
    fn id(&self) -> &'static str {
        "studio.providers"
    }

    fn register(&self, registry: &mut Registry) {
        registry.provider(forge::models::ProviderSpec::openai_compatible("openrouter", "OpenRouter", "https://openrouter.ai/api/v1"));
        registry.command("studio.about", "About Forge Studio", |_, _| println!("Forge Studio: a standalone Forge app."));
    }
}

fn main() -> anyhow::Result<()> {
    // One folder for everything this app keeps: settings, chats and notes.
    let notes = SyncStore::new(Database::open(app_data_dir(APP)?.join("notes.db"))?)?;
    Forge::new("Forge Studio").local_data(APP)?.plugin(MoreProviders).run(move |window, cx| {
        AppShell::new("Forge Studio", window, cx)
            .page("chat", "Chat", |window, cx| cx.new(|cx| ChatShell::new(window, cx)).into())
            .page_in("Library", "notes", "Notes", move |window, cx| {
                let notes = notes.clone();
                cx.new(|cx| Notes::new(notes, window, cx)).into()
            })
            .with_settings()
    });
    Ok(())
}
