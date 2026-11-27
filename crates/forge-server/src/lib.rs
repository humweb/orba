//! Forge Server: the backend half of a Forge app.
//!
//! A [`Server`] offers two things to the desktop app:
//!
//! - **A model proxy.** Register models with [`Server::model`] and the app
//!   reaches them through `forge_ai::RemoteModel`. Provider API keys stay on
//!   the server; the app only holds a token that identifies its user.
//! - **Typed endpoints.** Implement a `forge_net::Endpoint` with
//!   [`Server::endpoint`] and the app calls it with `forge_net::Client`.
//!
//! Every route except `GET /health` requires authentication. A server with
//! none configured rejects all calls, so a forgotten setting cannot expose
//! your provider account.
//!
//! Each model call is recorded per caller and per chat in a [`UsageStore`],
//! which [`Limits`] are enforced against and callers can read back through
//! `forge_net::usage::GetUsage`. Give the server a certificate with
//! [`Server::tls`] to serve HTTPS directly, without a reverse proxy.
//!
//! ```no_run
//! # async fn run() -> anyhow::Result<()> {
//! use forge_ai::Anthropic;
//! use forge_server::Server;
//!
//! Server::new()
//!     .model(Anthropic::from_env()?)
//!     .bearer_tokens([("alice", std::env::var("ALICE_TOKEN")?)])
//!     .limits(forge_server::Limits { tokens_per_day: Some(2_000_000), ..Default::default() })
//!     .tls("cert.pem", "key.pem")
//!     .serve("0.0.0.0:8787")
//!     .await
//! # }
//! ```

mod compat;
mod usage;

use std::collections::{HashMap, VecDeque};
use std::convert::Infallible;
use std::future::{Future, ready};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::Context as _;
use axum::extract::rejection::{JsonRejection, QueryRejection};
use axum::extract::{DefaultBodyLimit, Query, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::sse::{Event as SseEvent, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{MethodFilter, MethodRouter, get, on, post};
use axum::{Extension, Json, Router};
use axum_server::tls_rustls::RustlsConfig;
use forge_ai::{ChatFrame, ChatModel};
use forge_net::usage::{AllUsageQuery, GetAllUsage, GetUsage, UsageQuery, UsageReport};
use forge_net::{Method, StreamFrame};
use futures::{Stream, StreamExt as _, stream};
use serde::Serialize;
use serde::de::DeserializeOwned;
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

pub use forge_ai::ChatRequest;
pub use forge_net::{ApiError, Endpoint, StreamEndpoint};
pub use usage::{MemoryUsage, SqliteUsage, UsageRecord, UsageStore};

/// Who is making a request, as decided by the server's authentication.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Caller {
    /// A stable name for the user or app, such as an account id.
    pub id: String,
}

/// Caps on what one caller may use. Every field is off (`None`) by default.
///
/// Token limits count every token a call touched, cached or not, and are
/// checked when a model call starts. A call already under way is allowed to
/// finish, so a caller can end up over a limit by at most the calls it had
/// in flight.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Limits {
    /// Requests of any kind in any 60 seconds.
    pub requests_per_minute: Option<u32>,
    /// Model tokens in any 24 hours.
    pub tokens_per_day: Option<u64>,
    /// Model tokens in any 30 days.
    pub tokens_per_month: Option<u64>,
    /// Model tokens in a single chat. Only applies to requests that name
    /// their chat, so pair it with a daily limit.
    pub tokens_per_conversation: Option<u64>,
}

const DAY: u64 = 24 * 60 * 60;

type Auth = Arc<dyn Fn(&HeaderMap) -> Result<Caller, ApiError> + Send + Sync>;
type LimitsFor = Arc<dyn Fn(&Caller) -> Limits + Send + Sync>;
type ChatFilter = Arc<dyn Fn(&Caller, &mut ChatRequest) -> Result<(), ApiError> + Send + Sync>;

struct Shared {
    models: Vec<(String, Arc<dyn ChatModel>)>,
    auth: Option<Auth>,
    limits: LimitsFor,
    chat_filter: Option<ChatFilter>,
    usage: Arc<dyn UsageStore>,
    /// When each caller's requests of the last minute arrived, and when
    /// callers who have gone quiet were last cleared out.
    recent_requests: Mutex<(HashMap<String, VecDeque<Instant>>, Instant)>,
}

