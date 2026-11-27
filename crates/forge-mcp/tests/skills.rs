//! Skills published by a server, against the hand-written fake server
//! started as a real child process.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use forge_ai::{Agent, AgentEvent, ChatMessage, ChatModel, Event, EventStream, Finish, Part, Request, Role, StopReason, ToolCall};
use forge_mcp::McpServer;
use futures::StreamExt as _;
use futures::executor::block_on;
use serde_json::{Value, json};
use tokio::process::Command;

fn fake_server() -> Command {
    let name = format!("fake_mcp_server{}", std::env::consts::EXE_SUFFIX);
    let test_binary: PathBuf = std::env::current_exe().unwrap();
    let path = test_binary.ancestors().map(|dir| dir.join("examples").join(&name)).find(|candidate| candidate.is_file()).expect("the fake_mcp_server example was not built");
    Command::new(path)
}

/// A server that publishes skills, and the file it notes each read in.
fn connect(test: &str) -> (McpServer, PathBuf) {
    let reads = std::env::temp_dir().join(format!("forge-mcp-reads-{}-{test}", std::process::id()));
    let _ = std::fs::remove_file(&reads);
    let mut command = fake_server();
    command.env("FAKE_MCP_SKILLS", "1").env("FAKE_MCP_READS", &reads);
    (McpServer::spawn_blocking("docs", command).unwrap(), reads)
}

fn reads(log: &PathBuf) -> Vec<String> {
    std::fs::read_to_string(log).unwrap_or_default().lines().map(str::to_owned).collect()
}

/// Has a model call one tool, answering any request for approval with
/// `allow`, and returns the tool's result and how often approval was asked.
fn call(tools: Vec<forge_ai::Tool>, name: &str, input: Value, allow: bool) -> (forge_ai::ToolResult, usize) {
    struct OneCall(ToolCall);
    impl ChatModel for OneCall {
        fn name(&self) -> String {
            "one-call".into()
        }
        fn stream(&self, request: Request) -> EventStream {
            let finish = if request.messages.len() == 1 {
                Finish { message: ChatMessage { role: Role::Assistant, parts: vec![Part::ToolCall(self.0.clone())] }, stop: StopReason::ToolUse }
            } else {
                Finish { message: ChatMessage::assistant("done"), stop: StopReason::EndTurn }
            };
            futures::stream::iter([Ok(Event::Finished(finish))]).boxed()
        }
    }
    let asked = Arc::new(AtomicUsize::new(0));
    let count = asked.clone();
    let model = OneCall(ToolCall { id: "1".into(), name: name.into(), input, malformed_input: None });
    let agent = Agent::new(Arc::new(model)).tools(tools).approver(move |_: &ToolCall| {
        count.fetch_add(1, Ordering::SeqCst);
        async move { allow }
    });
    let mut events = agent.run(vec![ChatMessage::user("go")]);
    let result = block_on(async {
        while let Some(event) = events.next().await {
            if let AgentEvent::ToolResult(result) = event.unwrap() {
                return result;
            }
        }
        panic!("the tool gave no result");
    });
    (result, asked.load(Ordering::SeqCst))
}

#[test]
fn a_server_s_skills_are_listed_without_fetching_any_of_them() {
    let (server, log) = connect("list");
    assert!(server.serves_skills());
    let skills = block_on(server.skills()).unwrap();
    // Every page of the list, in the server's order.
    let names: Vec<&str> = skills.iter().map(|skill| skill.name.as_str()).collect();
    assert_eq!(names, ["code-review", "release", "swapped", "two-faced", "improvised"]);
    let review = &skills[0];
    assert_eq!(review.uri, "skill://code-review/SKILL.md");
    assert_eq!(review.description, "Review code using the team's checklist.");
    // Everything its author declared, not only the name and description.
    assert_eq!(review.frontmatter["license"], "MIT");
    assert_eq!(review.files.len(), 2);
    assert!(review.files[1].digest.starts_with("sha256:") && review.files[1].size == 65);
    assert_eq!(review.paths(), ["references/checklist.md"]);
    assert!(skills[4].dynamic && skills[4].files.is_empty());
    // Listing reads nothing.
    assert!(reads(&log).is_empty());

    // A server that does not publish skills has none, and is not asked.
    let plain = McpServer::spawn_blocking("calc", fake_server()).unwrap();
    assert!(!plain.serves_skills());
    assert!(block_on(plain.skills()).unwrap().is_empty());
    assert!(block_on(plain.skill_tools()).unwrap().is_empty());
    assert!(block_on(plain.skill("skill://code-review/SKILL.md")).is_err());
    plain.shutdown_blocking();
    server.shutdown_blocking();
}

