//! The client against a stand-in agent that speaks the protocol. The
//! stand-in is this same test program, started again with a variable set.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use forge_acp::AcpAgent;
use forge_ai::{Agent, AgentEvent, ChatMessage, ChatModel, Event, Part, Role, ToolCall};
use futures::StreamExt as _;
use futures::executor::block_on;

/// Not a test: what this program does when started as the stand-in agent.
#[test]
fn fake_agent() {
    forge_acp::fake::serve_if_asked();
}

fn fake(scenario: &str) -> AcpAgent {
    AcpAgent::new("Fake agent", std::env::current_exe().unwrap().to_string_lossy())
        .args(["--exact", "fake_agent", "--nocapture", "--test-threads=1"])
        .env("FORGE_FAKE_ACP", scenario)
        .cwd(std::env::temp_dir())
        .direct()
}

/// Runs a turn to its end and returns everything it reported.
fn run(agent: &Agent, messages: Vec<ChatMessage>) -> (Vec<AgentEvent>, Option<String>) {
    block_on(async {
        let mut events = Vec::new();
        let mut stream = agent.run(messages);
        while let Some(event) = stream.next().await {
            match event {
                Ok(event) => events.push(event),
                Err(error) => return (events, Some(format!("{error:#}"))),
            }
        }
        (events, None)
    })
}

fn text(events: &[AgentEvent]) -> String {
    events.iter().filter_map(|event| if let AgentEvent::Text(text) = event { Some(text.as_str()) } else { None }).collect()
}

fn done(events: &[AgentEvent]) -> Vec<ChatMessage> {
    match events.last() {
        Some(AgentEvent::Done { messages }) => messages.clone(),
        other => panic!("the turn did not finish: {other:?}"),
    }
}

/// Sends `said` after `so_far` and returns the reply's text and the conversation.
fn ask(agent: &Agent, mut so_far: Vec<ChatMessage>, said: &str) -> (String, Vec<ChatMessage>) {
    so_far.push(ChatMessage::user(said));
    let (events, error) = run(agent, so_far);
    assert_eq!(error, None);
    (text(&events), done(&events))
}

#[test]
fn a_reply_streams_with_its_reasoning_and_ends_the_turn() {
    let agent = Agent::new(Arc::new(fake("normal")));
    let (events, error) = run(&agent, vec![ChatMessage::user("hello")]);
    assert_eq!(error, None);
    assert_eq!(events[..3], [AgentEvent::Thinking("A greeting.".into()), AgentEvent::Text("Hi ".into()), AgentEvent::Text("there".into())]);
    // The conversation gains the reply as one message.
    let messages = done(&events);
    assert_eq!(messages.len(), 2);
    assert_eq!((messages[1].role, messages[1].text()), (Role::Assistant, "Hi there".to_owned()));
}

#[test]
fn the_agent_keeps_the_conversation_and_is_told_one_it_was_not_there_for() {
    let model = fake("normal");
    let agent = Agent::new(Arc::new(model.clone()));

    // Each turn of one conversation goes to the same session, new message only.
    let (first, so_far) = ask(&agent, Vec::new(), "count");
    assert!(first.contains("session=s1 prompts=1 blocks=1") && first.contains("recap=false"), "{first}");
    let (second, so_far) = ask(&agent, so_far, "count");
    assert!(second.contains("session=s1 prompts=2 blocks=1") && second.contains("recap=false"), "{second}");

    // A different conversation gets a session of its own, in the same program.
    let (other, _) = ask(&agent, Vec::new(), "count");
    assert!(other.contains("session=s2 prompts=1"), "{other}");
    // And the first is still where it was.
    let (third, so_far) = ask(&agent, so_far, "count");
    assert!(third.contains("session=s1 prompts=3"), "{third}");

    // A conversation the agent has no session for, as after the app is
    // reopened, starts one and brings what was said with it.
    let mut edited = so_far.clone();
    edited[1] = ChatMessage::assistant("something the agent never said");
    let (replayed, _) = ask(&agent, edited, "count");
    assert!(replayed.contains("session=s3 prompts=1 blocks=2") && replayed.contains("recap=true"), "{replayed}");
}

struct Decide(bool, Arc<AtomicUsize>, Arc<std::sync::Mutex<Option<ToolCall>>>);

impl forge_ai::Approver for Decide {
    fn approve(&self, call: &ToolCall) -> futures::future::BoxFuture<'static, bool> {
        self.1.fetch_add(1, Ordering::SeqCst);
        *self.2.lock().unwrap() = Some(call.clone());
        let answer = self.0;
        Box::pin(async move { answer })
    }
}

