//! Runs a real server on a local port and talks to it the way a desktop app
//! does: through `RemoteModel` and `forge_net::Client`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use forge_ai::{
    Agent, AgentEvent, ChatMessage, ChatModel, Event, EventStream, Finish, NoArgs, Part, RemoteModel,
    Request, Role, StopReason, Tool, ToolCall, ToolSpec, runtime,
};
use forge_net::{ApiError, CallError, Client, Endpoint};
use forge_server::Server;
use futures::StreamExt as _;
use serde::{Deserialize, Serialize};
use serde_json::json;

const TOKEN: &str = "s3cret-token";

/// Replays scripted turns and records the requests it was sent.
#[derive(Clone, Default)]
struct Scripted {
    turns: Arc<Mutex<Vec<Vec<anyhow::Result<Event>>>>>,
    requests: Arc<Mutex<Vec<Request>>>,
}

impl Scripted {
    fn new(turns: Vec<Vec<anyhow::Result<Event>>>) -> Self {
        Self { turns: Arc::new(Mutex::new(turns)), requests: Default::default() }
    }
}

impl ChatModel for Scripted {
    fn name(&self) -> String {
        "scripted".into()
    }

    fn stream(&self, request: Request) -> EventStream {
        self.requests.lock().unwrap().push(request);
        futures::stream::iter(self.turns.lock().unwrap().remove(0)).boxed()
    }
}

fn done(text: &str) -> Event {
    Event::Finished(Finish { message: ChatMessage::assistant(text), stop: StopReason::EndTurn })
}

fn server(model: impl ChatModel) -> Server {
    Server::new().model(model).bearer_tokens([("alice", TOKEN)])
}

fn collect(model: &RemoteModel, request: Request) -> Vec<anyhow::Result<Event>> {
    runtime().block_on(model.stream(request).collect())
}

#[test]
fn a_turn_arrives_unchanged_and_the_model_sees_the_same_request() {
    // A turn with everything in it: text, a provider block that must be
    // replayed verbatim, and a tool call.
    let finish = Finish {
        message: ChatMessage {
            role: Role::Assistant,
            parts: vec![
                Part::Opaque(json!({"type": "thinking", "thinking": "hm", "signature": "sig"})),
                Part::Text("Checking the caf\u{e9}.".into()),
                Part::ToolCall(ToolCall {
                    id: "t1".into(),
                    name: "get_weather".into(),
                    input: json!({"city": "Paris"}),
                    malformed_input: None,
                }),
            ],
        },
        stop: StopReason::ToolUse,
    };
    let events = vec![
        Event::Text("Checking the ".into()),
        Event::Text("caf\u{e9}.".into()),
        Event::ToolCallStarted { id: "t1".into(), name: "get_weather".into() },
        Event::Finished(finish),
    ];
    let model = Scripted::new(vec![events.iter().cloned().map(Ok).collect()]);
    let handle = server(model.clone()).spawn("127.0.0.1:0").unwrap();

    let request = Request {
        messages: vec![ChatMessage::user("Weather in Paris?")],
        tools: vec![ToolSpec {
            name: "get_weather".into(),
            description: "Look up the weather.".into(),
            input_schema: json!({"type": "object", "properties": {"city": {"type": "string"}}}),
        }],
    };
    let received = collect(&RemoteModel::new(handle.url()).token(TOKEN), request.clone());

    let received: Vec<Event> = received.into_iter().map(Result::unwrap).collect();
    assert_eq!(received, events);
    assert_eq!(*model.requests.lock().unwrap(), vec![request]);
}

#[test]
fn an_agent_runs_its_tools_locally_while_the_model_is_remote() {
    let tool_turn = Event::Finished(Finish {
        message: ChatMessage {
            role: Role::Assistant,
            parts: vec![Part::ToolCall(ToolCall {
                id: "t1".into(),
                name: "local_secret".into(),
                input: json!({}),
                malformed_input: None,
            })],
        },
        stop: StopReason::ToolUse,
    });
    let model = Scripted::new(vec![vec![Ok(tool_turn)], vec![Ok(done("Got it."))]]);
    let handle = server(model.clone()).spawn("127.0.0.1:0").unwrap();

    let ran = Arc::new(AtomicBool::new(false));
    let flag = ran.clone();
    let tool = Tool::new("local_secret", "Reads a value only this machine has.", move |_: NoArgs| {
        flag.store(true, Ordering::SeqCst);
        async { Ok("42".to_owned()) }
    });
    let agent = Agent::new(Arc::new(RemoteModel::new(handle.url()).token(TOKEN))).tool(tool);
    let events: Vec<_> = runtime().block_on(agent.run(vec![ChatMessage::user("What is the secret?")]).collect());

    assert!(ran.load(Ordering::SeqCst), "the tool should run in the app's process");
    let Some(Ok(AgentEvent::Done { messages })) = events.last() else { panic!("the run did not finish: {events:?}") };
    assert_eq!(messages.last().unwrap().text(), "Got it.");

    // The server's model was sent the tool's result on the second turn.
    let requests = model.requests.lock().unwrap();
    let sent_back = requests[1].messages.last().unwrap();
    assert!(matches!(&sent_back.parts[0], Part::ToolResult(result) if result.output == "42" && !result.is_error));
    assert_eq!(requests[0].tools[0].name, "local_secret");
}

