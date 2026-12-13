//! Choosing a model inside the app, with no server and no environment.

// The test macro expands to paths rooted at `gpui`.
extern crate gpui_kit as gpui;

use std::io::{Read as _, Write as _};
use std::net::TcpListener;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};

use orba::ai::{ChatMessage, Event, Request};
use orba::chat::ChatShell;
use orba::data::{MemorySecrets, SecretStore, Settings};
use orba::models::{ActiveModel, AppSecrets, AppSettings, MODEL_SETTING, ModelChoice, ProviderSpec};
use orba::{Plugin, Registry};
use orba::settings::{SettingsPage, THEME_SETTING};
use futures::StreamExt as _;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, App, AppContext as _, ElementId, Entity, TestAppContext, Window, WindowOptions};

fn choice(provider: &str, model: &str, address: &str) -> ModelChoice {
    ModelChoice::new(provider).model(model).address(address)
}

fn build(choice: ModelChoice, secrets: &dyn SecretStore) -> anyhow::Result<Arc<dyn orba::ai::ChatModel>> {
    choice.build(&ProviderSpec::built_in(), secrets)
}

fn secrets_with(entries: &[(&str, &str)]) -> MemorySecrets {
    let secrets = MemorySecrets::default();
    for (name, value) in entries {
        secrets.set(name, value).unwrap();
    }
    secrets
}

#[test]
fn each_provider_builds_from_a_choice_and_says_what_is_missing() {
    let all = secrets_with(&[("anthropic-credential", "sk-ant"), ("openai-credential", "sk-oai"), ("server-credential", "tok")]);
    let name = |choice: ModelChoice| build(choice, &all).unwrap().name();
    assert_eq!(name(choice("anthropic", "", "")), "claude-opus-5-5");
    assert_eq!(name(choice("anthropic", " claude-haiku-5-5 ", "")), "claude-haiku-5-5");
    assert_eq!(name(choice("openai", "some-model", "")), "some-model");
    assert_eq!(name(choice("ollama", "llama", "")), "llama");
    assert_eq!(name(choice("server", "", "https://api.example.com")), "Orba server");
    assert_eq!(name(choice("offline", "", "")), "mock");

    let none = MemorySecrets::default();
    let problem = |choice: ModelChoice| build(choice, &none).err().expect("should be refused").to_string();
    assert_eq!(problem(choice("anthropic", "", "")), "add your Anthropic API key first");
    assert_eq!(problem(choice("openai", "some-model", "")), "add your OpenAI API key first");
    assert_eq!(problem(choice("server", "", "")), "say where the Orba server is");
    assert_eq!(problem(choice("server", "", "https://x.example")), "add your Orba server access token first");
    assert_eq!(problem(choice("ollama", "", "")), "say which Ollama (local) model to use");
    // No key is needed for these.
    assert!(build(choice("ollama", "llama", ""), &none).is_ok());
    assert!(build(choice("offline", "", ""), &none).is_ok());
    assert_eq!(problem(choice("openai", "", "")), "add your OpenAI API key first");
    assert_eq!(build(choice("openai", "", ""), &all).err().unwrap().to_string(), "say which OpenAI model to use");
    assert!(build(choice("retired", "m", ""), &all).err().unwrap().to_string().contains("the provider `retired` is not available"));
}

/// Answers one request with `body` and hands back what was asked.
fn serve_once(content_type: &'static str, body: String) -> (String, Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let (seen, requests) = channel();
    std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        let mut request = Vec::new();
        let mut buffer = [0u8; 4096];
        loop {
            let read = socket.read(&mut buffer).unwrap();
            request.extend_from_slice(&buffer[..read]);
            let text = String::from_utf8_lossy(&request).to_string();
            if let Some(end) = text.find("\r\n\r\n") {
                let length: usize = text
                    .lines()
                    .find_map(|line| line.to_ascii_lowercase().strip_prefix("content-length:").map(|value| value.trim().parse().unwrap()))
                    .unwrap_or(0);
                if request.len() >= end + 4 + length || read == 0 {
                    break;
                }
            }
        }
        let _ = seen.send(String::from_utf8_lossy(&request).to_string());
        let _ = socket.write_all(format!("HTTP/1.1 200 OK\r\ncontent-type: {content_type}\r\nconnection: close\r\n\r\n{body}").as_bytes());
    });
    (address, requests)
}

