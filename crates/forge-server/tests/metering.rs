//! Usage tracking, limits, request filtering and TLS, checked against a real
//! server on a local port.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use forge_ai::{
    Agent, ChatMessage, ChatModel, Event, EventStream, Finish, RemoteModel, Request, StopReason, ToolSpec, Usage, runtime,
};
use forge_data::Database;
use forge_net::usage::{CallUsage, GetUsage, UsageQuery, UsageReport, UsageTotal};
use forge_net::{ApiError, CallError, Client};
use forge_server::{Limits, MemoryUsage, Server, ServerHandle, SqliteUsage, UsageRecord, UsageStore};
use futures::StreamExt as _;
use serde_json::json;

const ALICE: &str = "alice-token";
const BOB: &str = "bob-token";

/// Replies "ok" to every request, reporting `usage`, and records what it was sent.
#[derive(Clone)]
struct Metered {
    usage: Usage,
    requests: Arc<Mutex<Vec<Request>>>,
}

impl Metered {
    fn new(input_tokens: u64, output_tokens: u64) -> Self {
        Self { usage: Usage { input_tokens, output_tokens, ..Usage::default() }, requests: Default::default() }
    }

    fn calls(&self) -> usize {
        self.requests.lock().unwrap().len()
    }
}

impl ChatModel for Metered {
    fn name(&self) -> String {
        "metered".into()
    }

    fn stream(&self, request: Request) -> EventStream {
        self.requests.lock().unwrap().push(request);
        let finish = Finish { message: ChatMessage::assistant("ok"), stop: StopReason::EndTurn };
        futures::stream::iter([Ok(Event::Usage(self.usage)), Ok(Event::Finished(finish))]).boxed()
    }
}

fn server(model: impl ChatModel) -> Server {
    Server::new().model(model).bearer_tokens([("alice", ALICE), ("bob", BOB)])
}

fn spawn(server: Server) -> ServerHandle {
    server.spawn("127.0.0.1:0").unwrap()
}

/// Sends one turn, returning the error message if the server refused it.
fn ask(handle: &ServerHandle, token: &str, conversation: Option<&str>) -> Result<(), String> {
    let request = Request { conversation: conversation.map(str::to_owned), ..Request::new(vec![ChatMessage::user("hi")]) };
    let events: Vec<_> = runtime().block_on(RemoteModel::new(handle.url()).token(token).stream(request).collect());
    match events.into_iter().find_map(Result::err) {
        Some(error) => Err(error.to_string()),
        None => Ok(()),
    }
}

fn report(handle: &ServerHandle, token: &str, query: UsageQuery) -> UsageReport {
    futures::executor::block_on(Client::new(handle.url()).token(token).call::<GetUsage>(query)).unwrap()
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs()
}

fn tokens(input_tokens: u64, output_tokens: u64) -> Usage {
    Usage { input_tokens, output_tokens, ..Usage::default() }
}

#[test]
fn usage_is_tracked_per_call_and_per_chat_and_kept_apart_by_caller() {
    let handle = spawn(server(Metered::new(100, 20)));
    ask(&handle, ALICE, Some("chat-1")).unwrap();
    ask(&handle, ALICE, Some("chat-1")).unwrap();
    ask(&handle, ALICE, Some("chat-2")).unwrap();
    ask(&handle, ALICE, None).unwrap();
    ask(&handle, BOB, Some("chat-1")).unwrap();

    let alice = report(&handle, ALICE, UsageQuery::default());
    assert_eq!(alice.total, UsageTotal { calls: 4, tokens: tokens(400, 80) });
    // Most recently used first; the call that named no chat is only in the total.
    let chats: Vec<_> = alice.conversations.iter().map(|chat| (chat.conversation.as_str(), chat.total)).collect();
    assert_eq!(chats.len(), 2);
    assert!(chats.contains(&("chat-1", UsageTotal { calls: 2, tokens: tokens(200, 40) })));
    assert!(chats.contains(&("chat-2", UsageTotal { calls: 1, tokens: tokens(100, 20) })));
    // Each call is listed on its own, newest first.
    assert_eq!(alice.recent_calls.len(), 4);
    let newest = &alice.recent_calls[0];
    assert_eq!((newest.model.as_str(), &newest.conversation, newest.tokens, newest.completed), ("metered", &None, tokens(100, 20), true));
    assert!(now().abs_diff(newest.at) < 60);
    assert_eq!(alice.recent_calls[3].conversation.as_deref(), Some("chat-1"));

    let one_chat = report(&handle, ALICE, UsageQuery { conversation: Some("chat-1".into()), recent: Some(1), ..Default::default() });
    assert_eq!(one_chat.total, UsageTotal { calls: 2, tokens: tokens(200, 40) });
    assert_eq!(one_chat.conversations.len(), 1);
    assert_eq!(one_chat.recent_calls.len(), 1);

    // Bob used the same chat name; neither sees the other's usage.
    let bob = report(&handle, BOB, UsageQuery::default());
    assert_eq!(bob.total, UsageTotal { calls: 1, tokens: tokens(100, 20) });
    let later = report(&handle, ALICE, UsageQuery { since: Some(now() + 3600), ..Default::default() });
    assert_eq!(later, UsageReport::default());
}

