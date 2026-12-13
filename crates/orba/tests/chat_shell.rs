//! Drives the real chat shell in a headless window: typing, clicking and
//! waiting on an agent that runs on its own threads.

// The test macro expands to paths rooted at `gpui`.
extern crate gpui_kit as gpui;

use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use orba::Registry;
use orba::ai::{Attachment, ChatModel, EventStream, MockModel, NoArgs, Part, Request, Role, Tool, Usage};
use orba::chat::{ChatHistory, ChatShell};
use orba::data::ChatStore;
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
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
    /// The chat name sent with each model request.
    chats_sent: Arc<Mutex<Vec<Option<String>>>>,
    /// The system prompt sent with each model request.
    systems_sent: Arc<Mutex<Vec<Option<String>>>>,
}

/// The offline model, noting which chat each request said it belonged to.
struct Recording {
    model: MockModel,
    chats_sent: Arc<Mutex<Vec<Option<String>>>>,
    systems_sent: Arc<Mutex<Vec<Option<String>>>>,
}

impl ChatModel for Recording {
    fn name(&self) -> String {
        self.model.name()
    }

    fn stream(&self, request: Request) -> EventStream {
        self.chats_sent.lock().unwrap().push(request.conversation.clone());
        self.systems_sent.lock().unwrap().push(request.system.clone());
        self.model.stream(request)
    }
}

/// Opens a chat shell backed by the offline model, an approval-gated tool
/// and an in-memory history store.
fn open(cx: &mut TestAppContext) -> Fixture {
    let store = ChatStore::in_memory();
    open_with(cx, store)
}