impl Shared {
    /// Counts this request against the caller's per-minute limit. On refusal,
    /// returns how long until a request will be accepted again.
    fn admit(&self, caller: &str, per_minute: u32) -> Result<(), Duration> {
        const WINDOW: Duration = Duration::from_secs(60);
        let now = Instant::now();
        let mut guard = self.recent_requests.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let (recent, last_cleared) = &mut *guard;
        // Callers who have gone quiet would otherwise stay in the map
        // forever. Clearing them out looks at every caller, so it is done
        // once a minute rather than on every request.
        if now.duration_since(*last_cleared) >= WINDOW {
            recent.retain(|_, times| times.back().is_some_and(|last| now.duration_since(*last) < WINDOW));
            *last_cleared = now;
        }
        let times = recent.entry(caller.to_owned()).or_default();
        while times.front().is_some_and(|first| now.duration_since(*first) >= WINDOW) {
            times.pop_front();
        }
        if times.len() >= per_minute as usize {
            let oldest = times.front().copied().unwrap_or(now);
            return Err(WINDOW.saturating_sub(now.duration_since(oldest)));
        }
        times.push_back(now);
        Ok(())
    }

    /// Refuses a model call from a caller who has used up a token limit.
    fn check_tokens(&self, caller: &Caller, conversation: Option<&str>) -> Result<(), ApiError> {
        let limits = (self.limits)(caller);
        let now = usage::now();
        let used = |since: u64, conversation: Option<&str>| {
            // If usage cannot be read the limit cannot be checked, and
            // letting the call through would make the limit meaningless.
            self.usage.total(&caller.id, since, conversation).map(|total| total.tokens.total_tokens()).map_err(|error| {
                eprintln!("forge-server: could not read usage for {}: {error:#}", caller.id);
                ApiError::internal("usage is unavailable, so this request cannot be accepted")
            })
        };
        if let Some(limit) = limits.tokens_per_day
            && used(now.saturating_sub(DAY), None)? >= limit
        {
            return Err(ApiError::too_many_requests("daily token limit reached"));
        }
        if let Some(limit) = limits.tokens_per_month
            && used(now.saturating_sub(30 * DAY), None)? >= limit
        {
            return Err(ApiError::too_many_requests("monthly token limit reached"));
        }
        if let (Some(limit), Some(conversation)) = (limits.tokens_per_conversation, conversation)
            && used(0, Some(conversation))? >= limit
        {
            return Err(ApiError::too_many_requests("this chat has reached its token limit; start a new one"));
        }
        Ok(())
    }
}

enum Tls {
    Files { certificate: PathBuf, key: PathBuf },
    Pem { certificate: Vec<u8>, key: Vec<u8> },
}

impl Tls {
    /// Loads the certificate. One read from files is checked again every
    /// `recheck` and reloaded if the files have changed, so a renewed
    /// certificate is picked up without a restart.
    async fn load(self, recheck: Duration) -> anyhow::Result<RustlsConfig> {
        match self {
            Tls::Files { certificate, key } => {
                let config = RustlsConfig::from_pem_file(&certificate, &key)
                    .await
                    .with_context(|| format!("cannot load the certificate {} and key {}", certificate.display(), key.display()))?;
                let watched = config.clone();
                tokio::spawn(async move {
                    let read = |path: &PathBuf| std::fs::read(path).ok();
                    let mut current = (read(&certificate), read(&key));
                    loop {
                        tokio::time::sleep(recheck).await;
                        let latest = (read(&certificate), read(&key));
                        // A file caught half-written is tried again next time.
                        if latest == current || latest.0.is_none() || latest.1.is_none() {
                            continue;
                        }
                        match watched.reload_from_pem_file(&certificate, &key).await {
                            Ok(()) => current = latest,
                            Err(error) => eprintln!("forge-server: the renewed certificate could not be loaded, keeping the old one: {error:#}"),
                        }
                    }
                });
                Ok(config)
            }
            Tls::Pem { certificate, key } => {
                RustlsConfig::from_pem(certificate, key).await.context("cannot load the certificate and key")
            }
        }
    }
}

/// Builds a Forge backend. See the [crate docs](crate).
pub struct Server {
    api: Router,
    public: Router,
    models: Vec<(String, Arc<dyn ChatModel>)>,
    auth: Option<Auth>,
    limits: LimitsFor,
    chat_filter: Option<ChatFilter>,
    usage: Arc<dyn UsageStore>,
    admins: Vec<String>,
    tls: Option<Tls>,
    tls_recheck: Duration,
    max_body_bytes: usize,
}

