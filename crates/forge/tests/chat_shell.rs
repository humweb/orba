//! Drives the real chat shell in a headless window: typing, clicking and
//! waiting on an agent that runs on its own threads.

// The test macro expands to paths rooted at `gpui`.
extern crate gpui_kit as gpui;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use forge::Registry;
use forge::ai::{MockModel, NoArgs, Part, Role, Tool};
use forge::chat::{ChatHistory, ChatShell};
use forge::data::{ChatStore, Database};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Bounds, Entity, Point, TestAppContext, Window,
    WindowBounds, WindowOptions, px, size,
};

struct Fixture {
    window: AnyWindowHandle,
    shell: Entity<ChatShell>,
    store: ChatStore,
    /// How many times the approval-gated tool actually ran.
    rings: Arc<AtomicUsize>,
}

/// Opens a chat shell backed by the offline model, an approval-gated tool
/// and an in-memory history store.
fn open(cx: &mut TestAppContext) -> Fixture {
    // The agent runs on real threads, which the test executor must wait for.
    cx.executor().allow_parking();
    let rings = Arc::new(AtomicUsize::new(0));
    let store = ChatStore::new(Database::open_in_memory().unwrap()).unwrap();

    let (window, shell) = cx.update(|cx| {
        gpui_kit::init(cx);
        let mut registry = Registry::default();
        registry.model(MockModel { delay: Duration::ZERO });
        let counter = rings.clone();
        let ring = Tool::new("ring_bell", "Ring a bell.", move |_: NoArgs| {
            let counter = counter.clone();
            async move {
                counter.fetch_add(1, Ordering::SeqCst);
                Ok("The bell rang.".to_owned())
            }
        });
        registry.tool(ring.requires_approval(true));
        cx.set_global(registry);
        cx.set_global(ChatHistory(store.clone()));

        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: Point::default(),
                size: size(px(1000.), px(700.)),
            })),
            ..Default::default()
        };
        let (window, shell) =
            gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| ChatShell::new(window, cx)))
                .expect("open test window");
        (window.into(), shell)
    });
    Fixture { window, shell, store, rings }
}

impl Fixture {
    fn in_window<R>(&self, cx: &mut TestAppContext, f: impl FnOnce(&mut Window, &mut App) -> R) -> R {
        cx.update_window(self.window, |_, window, cx| {
            window.render_frame(cx);
            f(window, cx)
        })
        .expect("test window closed")
    }

    /// Types `prompt` into the composer and presses Enter.
    fn send(&self, cx: &mut TestAppContext, prompt: &str) {
        self.in_window(cx, |window, cx| {
            window.click("forge-chat-input", cx);
            window.input(prompt, cx);
            window.press("enter", cx);
        });
    }

