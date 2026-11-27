//! Forge Net: typed calls between a desktop app and its server.
//!
//! Describe each call once as an [`Endpoint`] in a crate both sides depend
//! on. The server implements it with `forge_server::Server::endpoint`, and
//! the app calls it with [`Client::call`]; the compiler keeps the two in step.
//!
//! ```
//! use forge_net::Endpoint;
//! use serde::{Deserialize, Serialize};
//!
//! #[derive(Serialize, Deserialize)]
//! pub struct NewNote { pub text: String }
//!
//! #[derive(Serialize, Deserialize)]
//! pub struct Note { pub id: u64, pub text: String }
//!
//! pub struct CreateNote;
//!
//! impl Endpoint for CreateNote {
//!     const PATH: &'static str = "/notes/create";
//!     type Request = NewNote;
//!     type Response = Note;
//! }
//! ```

pub mod usage;

use std::fmt;
use std::future::Future;

use forge_ai::SseParser;
use futures::StreamExt as _;
use futures::channel::{mpsc, oneshot};
use futures::future::{Either, select};
use futures::stream::BoxStream;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

/// The HTTP method an [`Endpoint`] uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    Get,
    Post,
    Put,
    Patch,
    Delete,
}

impl Method {
    /// Whether the request travels in the URL's query string instead of a
    /// JSON body. True for `Get` and `Delete`.
    pub fn sends_query(self) -> bool {
        matches!(self, Method::Get | Method::Delete)
    }
}

/// One call a server offers, answered with a JSON response.
///
/// With `Post`, `Put` and `Patch` the request is sent as a JSON body. With
/// `Get` and `Delete` it is sent in the query string, so it must be a flat
/// struct of simple values (strings, numbers, booleans and options of them).
pub trait Endpoint: 'static {
    /// The route, starting with `/`.
    const PATH: &'static str;
    const METHOD: Method = Method::Post;
    type Request: Serialize + DeserializeOwned + Send + 'static;
    type Response: Serialize + DeserializeOwned + Send + 'static;
}

/// A call answered with a stream of items instead of one response, such as
/// progress updates or rows as they are found. The request is posted as JSON
/// and the items arrive as server-sent events.
pub trait StreamEndpoint: 'static {
    /// The route, starting with `/`.
    const PATH: &'static str;
    type Request: Serialize + DeserializeOwned + Send + 'static;
    type Item: Serialize + DeserializeOwned + Send + 'static;
}

/// One server-sent event of a [`StreamEndpoint`] response.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum StreamFrame<T> {
    Item(T),
    /// The stream failed; nothing follows.
    Error { status: u16, message: String },
    /// The stream ended normally. Without this, a dropped connection would
    /// look like the end of the data.
    Done,
}

/// A failure an endpoint reports to its caller, carried as an HTTP status and
/// a message meant for the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApiError {
    pub status: u16,
    pub message: String,
}

impl ApiError {
    pub fn new(status: u16, message: impl Into<String>) -> Self {
        Self { status, message: message.into() }
    }

    pub fn bad_request(message: impl Into<String>) -> Self {
        Self::new(400, message)
    }

    pub fn unauthorized(message: impl Into<String>) -> Self {
        Self::new(401, message)
    }

    pub fn forbidden(message: impl Into<String>) -> Self {
        Self::new(403, message)
    }

    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new(404, message)
    }

    /// The caller has used up a limit and should try again later.
    pub fn too_many_requests(message: impl Into<String>) -> Self {
        Self::new(429, message)
    }

    /// A failure that is the server's fault. The message is sent to the
    /// caller, so keep internal details out of it.
    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(500, message)
    }

    /// The JSON body this error is sent as:
    /// `{"type": "error", "error": {"type": ..., "message": ...}}`. Clients
    /// of Forge, Anthropic and OpenAI servers all find the message there.
    pub fn to_body(&self) -> serde_json::Value {
        let kind = match self.status {
            400 | 422 => "invalid_request_error",
            401 => "authentication_error",
            403 => "permission_error",
            404 => "not_found_error",
            413 => "request_too_large",
            429 => "rate_limit_error",
            _ => "api_error",
        };
        serde_json::json!({ "type": "error", "error": { "type": kind, "message": self.message, "code": null, "param": null } })
    }
}

impl fmt::Display for ApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ({})", self.message, self.status)
    }
}

impl std::error::Error for ApiError {}

/// Why a [`Client::call`] failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CallError {
    /// The server answered with an error.
    Api(ApiError),
    /// The server could not be reached, or its answer could not be read.
    Transport(String),
}