fn reply_text(model: Arc<dyn orba::ai::ChatModel>) -> String {
    let events: Vec<_> = futures::executor::block_on(model.stream(Request::new(vec![ChatMessage::user("hi")])).collect());
    events
        .into_iter()
        .filter_map(|event| match event.expect("the request should succeed") {
            Event::Text(text) => Some(text),
            _ => None,
        })
        .collect()
}

#[test]
fn the_app_talks_to_anthropic_and_openai_directly_with_the_stored_key() {
    let secrets = secrets_with(&[("anthropic-credential", "sk-ant-from-keychain"), ("openai-credential", "sk-oai-from-keychain")]);

    let claude_reply = [
        "event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n",
        "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"Hello from Claude\"}}\n\n",
        "event: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"}}\n\n",
        "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n",
    ]
    .concat();
    let (address, requests) = serve_once("text/event-stream", claude_reply);
    let claude = build(choice("anthropic", "", &address), &secrets).unwrap();
    assert_eq!(reply_text(claude), "Hello from Claude");
    let request = requests.recv().unwrap().to_ascii_lowercase();
    assert!(request.starts_with("post /v1/messages "), "{request}");
    assert!(request.contains("x-api-key: sk-ant-from-keychain"));

    let openai_reply = "data: {\"choices\":[{\"delta\":{\"content\":\"Hello from OpenAI\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n".to_owned();
    let (address, requests) = serve_once("text/event-stream", openai_reply);
    let openai = build(choice("openai", "some-model", &format!("{address}/v1")), &secrets).unwrap();
    assert_eq!(reply_text(openai), "Hello from OpenAI");
    let request = requests.recv().unwrap().to_ascii_lowercase();
    assert!(request.starts_with("post /v1/chat/completions "), "{request}");
    assert!(request.contains("authorization: bearer sk-oai-from-keychain"));
    assert!(request.contains("\"model\":\"some-model\""));
}

struct Fixture {
    window: AnyWindowHandle,
    page: Entity<SettingsPage>,
    chat: Entity<ChatShell>,
    settings: Settings,
    secrets: Arc<MemorySecrets>,
}

/// A secret store the app and the test can both see.
struct Shared(Arc<MemorySecrets>);

impl SecretStore for Shared {
    fn get(&self, name: &str) -> anyhow::Result<Option<String>> {
        self.0.get(name)
    }
    fn set(&self, name: &str, secret: &str) -> anyhow::Result<()> {
        self.0.set(name, secret)
    }
    fn delete(&self, name: &str) -> anyhow::Result<()> {
        self.0.delete(name)
    }
}

fn open(cx: &mut TestAppContext, settings: Settings, secrets: Arc<MemorySecrets>) -> Fixture {
    let (window, page, chat) = cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(AppSettings(settings.clone()));
        cx.set_global(AppSecrets(Arc::new(Shared(secrets.clone()))));
        cx.set_global(ActiveModel::default());
        let (window, page) =
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| cx.new(|cx| SettingsPage::new(window, cx))).unwrap();
        // A chat elsewhere in the app, to see it follow the choice.
        let (_, chat) = gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| cx.new(|cx| ChatShell::new(window, cx))).unwrap();
        (window.into(), page, chat)
    });
    Fixture { window, page, chat, settings, secrets }
}

impl Fixture {
    fn in_window<R>(&self, cx: &mut TestAppContext, f: impl FnOnce(&mut Window, &mut App) -> R) -> R {
        cx.update_window(self.window, |_, window, cx| {
            window.render_frame(cx);
            f(window, cx)
        })
        .unwrap()
    }

