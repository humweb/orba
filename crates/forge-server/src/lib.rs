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
//! ```no_run
//! # async fn run() -> anyhow::Result<()> {
//! use forge_ai::Anthropic;
//! use forge_server::Server;
//!
//! Server::new()
//!     .model(Anthropic::from_env()?)
//!     .bearer_tokens([("alice", std::env::var("ALICE_TOKEN")?)])
//!     .serve("0.0.0.0:8787")
//!     .await
//! # }
//! ```

use std::convert::Infallible;
use std::future::Future;
use std::net::SocketAddr;
use std::sync::Arc;

use anyhow::Context as _;
use axum::extract::rejection::JsonRejection;
use axum::extract::{DefaultBodyLimit, Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::sse::{Event as SseEvent, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use forge_ai::{ChatFrame, ChatModel, ChatRequest};
use futures::StreamExt as _;
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

pub use forge_net::{ApiError, Endpoint};

/// Who is making a request, as decided by the server's authentication.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Caller {
    /// A stable name for the user or app, such as an account id.
    pub id: String,
}

type Auth = Arc<dyn Fn(&HeaderMap) -> Result<Caller, ApiError> + Send + Sync>;

struct Shared {
    models: Vec<(String, Arc<dyn ChatModel>)>,
    auth: Option<Auth>,
}

/// Builds a Forge backend. See the [crate docs](crate).
pub struct Server {
    api: Router,
    public: Router,
    models: Vec<(String, Arc<dyn ChatModel>)>,
    auth: Option<Auth>,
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
    /// the given `(caller id, token)` pairs.
    pub fn bearer_tokens<I, N, T>(self, tokens: I) -> Self
    where
        I: IntoIterator<Item = (N, T)>,
        N: Into<String>,
        T: Into<String>,
    {
        let tokens: Vec<(String, String)> =
            tokens.into_iter().map(|(id, token)| (id.into(), token.into())).filter(|(_, token)| !token.is_empty()).collect();
        self.auth(move |headers| {
            let sent = headers
                .get(header::AUTHORIZATION)
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.strip_prefix("Bearer "))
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

    /// Implements endpoint `E`. The handler receives who is calling and the
    /// decoded request.
    pub fn endpoint<E, F, Fut>(mut self, handler: F) -> Self
    where
        E: Endpoint,
        F: Fn(Caller, E::Request) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<E::Response, ApiError>> + Send + 'static,
    {
        let handler = Arc::new(handler);
        let route = post(move |Extension(caller): Extension<Caller>, body: Result<Json<E::Request>, JsonRejection>| {
            let handler = handler.clone();
            async move {
                let Json(request) = match body {
                    Ok(body) => body,
                    Err(rejection) => return error_response(&ApiError::new(rejection.status().as_u16(), rejection.body_text())),
                };
                match handler(caller, request).await {
                    Ok(response) => Json(response).into_response(),
                    Err(error) => error_response(&error),
                }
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

    /// The finished axum router, for mounting in a larger application.
    pub fn into_router(self) -> Router {
        let shared = Arc::new(Shared { models: self.models, auth: self.auth });
        let built_in = Router::new().route("/v1/chat", post(chat)).route("/v1/models", get(models)).with_state(shared.clone());
        self.api
            .merge(built_in)
            .layer(middleware::from_fn_with_state(shared, authenticate))
            .merge(self.public)
            .route("/health", get(|| async { "ok" }))
            .layer(DefaultBodyLimit::max(self.max_body_bytes))
    }

    /// Listens on `address` and serves until the task is cancelled. Call this
    /// from a Tokio runtime, typically `#[tokio::main]`.
    pub async fn serve(self, address: &str) -> anyhow::Result<()> {
        let listener = TcpListener::bind(address).await.with_context(|| format!("cannot listen on {address}"))?;
        axum::serve(listener, self.into_router()).await.context("server stopped")
    }

    /// Starts serving in the background on Forge's shared runtime and returns
    /// once the port is open. Useful for tests and for apps that embed their
    /// own local server; use port 0 to let the system pick a free port.
    pub fn spawn(self, address: &str) -> anyhow::Result<ServerHandle> {
        let runtime = forge_ai::runtime();
        let address = address.to_owned();
        let router = self.into_router();
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let task = runtime.spawn(async move {
            let listener = match TcpListener::bind(&address).await.with_context(|| format!("cannot listen on {address}")) {
                Ok(listener) => listener,
                Err(error) => {
                    let _ = ready_tx.send(Err(error));
                    return;
                }
            };
            let _ = ready_tx.send(listener.local_addr().context("no local address"));
            let _ = axum::serve(listener, router).await;
        });
        let address = ready_rx.recv().context("server task ended before it started")??;
        Ok(ServerHandle { address, task })
    }
}

/// A server started with [`Server::spawn`]. Dropping it stops the server.
pub struct ServerHandle {
    address: SocketAddr,
    task: JoinHandle<()>,
}

impl ServerHandle {
    pub fn address(&self) -> SocketAddr {
        self.address
    }

    /// The base URL to give `RemoteModel::new` or `Client::new`.
    pub fn url(&self) -> String {
        format!("http://{}", self.address)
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

async fn authenticate(State(shared): State<Arc<Shared>>, mut request: Request, next: Next) -> Response {
    let Some(auth) = &shared.auth else {
        return error_response(&ApiError::unauthorized("this server has no authentication configured"));
    };
    match auth(request.headers()) {
        Ok(caller) => {
            request.extensions_mut().insert(caller);
            next.run(request).await
        }
        Err(error) => error_response(&error),
    }
}

async fn models(State(shared): State<Arc<Shared>>) -> Json<serde_json::Value> {
    let names: Vec<&str> = shared.models.iter().map(|(name, _)| name.as_str()).collect();
    Json(serde_json::json!({ "models": names }))
}

/// Relays one model turn as server-sent events, one [`ChatFrame`] each.
async fn chat(State(shared): State<Arc<Shared>>, body: Result<Json<ChatRequest>, JsonRejection>) -> Response {
    let Json(body) = match body {
        Ok(body) => body,
        Err(rejection) => return error_response(&ApiError::new(rejection.status().as_u16(), rejection.body_text())),
    };
    let model = match &body.model {
        Some(name) => shared.models.iter().find(|(known, _)| known == name),
        None => shared.models.first(),
    };
    let Some((_, model)) = model else {
        return error_response(&ApiError::not_found(match &body.model {
            Some(name) => format!("this server has no model named {name}"),
            None => "this server has no models".to_owned(),
        }));
    };

    // Dropping this stream, which happens when the app disconnects, drops the
    // model's stream and so cancels the provider request.
    let events = model.stream(forge_ai::Request { messages: body.messages, tools: body.tools });
    let frames = events.map(|event| {
        let frame = match event {
            Ok(event) => ChatFrame::Event(event),
            Err(error) => ChatFrame::Error(format!("{error:#}")),
        };
        let data = serde_json::to_string(&frame).unwrap_or_else(|_| r#"{"type":"error","value":"unserializable event"}"#.into());
        Ok::<_, Infallible>(SseEvent::default().data(data))
    });
    Sse::new(frames).keep_alive(KeepAlive::default()).into_response()
}