impl fmt::Display for CallError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CallError::Api(error) => error.fmt(f),
            CallError::Transport(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for CallError {}

#[derive(Deserialize)]
struct ErrorBody {
    error: ErrorDetail,
}

#[derive(Deserialize)]
struct ErrorDetail {
    message: String,
}

/// Calls a server's [`Endpoint`]s.
#[derive(Clone)]
pub struct Client {
    http: reqwest::Client,
    base_url: String,
    token: Option<String>,
}

impl Client {
    /// `base_url` is the server's address, such as `https://api.example.com`.
    pub fn new(base_url: impl Into<String>) -> Self {
        Self {
            http: reqwest::Client::new(),
            base_url: base_url.into().trim_end_matches('/').to_owned(),
            token: None,
        }
    }

    /// Uses your own HTTP client, for example one that trusts a private
    /// certificate authority.
    pub fn http_client(mut self, client: reqwest::Client) -> Self {
        self.http = client;
        self
    }

    /// The bearer token sent with every call.
    pub fn token(mut self, token: impl Into<String>) -> Self {
        self.token = Some(token.into());
        self
    }

    /// Calls endpoint `E`.
    ///
    /// The returned future can be awaited on any executor, including a UI
    /// thread: the request itself runs on [`forge_ai::runtime`]. Dropping the
    /// future cancels the request.
    pub fn call<E: Endpoint>(
        &self,
        request: E::Request,
    ) -> impl Future<Output = Result<E::Response, CallError>> + Send + 'static {
        let url = format!("{}{}", self.base_url, E::PATH);
        let http = if E::METHOD.sends_query() {
            // Encoded here so a request type that cannot go in a query string
            // is reported instead of being sent half-formed.
            serde_urlencoded::to_string(&request)
                .map(|query| {
                    let url = if query.is_empty() { url } else { format!("{url}?{query}") };
                    if E::METHOD == Method::Get { self.http.get(url) } else { self.http.delete(url) }
                })
                .map_err(|error| CallError::Transport(format!("this request cannot be sent in a query string: {error}")))
        } else {
            let http = match E::METHOD {
                Method::Put => self.http.put(url),
                Method::Patch => self.http.patch(url),
                _ => self.http.post(url),
            };
            Ok(http.json(&request))
        };
        let http = http.map(|http| self.authorize(http));
        let (mut tx, rx) = oneshot::channel();
        forge_ai::runtime().spawn(async move {
            let send = Box::pin(async move { send::<E::Response>(http?).await });
            // The receiver going away means the caller stopped waiting.
            if let Either::Left((result, _)) = select(send, tx.cancellation()).await {
                let _ = tx.send(result);
            }
        });
        async move { rx.await.unwrap_or_else(|_| Err(CallError::Transport("the request was dropped".into()))) }
    }

    /// Calls stream endpoint `E`, yielding its items as they arrive.
    ///
    /// The stream ends after the server's last item, or with an `Err` if the
    /// server reports a failure or the connection is lost first. Like
    /// [`call`](Self::call) it can be polled on any executor, and dropping it
    /// cancels the request.
    pub fn stream<E: StreamEndpoint>(&self, request: E::Request) -> BoxStream<'static, Result<E::Item, CallError>> {
        let http = self.authorize(self.http.post(format!("{}{}", self.base_url, E::PATH)).json(&request));
        let (tx, rx) = mpsc::unbounded();
        let (cancel, cancelled) = oneshot::channel::<()>();
        let error_tx = tx.clone();
        forge_ai::runtime().spawn(async move {
            let run = Box::pin(receive::<E::Item>(http, tx));
            if let Either::Left((Err(error), _)) = select(run, cancelled).await {
                let _ = error_tx.unbounded_send(Err(error));
            }
        });
        rx.inspect(move |_| {
            let _ = &cancel;
        })
        .boxed()
    }

    fn authorize(&self, http: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        match &self.token {
            Some(token) => http.bearer_auth(token),
            None => http,
        }
    }
}

fn transport(error: reqwest::Error) -> CallError {
    CallError::Transport(error.to_string())
}

/// Turns an error response's body into the error it describes.
fn api_error(status: u16, body: &[u8]) -> CallError {
    let message = match serde_json::from_slice::<ErrorBody>(body) {
        Ok(body) => body.error.message,
        Err(_) => String::from_utf8_lossy(body).trim().to_owned(),
    };
    CallError::Api(ApiError::new(status, message))
}

async fn receive<T: DeserializeOwned>(
    http: reqwest::RequestBuilder,
    tx: mpsc::UnboundedSender<Result<T, CallError>>,
) -> Result<(), CallError> {
    let response = http.send().await.map_err(transport)?;
    let status = response.status();
    if !status.is_success() {
        return Err(api_error(status.as_u16(), &response.bytes().await.map_err(transport)?));
    }
    let mut body = response.bytes_stream();
    let mut parser = SseParser::default();
    while let Some(chunk) = body.next().await {
        for data in parser.feed(&chunk.map_err(transport)?) {
            let frame = serde_json::from_str::<StreamFrame<T>>(&data)
                .map_err(|error| CallError::Transport(format!("unreadable item: {error}")))?;
            match frame {
                StreamFrame::Item(item) => {
                    // A failed send means the caller dropped the stream.
                    if tx.unbounded_send(Ok(item)).is_err() {
                        return Ok(());
                    }
                }
                StreamFrame::Error { status, message } => return Err(CallError::Api(ApiError::new(status, message))),
                StreamFrame::Done => return Ok(()),
            }
        }
    }
    Err(CallError::Transport("the connection closed before the stream finished".into()))
}

async fn send<T: DeserializeOwned>(http: reqwest::RequestBuilder) -> Result<T, CallError> {
    let response = http.send().await.map_err(transport)?;
    let status = response.status();
    let body = response.bytes().await.map_err(transport)?;
    if !status.is_success() {
        return Err(api_error(status.as_u16(), &body));
    }
    serde_json::from_slice(&body).map_err(|error| CallError::Transport(format!("unreadable response: {error}")))
}
