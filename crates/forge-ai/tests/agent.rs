//! The agent loop's safety rules, driven by a scripted model.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use forge_ai::{
    Agent, AgentEvent, ChatMessage, ChatModel, Event, EventStream, Finish, NoArgs, Part, Request,
    Role, StopReason, Tool, ToolCall, ToolResult,
};
use futures::StreamExt as _;
use serde_json::{Value, json};

/// Replies with each scripted turn in order and records the requests it saw.
struct Scripted {
    turns: Mutex<Vec<Finish>>,
    requests: Mutex<Vec<Request>>,
}

impl Scripted {
    fn new(turns: Vec<Finish>) -> Arc<Self> {
        Arc::new(Self { turns: Mutex::new(turns), requests: Mutex::new(Vec::new()) })
    }

    /// The tool results the model was sent after its first turn.
    fn results_sent_back(&self) -> Vec<ToolResult> {
        let requests = self.requests.lock().unwrap();
        let second = requests.get(1).expect("the agent never sent tool results back");
        second
            .messages
            .last()
            .unwrap()
            .parts
            .iter()
            .filter_map(|part| match part {
                Part::ToolResult(result) => Some(result.clone()),
                _ => None,
            })
            .collect()
    }
}

impl ChatModel for Scripted {
    fn name(&self) -> String {
        "scripted".into()
    }

    fn stream(&self, request: Request) -> EventStream {
        self.requests.lock().unwrap().push(request);
        let mut turns = self.turns.lock().unwrap();
        let finish = if turns.len() > 1 { turns.remove(0) } else { turns[0].clone() };
        futures::stream::iter([Ok(Event::Finished(finish))]).boxed()
    }
}

fn call(id: &str, name: &str, input: Value) -> ToolCall {
    ToolCall { id: id.into(), name: name.into(), input, malformed_input: None }
}

fn calls(calls: Vec<ToolCall>, stop: StopReason) -> Finish {
    Finish {
        message: ChatMessage { role: Role::Assistant, parts: calls.into_iter().map(Part::ToolCall).collect() },
        stop,
    }
}

fn done(text: &str) -> Finish {
    Finish { message: ChatMessage::assistant(text), stop: StopReason::EndTurn }
}

#[derive(serde::Deserialize, schemars::JsonSchema)]
struct DeleteArgs {
    path: String,
}

/// A tool that counts how often it actually ran.
fn delete_tool(runs: &Arc<AtomicUsize>) -> Tool {
    let runs = runs.clone();
    Tool::new("delete_file", "Delete a file.", move |args: DeleteArgs| {
        let runs = runs.clone();
        async move {
            runs.fetch_add(1, Ordering::SeqCst);
            Ok(format!("deleted {}", args.path))
        }
    })
}

fn run(agent: &Agent) -> (Vec<AgentEvent>, Option<String>) {
    let mut stream = agent.run(vec![ChatMessage::user("go")]);
    futures::executor::block_on(async {
        let mut events = Vec::new();
        while let Some(item) = stream.next().await {
            match item {
                Ok(event) => events.push(event),
                Err(error) => return (events, Some(error.to_string())),
            }
        }
        (events, None)
    })
}

#[test]
fn a_cut_off_reply_never_runs_its_tools() {
    let runs = Arc::new(AtomicUsize::new(0));
    let model = Scripted::new(vec![calls(vec![call("1", "delete_file", json!({"path": "/"}))], StopReason::MaxTokens)]);
    let agent = Agent::new(model).tool(delete_tool(&runs));

    let (events, error) = run(&agent);

    assert_eq!(error.unwrap(), "the reply was cut off at the output limit");
    assert!(events.is_empty());
    assert_eq!(runs.load(Ordering::SeqCst), 0);
}

#[test]
fn bad_input_is_reported_to_the_model_without_running_the_tool() {
    let runs = Arc::new(AtomicUsize::new(0));
    let malformed = ToolCall { malformed_input: Some("{\"path\": \"/tmp".into()), ..call("1", "delete_file", json!({})) };
    let wrong_type = call("2", "delete_file", json!({"path": 42}));
    let unknown = call("3", "format_disk", json!({}));
    let model = Scripted::new(vec![calls(vec![malformed, wrong_type, unknown], StopReason::ToolUse), done("ok")]);
    let agent = Agent::new(model.clone()).tool(delete_tool(&runs));

    let (_, error) = run(&agent);

    assert_eq!(error, None);
    assert_eq!(runs.load(Ordering::SeqCst), 0);
    let results = model.results_sent_back();
    assert_eq!(results.len(), 3);
    assert!(results.iter().all(|result| result.is_error));
    assert_eq!(results[0].call_id, "1");
    assert_eq!(serde_json::from_str::<Value>(&results[0].output).unwrap(), json!({"INVALID_JSON": "{\"path\": \"/tmp"}));
    assert!(results[1].output.starts_with("invalid input:"), "{}", results[1].output);
    assert_eq!(results[2].output, "there is no tool named `format_disk`");
}

