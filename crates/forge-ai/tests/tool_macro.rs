//! The `#[tool]` attribute, used the way an app would.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use forge_ai::{Agent, AgentEvent, ChatMessage, ChatModel, Event, EventStream, Finish, Part, Request, Role, StopReason, ToolCall, ToolResult, tool};
use futures::StreamExt as _;
use serde_json::{Value, json};

/// Look up the current weather in a city. Call this whenever the user
/// asks about weather.
#[tool]
async fn get_weather(
    /// The city's name, such as "Lisbon".
    city: String,
    /// How many days ahead to forecast.
    days: Option<u32>,
) -> anyhow::Result<String> {
    if city.is_empty() {
        anyhow::bail!("no such city");
    }
    Ok(format!("{city}: 18C for {} days", days.unwrap_or(1)))
}

static DELETED: AtomicUsize = AtomicUsize::new(0);

/// Delete a file from the user's computer.
#[tool(requires_approval, name = "remove_file")]
fn delete_file(path: String) -> usize {
    assert!(!path.is_empty());
    DELETED.fetch_add(1, Ordering::SeqCst) + 1
}

/// Ring the bell.
#[tool]
fn ring() {}

/// Add two numbers.
#[tool]
pub fn add(a: i64, b: i64) -> Result<i64, std::num::ParseIntError> {
    Ok(a + b)
}

/// Calls the scripted tools in turn, then reports what they returned.
struct Calls {
    calls: Vec<ToolCall>,
    results: Arc<std::sync::Mutex<Vec<ToolResult>>>,
    turn: std::sync::Mutex<usize>,
}

impl ChatModel for Calls {
    fn name(&self) -> String {
        "calls".into()
    }

    fn stream(&self, request: Request) -> EventStream {
        let mut turn = self.turn.lock().unwrap();
        *turn += 1;
        let finish = if *turn == 1 {
            Finish { message: ChatMessage { role: Role::Assistant, parts: self.calls.iter().cloned().map(Part::ToolCall).collect() }, stop: StopReason::ToolUse }
        } else {
            for part in &request.messages.last().unwrap().parts {
                if let Part::ToolResult(result) = part {
                    self.results.lock().unwrap().push(result.clone());
                }
            }
            Finish { message: ChatMessage::assistant("done"), stop: StopReason::EndTurn }
        };
        futures::stream::iter([Ok(Event::Finished(finish))]).boxed()
    }
}

fn call(id: &str, name: &str, input: Value) -> ToolCall {
    ToolCall { id: id.into(), name: name.into(), input, malformed_input: None }
}

/// Runs the calls through an agent that has every tool, approving whatever asks.
fn run(calls: Vec<ToolCall>) -> Vec<(String, bool)> {
    let results = Arc::new(std::sync::Mutex::new(Vec::new()));
    let model = Calls { calls, results: results.clone(), turn: Default::default() };
    let agent = Agent::new(Arc::new(model))
        .tools([get_weather_tool(), delete_file_tool(), ring_tool(), add_tool()])
        .approver(|_: &ToolCall| async { true });
    let events: Vec<_> = futures::executor::block_on(agent.run(vec![ChatMessage::user("go")]).collect());
    assert!(matches!(events.last(), Some(Ok(AgentEvent::Done { .. }))), "{events:?}");
    let results = results.lock().unwrap();
    results.iter().map(|result| (result.output.clone(), result.is_error)).collect()
}

#[test]
fn the_model_is_shown_the_name_description_and_fields_from_the_function() {
    let spec = get_weather_tool().spec().clone();
    assert_eq!(spec.name, "get_weather");
    assert_eq!(spec.description, "Look up the current weather in a city. Call this whenever the user\nasks about weather.");
    let schema = &spec.input_schema;
    assert_eq!(schema["type"], "object");
    assert_eq!(schema["properties"]["city"]["type"], "string");
    assert_eq!(schema["properties"]["city"]["description"], "The city's name, such as \"Lisbon\".");
    assert_eq!(schema["properties"]["days"]["description"], "How many days ahead to forecast.");
    // An `Option` is a field the model may leave out.
    assert_eq!(schema["required"], json!(["city"]));
    // The type's own name is nothing the model needs.
    assert!(schema.get("title").is_none());

    // A tool with no parameters takes an empty object.
    assert_eq!(ring_tool().spec().input_schema["properties"], json!({}));
    // The name can differ from the function's.
    assert_eq!(delete_file_tool().spec().name, "remove_file");
}

#[test]
fn an_agent_calls_the_functions_with_the_models_input() {
    let results = run(vec![
        call("1", "get_weather", json!({"city": "Lisbon", "days": 3})),
        call("2", "get_weather", json!({"city": "Porto"})),
        call("3", "add", json!({"a": 40, "b": 2})),
        call("4", "ring", json!({})),
    ]);
    assert_eq!(
        results,
        vec![
            ("Lisbon: 18C for 3 days".to_owned(), false),
            ("Porto: 18C for 1 days".to_owned(), false),
            ("42".to_owned(), false),
            ("Done.".to_owned(), false),
        ]
    );
}

#[test]
fn bad_input_and_failures_are_reported_to_the_model_as_errors() {
    let results = run(vec![
        call("1", "get_weather", json!({"city": ""})),
        call("2", "get_weather", json!({"days": 2})),
        call("3", "add", json!({"a": "forty", "b": 2})),
    ]);
    assert_eq!(results[0], ("no such city".to_owned(), true));
    assert!(results[1].1 && results[1].0.contains("city"), "{:?}", results[1]);
    assert!(results[2].1 && results[2].0.contains("invalid input"), "{:?}", results[2]);
}

#[test]
fn a_tool_marked_as_needing_approval_does_not_run_without_it() {
    let before = DELETED.load(Ordering::SeqCst);
    // No approver: the call is refused and the function never runs.
    let results = Arc::new(std::sync::Mutex::new(Vec::new()));
    let model = Calls { calls: vec![call("1", "remove_file", json!({"path": "/tmp/x"}))], results: results.clone(), turn: Default::default() };
    let agent = Agent::new(Arc::new(model)).tool(delete_file_tool());
    futures::executor::block_on(agent.run(vec![ChatMessage::user("go")]).collect::<Vec<_>>());
    assert!(results.lock().unwrap()[0].is_error);
    assert_eq!(DELETED.load(Ordering::SeqCst), before);

    // Approved, it runs, and its return value goes back as text.
    let approved = run(vec![call("1", "remove_file", json!({"path": "/tmp/x"}))]);
    assert_eq!(approved, vec![((before + 1).to_string(), false)]);
    // The function is still there to call directly.
    assert_eq!(delete_file("/tmp/y".into()), before + 2);
}