    /// Waits in real time, since the agent's threads do not follow the test clock.
    fn wait_for(&self, cx: &mut TestAppContext, what: &str, ready: impl Fn(&mut Window, &mut App) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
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

    /// Waits for a tool card to ask for approval, returning its Allow button's id.
    fn wait_for_approval_prompt(&self, cx: &mut TestAppContext) -> String {
        self.wait_for(cx, "the approval prompt", |window, _| approve_button(window).is_some());
        self.in_window(cx, |window, _| approve_button(window).unwrap())
    }

    fn saved(&self, cx: &mut TestAppContext) -> Vec<(String, String)> {
        let id = self.shell.read_with(cx, |shell, _| shell.conversation_id()).expect("a saved conversation");
        self.store.messages(id).unwrap().into_iter().map(|m| (m.role, m.content)).collect()
    }
}

/// The id of the Allow button on a pending tool card, if one is showing.
fn approve_button(window: &Window) -> Option<String> {
    // The mock model numbers its calls by conversation length.
    (1..20).map(|n| format!("approve-mock_call_{n}")).find(|id| window.try_find(gpui_kit::SharedString::from(id.clone())).is_some())
}

fn decline_id(approve: &str) -> gpui_kit::SharedString {
    approve.replacen("approve-", "decline-", 1).into()
}

#[gpui_kit::test]
fn enter_sends_the_prompt_and_saves_the_exchange(cx: &mut TestAppContext) {
    let fixture = open(cx);

    // The offline model answers every prompt by calling the one tool it has.
    fixture.send(cx, "hello there");
    let approve = fixture.wait_for_approval_prompt(cx);
    // While the reply is running the composer is cleared and Stop replaces Send.
    fixture.in_window(cx, |window, _| {
        assert_eq!(window.find("forge-chat-input").value(), Some(""));
        assert!(window.try_find("forge-chat-stop").is_some());
        assert!(window.try_find("forge-chat-send").is_none());
    });
    fixture.in_window(cx, |window, cx| window.click(gpui_kit::SharedString::from(approve), cx));
    fixture.wait_for_reply(cx);

    fixture.in_window(cx, |window, _| assert!(window.try_find("forge-chat-send").is_some()));
    let saved = fixture.saved(cx);
    assert_eq!(saved[0], ("user".to_owned(), "hello there".to_owned()));
    assert!(saved.len() >= 2 && saved[1..].iter().all(|(role, _)| role == "assistant"), "{saved:?}");
}

#[gpui_kit::test]
fn allowing_a_tool_runs_it_and_continues_the_reply(cx: &mut TestAppContext) {
    let fixture = open(cx);

    fixture.send(cx, "ring_bell please");
    let approve = fixture.wait_for_approval_prompt(cx);
    assert_eq!(fixture.rings.load(Ordering::SeqCst), 0, "the tool ran before it was approved");
    fixture.in_window(cx, |window, cx| window.click(gpui_kit::SharedString::from(approve), cx));
    fixture.wait_for_reply(cx);

    assert_eq!(fixture.rings.load(Ordering::SeqCst), 1);
    fixture.shell.read_with(cx, |shell, _| {
        let messages = shell.messages();
        // user, assistant tool call, tool result, final assistant reply
        assert_eq!(messages.len(), 4, "{messages:?}");
        assert!(matches!(&messages[2].parts[0], Part::ToolResult(result) if !result.is_error && result.output == "The bell rang."));
        assert_eq!(messages[3].role, Role::Assistant);
        assert!(messages[3].text().contains("The bell rang."));
    });
    fixture.in_window(cx, |window, _| assert!(approve_button(window).is_none()));
}

#[gpui_kit::test]
fn declining_a_tool_reports_it_to_the_model_without_running_it(cx: &mut TestAppContext) {
    let fixture = open(cx);

    fixture.send(cx, "ring_bell please");
    let approve = fixture.wait_for_approval_prompt(cx);
    fixture.in_window(cx, |window, cx| window.click(decline_id(&approve), cx));
    fixture.wait_for_reply(cx);

    assert_eq!(fixture.rings.load(Ordering::SeqCst), 0);
    fixture.shell.read_with(cx, |shell, _| {
        let result = &shell.messages()[2].parts[0];
        assert!(
            matches!(result, Part::ToolResult(result) if result.is_error && result.output == "the user declined this tool call"),
            "{result:?}"
        );
    });
}

#[gpui_kit::test]
fn stopping_declines_a_pending_tool_and_leaves_a_usable_conversation(cx: &mut TestAppContext) {
    let fixture = open(cx);

    fixture.send(cx, "ring_bell please");
    fixture.wait_for_approval_prompt(cx);
    fixture.in_window(cx, |window, cx| window.click("forge-chat-stop", cx));
    fixture.wait_for_reply(cx);

    fixture.in_window(cx, |window, _| {
        assert!(approve_button(window).is_none());
        assert!(window.try_find("forge-chat-send").is_some());
    });
    fixture.shell.read_with(cx, |shell, _| {
        // The unanswered tool call is dropped: a call without a result would
        // make the next request invalid.
        assert!(shell.messages().iter().all(|message| message.tool_calls().next().is_none()), "{:?}", shell.messages());
    });

    // The next message works, and the stopped tool never ran.
    fixture.send(cx, "ring_bell again");
    let approve = fixture.wait_for_approval_prompt(cx);
    assert_eq!(fixture.rings.load(Ordering::SeqCst), 0);
    fixture.in_window(cx, |window, cx| window.click(gpui_kit::SharedString::from(approve), cx));
    fixture.wait_for_reply(cx);
    assert_eq!(fixture.rings.load(Ordering::SeqCst), 1);
}

#[gpui_kit::test]
fn new_chat_and_the_sidebar_switch_between_saved_conversations(cx: &mut TestAppContext) {
    let fixture = open(cx);
    let finish = |fixture: &Fixture, cx: &mut TestAppContext, prompt: &str| {
        fixture.send(cx, prompt);
        let approve = fixture.wait_for_approval_prompt(cx);
        fixture.in_window(cx, |window, cx| window.click(decline_id(&approve), cx));
        fixture.wait_for_reply(cx);
    };

    finish(&fixture, cx, "first topic");
    let first = fixture.shell.read_with(cx, |shell, _| shell.conversation_id()).unwrap();

    fixture.in_window(cx, |window, cx| window.click("forge-chat-new", cx));
    fixture.shell.read_with(cx, |shell, _| {
        assert_eq!(shell.conversation_id(), None);
        assert!(shell.messages().is_empty());
    });
    finish(&fixture, cx, "second topic");
    let second = fixture.shell.read_with(cx, |shell, _| shell.conversation_id()).unwrap();
    assert_ne!(first, second);
    let titles: Vec<String> = fixture.store.conversations().unwrap().into_iter().map(|c| c.title).collect();
    assert_eq!(titles.len(), 2);
    assert!(titles.contains(&"first topic".to_owned()) && titles.contains(&"second topic".to_owned()));

    // The sidebar marks the open conversation and switches on click.
    let row = |id: i64| ("forge-chat-conversation", id as u64);
    fixture.in_window(cx, |window, cx| {
        assert_eq!(window.find(row(second)).selected(), Some(true));
        assert_eq!(window.find(row(first)).selected(), Some(false));
        assert_eq!(window.find(row(first)).label(), Some("first topic"));
        window.click(row(first), cx);
    });
    fixture.shell.read_with(cx, |shell, _| {
        assert_eq!(shell.conversation_id(), Some(first));
        assert_eq!(shell.messages()[0].text(), "first topic");
    });
    fixture.in_window(cx, |window, _| assert_eq!(window.find(row(first)).selected(), Some(true)));
}