#[test]
fn a_tool_needing_approval_runs_only_when_approved() {
    let script = || vec![calls(vec![call("1", "delete_file", json!({"path": "a.txt"}))], StopReason::ToolUse), done("ok")];

    // No approver configured: refused.
    let runs = Arc::new(AtomicUsize::new(0));
    let model = Scripted::new(script());
    run(&Agent::new(model.clone()).tool(delete_tool(&runs).requires_approval(true)));
    assert_eq!(runs.load(Ordering::SeqCst), 0);
    assert_eq!(model.results_sent_back()[0].output, "this tool needs approval, and this app cannot ask for it");

    // Declined: refused.
    let model = Scripted::new(script());
    run(&Agent::new(model.clone()).tool(delete_tool(&runs).requires_approval(true)).approver(|_: &ToolCall| async { false }));
    assert_eq!(runs.load(Ordering::SeqCst), 0);
    assert_eq!(model.results_sent_back()[0].output, "the user declined this tool call");
    assert!(model.results_sent_back()[0].is_error);

    // Approved: runs, and the approver saw the real call.
    let seen = Arc::new(Mutex::new(Vec::new()));
    let seen_by_approver = seen.clone();
    let model = Scripted::new(script());
    let agent = Agent::new(model.clone()).tool(delete_tool(&runs).requires_approval(true)).approver(move |call: &ToolCall| {
        seen_by_approver.lock().unwrap().push(call.input.clone());
        async { true }
    });
    run(&agent);
    assert_eq!(runs.load(Ordering::SeqCst), 1);
    assert_eq!(*seen.lock().unwrap(), [json!({"path": "a.txt"})]);
    assert_eq!(model.results_sent_back()[0], ToolResult { call_id: "1".into(), output: "deleted a.txt".into(), is_error: false });
}

#[test]
fn a_failing_tool_becomes_an_error_result_and_the_run_continues() {
    let failing = Tool::new("flaky", "Always fails.", |_: NoArgs| async { anyhow::bail!("disk full") });
    let model = Scripted::new(vec![calls(vec![call("1", "flaky", json!({}))], StopReason::ToolUse), done("sorry")]);

    let (events, error) = run(&Agent::new(model.clone()).tool(failing));

    assert_eq!(error, None);
    assert_eq!(model.results_sent_back()[0], ToolResult { call_id: "1".into(), output: "disk full".into(), is_error: true });
    assert!(matches!(events.last(), Some(AgentEvent::Done { messages }) if messages.last().unwrap().text() == "sorry"));
}

#[test]
fn a_model_that_never_stops_calling_tools_is_halted() {
    let runs = Arc::new(AtomicUsize::new(0));
    let model = Scripted::new(vec![calls(vec![call("1", "delete_file", json!({"path": "x"}))], StopReason::ToolUse)]);
    let agent = Agent::new(model).tool(delete_tool(&runs)).max_turns(3);

    let (_, error) = run(&agent);

    assert_eq!(error.unwrap(), "stopped after 3 turns without a final reply");
    assert_eq!(runs.load(Ordering::SeqCst), 3);
}

#[test]
fn a_tool_that_hangs_or_crashes_is_reported_and_the_run_continues() {
    let slow = Tool::new("slow", "Never returns.", |_: NoArgs| async {
        futures::future::pending::<()>().await;
        Ok(String::new())
    });
    let crash_later = Tool::new("crash_later", "Panics while running.", |_: NoArgs| async {
        if true {
            panic!("boom");
        }
        Ok(String::new())
    });
    let crash_now = Tool::raw("crash_now", "Panics at once.", json!({"type": "object"}), |input| {
        assert!(input.is_null(), "boom");
        async { Ok(String::new()) }
    });
    let fine = Tool::new("fine", "Works.", |_: NoArgs| async { Ok("all good".to_owned()) });
    let turn = calls(
        vec![call("1", "slow", json!({})), call("2", "crash_later", json!({})), call("3", "crash_now", json!({})), call("4", "fine", json!({}))],
        StopReason::ToolUse,
    );
    let model = Scripted::new(vec![turn, done("ok")]);
    let agent = Agent::new(model.clone())
        .tools([slow, crash_later, crash_now, fine])
        .tool_timeout(Some(std::time::Duration::from_millis(200)));

    let (events, error) = run(&agent);

    assert_eq!(error, None);
    assert!(matches!(events.last(), Some(AgentEvent::Done { .. })));
    let results = model.results_sent_back();
    let summary: Vec<(&str, bool)> = results.iter().map(|result| (result.output.as_str(), result.is_error)).collect();
    assert_eq!(
        summary,
        vec![
            ("the tool did not finish within 0 seconds", true),
            ("the tool crashed", true),
            ("the tool crashed", true),
            ("all good", false),
        ]
    );
}

#[test]
fn oversized_tool_output_is_cut_before_the_model_pays_for_it() {
    let big = Tool::new("dump", "Returns a lot.", |_: NoArgs| async { Ok("\u{e9}".repeat(500)) });
    let small = Tool::new("small", "Returns a little.", |_: NoArgs| async { Ok("\u{e9}".repeat(100)) });
    let turn = calls(vec![call("1", "dump", json!({})), call("2", "small", json!({}))], StopReason::ToolUse);
    let model = Scripted::new(vec![turn, done("ok")]);
    let agent = Agent::new(model.clone()).tools([big, small]).max_tool_output(100);

    let (_, error) = run(&agent);

    assert_eq!(error, None);
    let results = model.results_sent_back();
    let expected = format!("{}\n\n[Output cut: the first 100 of 500 characters are shown.]", "\u{e9}".repeat(100));
    assert_eq!(results[0].output, expected);
    assert!(!results[0].is_error);
    // Output at the limit is left alone.
    assert_eq!(results[1].output, "\u{e9}".repeat(100));
}
