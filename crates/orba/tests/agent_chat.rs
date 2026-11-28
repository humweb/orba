//! A coding agent that runs as its own program, shown in the real chat
//! view. The agent is a stand-in that speaks the same protocol: this test
//! program, started again with a variable set.

// The test macro expands to paths rooted at `gpui`.
extern crate gpui_kit as gpui;

use std::sync::Arc;
use std::time::{Duration, Instant};

use orba::acp::AcpAgent;
use orba::ai::{Part, Role};
use orba::chat::ChatShell;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, App, AppContext as _, Bounds, Entity, Point, TestAppContext, Window, WindowBounds, WindowOptions, px, size};

/// Not a test: what this program does when started as the stand-in agent.
#[test]
fn fake_agent() {
    orba::acp::fake::serve_if_asked();
}

struct Chat {
    window: AnyWindowHandle,
    shell: Entity<ChatShell>,
}

fn open(cx: &mut TestAppContext) -> Chat {
    // The agent runs on real threads, which the test executor must wait for.
    cx.executor().allow_parking();
    let agent = AcpAgent::new("Fake agent", std::env::current_exe().unwrap().to_string_lossy())
        .args(["--exact", "fake_agent", "--nocapture", "--test-threads=1"])
        .env("ORBA_FAKE_ACP", "normal")
        .cwd(std::env::temp_dir())
        .direct();
    let (window, shell) = cx.update(|cx| {
        gpui_kit::init(cx);
        let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(Bounds { origin: Point::default(), size: size(px(1000.), px(700.)) })), ..Default::default() };
        let (window, shell) = gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| ChatShell::with_model(Arc::new(agent), window, cx))).unwrap();
        (window.into(), shell)
    });
    Chat { window, shell }
}

impl Chat {
    fn in_window<R>(&self, cx: &mut TestAppContext, f: impl FnOnce(&mut Window, &mut App) -> R) -> R {
        cx.update_window(self.window, |_, window, cx| {
            window.render_frame(cx);
            f(window, cx)
        })
        .unwrap()
    }

    fn send(&self, cx: &mut TestAppContext, prompt: &str) {
        self.in_window(cx, |window, cx| {
            window.click("orba-chat-input", cx);
            window.input(prompt, cx);
            window.press("enter", cx);
        });
    }