impl Default for Server {
    fn default() -> Self {
        Self::new()
    }
}

impl Server {
    pub fn new() -> Self {
        Self {
            api: Router::new(),
            public: Router::new(),
            models: Vec::new(),
            auth: None,
            limits: Arc::new(|_| Limits::default()),
            chat_filter: None,
            usage: Arc::new(MemoryUsage::default()),
            admins: Vec::new(),
            tls: None,
            tls_recheck: Duration::from_secs(300),
            max_body_bytes: 8 * 1024 * 1024,
        }
    }

    /// Offers `model` to apps under its own name. The first model added is
    /// the default for requests that do not name one.
    pub fn model(self, model: impl ChatModel) -> Self {
        let name = model.name();
        self.model_named(name, model)
    }

    /// Offers `model` under a name of your choosing.
    pub fn model_named(mut self, name: impl Into<String>, model: impl ChatModel) -> Self {
        self.models.push((name.into(), Arc::new(model)));
        self
    }

    /// Accepts requests carrying `Authorization: Bearer <token>` for one of
    /// the given `(caller id, token)` pairs. The token is also accepted in an
    /// `x-api-key` header, which is where Anthropic's SDKs put it.
    pub fn bearer_tokens<I, N, T>(self, tokens: I) -> Self
    where
        I: IntoIterator<Item = (N, T)>,
        N: Into<String>,
        T: Into<String>,
    {
        let tokens: Vec<(String, String)> =
            tokens.into_iter().map(|(id, token)| (id.into(), token.into())).filter(|(_, token)| !token.is_empty()).collect();
        self.auth(move |headers| {
            let bearer = headers
                .get(header::AUTHORIZATION)
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.strip_prefix("Bearer "));
            let sent = bearer
                .or_else(|| headers.get("x-api-key").and_then(|value| value.to_str().ok()))
                .ok_or_else(|| ApiError::unauthorized("missing bearer token"))?;
            // Check every token so timing does not reveal which one matched.
            let mut caller = None;
            for (id, token) in &tokens {
                if same_bytes(sent.as_bytes(), token.as_bytes()) {
                    caller = Some(Caller { id: id.clone() });
                }
            }
            caller.ok_or_else(|| ApiError::unauthorized("invalid token"))
        })
    }

    /// Decides who a request comes from, or rejects it. Use this to verify
    /// session tokens or JWTs from your own account system.
    pub fn auth(mut self, auth: impl Fn(&HeaderMap) -> Result<Caller, ApiError> + Send + Sync + 'static) -> Self {
        self.auth = Some(Arc::new(auth));
        self
    }

    /// Accepts every request, as a caller named `anonymous`. Anyone who can
    /// reach the server can then spend its model credits: only use this on a
    /// trusted network or behind your own gateway.
    pub fn allow_anonymous(self) -> Self {
        self.auth(|_| Ok(Caller { id: "anonymous".into() }))
    }

    /// Applies the same [`Limits`] to every caller.
    pub fn limits(self, limits: Limits) -> Self {
        self.limits_for(move |_| limits.clone())
    }

    /// Chooses [`Limits`] per caller, for example by plan. Called on every
    /// request, so it should not block.
    pub fn limits_for(mut self, limits: impl Fn(&Caller) -> Limits + Send + Sync + 'static) -> Self {
        self.limits = Arc::new(limits);
        self
    }

    /// Where model usage is recorded: [`MemoryUsage`] unless set. Use
    /// [`SqliteUsage`] to keep it across restarts.
    pub fn usage_store(mut self, store: impl UsageStore) -> Self {
        self.usage = Arc::new(store);
        self
    }

    /// Names the callers who operate the server. They can read every
    /// caller's usage at `GET /v1/admin/usage`; nobody else can.
    pub fn admins<I, S>(mut self, callers: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.admins = callers.into_iter().map(Into::into).collect();
        self
    }

    /// Inspects every model request before it reaches a model. The filter
    /// can reject it, or change it: drop tools the app should not offer, cap
    /// the conversation's length, or force a model.
    pub fn chat_filter(
        mut self,
        filter: impl Fn(&Caller, &mut ChatRequest) -> Result<(), ApiError> + Send + Sync + 'static,
    ) -> Self {
        self.chat_filter = Some(Arc::new(filter));
        self
    }

    /// Serves HTTPS using a PEM certificate chain and private key read from
    /// these files. The files are checked again every few minutes, so a
    /// renewed certificate takes effect without a restart. Without this
    /// the server speaks plain HTTP and must sit behind something that
    /// adds TLS.
    pub fn tls(mut self, certificate: impl Into<PathBuf>, key: impl Into<PathBuf>) -> Self {
        self.tls = Some(Tls::Files { certificate: certificate.into(), key: key.into() });
        self
    }

    /// How often the certificate files given to [`tls`](Self::tls) are
    /// checked for a renewed certificate: every five minutes unless set.
    pub fn tls_recheck_every(mut self, interval: Duration) -> Self {
        self.tls_recheck = interval.max(Duration::from_millis(50));
        self
    }

    /// Like [`tls`](Self::tls), with the PEM text supplied directly, for
    /// certificates that come from a secret manager rather than a file.
    pub fn tls_pem(mut self, certificate: impl Into<Vec<u8>>, key: impl Into<Vec<u8>>) -> Self {
        self.tls = Some(Tls::Pem { certificate: certificate.into(), key: key.into() });
        self
    }

    /// Implements endpoint `E`. The handler receives who is calling and the
    /// decoded request.
    pub fn endpoint<E, F, Fut>(mut self, handler: F) -> Self
    where
        E: Endpoint,
        F: Fn(Caller, E::Request) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<E::Response, ApiError>> + Send + 'static,
    {
        self.api = self.api.route(E::PATH, endpoint_route(E::METHOD, handler));
        self
    }

    /// Implements stream endpoint `E`. The handler either refuses the
    /// request or returns the stream of items to send; an `Err` item ends
    /// the stream and reaches the caller as its last result.
    pub fn stream_endpoint<E, F, Fut, S>(mut self, handler: F) -> Self
    where
        E: StreamEndpoint,
        F: Fn(Caller, E::Request) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<S, ApiError>> + Send + 'static,
        S: Stream<Item = Result<E::Item, ApiError>> + Send + 'static,
    {
        let handler = Arc::new(handler);
        let route = post(move |Extension(caller): Extension<Caller>, body: Result<Json<E::Request>, JsonRejection>| {
            let handler = handler.clone();
            async move {
                let Json(request) = match body {
                    Ok(body) => body,
                    Err(rejection) => return error_response(&ApiError::new(rejection.status().as_u16(), rejection.body_text())),
                };
                let items = match handler(caller, request).await {
                    Ok(items) => items,
                    Err(error) => return error_response(&error),
                };
                let mut failed = false;
                let frames = items
                    .map(|item| match item {
                        Ok(item) => StreamFrame::Item(item),
                        Err(error) => StreamFrame::Error { status: error.status, message: error.message },
                    })
                    .chain(stream::once(ready(StreamFrame::Done)))
                    // Nothing follows an error, not even the end marker.
                    .take_while(move |frame| {
                        let send = !failed;
                        failed |= matches!(frame, StreamFrame::Error { .. });
                        ready(send)
                    })
                    .map(|frame| Ok::<_, Infallible>(sse_json(&frame)));
                Sse::new(frames).keep_alive(KeepAlive::default()).into_response()
            }
        });
        self.api = self.api.route(E::PATH, route);
        self
    }

    /// Adds your own axum routes behind the server's authentication. Handlers
    /// can read the caller with `Extension<Caller>`.
    pub fn routes(mut self, routes: Router) -> Self {
        self.api = self.api.merge(routes);
        self
    }

    /// Adds axum routes that need no authentication, such as webhooks that
    /// verify their own signatures.
    pub fn public_routes(mut self, routes: Router) -> Self {
        self.public = self.public.merge(routes);
        self
    }

    /// The largest request body accepted, 8 MB unless changed.
    pub fn max_body_bytes(mut self, bytes: usize) -> Self {
        self.max_body_bytes = bytes;
        self
    }

    /// The finished axum router, for mounting in a larger application. TLS
    /// settings do not apply to it: whatever serves the router decides that.
    pub fn into_router(self) -> Router {
        self.build().0
    }

    fn build(self) -> (Router, Option<Tls>, Duration) {
        let usage = self.usage.clone();
        let report = move |caller: Caller, query: UsageQuery| {
            let usage = usage.clone();
            async move { usage_report(usage.as_ref(), &caller, &query) }
        };
        let (usage, admins) = (self.usage.clone(), Arc::new(self.admins));
        let all = move |caller: Caller, query: AllUsageQuery| {
            let (usage, admins) = (usage.clone(), admins.clone());
            async move {
                if !admins.contains(&caller.id) {
                    return Err(ApiError::forbidden("only the server's operators can see everyone's usage"));
                }
                usage.callers(query.since.unwrap_or(0)).map_err(|error| {
                    eprintln!("forge-server: could not read usage: {error:#}");
                    ApiError::internal("usage is unavailable")
                })
            }
        };
        let api = self
            .api
            .route(GetUsage::PATH, endpoint_route(GetUsage::METHOD, report))
            .route(GetAllUsage::PATH, endpoint_route(GetAllUsage::METHOD, all));

        let shared = Arc::new(Shared {
            models: self.models,
            auth: self.auth,
            limits: self.limits,
            chat_filter: self.chat_filter,
            usage: self.usage,
            recent_requests: Mutex::new((HashMap::new(), Instant::now())),
        });
        let built_in = Router::new()
            .route("/v1/chat", post(chat))
            .route("/v1/messages", post(anthropic_messages))
            .route("/v1/responses", post(openai_responses))
            .route("/v1/models", get(models))
            .with_state(shared.clone());
        let router = api
            .merge(built_in)
            .layer(middleware::from_fn_with_state(shared, authenticate))
            .merge(self.public)
            .route("/health", get(|| async { "ok" }))
            .layer(DefaultBodyLimit::max(self.max_body_bytes));
        (router, self.tls, self.tls_recheck)
    }

    /// Listens on `address` and serves until the task is cancelled. Call this
    /// from a Tokio runtime, typically `#[tokio::main]`.
    pub async fn serve(self, address: &str) -> anyhow::Result<()> {
        let (router, tls, recheck) = self.build();
        let listener = TcpListener::bind(address).await.with_context(|| format!("cannot listen on {address}"))?;
        let tls = match tls {
            Some(tls) => Some(tls.load(recheck).await?),
            None => None,
        };
        run(listener, router, tls).await
    }

    /// Starts serving in the background on Forge's shared runtime and returns
    /// once the port is open. Useful for tests and for apps that embed their
    /// own local server; use port 0 to let the system pick a free port.
    pub fn spawn(self, address: &str) -> anyhow::Result<ServerHandle> {
        let runtime = forge_ai::runtime();
        let address = address.to_owned();
        let (router, tls, recheck) = self.build();
        let secure = tls.is_some();
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let task = runtime.spawn(async move {
            let start = async {
                let listener = TcpListener::bind(&address).await.with_context(|| format!("cannot listen on {address}"))?;
                let tls = match tls {
                    Some(tls) => Some(tls.load(recheck).await?),
                    None => None,
                };
                let local = listener.local_addr().context("no local address")?;
                anyhow::Ok((listener, tls, local))
            };
            match start.await {
                Ok((listener, tls, local)) => {
                    let _ = ready_tx.send(Ok(local));
                    let _ = run(listener, router, tls).await;
                }
                Err(error) => {
                    let _ = ready_tx.send(Err(error));
                }
            }
        });
        let address = ready_rx.recv().context("server task ended before it started")??;
        Ok(ServerHandle { address, secure, task })
    }
}