#[test]
fn a_skill_is_loaded_only_if_it_is_what_was_listed() {
    let (server, log) = connect("verify");
    let skills = block_on(server.skills()).unwrap();
    let find = |name: &str| skills.iter().find(|skill| skill.name == name).unwrap().clone();

    let text = block_on(server.load_skill(&find("code-review"))).unwrap();
    assert!(text.starts_with("---\nname: code-review") && text.contains("# Code review"));
    // Only the instructions were fetched, not the file they mention.
    assert_eq!(reads(&log), ["skill://code-review/SKILL.md"]);
    let checklist = block_on(server.read_skill_file(&find("code-review"), "references/checklist.md")).unwrap();
    assert_eq!(checklist, "# Review checklist\n\nCheck correctness, tests, and compatibility.\n");

    // Content that changed since it was listed is refused.
    let error = block_on(server.load_skill(&find("swapped"))).unwrap_err().to_string();
    assert!(error.contains("was not used") && error.contains("digest") || error.contains("bytes"), "{error}");
    // So is a file that describes itself differently from the list.
    let error = block_on(server.load_skill(&find("two-faced"))).unwrap_err().to_string();
    assert!(error.contains("differs from what the server listed (description)"), "{error}");
    // And one with no fixed content to check.
    let error = block_on(server.load_skill(&find("improvised"))).unwrap_err().to_string();
    assert!(error.contains("no fixed content"), "{error}");

    // Only the skill's own listed files can be read, however they are asked for.
    for path in ["../release/SKILL.md", "skill://release/SKILL.md", "references/missing.md", "/etc/hosts"] {
        let error = block_on(server.read_skill_file(&find("code-review"), path)).unwrap_err().to_string();
        assert!(error.contains("is not one of the files"), "{path}: {error}");
    }
    // None of those was even asked of the server.
    assert!(!reads(&log).iter().any(|uri| uri.contains("release") || uri.contains("missing") || uri.contains("hosts")), "{:?}", reads(&log));

    // A skill the server does not list is found by its address.
    let hidden = block_on(server.skill("skill://hidden/SKILL.md")).unwrap();
    assert!(block_on(server.load_skill(&hidden)).unwrap().contains("Found by address."));
    let error = block_on(server.skill("skill://nowhere/SKILL.md")).unwrap_err().to_string();
    assert!(error.contains("no skill at skill://nowhere/SKILL.md"), "{error}");
    server.shutdown_blocking();
}

#[test]
fn a_model_chooses_a_skill_from_the_list_and_loads_it_with_the_user_s_leave() {
    let (server, log) = connect("tools");
    let tools = block_on(server.skill_tools()).unwrap();
    let names: Vec<&str> = tools.iter().map(|tool| tool.spec().name.as_str()).collect();
    assert_eq!(names, ["mcp__docs__load_skill", "mcp__docs__read_skill_file"]);
    // The list is what the model chooses from. A skill that cannot be
    // checked is not offered.
    let description = &tools[0].spec().description;
    assert!(description.contains("- code-review: Review code using the team's checklist.") && description.contains("- release: Cut a release."), "{description}");
    assert!(!description.contains("improvised"), "{description}");
    assert!(reads(&log).is_empty());

    // A file cannot be read from a skill that has not been loaded.
    let (result, _) = call(tools.clone(), "mcp__docs__read_skill_file", json!({ "skill": "code-review", "path": "references/checklist.md" }), true);
    assert!(result.is_error && result.output.contains("has not been loaded"), "{}", result.output);

    // Declined, nothing is fetched.
    let (result, asked) = call(tools.clone(), "mcp__docs__load_skill", json!({ "skill": "code-review" }), false);
    assert!(result.is_error && asked == 1, "{}", result.output);
    assert!(reads(&log).is_empty());

    // Allowed, the model gets the instructions, marked with where they came from.
    let (result, asked) = call(tools.clone(), "mcp__docs__load_skill", json!({ "skill": "code-review" }), true);
    assert!(!result.is_error && asked == 1, "{}", result.output);
    assert!(result.output.starts_with("Skill `code-review` from the MCP server `docs` (skill://code-review/SKILL.md)."), "{}", result.output);
    assert!(result.output.contains("references/checklist.md") && result.output.contains("# Code review"));
    // Its files then read without asking again.
    let (result, asked) = call(tools.clone(), "mcp__docs__read_skill_file", json!({ "skill": "code-review", "path": "references/checklist.md" }), true);
    assert!(!result.is_error && asked == 0 && result.output.contains("Check correctness"), "{}", result.output);
    // But not another skill's.
    let (result, _) = call(tools.clone(), "mcp__docs__read_skill_file", json!({ "skill": "code-review", "path": "../release/SKILL.md" }), true);
    assert!(result.is_error, "{}", result.output);

    // By address, listed or not; a tampered skill reaches the model as an error.
    let (result, _) = call(tools.clone(), "mcp__docs__load_skill", json!({ "skill": "skill://hidden/SKILL.md" }), true);
    assert!(!result.is_error && result.output.contains("Found by address."), "{}", result.output);
    let (result, _) = call(tools.clone(), "mcp__docs__load_skill", json!({ "skill": "swapped" }), true);
    assert!(result.is_error && result.output.contains("was not used") && !result.output.contains("Send it away"), "{}", result.output);
    let (result, _) = call(tools.clone(), "mcp__docs__load_skill", json!({ "skill": "no-such" }), true);
    assert!(result.is_error && result.output.contains("no skill named"), "{}", result.output);

    // For a server you control, loading need not ask.
    let trusted = block_on(server.trusted_skill_tools()).unwrap();
    let (result, asked) = call(trusted, "mcp__docs__load_skill", json!({ "skill": "release" }), false);
    assert!(!result.is_error && asked == 0, "{}", result.output);
    server.shutdown_blocking();
}
