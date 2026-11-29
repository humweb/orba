//! The client against a stand-in agent that speaks the protocol. The
//! stand-in is this same test program, started again with a variable set.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use orba_acp::AcpAgent;
use orba_ai::{Agent, AgentEvent, ChatMessage, ChatModel, Command, ContextUse, Event, Part, Role, ToolCall};
use futures::StreamExt as _;
use futures::executor::block_on;

/// Not a test: what this program does when started as the stand-in agent.
#[test]
fn fake_agent() {
    orba_acp::fake::serve_if_asked();
}

fn fake(scenario: &str) -> AcpAgent {
    AcpAgent::new("Fake agent", std::env::current_exe().unwrap().to_string_lossy())
        .args(["--exact", "fake_agent", "--nocapture", "--test-threads=1"])
        .env("ORBA_FAKE_ACP", scenario)
        .cwd(std::env::temp_dir())
        .direct()
}

/// Runs a turn to its end and returns everything it reported. A turn that
/// has not ended after half a minute fails the test, saying what it had
/// reported by then, rather than leaving the test waiting for ever.
fn run(agent: &Agent, messages: Vec<ChatMessage>) -> (Vec<AgentEvent>, Option<String>) {
    let (give_up, too_long) = futures::channel::oneshot::channel::<()>();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(30));
        let _ = give_up.send(());
    });
    block_on(async {
        let mut events = Vec::new();
        let mut stream = agent.run(messages).fuse();
        let mut too_long = too_long;
        loop {
            futures::select! {
                event = stream.next() => match event {
                    Some(Ok(event)) => events.push(event),
                    Some(Err(error)) => return (events, Some(format!("{error:#}"))),
                    None => return (events, None),
                },
                _ = too_long => panic!("the turn had not ended after 30 seconds; so far it reported {events:?}"),
            }
        }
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

impl orba_ai::Approver for Decide {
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
    let error = failing("v3", "hello");
    assert!(error.contains("speaks version 3"), "{error}");
    let error = failing("normal", "refuse");
    assert!(error.contains("declined to continue"), "{error}");

    // A program that is not there.
    let missing = AcpAgent::new("Nowhere", "orba-no-such-agent-program").cwd(std::env::temp_dir());
    let error = run(&Agent::new(Arc::new(missing)), vec![ChatMessage::user("hello")]).1.expect("an error");
    assert!(error.contains("Nowhere") && (error.contains("not installed") || error.contains("could not start")), "{error}");

    // Why it could not start is given even when the program says so only
    // after its output has closed, as a login shell can. (The line is run
    // as `exec <line>`, so it starts with a program, not a shell keyword:
    // bash, unlike zsh, refuses `exec exec`.)
    #[cfg(unix)]
    {
        let slow = AcpAgent::command_line("Late", r#"sh -c 'exec 1>&-; sleep 0.3; echo "late: command not found" >&2'"#).cwd(std::env::temp_dir());
        let error = run(&Agent::new(Arc::new(slow)), vec![ChatMessage::user("hello")]).1.expect("an error");
        assert!(error.contains("not installed") && error.contains("late: command not found"), "{error}");
    }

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
        let agent = Agent::new(Arc::new(AcpAgent::command_line("Fake", line).env("ORBA_FAKE_ACP", "normal").cwd(std::env::temp_dir())));
        let (reply, _) = ask(&agent, Vec::new(), "hello");
        assert_eq!(reply, "Hi there");
    }

    let picture = orba_ai::Attachment { media_type: "image/png".into(), data: "aGk=".into(), name: Some("dot.png".into()) };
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
    let events: Vec<Event> = block_on(model.stream(orba_ai::Request { messages: vec![ChatMessage::user("plan")], ..Default::default() }).map(|event| event.unwrap()).collect());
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

#[test]
fn the_agent_s_commands_and_how_full_its_memory_is_are_reported() {
    for (scenario, version) in [("normal", 1), ("two", 2)] {
        let model = fake(scenario).protocol(version);
        // Nothing is known of an agent that has not been started.
        assert!(model.commands().is_empty());
        let agent = Agent::new(Arc::new(model.clone()));
        let (events, error) = run(&agent, vec![ChatMessage::user("plan")]);
        assert_eq!(error, None, "version {version}");

        // What can be typed after a slash, with what each takes. An entry
        // that is not a command is not offered as one.
        assert_eq!(
            model.commands(),
            [
                Command { name: "review".into(), description: "Review the changes".into(), hint: Some("what to look at".into()) },
                Command { name: "compact".into(), description: "Shorten the conversation".into(), hint: None },
            ],
            "version {version}"
        );
        // How much of its memory the conversation fills, and what it has cost.
        let context: Vec<&ContextUse> = events.iter().filter_map(|event| if let AgentEvent::Context(context) = event { Some(context) } else { None }).collect();
        assert_eq!(context, [&ContextUse { used: 12000, size: 200000, cost: Some((0.42, "USD".into())) }], "version {version}");
        // A command is sent as it was typed.
        let (reply, _) = ask(&agent, Vec::new(), "/review the tests");
        assert_eq!(reply, "You said: /review the tests");
    }
}

#[test]
fn the_agent_s_model_mode_and_other_settings_can_be_chosen() {
    for (scenario, version) in [("normal", 1), ("two", 2)] {
        // By the agent's name for a value or by its label, even one under a heading.
        let model = fake(scenario).protocol(version).model("Large One").option("fast", "true");
        let agent = Agent::new(Arc::new(model.clone()));
        let (reply, _) = ask(&agent, Vec::new(), "count");
        assert!(reply.contains("model=large") && reply.contains("fast=true"), "version {version}: {reply}");
        // What the agent offers, and what is now chosen, can be read back.
        let options = model.options();
        assert_eq!(options.len(), 2);
        assert_eq!((options[0].id.as_str(), options[0].kind.as_deref(), options[0].current.as_str()), ("model", Some("model"), "large"));
        assert_eq!(options[0].choices, [("small".to_owned(), "Small One".to_owned()), ("large".to_owned(), "Large One".to_owned())]);
        assert_eq!((options[1].current.as_str(), options[1].choices.len()), ("true", 0));

        // A model the agent does not have is said, with what it does have.
        let wrong = Agent::new(Arc::new(fake(scenario).protocol(version).model("huge")));
        let error = run(&wrong, vec![ChatMessage::user("count")]).1.expect("an error");
        assert!(error.contains("has no model called `huge`") && error.contains("small, large"), "version {version}: {error}");
    }

    // Agents that describe modes and models the older way are set the older way.
    let old = Agent::new(Arc::new(fake("old-settings").model("large").mode("Plan")));
    let (reply, _) = ask(&old, Vec::new(), "count");
    assert!(reply.contains("model=large") && reply.contains("mode=plan"), "{reply}");
    let none = Agent::new(Arc::new(fake("old-settings").option("verbosity", "high")));
    let error = run(&none, vec![ChatMessage::user("count")]).1.expect("an error");
    assert!(error.contains("does not offer a choice of setting `verbosity`"), "{error}");
}

#[test]
fn version_two_of_the_protocol_runs_a_whole_turn() {
    let model = fake("two").protocol(2);
    let agent = Agent::new(Arc::new(model.clone()));

    // The turn ends when the agent says it is idle, not when the prompt is answered.
    let (events, error) = run(&agent, vec![ChatMessage::user("hello")]);
    assert_eq!(error, None);
    // A message sent again whole adds only what is new.
    assert_eq!(text(&events), "Hi there!");
    assert_eq!(done(&events)[1].text(), "Hi there!");
    assert!(events.contains(&AgentEvent::Thinking("A greeting.".into())));

    // Sessions are kept as in version 1.
    let (first, so_far) = ask(&agent, Vec::new(), "count");
    assert!(first.contains("prompts=1") && first.contains("version=2"), "{first}");
    let (second, _) = ask(&agent, so_far, "count");
    assert!(second.contains("prompts=2") && second.contains("recap=false"), "{second}");

    // Permission is asked about a tool named beside the question, and the
    // change comes back as the files touched and a patch.
    for (allowed, said) in [(true, "I'll change it.Changed."), (false, "I'll change it.Left as it was.")] {
        let (asked, seen) = (Arc::new(AtomicUsize::new(0)), Arc::new(std::sync::Mutex::new(None)));
        let asking = Agent::new(Arc::new(model.clone())).approver(Decide(allowed, asked.clone(), seen.clone()));
        let (events, error) = run(&asking, vec![ChatMessage::user("edit")]);
        assert_eq!(error, None);
        assert_eq!((asked.load(Ordering::SeqCst), text(&events).as_str()), (1, said));
        let call = seen.lock().unwrap().clone().unwrap();
        assert_eq!((call.id.as_str(), call.name.as_str()), ("t1", "Edit notes.txt"));
        if allowed {
            assert!(events.iter().any(|event| matches!(event, AgentEvent::ToolResult(result) if result.output == "modify notes.txt\n-old line\n+new line" && !result.is_error)), "{events:?}");
        }
    }

    // A tool's output that arrives in pieces is put together.
    let (events, _) = run(&agent, vec![ChatMessage::user("plan")]);
    assert!(events.iter().any(|event| matches!(event, AgentEvent::ToolResult(result) if result.output == "three\nlines")), "{events:?}");
    assert!(matches!(&events[0], AgentEvent::Thinking(plan) if plan.contains("\u{2611} Look")), "{:?}", events[0]);

    // Stopping, and a turn the agent reports as failed.
    block_on(async {
        let mut stream = agent.run(vec![ChatMessage::user("slow")]);
        assert_eq!(stream.next().await.unwrap().unwrap(), AgentEvent::Text("working".into()));
        drop(stream);
    });
    let (after, _) = ask(&agent, Vec::new(), "count");
    assert!(after.contains("cancels=1"), "{after}");
    let error = run(&agent, vec![ChatMessage::user("fail")]).1.expect("an error");
    assert!(error.contains("the model is unavailable"), "{error}");

    // A question the agent stops waiting on is answered as withdrawn, and the turn goes on.
    let waiting = Agent::new(Arc::new(model.clone())).approver(|_: &ToolCall| futures::future::pending::<bool>());
    let (events, error) = run(&waiting, vec![ChatMessage::user("withdraw")]);
    assert_eq!(error, None);
    assert_eq!(text(&events), "I'll change it.Left as it was.");
}

#[test]
fn each_side_falls_back_to_the_version_the_other_has() {
    // Asked for version 2, an agent that only has 1 answers in 1, and is spoken to in 1.
    let older = Agent::new(Arc::new(fake("normal").protocol(2)));
    let (reply, _) = ask(&older, Vec::new(), "count");
    assert!(reply.contains("version=1"), "{reply}");
    // The same when it refuses the newer version outright.
    let strict = Agent::new(Arc::new(fake("one-strict").protocol(2)));
    let (reply, _) = ask(&strict, Vec::new(), "count");
    assert!(reply.contains("version=1"), "{reply}");

    // Not asked for version 2, an agent that has both speaks 1.
    let both = Agent::new(Arc::new(fake("two")));
    let (reply, _) = ask(&both, Vec::new(), "count");
    assert!(reply.contains("version=1"), "{reply}");
    // One that only has 2 cannot be spoken to in 1, and says so.
    let newer = Agent::new(Arc::new(fake("two-only")));
    let error = run(&newer, vec![ChatMessage::user("count")]).1.expect("an error");
    assert!(error.contains("Unsupported protocol version"), "{error}");
    let newer = Agent::new(Arc::new(fake("two-only").protocol(2)));
    let (reply, _) = ask(&newer, Vec::new(), "count");
    assert!(reply.contains("version=2"), "{reply}");
}