    fn click(&self, cx: &mut TestAppContext, id: impl Into<ElementId>) {
        self.in_window(cx, |window, cx| window.click(id, cx));
        cx.run_until_parked();
    }

    /// Goes to one of the settings pages.
    fn show(&self, cx: &mut TestAppContext, page: &'static str) {
        self.page.update(cx, |settings, cx| settings.open(page, cx));
        cx.run_until_parked();
    }

    /// Opens a dropdown and picks the option at a place in its list.
    fn pick(&self, cx: &mut TestAppContext, dropdown: &'static str, index: usize) {
        self.click(cx, dropdown);
        self.click(cx, (dropdown, index));
    }

    /// Picks a model provider by its id.
    fn provider(&self, cx: &mut TestAppContext, id: &str) {
        let index = cx.read(orba::models::providers).iter().position(|spec| spec.id == id).expect("the provider is offered");
        self.pick(cx, "orba-settings-provider", index);
    }

    fn type_into(&self, cx: &mut TestAppContext, id: &'static str, text: &str) {
        self.in_window(cx, |window, cx| {
            window.click(id, cx);
            window.press(&orba::app::shortcut("a"), cx);
            window.input(text, cx);
        });
    }

    fn label(&self, cx: &mut TestAppContext, id: &'static str) -> String {
        self.in_window(cx, |window, _| window.find(id).label().unwrap_or_default().to_owned())
    }

    fn saved_choice(&self) -> Option<ModelChoice> {
        self.settings.get(MODEL_SETTING).unwrap()
    }
}

fn fresh(cx: &mut TestAppContext) -> Fixture {
    let settings = Settings::in_memory();
    open(cx, settings, Arc::new(MemorySecrets::default()))
}

#[gpui_kit::test]
fn entering_a_key_saves_it_to_the_credential_store_and_switches_the_model(cx: &mut TestAppContext) {
    let fixture = fresh(cx);
    assert_eq!(fixture.chat.read_with(cx, |chat, _| chat.model_name()), None);
    assert_eq!(fixture.label(cx, "orba-settings-secret-state"), "none");

    fixture.type_into(cx, "orba-settings-secret", "sk-ant-secret-123");
    fixture.click(cx, "orba-settings-save");

    assert_eq!(fixture.label(cx, "orba-settings-status"), "Saved. Now using claude-opus-5-5.");
    assert_eq!(fixture.secrets.get("anthropic-credential").unwrap().as_deref(), Some("sk-ant-secret-123"));
    assert_eq!(fixture.saved_choice(), Some(choice("anthropic", "", "")));
    // The key is in the credential store and nowhere in the settings database.
    for key in fixture.settings.keys("").unwrap() {
        let stored: serde_json::Value = fixture.settings.get(&key).unwrap().unwrap();
        assert!(!stored.to_string().contains("sk-ant-secret-123"), "{key} holds the key");
    }
    // The form no longer holds it either, and only says that one is saved.
    assert_eq!(fixture.label(cx, "orba-settings-secret-state"), "saved");
    fixture.page.read_with(cx, |_, cx| assert!(cx.global::<ActiveModel>().0.is_some()));
    // The chat already open elsewhere now uses the chosen model.
    assert_eq!(fixture.chat.read_with(cx, |chat, _| chat.model_name()).as_deref(), Some("claude-opus-5-5"));
}

#[gpui_kit::test]
fn a_choice_that_cannot_work_is_refused_and_nothing_changes(cx: &mut TestAppContext) {
    let fixture = fresh(cx);
    fixture.provider(cx, "offline");
    fixture.click(cx, "orba-settings-save");
    assert_eq!(fixture.label(cx, "orba-settings-status"), "Saved. Now using mock.");

    // OpenAI with a model named but no key.
    fixture.provider(cx, "openai");
    fixture.type_into(cx, "orba-settings-model", "some-model");
    fixture.click(cx, "orba-settings-save");

    assert_eq!(fixture.label(cx, "orba-settings-status"), "add your OpenAI API key first");
    assert_eq!(fixture.saved_choice(), Some(choice("offline", "", "")));
    assert_eq!(fixture.chat.read_with(cx, |chat, _| chat.model_name()).as_deref(), Some("mock"));

    // With the key, the same choice goes through.
    fixture.type_into(cx, "orba-settings-secret", "sk-oai-1");
    fixture.click(cx, "orba-settings-save");
    assert_eq!(fixture.label(cx, "orba-settings-status"), "Saved. Now using some-model.");
    assert_eq!(fixture.saved_choice(), Some(choice("openai", "some-model", "")));
    assert_eq!(fixture.secrets.get("openai-credential").unwrap().as_deref(), Some("sk-oai-1"));
}