#[test]
fn a_change_waits_for_permission_and_follows_the_answer() {
    for (allowed, said, result) in [(true, "I'll change it.Changed.", "Changed notes.txt\n- old line\n+ new line"), (false, "I'll change it.Left as it was.", "Not allowed (no)")] {
        let (asked, seen) = (Arc::new(AtomicUsize::new(0)), Arc::new(std::sync::Mutex::new(None)));
        let agent = Agent::new(Arc::new(fake("normal"))).approver(Decide(allowed, asked.clone(), seen.clone()));
        let (events, error) = run(&agent, vec![ChatMessage::user("edit")]);
        assert_eq!(error, None);
        assert_eq!(asked.load(Ordering::SeqCst), 1);
        // The question was about the tool as the agent described it.
        let call = seen.lock().unwrap().clone().unwrap();
        assert_eq!((call.id.as_str(), call.name.as_str(), &call.input), ("t1", "Edit notes.txt", &serde_json::json!({ "path": "notes.txt" })));
        assert_eq!(text(&events), said);
        // The tool is shown once, before its outcome.
        let shown: Vec<&AgentEvent> = events.iter().filter(|event| matches!(event, AgentEvent::ToolCall(_) | AgentEvent::ToolResult(_))).collect();
        assert!(matches!(shown[0], AgentEvent::ToolCall(call) if call.id == "t1"), "{shown:?}");
        assert!(matches!(shown[1], AgentEvent::ToolResult(outcome) if outcome.call_id == "t1" && outcome.output == result && outcome.is_error != allowed), "{shown:?}");
        assert_eq!(shown.len(), 2);

        // The conversation records it in the shape a model's own tools leave:
        // the reply with the call, the result, then the rest of the reply.
        let messages = done(&events);
        assert_eq!(messages.len(), 4);
        assert!(matches!(&messages[1].parts[..], [Part::Text(_), Part::ToolCall(_)]));
        assert!(matches!(&messages[2].parts[..], [Part::ToolResult(_)]) && messages[2].role == Role::User);
        assert_eq!(messages[3].text(), if allowed { "Changed." } else { "Left as it was." });
    }

    // With nobody to ask, the change is not made.
    let agent = Agent::new(Arc::new(fake("normal")));
    let (events, _) = run(&agent, vec![ChatMessage::user("edit")]);
    assert_eq!(text(&events), "I'll change it.Left as it was.");
}

#[test]
fn tools_the_agent_runs_itself_are_shown_as_they_change() {
    let agent = Agent::new(Arc::new(fake("normal")));
    let (events, error) = run(&agent, vec![ChatMessage::user("plan")]);
    assert_eq!(error, None);
    assert!(matches!(&events[0], AgentEvent::Thinking(plan) if plan.contains("\u{2611} Look") && plan.contains("\u{2610} Report")), "{:?}", events[0]);
    let tools: Vec<String> = events
        .iter()
        .filter_map(|event| match event {
            AgentEvent::ToolCall(call) => Some(format!("call {} {}", call.name, call.input)),
            AgentEvent::ToolResult(result) => Some(format!("result {} {}", result.output, result.is_error)),
            _ => None,
        })
        .collect();
    // Shown when it starts, again when the agent says more about it, then its outcome.
    assert_eq!(tools, ["call Read {}", "call Read notes.txt {\"path\":\"notes.txt\"}", "result three lines false"]);
    assert_eq!(text(&events), "Looking.It has three lines.");
    // The conversation keeps the fuller description.
    let messages = done(&events);
    assert!(matches!(&messages[1].parts[1], Part::ToolCall(call) if call.name == "Read notes.txt"));
}

#[test]
fn stopping_tells_the_agent_and_leaves_it_usable() {
    let model = fake("normal");
    let agent = Agent::new(Arc::new(model.clone()));
    block_on(async {
        let mut stream = agent.run(vec![ChatMessage::user("slow")]);
        assert_eq!(stream.next().await.unwrap().unwrap(), AgentEvent::Text("working".into()));
        // Dropping the reply is how a chat stops one.
        drop(stream);
    });
    // The agent heard, and answers the next thing asked.
    let (after, _) = ask(&agent, Vec::new(), "count");
    assert!(after.contains("cancels=1"), "{after}");

    // Stopping while it waits for permission withdraws the question.
    let waiting = Agent::new(Arc::new(model.clone())).approver(|_: &ToolCall| futures::future::pending::<bool>());
    block_on(async {
        let mut stream = waiting.run(vec![ChatMessage::user("ask-then-wait")]);
        while let Some(event) = stream.next().await {
            if matches!(event.unwrap(), AgentEvent::ToolCall(_)) {
                break;
            }
        }
        // Give the question time to arrive before stopping.
        std::thread::sleep(std::time::Duration::from_millis(200));
        drop(stream);
    });
    let (after, _) = ask(&agent, Vec::new(), "count");
    assert!(after.contains("cancels=2") && after.contains("unanswered=0"), "{after}");
}

