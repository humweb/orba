//! The real agents. Each test starts the agent's program and sends it one
//! short message, which uses that agent's sign-in and a little of its
//! allowance, so they only run when asked for by name:
//!
//! ```sh
//! cargo test -p forge-acp --test live -- --ignored claude_code --nocapture
//! ```

use std::sync::Arc;

use forge_acp::AcpAgent;
use forge_ai::{Agent, AgentEvent, ChatMessage, ToolCall};
use futures::StreamExt as _;
use futures::executor::block_on;

/// Asks for one word back, twice, and checks the second turn remembers the first.
fn check(agent: AcpAgent) {
    let folder = std::env::temp_dir().join("forge-acp-live");
    std::fs::create_dir_all(&folder).unwrap();
    // Anything the agent wants permission for is declined.
    let agent = Agent::new(Arc::new(agent.cwd(folder))).approver(|call: &ToolCall| {
        println!("asked permission for: {} {}", call.name, call.input);
        async { false }
    });
    let turn = |messages: Vec<ChatMessage>| {
        block_on(async {
            let mut stream = agent.run(messages);
            let mut said = String::new();
            while let Some(event) = stream.next().await {
                match event.unwrap_or_else(|error| panic!("{error:#}")) {
                    AgentEvent::Text(text) => said.push_str(&text),
                    AgentEvent::Thinking(text) => println!("(thinking) {text}"),
                    AgentEvent::ToolCall(call) => println!("(tool) {} {}", call.name, call.input),
                    AgentEvent::ToolResult(result) => println!("(result) {}", result.output),
                    AgentEvent::Done { messages } => return (said, messages),
                    _ => {}
                }
            }
            panic!("the turn ended without finishing; it said: {said}");
        })
    };
    let (first, so_far) = turn(vec![ChatMessage::user("Reply with only the word: ready. Do not use any tools.")]);
    println!("first reply: {first}");
    assert!(first.to_lowercase().contains("ready"), "{first}");
    let mut next = so_far;
    next.push(ChatMessage::user("What single word did I ask you to reply with? Reply with only that word."));
    let (second, _) = turn(next);
    println!("second reply: {second}");
    assert!(second.to_lowercase().contains("ready"), "{second}");
}

#[test]
#[ignore = "starts Claude Code and sends it a message"]
fn claude_code() {
    check(AcpAgent::claude_code());
}

#[test]
#[ignore = "starts Codex and sends it a message"]
fn codex() {
    check(AcpAgent::codex());
}

#[test]
#[ignore = "starts Gemini CLI and sends it a message"]
fn gemini() {
    check(AcpAgent::gemini());
}

#[test]
#[ignore = "starts OpenCode and sends it a message"]
fn opencode() {
    check(AcpAgent::opencode());
}