#[gpui_kit::test]
fn a_saved_key_can_be_replaced_or_removed_and_each_provider_keeps_its_own(cx: &mut TestAppContext) {
    let fixture = fresh(cx);
    fixture.type_into(cx, "orba-settings-secret", "first-key");
    fixture.click(cx, "orba-settings-save");
    fixture.type_into(cx, "orba-settings-secret", "second-key");
    fixture.click(cx, "orba-settings-save");
    assert_eq!(fixture.secrets.get("anthropic-credential").unwrap().as_deref(), Some("second-key"));

    // Saving again with the field empty keeps the key that is there.
    fixture.click(cx, "orba-settings-save");
    assert_eq!(fixture.secrets.get("anthropic-credential").unwrap().as_deref(), Some("second-key"));

    // Another provider has no key of its own yet.
    fixture.provider(cx, "openai");
    assert_eq!(fixture.label(cx, "orba-settings-secret-state"), "none");
    fixture.provider(cx, "anthropic");
    assert_eq!(fixture.label(cx, "orba-settings-secret-state"), "saved");

    fixture.click(cx, "orba-settings-forget");
    assert_eq!(fixture.secrets.get("anthropic-credential").unwrap(), None);
    assert_eq!(fixture.label(cx, "orba-settings-secret-state"), "none");
    assert_eq!(fixture.label(cx, "orba-settings-status"), "Your Anthropic API key was removed from this computer.");
}

#[gpui_kit::test]
fn the_choice_and_the_appearance_are_there_the_next_time_the_app_opens(cx: &mut TestAppContext) {
    let fixture = fresh(cx);
    fixture.provider(cx, "ollama");
    fixture.type_into(cx, "orba-settings-model", "llama-local");
    fixture.click(cx, "orba-settings-save");
    fixture.show(cx, "appearance");
    fixture.click(cx, ("orba-settings-mode", 2usize));
    assert_eq!(fixture.settings.get::<String>(THEME_SETTING).unwrap().as_deref(), Some("dark"));
    // Leave the shared theme as other tests expect to find it.
    fixture.click(cx, ("orba-settings-mode", 1usize));
    fixture.settings.set(THEME_SETTING, &"dark").unwrap();

    // A second launch over the same stores, before anything is clicked.
    let reopened = open(cx, fixture.settings.clone(), fixture.secrets.clone());
    reopened.in_window(cx, |window, _| {
        assert_eq!(window.find("orba-settings-model").value(), Some("llama-local"));
    });
    cx.update(|cx| orba::models::activate_saved(cx)).unwrap();
    assert_eq!(reopened.chat.read_with(cx, |chat, _| chat.model_name()).as_deref(), Some("llama-local"));
}

/// What an app adds to offer a provider Orba does not ship with.
struct MoreProviders(String);

impl Plugin for MoreProviders {
    fn id(&self) -> &'static str {
        "test.providers"
    }

    fn register(&self, registry: &mut Registry) {
        registry.provider(ProviderSpec::openai_compatible("grok", "Grok", self.0.clone()).default_model("grok-test"));
    }
}