    fn wait_for(&self, cx: &mut TestAppContext, what: &str, ready: impl Fn(&mut Window, &mut App) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            cx.run_until_parked();
            if self.in_window(cx, &ready) {
                return;
            }
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn wait_for_reply(&self, cx: &mut TestAppContext) {
        let shell = self.shell.clone();
        self.wait_for(cx, "the reply to finish", move |_, cx| !shell.read(cx).is_streaming());
    }

    fn last_reply(&self, cx: &mut TestAppContext) -> String {
        self.shell.read_with(cx, |shell, _| shell.messages().last().map(|message| message.text()).unwrap_or_default())
    }
}

#[gpui_kit::test]
fn the_chat_shows_an_agent_s_work_and_asks_before_it_changes_anything(cx: &mut TestAppContext) {
    let chat = open(cx);
    assert_eq!(chat.shell.read_with(cx, |shell, _| shell.model_name()), Some("Fake agent".to_owned()));

    chat.send(cx, "edit");
    // The agent's tool gets a card with the same Allow and Decline as any other.
    chat.wait_for(cx, "the agent to ask", |window, _| window.try_find("approve-t1").is_some());
    chat.in_window(cx, |window, cx| window.click("approve-t1", cx));
    chat.wait_for_reply(cx);
    chat.in_window(cx, |window, _| {
        assert!(window.try_find("orba-chat-tool-t1").is_some());
        assert!(window.try_find("approve-t1").is_none());
    });
    chat.shell.read_with(cx, |shell, _| {
        let messages = shell.messages();
        assert_eq!(messages.len(), 4, "{messages:?}");
        assert!(matches!(&messages[2].parts[0], Part::ToolResult(result) if !result.is_error && result.output.contains("+ new line")));
        assert_eq!((messages[3].role, messages[3].text()), (Role::Assistant, "Changed.".to_owned()));
    });

    // The next message continues the agent's own session: it is sent
    // alone, not with the conversation repeated.
    chat.send(cx, "count");
    chat.wait_for_reply(cx);
    let reply = chat.last_reply(cx);
    assert!(reply.contains("session=s1 prompts=2 blocks=1") && reply.contains("recap=false"), "{reply}");

    // Declining leaves things as they were, and says so.
    chat.send(cx, "edit");
    chat.wait_for(cx, "the agent to ask again", |window, _| window.try_find("decline-t1").is_some());
    chat.in_window(cx, |window, cx| window.click("decline-t1", cx));
    chat.wait_for_reply(cx);
    assert_eq!(chat.last_reply(cx), "Left as it was.");
}

#[gpui_kit::test]
fn stopping_a_reply_stops_the_agent_and_the_chat_carries_on(cx: &mut TestAppContext) {
    let chat = open(cx);
    chat.send(cx, "slow");
    let shell = chat.shell.clone();
    chat.wait_for(cx, "the agent to start", move |_, cx| shell.read(cx).messages().len() >= 1 && shell.read(cx).is_streaming());
    // Give its first words time to arrive.
    std::thread::sleep(Duration::from_millis(200));
    chat.in_window(cx, |window, cx| window.click("orba-chat-stop", cx));
    chat.wait_for_reply(cx);

    chat.send(cx, "count");
    chat.wait_for_reply(cx);
    let reply = chat.last_reply(cx);
    assert!(reply.contains("cancels=1"), "{reply}");
}

#[test]
fn agents_and_more_hosted_services_are_offered_as_providers() {
    use orba::data::MemorySecrets;
    use orba::models::{ModelChoice, ProviderSpec};

    let providers = ProviderSpec::built_in();
    let ids: Vec<&str> = providers.iter().map(|spec| spec.id.as_str()).collect();
    for id in ["anthropic", "openai", "xai", "gemini", "mistral", "deepseek", "groq", "openrouter", "ollama", "claude-code", "codex", "gemini-cli", "opencode", "acp"] {
        assert!(ids.contains(&id), "{id} is missing from {ids:?}");
    }
    let secrets = MemorySecrets::default();

    // An agent needs no key and no model name: it has its own.
    let claude = ModelChoice::new("claude-code").build(&providers, &secrets).unwrap();
    assert_eq!(claude.name(), "Claude Code");
    let spec = providers.iter().find(|spec| spec.id == "claude-code").unwrap();
    assert!(spec.credential.is_none() && spec.model_optional && !spec.needs_nothing());
    assert_eq!(spec.model_label, "Model");
    assert_eq!(spec.address_label, "Working folder");

    // Any other agent is a command the user gives.
    let error = ModelChoice::new("acp").build(&providers, &secrets).err().unwrap().to_string();
    assert!(error.contains("say which"), "{error}");
    let other = ModelChoice { provider: "acp".into(), model: "my-agent --acp".into(), address: String::new() };
    assert!(other.build(&providers, &secrets).is_ok());

    // A hosted service wants its key before anything is sent.
    let error = ModelChoice { provider: "xai".into(), model: "some-model".into(), address: String::new() }.build(&providers, &secrets).err().unwrap().to_string();
    assert!(error.contains("add your xAI (Grok) API key first"), "{error}");
}

#[gpui_kit::test]
fn typing_a_slash_offers_the_agent_s_commands_and_the_chat_shows_its_memory(cx: &mut TestAppContext) {
    let chat = open(cx);
    let typed = |cx: &mut TestAppContext, text: &str| {
        chat.in_window(cx, |window, cx| {
            window.click("orba-chat-input", cx);
            window.press(&orba::app::shortcut("a"), cx);
            window.input(text, cx);
        });
        cx.run_until_parked();
    };
    let offered = |cx: &mut TestAppContext| chat.shell.read_with(cx, |shell, cx| shell.offered_commands(cx).into_iter().map(|command| command.name).collect::<Vec<_>>());

    // Before the agent has been started, nothing is known of its commands.
    typed(cx, "/");
    assert!(offered(cx).is_empty());
    typed(cx, "plan");
    chat.in_window(cx, |window, cx| window.press("enter", cx));
    chat.wait_for_reply(cx);
    // Its memory and what the chat has cost are shown where usage is.
    assert_eq!(chat.shell.read_with(cx, |shell, _| shell.context().map(|context| (context.used, context.size))), Some((12000, 200000)));
    chat.in_window(cx, |window, _| assert_eq!(window.find("orba-chat-usage").label(), Some("12.0k of 200.0k tokens of context (6%) \u{b7} $0.42")));

    // A slash offers them all; more letters narrow them; a space ends the offer.
    typed(cx, "/");
    assert_eq!(offered(cx), ["review", "compact"]);
    chat.in_window(cx, |window, _| assert_eq!(window.find(("orba-chat-command", 0usize)).label(), Some("/review")));
    typed(cx, "/co");
    assert_eq!(offered(cx), ["compact"]);
    typed(cx, "/compact now");
    assert!(offered(cx).is_empty());
    typed(cx, "not a command /re");
    assert!(offered(cx).is_empty());

    // Clicking one, or Tab, puts it in the box ready for what it takes.
    typed(cx, "/re");
    chat.in_window(cx, |window, cx| window.click(("orba-chat-command", 0usize), cx));
    chat.in_window(cx, |window, _| assert_eq!(window.find("orba-chat-input").value(), Some("/review ")));
    typed(cx, "/c");
    chat.in_window(cx, |window, cx| window.press("tab", cx));
    chat.in_window(cx, |window, _| assert_eq!(window.find("orba-chat-input").value(), Some("/compact ")));

    // And it is sent to the agent as typed.
    chat.in_window(cx, |window, cx| {
        window.input("please", cx);
        window.press("enter", cx);
    });
    chat.wait_for_reply(cx);
    assert_eq!(chat.last_reply(cx), "You said: /compact please");
}