async fn run(listener: TcpListener, router: Router, tls: Option<RustlsConfig>) -> anyhow::Result<()> {
    match tls {
        None => axum::serve(listener, router).await.context("server stopped"),
        Some(tls) => {
            let listener = listener.into_std().context("cannot hand over the listening socket")?;
            axum_server::from_tcp_rustls(listener, tls)
                .context("cannot start TLS")?
                .serve(router.into_make_service())
                .await
                .context("server stopped")
        }
    }
}

/// A server started with [`Server::spawn`]. Dropping it stops the server.
pub struct ServerHandle {
    address: SocketAddr,
    secure: bool,
    task: JoinHandle<()>,
}

impl ServerHandle {
    pub fn address(&self) -> SocketAddr {
        self.address
    }

    /// The base URL to give `RemoteModel::new` or `Client::new`.
    pub fn url(&self) -> String {
        format!("{}://{}", if self.secure { "https" } else { "http" }, self.address)
    }
}

impl Drop for ServerHandle {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn same_bytes(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |diff, (x, y)| diff | (x ^ y)) == 0
}

fn error_response(error: &ApiError) -> Response {
    let status = StatusCode::from_u16(error.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    (status, Json(error.to_body())).into_response()
}

fn sse_json(frame: &impl Serialize) -> SseEvent {
    let data = serde_json::to_string(frame)
        .unwrap_or_else(|_| r#"{"type":"error","value":{"status":500,"message":"unserializable item"}}"#.into());
    SseEvent::default().data(data)
}

/// The route for a typed endpoint: decodes the request from the query string
/// or the JSON body, as the method calls for, and encodes the result.
fn endpoint_route<Req, Res, F, Fut>(method: Method, handler: F) -> MethodRouter
where
    Req: DeserializeOwned + Send + 'static,
    Res: Serialize + Send + 'static,
    F: Fn(Caller, Req) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<Res, ApiError>> + Send + 'static,
{
    async fn respond<Res: Serialize, Fut: Future<Output = Result<Res, ApiError>>>(
        request: Result<Fut, ApiError>,
    ) -> Response {
        let result = match request {
            Ok(running) => running.await,
            Err(error) => Err(error),
        };
        match result {
            Ok(response) => Json(response).into_response(),
            Err(error) => error_response(&error),
        }
    }

    let handler = Arc::new(handler);
    let filter = match method {
        Method::Get => MethodFilter::GET,
        Method::Post => MethodFilter::POST,
        Method::Put => MethodFilter::PUT,
        Method::Patch => MethodFilter::PATCH,
        Method::Delete => MethodFilter::DELETE,
    };
    if method.sends_query() {
        on(filter, move |Extension(caller): Extension<Caller>, query: Result<Query<Req>, QueryRejection>| {
            let request = match query {
                Ok(Query(request)) => Ok(handler(caller, request)),
                Err(rejection) => Err(ApiError::new(rejection.status().as_u16(), rejection.body_text())),
            };
            respond(request)
        })
    } else {
        on(filter, move |Extension(caller): Extension<Caller>, body: Result<Json<Req>, JsonRejection>| {
            let request = match body {
                Ok(Json(request)) => Ok(handler(caller, request)),
                Err(rejection) => Err(ApiError::new(rejection.status().as_u16(), rejection.body_text())),
            };
            respond(request)
        })
    }
}

async fn authenticate(State(shared): State<Arc<Shared>>, mut request: Request, next: Next) -> Response {
    let Some(auth) = &shared.auth else {
        return error_response(&ApiError::unauthorized("this server has no authentication configured"));
    };
    let caller = match auth(request.headers()) {
        Ok(caller) => caller,
        Err(error) => return error_response(&error),
    };
    if let Some(per_minute) = (shared.limits)(&caller).requests_per_minute
        && let Err(wait) = shared.admit(&caller.id, per_minute)
    {
        let mut response = error_response(&ApiError::too_many_requests("too many requests; slow down"));
        let seconds = wait.as_secs().max(1);
        response.headers_mut().insert(header::RETRY_AFTER, HeaderValue::from(seconds));
        return response;
    }
    request.extensions_mut().insert(caller);
    next.run(request).await
}

fn usage_report(usage: &dyn UsageStore, caller: &Caller, query: &UsageQuery) -> Result<UsageReport, ApiError> {
    let since = query.since.unwrap_or(0);
    let conversation = query.conversation.as_deref();
    let report = (|| {
        let mut conversations = usage.conversations(&caller.id, since)?;
        if let Some(wanted) = conversation {
            conversations.retain(|chat| chat.conversation == wanted);
        }
        anyhow::Ok(UsageReport {
            total: usage.total(&caller.id, since, conversation)?,
            conversations,
            recent_calls: usage.recent(&caller.id, since, conversation, query.recent.unwrap_or(50).min(500))?,
        })
    })();
    report.map_err(|error| {
        eprintln!("forge-server: could not read usage for {}: {error:#}", caller.id);
        ApiError::internal("usage is unavailable")
    })
}

async fn models(State(shared): State<Arc<Shared>>) -> Json<serde_json::Value> {
    let names: Vec<&str> = shared.models.iter().map(|(name, _)| name.as_str()).collect();
    // `models` is Forge's own listing; `data` is the shape Anthropic's and
    // OpenAI's SDKs read.
    let data: Vec<_> = names
        .iter()
        .map(|name| serde_json::json!({ "id": name, "object": "model", "type": "model", "display_name": name, "created": 0, "owned_by": "forge" }))
        .collect();
    Json(serde_json::json!({ "models": names, "object": "list", "data": data, "has_more": false }))
}

impl Shared {
    /// Starts a model turn for `caller`: applies the chat filter and token
    /// limits, picks the model, and meters the reply. Every way of reaching
    /// a model goes through here.
    fn start(&self, caller: Caller, mut body: ChatRequest) -> Result<(String, usage::Metered), ApiError> {
        if let Some(filter) = &self.chat_filter {
            filter(&caller, &mut body)?;
        }
        self.check_tokens(&caller, body.conversation.as_deref())?;
        let model = match &body.model {
            Some(name) => self.models.iter().find(|(known, _)| known == name),
            None => self.models.first(),
        };
        let Some((name, model)) = model else {
            return Err(ApiError::not_found(match &body.model {
                Some(name) => format!("this server has no model named {name}"),
                None => "this server has no models".to_owned(),
            }));
        };

        // Dropping the returned stream, which happens when the caller
        // disconnects, drops the model's stream and so cancels the provider
        // request. It also records the call's usage, however the call ended.
        let conversation = body.conversation.clone();
        let events = model.stream(forge_ai::Request {
            messages: body.messages,
            tools: body.tools,
            conversation: body.conversation,
            system: body.system,
            max_output_tokens: body.max_output_tokens,
            output_schema: body.output_schema,
        });
        Ok((name.clone(), usage::Metered::new(events, self.usage.clone(), caller.id, name.clone(), conversation)))
    }
}

/// Relays one model turn as server-sent events, one [`ChatFrame`] each.
async fn chat(
    State(shared): State<Arc<Shared>>,
    Extension(caller): Extension<Caller>,
    body: Result<Json<ChatRequest>, JsonRejection>,
) -> Response {
    let Json(body) = match body {
        Ok(body) => body,
        Err(rejection) => return error_response(&ApiError::new(rejection.status().as_u16(), rejection.body_text())),
    };
    let events = match shared.start(caller, body) {
        Ok((_, events)) => events,
        Err(error) => return error_response(&error),
    };
    let frames = events.map(|event| {
        let frame = match event {
            Ok(event) => ChatFrame::Event(event),
            Err(error) => ChatFrame::Error(format!("{error:#}")),
        };
        Ok::<_, Infallible>(sse_json(&frame))
    });
    Sse::new(frames).keep_alive(KeepAlive::default()).into_response()
}

/// Anthropic's Messages API. See [`compat`].
async fn anthropic_messages(
    State(shared): State<Arc<Shared>>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    body: Result<Json<serde_json::Value>, JsonRejection>,
) -> Response {
    let turn = async {
        let Json(body) = body.map_err(|rejection| ApiError::new(rejection.status().as_u16(), rejection.body_text()))?;
        let (mut request, stream) = compat::messages::parse(&body)?;
        request.conversation = compat::conversation(&headers);
        let (model, events) = shared.start(caller, request)?;
        if stream {
            let mut streamer = compat::messages::Streamer::new(model);
            return Ok(compat::relay(events, move |event| streamer.on(event)));
        }
        let (finish, usage) = compat::collect(events).await?;
        Ok(Json(compat::messages::response(&model, &finish, &usage)).into_response())
    };
    turn.await.unwrap_or_else(|error: ApiError| error_response(&error))
}

/// OpenAI's Responses API. See [`compat`].
async fn openai_responses(
    State(shared): State<Arc<Shared>>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    body: Result<Json<serde_json::Value>, JsonRejection>,
) -> Response {
    let turn = async {
        let Json(body) = body.map_err(|rejection| ApiError::new(rejection.status().as_u16(), rejection.body_text()))?;
        let (mut request, stream) = compat::responses::parse(&body)?;
        request.conversation = compat::conversation(&headers);
        let (model, events) = shared.start(caller, request)?;
        let echo = compat::responses::Echo::new(&model, &body);
        if stream {
            let mut streamer = compat::responses::Streamer::new(echo);
            return Ok(compat::relay(events, move |event| streamer.on(event)));
        }
        let (finish, usage) = compat::collect(events).await?;
        Ok(Json(compat::responses::response(&echo, &finish, &usage)).into_response())
    };
    turn.await.unwrap_or_else(|error: ApiError| error_response(&error))
}