#[gpui_kit::test]
fn a_plugin_can_add_a_provider_that_then_works_like_the_built_in_ones(cx: &mut TestAppContext) {
    let reply = "data: {\"choices\":[{\"delta\":{\"content\":\"Hello from Grok\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n".to_owned();
    let (address, requests) = serve_once("text/event-stream", reply);
    cx.update(|cx| {
        let mut registry = Registry::default();
        MoreProviders(format!("{address}/v1")).register(&mut registry);
        cx.set_global(registry);
    });
    let fixture = fresh(cx);

    // It is offered next to the built-in providers, with a key of its own.
    fixture.provider(cx, "grok");
    assert_eq!(fixture.label(cx, "orba-settings-secret-state"), "none");
    fixture.type_into(cx, "orba-settings-secret", "xai-key-1");
    fixture.click(cx, "orba-settings-save");

    assert_eq!(fixture.label(cx, "orba-settings-status"), "Saved. Now using grok-test.");
    assert_eq!(fixture.secrets.get("grok-credential").unwrap().as_deref(), Some("xai-key-1"));
    assert_eq!(fixture.secrets.get("openai-credential").unwrap(), None);
    assert_eq!(fixture.saved_choice(), Some(choice("grok", "", "")));

    // And the model it built talks to that provider with that key.
    let model = fixture.page.read_with(cx, |_, cx| cx.global::<ActiveModel>().0.clone()).unwrap();
    assert_eq!(reply_text(model), "Hello from Grok");
    let request = requests.recv().unwrap().to_ascii_lowercase();
    assert!(request.starts_with("post /v1/chat/completions "), "{request}");
    assert!(request.contains("authorization: bearer xai-key-1"));
    assert!(request.contains("\"model\":\"grok-test\""));
}

const BRAND_THEMES: &str = r##"{
  "name": "Acme",
  "themes": [
    {"name": "Acme Dark", "mode": "dark", "radius": 2, "colors": {"background": "#0b1020", "primary.background": "#7c3aed"}},
    {"name": "Acme Paper", "mode": "light", "colors": {"background": "#fdf6e3"}}
  ]
}"##;

#[gpui_kit::test]
fn the_app_can_be_light_dark_or_follow_the_system_and_remembers_which(cx: &mut TestAppContext) {
    use orba::theme::{self, Appearance};
    let fixture = fresh(cx);
    // Until the user chooses, the app follows the system.
    fixture.page.read_with(cx, |_, cx| assert_eq!(theme::appearance(cx), Appearance::System));

    fixture.show(cx, "appearance");
    fixture.click(cx, ("orba-settings-mode", 2usize));
    fixture.page.read_with(cx, |_, cx| {
        assert_eq!(theme::appearance(cx), Appearance::Dark);
        assert!(gpui_kit::component::Theme::global(cx).is_dark());
    });
    assert_eq!(fixture.settings.get::<Appearance>(THEME_SETTING).unwrap(), Some(Appearance::Dark));

    fixture.click(cx, ("orba-settings-mode", 1usize));
    fixture.page.read_with(cx, |_, cx| assert!(!gpui_kit::component::Theme::global(cx).is_dark()));

    fixture.click(cx, ("orba-settings-mode", 0usize));
    assert_eq!(fixture.settings.get::<Appearance>(THEME_SETTING).unwrap(), Some(Appearance::System));
}