fn error_of(events: Vec<anyhow::Result<Event>>) -> String {
    assert_eq!(events.len(), 1, "expected only an error: {events:?}");
    events.into_iter().next().unwrap().unwrap_err().to_string()
}

#[test]
fn calls_without_a_valid_token_are_rejected_before_reaching_the_model() {
    let model = Scripted::new(vec![vec![Ok(done("hi"))]]);
    let handle = server(model.clone()).spawn("127.0.0.1:0").unwrap();
    let request = Request::new(vec![ChatMessage::user("hi")]);

    let missing = error_of(collect(&RemoteModel::new(handle.url()), request.clone()));
    assert!(missing.contains("401") && missing.contains("missing bearer token"), "{missing}");
    let wrong = error_of(collect(&RemoteModel::new(handle.url()).token("s3cret-tokeX"), request.clone()));
    assert!(wrong.contains("401") && wrong.contains("invalid token"), "{wrong}");
    assert!(model.requests.lock().unwrap().is_empty());

    let ok = collect(&RemoteModel::new(handle.url()).token(TOKEN), request);
    assert_eq!(ok.into_iter().map(Result::unwrap).collect::<Vec<_>>(), vec![done("hi")]);
}

#[test]
fn a_server_with_no_authentication_configured_rejects_everything_but_health() {
    let model = Scripted::new(vec![]);
    let handle = Server::new().model(model.clone()).spawn("127.0.0.1:0").unwrap();

    let error = error_of(collect(&RemoteModel::new(handle.url()).token(TOKEN), Request::new(vec![ChatMessage::user("hi")])));
    assert!(error.contains("401") && error.contains("no authentication configured"), "{error}");
    assert!(model.requests.lock().unwrap().is_empty());

    let health = runtime().block_on(async { reqwest::get(format!("{}/health", handle.url())).await.unwrap().text().await.unwrap() });
    assert_eq!(health, "ok");
}

#[test]
fn an_empty_token_never_matches() {
    let handle = Server::new().model(Scripted::new(vec![])).bearer_tokens([("alice", "")]).spawn("127.0.0.1:0").unwrap();
    let error = error_of(collect(&RemoteModel::new(handle.url()).token(""), Request::new(vec![ChatMessage::user("hi")])));
    assert!(error.contains("401"), "{error}");
}

#[test]
fn a_model_failure_reaches_the_app_as_an_error_after_the_text_so_far() {
    let model = Scripted::new(vec![vec![Ok(Event::Text("Partial".into())), Err(anyhow::anyhow!("529: the provider is overloaded"))]]);
    let handle = server(model).spawn("127.0.0.1:0").unwrap();

    let events = collect(&RemoteModel::new(handle.url()).token(TOKEN), Request::new(vec![ChatMessage::user("hi")]));
    assert_eq!(events.len(), 2);
    assert_eq!(*events[0].as_ref().unwrap(), Event::Text("Partial".into()));
    assert_eq!(events[1].as_ref().unwrap_err().to_string(), "529: the provider is overloaded");
}

#[test]
fn models_are_chosen_by_name_and_unknown_names_are_reported() {
    let first = Scripted::new(vec![vec![Ok(done("from first"))]]);
    let second = Scripted::new(vec![vec![Ok(done("from second"))]]);
    let handle = Server::new()
        .model_named("fast", first)
        .model_named("smart", second)
        .bearer_tokens([("alice", TOKEN)])
        .spawn("127.0.0.1:0")
        .unwrap();
    let request = Request::new(vec![ChatMessage::user("hi")]);
    let remote = |name: &str| RemoteModel::new(handle.url()).token(TOKEN).model(name);

    assert_eq!(collect(&remote("smart"), request.clone()).remove(0).unwrap(), done("from second"));
    assert_eq!(collect(&RemoteModel::new(handle.url()).token(TOKEN), request.clone()).remove(0).unwrap(), done("from first"));
    let unknown = error_of(collect(&remote("nope"), request));
    assert!(unknown.contains("404") && unknown.contains("no model named nope"), "{unknown}");

    let listed: serde_json::Value = runtime().block_on(async {
        let client = reqwest::Client::new();
        client.get(format!("{}/v1/models", handle.url())).bearer_auth(TOKEN).send().await.unwrap().json().await.unwrap()
    });
    assert_eq!(listed, json!({"models": ["fast", "smart"]}));
}