#[test]
fn what_the_agent_may_not_do_and_what_goes_wrong_are_said_plainly() {
    // It did not offer to read files for the agent, and says so if asked.
    let agent = Agent::new(Arc::new(fake("normal")));
    let (reply, _) = ask(&agent, Vec::new(), "files");
    assert_eq!(reply, "fs error=-32601");

    let failing = |scenario: &str, said: &str| run(&Agent::new(Arc::new(fake(scenario))), vec![ChatMessage::user(said)]).1.expect("an error");
    let error = failing("auth", "hello");
    assert!(error.contains("needs you to sign in first (Fake login)"), "{error}");
    let error = failing("v2", "hello");
    assert!(error.contains("speaks version 2"), "{error}");
    let error = failing("normal", "refuse");
    assert!(error.contains("declined to continue"), "{error}");

    // A program that is not there.
    let missing = AcpAgent::new("Nowhere", "forge-no-such-agent-program").cwd(std::env::temp_dir());
    let error = run(&Agent::new(Arc::new(missing)), vec![ChatMessage::user("hello")]).1.expect("an error");
    assert!(error.contains("Nowhere") && (error.contains("not installed") || error.contains("could not start")), "{error}");

    // One that falls over mid-reply says what it said, and is started
    // afresh for the next message.
    let model = fake("normal");
    let agent = Agent::new(Arc::new(model));
    let error = run(&agent, vec![ChatMessage::user("die")]).1.expect("an error");
    assert!(error.contains("stopped running") && error.contains("fell over"), "{error}");
    let (after, _) = ask(&agent, Vec::new(), "count");
    assert!(after.contains("session=s1 prompts=1"), "{after}");
}

#[test]
fn it_starts_through_the_shell_and_sends_images_only_where_they_are_taken() {
    let exe = std::env::current_exe().unwrap();
    // A whole command line, with a path that needs quoting left to the shell.
    if cfg!(unix) {
        let line = format!("'{}' --exact fake_agent --nocapture --test-threads=1", exe.display());
        let agent = Agent::new(Arc::new(AcpAgent::command_line("Fake", line).env("FORGE_FAKE_ACP", "normal").cwd(std::env::temp_dir())));
        let (reply, _) = ask(&agent, Vec::new(), "hello");
        assert_eq!(reply, "Hi there");
    }

    let picture = forge_ai::Attachment { media_type: "image/png".into(), data: "aGk=".into(), name: Some("dot.png".into()) };
    let with_picture = vec![ChatMessage::user_with("count", [picture])];
    let (events, _) = run(&Agent::new(Arc::new(fake("normal"))), with_picture.clone());
    assert!(text(&events).contains("images=1"), "{}", text(&events));
    let (events, _) = run(&Agent::new(Arc::new(fake("no-images"))), with_picture);
    assert!(text(&events).contains("images=0") && text(&events).contains("blocks=2"), "{}", text(&events));
}

#[test]
fn used_as_a_plain_model_it_gives_its_text() {
    let model = fake("normal");
    assert_eq!(model.name(), "Fake agent");
    let events: Vec<Event> = block_on(model.stream(forge_ai::Request { messages: vec![ChatMessage::user("plan")], ..Default::default() }).map(|event| event.unwrap()).collect());
    assert!(matches!(events.last(), Some(Event::Finished(finish)) if finish.message.text() == "Looking.It has three lines."), "{events:?}");
}

#[test]
fn the_program_ends_when_nothing_uses_it_any_more() {
    let model = fake("normal");
    let agent = Agent::new(Arc::new(model.clone()));
    let (reply, _) = ask(&agent, Vec::new(), "pid");
    let pid = reply.trim_start_matches("You said: pid ").to_owned();
    let running = |pid: &str| std::process::Command::new("kill").args(["-0", pid]).status().map(|status| status.success()).unwrap_or(false);
    if cfg!(unix) {
        assert!(running(&pid), "{reply}");
        drop((agent, model));
        // Ending a program takes a moment.
        let gone = (0..50).any(|_| {
            std::thread::sleep(std::time::Duration::from_millis(100));
            !running(&pid)
        });
        assert!(gone, "the agent's program {pid} was left running");
    }
}
