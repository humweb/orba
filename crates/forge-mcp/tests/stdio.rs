//! Connects to the hand-written fake server as a real child process.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use forge_ai::{
    Agent, AgentEvent, ChatMessage, ChatModel, Event, EventStream, Finish, Part, Request, Role,
    StopReason, ToolCall,
};
use forge_mcp::McpServer;
use futures::StreamExt as _;
use serde_json::{Value, json};
use tokio::process::Command;

/// Cargo builds this package's examples into an `examples` folder in the
/// profile directory, somewhere above the test binary.
fn fake_server() -> Command {
    let name = format!("fake_mcp_server{}", std::env::consts::EXE_SUFFIX);
    let test_binary: PathBuf = std::env::current_exe().unwrap();
    let path = test_binary
        .ancestors()
        .map(|dir| dir.join("examples").join(&name))
        .find(|candidate| candidate.is_file())
        .expect("the fake_mcp_server example was not built");
    Command::new(path)
}

fn connect() -> McpServer {
    McpServer::spawn_blocking("calc", fake_server()).unwrap()
}

/// Runs one tool the way the agent loop does, returning its result.
fn call(tools: Vec<forge_ai::Tool>, name: &str, input: Value) -> forge_ai::ToolResult {
    struct OneCall(ToolCall);
    impl ChatModel for OneCall {
        fn name(&self) -> String {
            "one-call".into()
        }
        fn stream(&self, request: Request) -> EventStream {
            let finish = if request.messages.len() == 1 {
                Finish {
                    message: ChatMessage { role: Role::Assistant, parts: vec![Part::ToolCall(self.0.clone())] },
                    stop: StopReason::ToolUse,
                }
            } else {
                Finish { message: ChatMessage::assistant("done"), stop: StopReason::EndTurn }
            };
            futures::stream::iter([Ok(Event::Finished(finish))]).boxed()
        }
    }
    let model = OneCall(ToolCall { id: "1".into(), name: name.into(), input, malformed_input: None });
    let agent = Agent::new(Arc::new(model)).tools(tools);
    let mut events = agent.run(vec![ChatMessage::user("go")]);
    futures::executor::block_on(async {
        while let Some(event) = events.next().await {
            if let AgentEvent::ToolResult(result) = event.unwrap() {
                return result;
            }
        }
        panic!("the agent produced no tool result");
    })
}

#[test]
fn lists_the_servers_tools_with_namespaced_names_and_schemas() {
    let server = connect();
    let tools = server.trusted_tools();

    let names: Vec<&str> = tools.iter().map(|tool| tool.spec().name.as_str()).collect();
    assert_eq!(names, ["mcp__calc__add", "mcp__calc__fail", "mcp__calc__slow"]);
    let add = tools[0].spec();
    assert_eq!(add.description, "Add two numbers.");
    assert_eq!(add.input_schema["required"], json!(["a", "b"]));
    assert_eq!(add.input_schema["properties"]["a"]["type"], "number");
}

#[test]
fn calls_a_tool_and_returns_its_text() {
    let server = connect();
    let result = call(server.trusted_tools(), "mcp__calc__add", json!({"a": 2, "b": 40.5}));
    assert_eq!((result.output.as_str(), result.is_error), ("42.5", false));
}

#[test]
fn tool_errors_and_protocol_errors_both_reach_the_model_as_errors() {
    let server = connect();

    let reported = call(server.trusted_tools(), "mcp__calc__fail", json!({}));
    assert_eq!((reported.output.as_str(), reported.is_error), ("the disk is full", true));

    let rejected = call(server.trusted_tools(), "mcp__calc__add", json!({"a": "two", "b": 1}));
    assert!(rejected.is_error);
    assert!(rejected.output.contains("add needs numbers a and b"), "{}", rejected.output);
}

#[test]
fn tools_need_approval_unless_the_server_is_trusted() {
    let server = connect();
    // With no approver configured, the agent refuses approval-gated tools.
    let gated = call(server.tools(), "mcp__calc__add", json!({"a": 1, "b": 1}));
    assert_eq!(
        (gated.output.as_str(), gated.is_error),
        ("this tool needs approval, and this app cannot ask for it", true)
    );
}

#[test]
fn a_tool_that_never_answers_times_out() {
    let server = connect().call_timeout(Duration::from_millis(200));
    let result = call(server.trusted_tools(), "mcp__calc__slow", json!({}));
    assert!(result.is_error);
    assert!(result.output.contains("did not answer within 200ms"), "{}", result.output);
}

#[test]
fn a_command_that_cannot_start_is_reported() {
    let error = McpServer::spawn_blocking("ghost", Command::new("/nonexistent/forge-mcp-server")).err().unwrap();
    assert!(format!("{error:#}").contains("could not start MCP server `ghost`"), "{error:#}");
}

#[test]
fn shutdown_stops_the_server_and_later_calls_fail_fast() {
    let server = connect();
    let tools = server.trusted_tools();
    assert!(!call(tools.clone(), "mcp__calc__add", json!({"a": 1, "b": 1})).is_error);

    server.shutdown_blocking();
    server.shutdown_blocking();

    let started = std::time::Instant::now();
    let result = call(tools, "mcp__calc__add", json!({"a": 1, "b": 1}));
    assert!(result.is_error, "{}", result.output);
    assert!(result.output.contains("MCP server `calc` failed"), "{}", result.output);
    assert!(started.elapsed() < Duration::from_secs(5), "the call waited for its timeout");
}