/// A model that sends one event and then never finishes, noting when its
/// stream is dropped.
struct Endless {
    dropped: Arc<AtomicBool>,
}

struct DropFlag(Arc<AtomicBool>);

impl Drop for DropFlag {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

impl ChatModel for Endless {
    fn name(&self) -> String {
        "endless".into()
    }

    fn stream(&self, _: Request) -> EventStream {
        let flag = DropFlag(self.dropped.clone());
        futures::stream::iter([Ok(Event::Text("thinking".into()))])
            .chain(futures::stream::pending())
            .inspect(move |_| {
                let _ = &flag;
            })
            .boxed()
    }
}

#[test]
fn stopping_in_the_app_cancels_the_model_on_the_server() {
    let dropped = Arc::new(AtomicBool::new(false));
    let handle = server(Endless { dropped: dropped.clone() }).spawn("127.0.0.1:0").unwrap();

    let remote = RemoteModel::new(handle.url()).token(TOKEN);
    let mut stream = remote.stream(Request::new(vec![ChatMessage::user("hi")]));
    let first = runtime().block_on(stream.next()).unwrap().unwrap();
    assert_eq!(first, Event::Text("thinking".into()));
    assert!(!dropped.load(Ordering::SeqCst));

    drop(stream);
    for _ in 0..100 {
        if dropped.load(Ordering::SeqCst) {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("the server kept the model running after the app disconnected");
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
struct NewNote {
    text: String,
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
struct Note {
    id: u64,
    text: String,
    author: String,
}

struct CreateNote;

impl Endpoint for CreateNote {
    const PATH: &'static str = "/notes/create";
    type Request = NewNote;
    type Response = Note;
}

fn notes_server() -> forge_server::ServerHandle {
    Server::new()
        .bearer_tokens([("alice", TOKEN), ("bob", "bobs-token")])
        .endpoint::<CreateNote, _, _>(|caller, new: NewNote| async move {
            if new.text.is_empty() {
                return Err(ApiError::bad_request("a note needs some text"));
            }
            Ok(Note { id: 7, text: new.text, author: caller.id })
        })
        .spawn("127.0.0.1:0")
        .unwrap()
}

#[test]
fn a_typed_endpoint_round_trips_and_knows_its_caller() {
    let handle = notes_server();
    // Awaited outside Tokio, as a UI thread would.
    let call = |token: &str| {
        futures::executor::block_on(Client::new(handle.url()).token(token).call::<CreateNote>(NewNote { text: "buy milk".into() }))
    };

    assert_eq!(call(TOKEN).unwrap(), Note { id: 7, text: "buy milk".into(), author: "alice".into() });
    assert_eq!(call("bobs-token").unwrap().author, "bob");
    assert_eq!(call("nope"), Err(CallError::Api(ApiError::unauthorized("invalid token"))));
}

#[test]
fn endpoint_errors_and_bad_requests_reach_the_caller_with_their_status() {
    let handle = notes_server();
    let client = Client::new(handle.url()).token(TOKEN);

    let empty = futures::executor::block_on(client.call::<CreateNote>(NewNote { text: String::new() }));
    assert_eq!(empty, Err(CallError::Api(ApiError::bad_request("a note needs some text"))));

    // A body that is not the endpoint's request type.
    let (status, body): (u16, serde_json::Value) = runtime().block_on(async {
        let http = reqwest::Client::new();
        let response = http.post(format!("{}/notes/create", handle.url())).bearer_auth(TOKEN).json(&json!({"wrong": 1})).send().await.unwrap();
        (response.status().as_u16(), response.json().await.unwrap())
    });
    assert_eq!(status, 422);
    assert!(body["error"]["message"].as_str().unwrap().contains("text"), "{body}");

    let down = futures::executor::block_on(Client::new("http://127.0.0.1:1").call::<CreateNote>(NewNote { text: "x".into() }));
    assert!(matches!(down, Err(CallError::Transport(_))), "{down:?}");
}

#[test]
fn oversized_requests_are_refused() {
    let handle = Server::new()
        .bearer_tokens([("alice", TOKEN)])
        .max_body_bytes(1024)
        .endpoint::<CreateNote, _, _>(|caller, new: NewNote| async move { Ok(Note { id: 1, text: new.text, author: caller.id }) })
        .spawn("127.0.0.1:0")
        .unwrap();
    let result = futures::executor::block_on(
        Client::new(handle.url()).token(TOKEN).call::<CreateNote>(NewNote { text: "x".repeat(5000) }),
    );
    assert!(matches!(&result, Err(CallError::Api(error)) if error.status == 413), "{result:?}");
}
