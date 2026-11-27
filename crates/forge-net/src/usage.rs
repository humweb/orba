//! What a Forge server reports about a caller's own model usage, through the
//! built-in [`GetUsage`] endpoint.

use forge_ai::Usage;
use serde::{Deserialize, Serialize};

use crate::{Endpoint, Method};

/// Usage added up over some number of model calls.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageTotal {
    /// How many model calls this covers. An agent run makes one per turn.
    pub calls: u64,
    pub tokens: Usage,
}

impl UsageTotal {
    pub fn add(&mut self, usage: &Usage) {
        self.calls += 1;
        self.tokens.add(usage);
    }
}

/// One model call.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CallUsage {
    pub model: String,
    /// The chat it belonged to, if the app said.
    pub conversation: Option<String>,
    pub tokens: Usage,
    /// When the call ended, in seconds since the Unix epoch.
    pub at: u64,
    /// False if the reply was stopped or failed before it finished. Its
    /// tokens are then the last count the provider had reported.
    pub completed: bool,
}

/// One chat's usage.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConversationUsage {
    pub conversation: String,
    pub total: UsageTotal,
    /// When its latest call ended, in seconds since the Unix epoch.
    pub last_used: u64,
}

/// Which usage to report. Everything is optional.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageQuery {
    /// Only count calls that ended at or after this time, in seconds since
    /// the Unix epoch.
    pub since: Option<u64>,
    /// Only count calls belonging to this chat.
    pub conversation: Option<String>,
    /// How many of the most recent calls to list, 50 unless set.
    pub recent: Option<u32>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageReport {
    pub total: UsageTotal,
    /// Per chat, most recently used first. Calls that named no chat are
    /// in `total` but not here.
    pub conversations: Vec<ConversationUsage>,
    /// The latest calls, newest first.
    pub recent_calls: Vec<CallUsage>,
}

/// One caller's usage, as an operator sees it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CallerUsage {
    pub caller: String,
    pub total: UsageTotal,
}

/// Which usage an operator wants.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AllUsageQuery {
    /// Only count calls that ended at or after this time, in seconds since
    /// the Unix epoch.
    pub since: Option<u64>,
}

/// `GET /v1/admin/usage`: every caller's usage, heaviest first. Only
/// callers the server names as operators may call it.
pub struct GetAllUsage;

impl Endpoint for GetAllUsage {
    const PATH: &'static str = "/v1/admin/usage";
    const METHOD: Method = Method::Get;
    type Request = AllUsageQuery;
    type Response = Vec<CallerUsage>;
}

/// `GET /v1/usage`: the caller's own usage on this server.
pub struct GetUsage;

impl Endpoint for GetUsage {
    const PATH: &'static str = "/v1/usage";
    const METHOD: Method = Method::Get;
    type Request = UsageQuery;
    type Response = UsageReport;
}