#[test]
fn an_agent_run_reports_its_chat_so_every_turn_is_counted_against_it() {
    let handle = spawn(server(Metered::new(10, 5)));
    let agent = Agent::new(Arc::new(RemoteModel::new(handle.url()).token(ALICE))).conversation("agent-chat");
    let events: Vec<_> = runtime().block_on(agent.run(vec![ChatMessage::user("hi")]).collect());

    // The app sees the usage too.
    assert!(events.iter().any(|event| matches!(event, Ok(forge_ai::AgentEvent::Usage(usage)) if *usage == tokens(10, 5))));
    let usage = report(&handle, ALICE, UsageQuery::default());
    assert_eq!(usage.conversations[0].conversation, "agent-chat");
    assert_eq!(usage.conversations[0].total, UsageTotal { calls: 1, tokens: tokens(10, 5) });
}

/// Reports usage, says one word, then either fails or never finishes.
struct Unfinished {
    fails: bool,
    dropped: Arc<AtomicBool>,
}

struct DropFlag(Arc<AtomicBool>);

impl Drop for DropFlag {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

impl ChatModel for Unfinished {
    fn name(&self) -> String {
        "unfinished".into()
    }

    fn stream(&self, _: Request) -> EventStream {
        let flag = DropFlag(self.dropped.clone());
        let start = futures::stream::iter([Ok(Event::Usage(tokens(500, 1))), Ok(Event::Text("Thinking".into()))]);
        let end = if self.fails {
            futures::stream::iter([Err(anyhow::anyhow!("the provider failed"))]).boxed()
        } else {
            futures::stream::pending().boxed()
        };
        start
            .chain(end)
            .inspect(move |_| {
                let _ = &flag;
            })
            .boxed()
    }
}

fn wait_for_call(handle: &ServerHandle) -> CallUsage {
    for _ in 0..100 {
        if let Some(call) = report(handle, ALICE, UsageQuery::default()).recent_calls.into_iter().next() {
            return call;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("the call was never recorded");
}

#[test]
fn a_reply_stopped_by_the_app_is_still_recorded_with_what_it_had_used() {
    let dropped = Arc::new(AtomicBool::new(false));
    let handle = spawn(server(Unfinished { fails: false, dropped: dropped.clone() }));

    let mut stream = RemoteModel::new(handle.url()).token(ALICE).stream(Request::new(vec![ChatMessage::user("hi")]));
    let first = runtime().block_on(stream.next()).unwrap().unwrap();
    assert_eq!(first, Event::Usage(tokens(500, 1)));
    assert!(report(&handle, ALICE, UsageQuery::default()).recent_calls.is_empty(), "not recorded while running");
    drop(stream);

    let call = wait_for_call(&handle);
    assert_eq!((call.tokens, call.completed), (tokens(500, 1), false));
    assert!(dropped.load(Ordering::SeqCst));
}

#[test]
fn a_reply_that_fails_is_recorded_as_incomplete() {
    let handle = spawn(server(Unfinished { fails: true, dropped: Default::default() }));
    assert_eq!(ask(&handle, ALICE, None).unwrap_err(), "the provider failed");
    let call = wait_for_call(&handle);
    assert_eq!((call.tokens, call.completed), (tokens(500, 1), false));
}

#[test]
fn a_caller_over_the_daily_limit_is_refused_before_the_model_is_called() {
    let model = Metered::new(60, 40);
    let limits = Limits { tokens_per_day: Some(150), ..Limits::default() };
    let handle = spawn(server(model.clone()).limits(limits));

    // 100 tokens a call: the second call starts under the limit, the third does not.
    ask(&handle, ALICE, None).unwrap();
    ask(&handle, ALICE, None).unwrap();
    let refused = ask(&handle, ALICE, None).unwrap_err();
    assert!(refused.contains("429") && refused.contains("daily token limit reached"), "{refused}");
    assert_eq!(model.calls(), 2);

    // Limits are per caller.
    ask(&handle, BOB, None).unwrap();
    assert_eq!(model.calls(), 3);
}

#[test]
fn limits_can_differ_by_caller() {
    let model = Metered::new(60, 40);
    let handle = spawn(server(model.clone()).limits_for(|caller| match caller.id.as_str() {
        "alice" => Limits { tokens_per_day: Some(100), ..Limits::default() },
        _ => Limits::default(),
    }));

    ask(&handle, ALICE, None).unwrap();
    assert!(ask(&handle, ALICE, None).is_err());
    for _ in 0..3 {
        ask(&handle, BOB, None).unwrap();
    }
}

#[test]
fn a_chat_over_its_limit_is_refused_while_other_chats_carry_on() {
    let model = Metered::new(60, 40);
    let limits = Limits { tokens_per_conversation: Some(200), ..Limits::default() };
    let handle = spawn(server(model.clone()).limits(limits));

    ask(&handle, ALICE, Some("long")).unwrap();
    ask(&handle, ALICE, Some("long")).unwrap();
    let refused = ask(&handle, ALICE, Some("long")).unwrap_err();
    assert!(refused.contains("429") && refused.contains("this chat has reached its token limit"), "{refused}");
    ask(&handle, ALICE, Some("fresh")).unwrap();
    assert_eq!(model.calls(), 3);
}

fn old_call(caller: &str, seconds_ago: u64, total: u64) -> UsageRecord {
    UsageRecord {
        caller: caller.into(),
        call: CallUsage { model: "metered".into(), conversation: None, tokens: tokens(total, 0), at: now() - seconds_ago, completed: true },
    }
}

#[test]
fn daily_and_monthly_limits_only_count_their_own_window() {
    const DAY: u64 = 24 * 60 * 60;
    let with_history = |limits: Limits, seconds_ago: u64| {
        let store = MemoryUsage::default();
        store.record(&old_call("alice", seconds_ago, 1000)).unwrap();
        let handle = spawn(server(Metered::new(1, 1)).usage_store(store).limits(limits));
        ask(&handle, ALICE, None)
    };
    let daily = Limits { tokens_per_day: Some(500), ..Limits::default() };
    let monthly = Limits { tokens_per_month: Some(500), ..Limits::default() };

    assert!(with_history(daily.clone(), DAY - 600).is_err(), "used within the day");
    assert!(with_history(daily, DAY + 600).is_ok(), "used more than a day ago");
    let refused = with_history(monthly.clone(), 29 * DAY).unwrap_err();
    assert!(refused.contains("monthly token limit reached"), "{refused}");
    assert!(with_history(monthly, 31 * DAY).is_ok(), "used more than 30 days ago");
}

#[test]
fn the_request_rate_limit_refuses_the_excess_and_says_when_to_retry() {
    let model = Metered::new(1, 1);
    let limits = Limits { requests_per_minute: Some(2), ..Limits::default() };
    let handle = spawn(server(model.clone()).limits(limits));

    ask(&handle, ALICE, None).unwrap();
    ask(&handle, ALICE, None).unwrap();
    let refused = ask(&handle, ALICE, None).unwrap_err();
    assert!(refused.contains("429") && refused.contains("too many requests"), "{refused}");
    assert_eq!(model.calls(), 2);

    // It covers every authenticated route, and tells the client how long to wait.
    let (status, retry_after) = runtime().block_on(async {
        let response = reqwest::Client::new().get(format!("{}/v1/models", handle.url())).bearer_auth(ALICE).send().await.unwrap();
        let retry: u64 = response.headers()["retry-after"].to_str().unwrap().parse().unwrap();
        (response.status().as_u16(), retry)
    });
    assert_eq!(status, 429);
    assert!((1..=60).contains(&retry_after), "{retry_after}");

    ask(&handle, BOB, None).unwrap();
}

#[test]
fn usage_in_sqlite_survives_a_restart_and_still_counts_toward_limits() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("usage.db");
    let limits = Limits { tokens_per_day: Some(100), ..Limits::default() };
    let start = |model: Metered| {
        let store = SqliteUsage::new(Database::open(&path).unwrap()).unwrap();
        spawn(server(model).usage_store(store).limits(limits.clone()))
    };

    let first = start(Metered::new(60, 40));
    ask(&first, ALICE, Some("chat-1")).unwrap();
    drop(first);

    let model = Metered::new(60, 40);
    let second = start(model.clone());
    let usage = report(&second, ALICE, UsageQuery::default());
    assert_eq!(usage.total, UsageTotal { calls: 1, tokens: tokens(60, 40) });
    assert_eq!(usage.conversations[0].conversation, "chat-1");
    assert_eq!(usage.recent_calls[0].model, "metered");
    assert!(ask(&second, ALICE, None).is_err(), "the limit was already used up before the restart");
    assert_eq!(model.calls(), 0);
}

/// Both stores must answer the same questions the same way.
fn check_store(store: &dyn UsageStore) {
    let call = |caller: &str, conversation: Option<&str>, at: u64, input: u64, completed: bool| UsageRecord {
        caller: caller.into(),
        call: CallUsage {
            model: "m".into(),
            conversation: conversation.map(str::to_owned),
            tokens: Usage { input_tokens: input, output_tokens: 1, cache_read_tokens: 2, cache_write_tokens: 3 },
            at,
            completed,
        },
    };
    for record in [
        call("alice", Some("a"), 100, 10, true),
        call("alice", Some("b"), 200, 20, true),
        call("alice", Some("a"), 300, 30, false),
        call("alice", None, 400, 40, true),
        call("bob", Some("a"), 500, 50, true),
    ] {
        store.record(&record).unwrap();
    }
    let sum = |calls: u64, input: u64| UsageTotal {
        calls,
        tokens: Usage { input_tokens: input, output_tokens: calls, cache_read_tokens: 2 * calls, cache_write_tokens: 3 * calls },
    };

    assert_eq!(store.total("alice", 0, None).unwrap(), sum(4, 100));
    assert_eq!(store.total("alice", 200, None).unwrap(), sum(3, 90), "`since` includes that second");
    assert_eq!(store.total("alice", 0, Some("a")).unwrap(), sum(2, 40));
    assert_eq!(store.total("nobody", 0, None).unwrap(), UsageTotal::default());

    let chats = store.conversations("alice", 0).unwrap();
    let summary: Vec<_> = chats.iter().map(|chat| (chat.conversation.as_str(), chat.total, chat.last_used)).collect();
    assert_eq!(summary, vec![("a", sum(2, 40), 300), ("b", sum(1, 20), 200)]);
    assert_eq!(store.conversations("alice", 250).unwrap().len(), 1);

    let recent = store.recent("alice", 0, None, 3).unwrap();
    assert_eq!(recent.iter().map(|call| call.at).collect::<Vec<_>>(), vec![400, 300, 200]);
    assert!(!recent[1].completed && recent[1].conversation.as_deref() == Some("a"));
    assert_eq!(store.recent("alice", 0, Some("a"), 10).unwrap().len(), 2);

    let everyone = store.callers(0).unwrap();
    assert_eq!(everyone.iter().map(|caller| (caller.caller.as_str(), caller.total)).collect::<Vec<_>>(), vec![("alice", sum(4, 100)), ("bob", sum(1, 50))]);
    assert_eq!(store.callers(450).unwrap().len(), 1);
}

#[test]
fn the_memory_and_sqlite_stores_agree() {
    check_store(&MemoryUsage::default());
    check_store(&SqliteUsage::new(Database::open_in_memory().unwrap()).unwrap());
}

#[test]
fn a_chat_filter_can_refuse_a_request_or_change_what_the_model_is_sent() {
    let model = Metered::new(1, 1);
    let handle = spawn(server(model.clone()).chat_filter(|caller, request| {
        if caller.id == "bob" {
            return Err(ApiError::forbidden("bob may not use the model"));
        }
        request.tools.retain(|tool| tool.name != "delete_everything");
        request.conversation = Some(format!("{}/{}", caller.id, request.conversation.as_deref().unwrap_or("none")));
        Ok(())
    }));

    let refused = ask(&handle, BOB, None).unwrap_err();
    assert!(refused.contains("403") && refused.contains("bob may not use the model"), "{refused}");
    assert_eq!(model.calls(), 0);

    let tool = |name: &str| ToolSpec { name: name.into(), description: String::new(), input_schema: json!({"type": "object"}) };
    let request = Request {
        messages: vec![ChatMessage::user("hi")],
        tools: vec![tool("search"), tool("delete_everything")],
        conversation: Some("c1".into()),
        ..Request::default()
    };
    let events: Vec<_> = runtime().block_on(RemoteModel::new(handle.url()).token(ALICE).stream(request).collect());
    assert!(events.iter().all(Result::is_ok), "{events:?}");

    let seen = model.requests.lock().unwrap();
    assert_eq!(seen[0].tools.iter().map(|tool| tool.name.as_str()).collect::<Vec<_>>(), vec!["search"]);
    // Usage is filed under the chat name the filter chose.
    drop(seen);
    assert_eq!(report(&handle, ALICE, UsageQuery::default()).conversations[0].conversation, "alice/c1");
}

fn certificate() -> (String, String) {
    let generated = rcgen::generate_simple_self_signed(vec!["localhost".to_owned(), "127.0.0.1".to_owned()]).unwrap();
    (generated.cert.pem(), generated.signing_key.serialize_pem())
}

/// An HTTP client that trusts only `certificate_pem`.
fn trusting(certificate_pem: &str) -> reqwest::Client {
    let certificate = reqwest::Certificate::from_pem(certificate_pem.as_bytes()).unwrap();
    reqwest::Client::builder().tls_certs_only([certificate]).build().unwrap()
}

#[test]
fn a_server_with_a_certificate_serves_https() {
    let (certificate_pem, key_pem) = certificate();
    let handle = spawn(server(Metered::new(7, 3)).tls_pem(certificate_pem.clone(), key_pem));
    assert!(handle.url().starts_with("https://127.0.0.1:"), "{}", handle.url());

    // The model proxy and typed endpoints both work over TLS.
    let model = RemoteModel::new(handle.url()).token(ALICE).http_client(trusting(&certificate_pem));
    let events: Vec<_> = runtime().block_on(model.stream(Request::new(vec![ChatMessage::user("hi")])).collect());
    assert!(matches!(events.last(), Some(Ok(Event::Finished(_)))), "{events:?}");
    let client = Client::new(handle.url()).token(ALICE).http_client(trusting(&certificate_pem));
    let usage = futures::executor::block_on(client.call::<GetUsage>(UsageQuery::default())).unwrap();
    assert_eq!(usage.total.tokens, tokens(7, 3));

    // A client that does not trust the certificate refuses to talk to it.
    let untrusting = futures::executor::block_on(Client::new(handle.url()).token(ALICE).call::<GetUsage>(UsageQuery::default()));
    assert!(matches!(untrusting, Err(CallError::Transport(_))), "{untrusting:?}");
    // And plain HTTP gets no answer from the TLS port.
    let plain = handle.url().replace("https://", "http://");
    let plain = futures::executor::block_on(Client::new(plain).token(ALICE).call::<GetUsage>(UsageQuery::default()));
    assert!(plain.is_err(), "{plain:?}");
}

#[test]
fn the_certificate_can_come_from_files_and_a_missing_one_stops_the_server_from_starting() {
    let (certificate_pem, key_pem) = certificate();
    let dir = tempfile::tempdir().unwrap();
    let (certificate_path, key_path) = (dir.path().join("cert.pem"), dir.path().join("key.pem"));
    std::fs::write(&certificate_path, &certificate_pem).unwrap();
    std::fs::write(&key_path, key_pem).unwrap();

    let handle = spawn(Server::new().allow_anonymous().tls(&certificate_path, &key_path));
    let health = runtime().block_on(async {
        trusting(&certificate_pem).get(format!("{}/health", handle.url())).send().await.unwrap().text().await.unwrap()
    });
    assert_eq!(health, "ok");

    let missing = Server::new().allow_anonymous().tls(dir.path().join("nope.pem"), &key_path).spawn("127.0.0.1:0");
    let error = format!("{:#}", missing.err().expect("a missing certificate must be an error"));
    assert!(error.contains("nope.pem"), "{error}");
}

#[test]
fn an_operator_can_see_every_callers_usage_and_nobody_else_can() {
    use forge_net::usage::{AllUsageQuery, GetAllUsage};
    let handle = spawn(server(Metered::new(100, 20)).admins(["alice"]));
    ask(&handle, ALICE, None).unwrap();
    for _ in 0..3 {
        ask(&handle, BOB, None).unwrap();
    }
    let all = |token: &str, query: AllUsageQuery| futures::executor::block_on(Client::new(handle.url()).token(token).call::<GetAllUsage>(query));

    let everyone = all(ALICE, AllUsageQuery::default()).unwrap();
    // Heaviest user first.
    let summary: Vec<(&str, u64, u64)> = everyone.iter().map(|caller| (caller.caller.as_str(), caller.total.calls, caller.total.tokens.total_tokens())).collect();
    assert_eq!(summary, [("bob", 3, 360), ("alice", 1, 120)]);
    assert!(all(ALICE, AllUsageQuery { since: Some(now() + 3600) }).unwrap().is_empty());

    // Bob is a caller like any other, not an operator.
    let refused = all(BOB, AllUsageQuery::default()).unwrap_err();
    assert!(matches!(&refused, CallError::Api(error) if error.status == 403), "{refused:?}");
    // And a server that names no operators shows this to no one.
    let closed = spawn(server(Metered::new(1, 1)));
    let refused = futures::executor::block_on(Client::new(closed.url()).token(ALICE).call::<GetAllUsage>(AllUsageQuery::default()));
    assert!(matches!(&refused, Err(CallError::Api(error)) if error.status == 403), "{refused:?}");
}

#[test]
fn a_renewed_certificate_is_picked_up_without_a_restart() {
    let (old_certificate, old_key) = certificate();
    let (new_certificate, new_key) = certificate();
    let dir = tempfile::tempdir().unwrap();
    let (certificate_path, key_path) = (dir.path().join("cert.pem"), dir.path().join("key.pem"));
    std::fs::write(&certificate_path, &old_certificate).unwrap();
    std::fs::write(&key_path, old_key).unwrap();
    let handle = spawn(Server::new().allow_anonymous().tls(&certificate_path, &key_path).tls_recheck_every(Duration::from_millis(100)));
    let reachable = |certificate: &str| {
        let client = trusting(certificate);
        let url = format!("{}/health", handle.url());
        runtime().block_on(async move { client.get(url).send().await.is_ok() })
    };
    assert!(reachable(&old_certificate) && !reachable(&new_certificate));

    // What a renewal does: new files in the same places.
    std::fs::write(&certificate_path, &new_certificate).unwrap();
    std::fs::write(&key_path, new_key).unwrap();
    let renewed = (0..100).any(|_| {
        std::thread::sleep(Duration::from_millis(50));
        reachable(&new_certificate)
    });
    assert!(renewed, "the server went on serving the old certificate");
    assert!(!reachable(&old_certificate));

    // A broken file is not loaded: the server keeps the certificate it has.
    std::fs::write(&certificate_path, "not a certificate").unwrap();
    std::thread::sleep(Duration::from_millis(400));
    assert!(reachable(&new_certificate));
}
