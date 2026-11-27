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

use std::fmt;
use std::future::Future;

use futures::channel::oneshot;
use futures::future::{Either, select};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

/// One call a server offers: a JSON request posted to `PATH`, answered with a
/// JSON response.
pub trait Endpoint: 'static {
    /// The route, starting with `/`.
    const PATH: &'static str;
    type Request: Serialize + DeserializeOwned + Send + 'static;
    type Response: Serialize + DeserializeOwned + Send + 'static;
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

    /// A failure that is the server's fault. The message is sent to the
    /// caller, so keep internal details out of it.
    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(500, message)
    }

    /// The JSON body this error is sent as: `{"error": {"message": ...}}`.
    pub fn to_body(&self) -> serde_json::Value {
        serde_json::json!({ "error": { "message": self.message } })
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
        let mut http = self.http.post(format!("{}{}", self.base_url, E::PATH)).json(&request);
        if let Some(token) = &self.token {
            http = http.bearer_auth(token);
        }
        let (mut tx, rx) = oneshot::channel();
        forge_ai::runtime().spawn(async move {
            let send = Box::pin(send::<E::Response>(http));
            // The receiver going away means the caller stopped waiting.
            if let Either::Left((result, _)) = select(send, tx.cancellation()).await {
                let _ = tx.send(result);
            }
        });
        async move { rx.await.unwrap_or_else(|_| Err(CallError::Transport("the request was dropped".into()))) }
    }
}

async fn send<T: DeserializeOwned>(http: reqwest::RequestBuilder) -> Result<T, CallError> {
    let transport = |error: reqwest::Error| CallError::Transport(error.to_string());
    let response = http.send().await.map_err(transport)?;
    let status = response.status();
    let body = response.bytes().await.map_err(transport)?;
    if !status.is_success() {
        let message = match serde_json::from_slice::<ErrorBody>(&body) {
            Ok(body) => body.error.message,
            Err(_) => String::from_utf8_lossy(&body).trim().to_owned(),
        };
        return Err(CallError::Api(ApiError::new(status.as_u16(), message)));
    }
    serde_json::from_slice(&body).map_err(|error| CallError::Transport(format!("unreadable response: {error}")))
}