#[gpui_kit::test]
fn an_apps_own_themes_can_be_chosen_one_for_light_and_one_for_dark(cx: &mut TestAppContext) {
    use orba::theme::{self, Appearance};
    use gpui_kit::component::{ActiveTheme as _, Theme};
    let fixture = fresh(cx);
    // With only the built-in pair there is nothing to choose between.
    fixture.show(cx, "appearance");
    assert!(fixture.in_window(cx, |window, _| window.find_all("orba-settings-dark-theme").is_empty()));

    let added = cx.update(|cx| theme::register(BRAND_THEMES, cx)).unwrap();
    assert_eq!(added, ["Acme Dark", "Acme Paper"]);
    // Registering the same themes again adds nothing.
    assert!(cx.update(|cx| theme::register(BRAND_THEMES, cx)).unwrap().is_empty());
    assert!(cx.update(|cx| theme::register("not json", cx)).is_err());
    cx.run_until_parked();

    fixture.click(cx, ("orba-settings-mode", 2usize));
    let default_background = fixture.page.read_with(cx, |_, cx| cx.theme().background);
    fixture.pick(cx, "orba-settings-dark-theme", 0);

    fixture.page.read_with(cx, |_, cx| {
        assert_eq!(cx.theme().theme_name().as_ref(), "Acme Dark");
        assert_ne!(cx.theme().background, default_background);
        assert_eq!(cx.theme().radius, gpui_kit::px(2.));
        assert_eq!(theme::selected(true, cx), "Acme Dark");
        // The light look is untouched.
        assert_eq!(theme::selected(false, cx), "Default Light");
    });
    assert_eq!(fixture.settings.get::<String>(theme::DARK_THEME_SETTING).unwrap().as_deref(), Some("Acme Dark"));

    // Switching to light shows the light theme; back to dark, the chosen one.
    fixture.click(cx, ("orba-settings-mode", 1usize));
    fixture.page.read_with(cx, |_, cx| assert_eq!(cx.theme().theme_name().as_ref(), "Default Light"));
    fixture.pick(cx, "orba-settings-light-theme", 0);
    fixture.page.read_with(cx, |_, cx| assert_eq!(cx.theme().theme_name().as_ref(), "Acme Paper"));
    fixture.click(cx, ("orba-settings-mode", 2usize));
    fixture.page.read_with(cx, |_, cx| {
        assert_eq!(cx.theme().theme_name().as_ref(), "Acme Dark");
        assert_eq!(theme::appearance(cx), Appearance::Dark);
        assert!(Theme::global(cx).is_dark());
    });
    assert!(cx.update(|cx| theme::select("No Such Theme", cx)).is_err());
}

#[gpui_kit::test]
fn an_apps_default_theme_is_used_without_becoming_the_users_choice(cx: &mut TestAppContext) {
    use orba::theme::{self, Appearance};
    let fixture = fresh(cx);
    cx.update(|cx| theme::register(BRAND_THEMES, cx)).unwrap();
    cx.update(|cx| theme::use_default("Acme Dark", cx)).unwrap();
    cx.update(|cx| theme::set_appearance(Appearance::Dark, None, cx));
    cx.run_until_parked();
    fixture.page.read_with(cx, |_, cx| assert_eq!(theme::selected(true, cx), "Acme Dark"));
    // Nothing is saved, so a choice the user makes later is the only one kept.
    assert_eq!(fixture.settings.get::<String>(theme::DARK_THEME_SETTING).unwrap(), None);
    assert!(cx.update(|cx| theme::use_default("No Such Theme", cx)).is_err());
}

#[gpui_kit::test]
fn density_is_chosen_on_the_settings_page_and_kept(cx: &mut TestAppContext) {
    use orba::density::{self, DENSITY_SETTING, Density};
    let fixture = fresh(cx);
    assert_eq!(cx.read(density::current), Density::Comfortable);
    fixture.show(cx, "appearance");
    fixture.click(cx, ("orba-settings-density", 2usize));
    assert_eq!(cx.read(density::current), Density::Relaxed);
    assert_eq!(fixture.settings.get::<Density>(DENSITY_SETTING).unwrap(), Some(Density::Relaxed));
    // Relaxed rows are 36 px, grown by the interface size.
    assert_eq!(cx.read(density::spacing).row, gpui_kit::px(36.) * cx.read(orba::scale::factor));
    fixture.click(cx, ("orba-settings-density", 0usize));
    assert_eq!(cx.read(density::spacing).table, gpui_kit::component::Size::XSmall);
}

#[test]
fn a_setting_can_be_read_without_the_app() {
    const LIMIT: orba::settings::Setting<f64> = orba::settings::Setting::new("tests.limit", || 3.0);
    let store = orba::data::Settings::in_memory();
    assert_eq!(LIMIT.read(&store), 3.0, "the default until set");
    store.set("tests.limit", &7.5).unwrap();
    assert_eq!(LIMIT.read(&store), 7.5);
}