/// Opens a shell over an existing history store, as relaunching the app does.
fn open_with(cx: &mut TestAppContext, store: ChatStore) -> Fixture {
    // The agent runs on real threads, which the test executor must wait for.
    cx.executor().allow_parking();
    let rings = Arc::new(AtomicUsize::new(0));
    let chats_sent = Arc::new(Mutex::new(Vec::new()));
    let systems_sent = Arc::new(Mutex::new(Vec::new()));
    let recording = Recording { model: MockModel { delay: Duration::ZERO }, chats_sent: chats_sent.clone(), systems_sent: systems_sent.clone() };

    let (window, shell) = cx.update(|cx| {
        if !cx.has_global::<Registry>() {
            gpui_kit::init(cx);
        }
        let mut registry = Registry::default();
        registry.model(recording);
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
    Fixture { window, shell, store, rings, chats_sent, systems_sent }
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
            window.click("orba-chat-input", cx);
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
        // History is written in the background, so wait for that too.
        self.wait_for(cx, "the reply to finish and be saved", move |_, cx| {
            let shell = shell.read(cx);
            !shell.is_streaming() && !shell.is_saving()
        });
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
        assert_eq!(window.find("orba-chat-input").value(), Some(""));
        assert!(window.try_find("orba-chat-stop").is_some());
        assert!(window.try_find("orba-chat-send").is_none());
    });
    fixture.in_window(cx, |window, cx| window.click(gpui_kit::SharedString::from(approve), cx));
    fixture.wait_for_reply(cx);

    fixture.in_window(cx, |window, _| assert!(window.try_find("orba-chat-send").is_some()));
    // The prompt, the reply that calls the tool, the tool's result, the final reply.
    let saved = fixture.saved(cx);
    let roles: Vec<&str> = saved.iter().map(|(role, _)| role.as_str()).collect();
    assert_eq!(roles, ["user", "assistant", "user", "assistant"], "{saved:?}");
    assert_eq!(saved[0].1, "hello there");
    assert!(saved[3].1.contains("The bell rang."), "{saved:?}");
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
    fixture.in_window(cx, |window, cx| window.click("orba-chat-stop", cx));
    fixture.wait_for_reply(cx);

    fixture.in_window(cx, |window, _| {
        assert!(approve_button(window).is_none());
        assert!(window.try_find("orba-chat-send").is_some());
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

    fixture.in_window(cx, |window, cx| window.click("orba-chat-new", cx));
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
    let row = |id: i64| ("orba-chat-conversation", id as u64);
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

#[gpui_kit::test]
fn a_reloaded_conversation_keeps_its_tool_calls(cx: &mut TestAppContext) {
    let fixture = open(cx);
    fixture.send(cx, "ring_bell please");
    let approve = fixture.wait_for_approval_prompt(cx);
    fixture.in_window(cx, |window, cx| window.click(gpui_kit::SharedString::from(approve), cx));
    fixture.wait_for_reply(cx);
    let before = fixture.shell.read_with(cx, |shell, _| shell.messages().to_vec());
    assert!(before.iter().any(|message| message.tool_calls().next().is_some()));

    // Relaunch over the same history.
    let reopened = open_with(cx, fixture.store.clone());

    // The model would be sent exactly the conversation it had before.
    reopened.shell.read_with(cx, |shell, _| assert_eq!(shell.messages(), before.as_slice()));
    // The tool card is back, and it is not waiting on anything.
    reopened.in_window(cx, |window, _| {
        assert!(window.try_find("orba-chat-tool-mock_call_1").is_some());
        assert!(approve_button(window).is_none());
    });
    assert_eq!(reopened.rings.load(Ordering::SeqCst), 0, "reloading ran the tool again");

    // And the conversation can simply continue.
    reopened.send(cx, "ring_bell again");
    let approve = reopened.wait_for_approval_prompt(cx);
    reopened.in_window(cx, |window, cx| window.click(decline_id(&approve), cx));
    reopened.wait_for_reply(cx);
    reopened.shell.read_with(cx, |shell, _| assert_eq!(shell.messages().len(), before.len() + 4));
}

#[gpui_kit::test]
fn a_stopped_reply_is_saved_without_its_unanswered_tool_call(cx: &mut TestAppContext) {
    let fixture = open(cx);
    fixture.send(cx, "ring_bell please");
    fixture.wait_for_approval_prompt(cx);
    fixture.in_window(cx, |window, cx| window.click("orba-chat-stop", cx));
    fixture.wait_for_reply(cx);

    let reopened = open_with(cx, fixture.store.clone());

    reopened.shell.read_with(cx, |shell, _| {
        let messages = shell.messages();
        assert_eq!(messages.len(), 2, "{messages:?}");
        assert!(messages.iter().all(|message| message.tool_calls().next().is_none()), "{messages:?}");
    });
}

#[gpui_kit::test]
fn each_chat_names_itself_to_the_model_and_totals_its_usage(cx: &mut TestAppContext) {
    let fixture = open(cx);
    let finish = |fixture: &Fixture, cx: &mut TestAppContext, prompt: &str| {
        fixture.send(cx, prompt);
        let approve = fixture.wait_for_approval_prompt(cx);
        fixture.in_window(cx, |window, cx| window.click(decline_id(&approve), cx));
        fixture.wait_for_reply(cx);
    };
    let usage = |fixture: &Fixture, cx: &mut TestAppContext| fixture.shell.read_with(cx, |shell, _| shell.usage());

    assert_eq!(usage(&fixture, cx), Usage::default());
    finish(&fixture, cx, "first topic");
    let after_first = usage(&fixture, cx);
    assert!(after_first.input_tokens > 0 && after_first.output_tokens > 0, "{after_first:?}");

    // Declining the tool made two model calls; both named the same chat.
    let first_chat = {
        let sent = fixture.chats_sent.lock().unwrap();
        assert_eq!(sent.len(), 2);
        assert_eq!(sent[0], sent[1]);
        sent[0].clone().expect("the chat should be named")
    };
    let first_id = fixture.shell.read_with(cx, |shell, _| shell.conversation_id()).unwrap();
    assert_eq!(fixture.store.conversation_key(first_id).unwrap(), first_chat);
    // Not the local row id, which another install would reuse.
    assert_eq!(first_chat.len(), 32);

    // A new chat starts its count again and has a name of its own.
    fixture.in_window(cx, |window, cx| window.click("orba-chat-new", cx));
    assert_eq!(usage(&fixture, cx), Usage::default());
    finish(&fixture, cx, "second topic");
    let sent = fixture.chats_sent.lock().unwrap();
    assert_eq!(sent.len(), 4);
    assert!(sent[2].is_some() && sent[2] != Some(first_chat));
}

/// Sends a prompt and declines the bell, the quickest way to a finished reply.
fn exchange(fixture: &Fixture, cx: &mut TestAppContext, prompt: &str) {
    fixture.send(cx, prompt);
    let approve = fixture.wait_for_approval_prompt(cx);
    fixture.in_window(cx, |window, cx| window.click(decline_id(&approve), cx));
    fixture.wait_for_reply(cx);
}

fn count(fixture: &Fixture, cx: &mut TestAppContext, id: impl Into<gpui_kit::ElementId>) -> usize {
    let id = id.into();
    fixture.in_window(cx, |window, _| window.find_all(id).len())
}

#[gpui_kit::test]
fn attached_files_go_out_with_the_message_and_come_back_with_the_history(cx: &mut TestAppContext) {
    let fixture = open(cx);
    let notes = Attachment::from_bytes("text/plain", b"buy milk").named("notes.txt");
    let report = Attachment::from_bytes("application/pdf", b"%PDF-1.7").named("report.pdf");
    fixture.shell.update(cx, |shell, cx| {
        shell.attach(notes.clone(), cx);
        shell.attach(report.clone(), cx);
        shell.attach(Attachment::from_bytes("text/plain", b"oops").named("wrong.txt"), cx);
    });

    // Each waiting file is listed with a way to take it back.
    assert_eq!(count(&fixture, cx, ("orba-chat-attachment", 2u64)), 1);
    fixture.in_window(cx, |window, cx| {
        assert_eq!(window.find(("orba-chat-attachment", 2u64)).label(), Some("wrong.txt"));
        window.click(("orba-chat-attachment-remove", 2u64), cx);
    });
    assert_eq!(count(&fixture, cx, ("orba-chat-attachment", 2u64)), 0);
    fixture.shell.read_with(cx, |shell, _| assert_eq!(shell.pending_files(), [notes.clone(), report.clone()]));

    fixture.send(cx, "What is in these?");
    fixture.wait_for_reply(cx);

    // The model was given both files, ahead of the question.
    fixture.shell.read_with(cx, |shell, _| {
        assert!(shell.pending_files().is_empty());
        let sent = &shell.messages()[0];
        assert_eq!(sent.parts, vec![Part::File(notes.clone()), Part::File(report.clone()), Part::Text("What is in these?".into())]);
        let reply = shell.messages()[1].text();
        assert!(reply.contains("You attached: notes.txt (text/plain, 8 bytes), report.pdf (application/pdf, 8 bytes)."), "{reply}");
    });
    assert_eq!(count(&fixture, cx, "orba-chat-attachment"), 0);

    // Reopening the app shows the files again and still sends them.
    let reopened = open_with(cx, fixture.store.clone());
    reopened.shell.read_with(cx, |shell, _| {
        assert_eq!(shell.messages()[0].files().cloned().collect::<Vec<_>>(), [notes.clone(), report.clone()]);
    });
    reopened.in_window(cx, |window, _| {
        let shown: Vec<String> = window.find_all_by_role(gpui_kit::Role::Image).iter().filter_map(|file| file.label().map(str::to_owned)).collect();
        assert_eq!(shown, ["notes.txt", "report.pdf"]);
    });
}

#[gpui_kit::test]
fn a_message_can_be_only_a_file(cx: &mut TestAppContext) {
    let fixture = open(cx);
    // A 1x1 PNG, which the history shows as a picture.
    let pixel = [
        0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 0x0d, 0x49, 0x48, 0x44, 0x52, 0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0,
        0x1f, 0x15, 0xc4, 0x89, 0, 0, 0, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0xf8, 0xcf, 0xc0, 0xf0, 0x1f, 0, 5, 0, 1,
        0xff, 0x89, 0x99, 0x3d, 0x1d, 0, 0, 0, 0, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
    ];
    let photo = Attachment::from_bytes("image/png", &pixel).named("photo.png");
    fixture.shell.update(cx, |shell, cx| shell.attach(photo.clone(), cx));

    fixture.in_window(cx, |window, cx| window.click("orba-chat-send", cx));
    fixture.wait_for_reply(cx);

    fixture.shell.read_with(cx, |shell, _| {
        assert_eq!(shell.messages()[0].files().count(), 1);
        assert!(shell.messages()[1].text().contains("photo.png (image/png"));
    });
    // With no words to go by, the chat is named after the file.
    assert_eq!(fixture.store.conversations().unwrap()[0].title, "photo.png");
}

#[gpui_kit::test]
fn a_file_a_model_cannot_read_is_refused_with_a_reason(cx: &mut TestAppContext) {
    let fixture = open(cx);
    let dir = std::env::temp_dir().join(format!("orba-shell-attach-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (binary, text) = (dir.join("archive.zip"), dir.join("readme.md"));
    std::fs::write(&binary, [0x50, 0x4b, 0xff, 0xfe]).unwrap();
    std::fs::write(&text, "# Hello").unwrap();

    fixture.shell.update(cx, |shell, cx| shell.attach_paths(vec![binary, text], cx));
    let shell = fixture.shell.clone();
    fixture.wait_for(cx, "the readable file to be attached", move |_, cx| shell.read(cx).pending_files().len() == 1);

    fixture.shell.read_with(cx, |shell, _| assert_eq!(shell.pending_files()[0].name.as_deref(), Some("readme.md")));
    fixture.in_window(cx, |window, _| {
        let error = window.find("orba-chat-attach-error").label().unwrap_or_default().to_owned();
        assert!(error.contains("archive.zip is not an image, a PDF or a text file"), "{error}");
    });
    std::fs::remove_dir_all(&dir).unwrap();
}

#[gpui_kit::test]
fn the_models_thinking_is_folded_away_until_opened(cx: &mut TestAppContext) {
    let fixture = open(cx);
    exchange(&fixture, cx, "hello");

    // Each model call shows its thinking, ahead of what it went on to say.
    let rows = fixture.shell.read_with(cx, |shell, _| shell.row_kinds());
    assert_eq!(rows, ["user", "thinking", "reply", "tool", "thinking", "reply"]);
    assert_eq!(fixture.in_window(cx, |window, _| window.find_all_by_label("Thinking").len()), 2);
    assert_eq!(count(&fixture, cx, ("orba-chat-thinking-text", 1u64)), 0);

    // The first reply's thinking sits right after the user's message.
    fixture.in_window(cx, |window, cx| window.click(("orba-chat-thinking", 1u64), cx));
    assert_eq!(count(&fixture, cx, ("orba-chat-thinking-text", 1u64)), 1);
    fixture.in_window(cx, |window, cx| window.click(("orba-chat-thinking", 1u64), cx));
    assert_eq!(count(&fixture, cx, ("orba-chat-thinking-text", 1u64)), 0);

    // Thinking is shown, not kept: it is no part of what the model is sent next.
    fixture.shell.read_with(cx, |shell, _| {
        assert!(shell.messages().iter().all(|message| !message.text().contains("Working out how to reply")));
    });
}

#[gpui_kit::test]
fn a_chats_usage_is_shown_and_remembered(cx: &mut TestAppContext) {
    let fixture = open(cx);
    assert_eq!(count(&fixture, cx, "orba-chat-usage"), 0);

    exchange(&fixture, cx, "hello");

    let used = fixture.shell.read_with(cx, |shell, _| shell.usage());
    assert!(used.input_tokens > 0 && used.output_tokens > 0);
    let label = fixture.in_window(cx, |window, _| window.find("orba-chat-usage").label().unwrap_or_default().to_owned());
    assert_eq!(label, format!("{} tokens in \u{b7} {} out", used.input_tokens, used.output_tokens));

    // Reopening the app picks the total up where it left off.
    let reopened = open_with(cx, fixture.store.clone());
    assert_eq!(reopened.shell.read_with(cx, |shell, _| shell.usage()), used);
    exchange(&reopened, cx, "again");
    let more = reopened.shell.read_with(cx, |shell, _| shell.usage());
    assert!(more.output_tokens > used.output_tokens);
    let id = reopened.shell.read_with(cx, |shell, _| shell.conversation_id()).unwrap();
    assert_eq!(reopened.store.usage(id).unwrap().output, more.output_tokens);
}

#[gpui_kit::test]
fn the_open_chat_can_be_renamed_from_the_sidebar(cx: &mut TestAppContext) {
    let fixture = open(cx);
    exchange(&fixture, cx, "first topic");
    let id = fixture.shell.read_with(cx, |shell, _| shell.conversation_id()).unwrap();

    fixture.in_window(cx, |window, cx| window.click("orba-chat-rename", cx));
    assert_eq!(count(&fixture, cx, "orba-chat-rename-input"), 1);
    fixture.in_window(cx, |window, cx| {
        // The field starts with the current title, selected by a click.
        window.click("orba-chat-rename-input", cx);
        window.press(&orba::app::shortcut("a"), cx);
        window.input("Trip to Lisbon", cx);
        window.press("enter", cx);
    });

    assert_eq!(count(&fixture, cx, "orba-chat-rename-input"), 0);
    assert_eq!(fixture.store.conversations().unwrap()[0].title, "Trip to Lisbon");
    fixture.in_window(cx, |window, _| {
        assert_eq!(window.find(("orba-chat-conversation", id as u64)).label(), Some("Trip to Lisbon"));
    });
    // Renaming changes nothing about the conversation itself.
    fixture.shell.read_with(cx, |shell, _| assert_eq!(shell.messages()[0].text(), "first topic"));
}

#[gpui_kit::test]
fn deleting_a_chat_takes_a_second_click_and_removes_it_for_good(cx: &mut TestAppContext) {
    let fixture = open(cx);
    exchange(&fixture, cx, "keep me");
    let kept = fixture.shell.read_with(cx, |shell, _| shell.conversation_id()).unwrap();
    fixture.in_window(cx, |window, cx| window.click("orba-chat-new", cx));
    exchange(&fixture, cx, "delete me");
    let doomed = fixture.shell.read_with(cx, |shell, _| shell.conversation_id()).unwrap();

    // Backing out leaves everything as it was.
    fixture.in_window(cx, |window, cx| window.click("orba-chat-delete", cx));
    fixture.in_window(cx, |window, cx| window.click("orba-chat-delete-cancel", cx));
    assert_eq!(fixture.store.conversations().unwrap().len(), 2);
    assert_eq!(count(&fixture, cx, "orba-chat-delete-confirm"), 0);

    fixture.in_window(cx, |window, cx| window.click("orba-chat-delete", cx));
    fixture.in_window(cx, |window, cx| window.click("orba-chat-delete-confirm", cx));

    let left: Vec<i64> = fixture.store.conversations().unwrap().into_iter().map(|conversation| conversation.id).collect();
    assert_eq!(left, [kept]);
    assert!(fixture.store.messages(doomed).unwrap().is_empty());
    assert_eq!(count(&fixture, cx, ("orba-chat-conversation", doomed as u64)), 0);
    // The deleted chat was on screen, so the view starts fresh.
    fixture.shell.read_with(cx, |shell, _| {
        assert_eq!(shell.conversation_id(), None);
        assert!(shell.messages().is_empty());
        assert_eq!(shell.usage(), Usage::default());
    });
    // The other chat is untouched and still opens.
    fixture.in_window(cx, |window, cx| window.click(("orba-chat-conversation", kept as u64), cx));
    fixture.shell.read_with(cx, |shell, _| assert_eq!(shell.messages()[0].text(), "keep me"));
}


#[gpui_kit::test]
fn the_app_gives_instructions_and_suggestions_and_keeps_its_own_history(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let systems_sent = Arc::new(Mutex::new(Vec::new()));
    let recording = Recording { model: MockModel { delay: Duration::ZERO }, chats_sent: Arc::new(Mutex::new(Vec::new())), systems_sent: systems_sent.clone() };
    let (app_store, scoped) = (ChatStore::in_memory(), ChatStore::in_memory());
    let (window, shell) = cx.update(|cx| {
        gpui_kit::init(cx);
        let mut registry = Registry::default();
        registry.model(recording);
        cx.set_global(registry);
        cx.set_global(ChatHistory(app_store.clone()));
        let (window, shell) = gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| cx.new(|cx| ChatShell::with_history(Some(scoped.clone()), window, cx))).unwrap();
        (AnyWindowHandle::from(window), shell)
    });
    shell.update(cx, |shell, cx| {
        shell.set_system(Some("You help with clusters.".into()));
        shell.set_suggestions(vec!["Is anything wrong?".into()], cx);
    });
    // The suggestion is a button that sends itself, with the instructions.
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click(("orba-chat-suggestion", 0u64), cx);
    })
    .unwrap();
    let wait = Instant::now() + Duration::from_secs(10);
    loop {
        cx.run_until_parked();
        if shell.read_with(cx, |shell, _| !shell.messages().is_empty() && !shell.is_streaming() && !shell.is_saving()) {
            break;
        }
        assert!(Instant::now() < wait, "the reply did not finish");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(systems_sent.lock().unwrap().last().cloned().flatten().as_deref(), Some("You help with clusters."));
    assert_eq!(scoped.conversations().unwrap().len(), 1, "kept in its own store");
    assert!(app_store.conversations().unwrap().is_empty(), "not in the app's");
    let markdown = shell.read_with(cx, |shell, _| shell.markdown());
    assert!(markdown.starts_with("## You\n\nIs anything wrong?"), "{markdown}");
    assert!(markdown.contains("## Assistant"), "{markdown}");
}
