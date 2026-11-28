//! HTTP settings shared by the providers: timeouts and retries.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use reqwest::StatusCode;

/// How long to wait for a connection before giving up.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// How long a reply may go silent before it counts as stalled. Providers
/// send keep-alives while a model thinks, so real replies stay well inside this.
const IDLE_TIMEOUT: Duration = Duration::from_secs(300);

/// An HTTP client that gives up on a connection that cannot be made or a
/// reply that has stopped arriving, instead of waiting forever.
pub(crate) fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        // Applies to each read, so a long reply is fine as long as it keeps coming.
        .read_timeout(IDLE_TIMEOUT)
        .build()
        .unwrap_or_default()
}

/// When a request that failed before producing anything is tried again.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Retry {
    /// How many more attempts follow the first.
    pub(crate) max_retries: u32,
    /// The first wait; each later one doubles.
    pub(crate) base: Duration,
    /// The longest single wait. A server asking for more gets no retry: the
    /// user is better served by the error than by a silent long pause.
    pub(crate) max_wait: Duration,
    /// Whether "too many requests" is retried when the server gives no
    /// retry time. An Orba server answers that way for a used-up quota,
    /// which no amount of waiting fixes.
    pub(crate) rate_limits_without_hint: bool,
}

impl Default for Retry {
    fn default() -> Self {
        Self { max_retries: 2, base: Duration::from_millis(500), max_wait: Duration::from_secs(30), rate_limits_without_hint: true }
    }
}

impl Retry {
    /// How long to wait before attempt `attempt + 1` after a response with
    /// this status, or `None` if it should not be retried.
    pub(crate) fn after_status(&self, attempt: u32, status: StatusCode, retry_after: Option<Duration>) -> Option<Duration> {
        if attempt >= self.max_retries {
            return None;
        }
        let transient = match status.as_u16() {
            429 => retry_after.is_some() || self.rate_limits_without_hint,
            // Timeouts, server faults, bad gateways and "overloaded".
            408 | 500 | 502 | 503 | 504 | 529 => true,
            _ => false,
        };
        if !transient {
            return None;
        }
        match retry_after {
            Some(wait) if wait > self.max_wait => None,
            Some(wait) => Some(wait),
            None => Some(self.backoff(attempt)),
        }
    }

    /// How long to wait after a request that never got a response.
    pub(crate) fn after_failure(&self, attempt: u32) -> Option<Duration> {
        (attempt < self.max_retries).then(|| self.backoff(attempt))
    }

    fn backoff(&self, attempt: u32) -> Duration {
        let wait = self.base.saturating_mul(2u32.saturating_pow(attempt)).min(self.max_wait);
        // Up to a quarter extra, so clients that failed together do not all
        // come back at the same instant.
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|now| now.subsec_nanos()).unwrap_or(0);
        wait + wait.mul_f64(f64::from(nanos % 1000) / 4000.0)
    }
}

/// Reads a `retry-after` header given in seconds.
pub(crate) fn retry_after(response: &reqwest::Response) -> Option<Duration> {
    let seconds: f64 = response.headers().get("retry-after")?.to_str().ok()?.trim().parse().ok()?;
    (seconds.is_finite() && seconds >= 0.0).then(|| Duration::from_secs_f64(seconds))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(code: u16) -> StatusCode {
        StatusCode::from_u16(code).unwrap()
    }

    #[test]
    fn only_transient_failures_are_retried_and_only_so_many_times() {
        let retry = Retry::default();
        for code in [408, 429, 500, 502, 503, 504, 529] {
            assert!(retry.after_status(0, status(code), None).is_some(), "{code}");
        }
        for code in [400, 401, 403, 404, 413, 422] {
            assert!(retry.after_status(0, status(code), None).is_none(), "{code}");
        }
        assert!(retry.after_status(1, status(529), None).is_some());
        assert!(retry.after_status(2, status(529), None).is_none());
        assert!(retry.after_failure(1).is_some() && retry.after_failure(2).is_none());
    }

    #[test]
    fn waits_grow_and_follow_the_servers_hint_within_reason() {
        let retry = Retry::default();
        let first = retry.after_status(0, status(500), None).unwrap();
        let second = retry.after_status(1, status(500), None).unwrap();
        assert!(first >= Duration::from_millis(500) && first < Duration::from_millis(700), "{first:?}");
        assert!(second >= Duration::from_secs(1) && second < Duration::from_millis(1300), "{second:?}");

        let hinted = retry.after_status(0, status(429), Some(Duration::from_secs(7)));
        assert_eq!(hinted, Some(Duration::from_secs(7)));
        // Asked to wait longer than is reasonable: report the error instead.
        assert_eq!(retry.after_status(0, status(429), Some(Duration::from_secs(120))), None);
    }

    #[test]
    fn a_quota_refusal_with_no_retry_time_is_not_retried_when_told_so() {
        let retry = Retry { rate_limits_without_hint: false, ..Retry::default() };
        assert_eq!(retry.after_status(0, status(429), None), None);
        assert!(retry.after_status(0, status(429), Some(Duration::from_secs(1))).is_some());
        assert!(retry.after_status(0, status(503), None).is_some());
    }
}

/// Sends `request`, trying again as `retry` allows when it fails before
/// answering. Returns the first successful response, or an error carrying
/// the status and the provider's own message.
pub(crate) async fn send(request: reqwest::RequestBuilder, retry: Retry) -> anyhow::Result<reqwest::Response> {
    use anyhow::{Context as _, anyhow};

    let mut attempt = 0;
    loop {
        // A request whose body cannot be copied gets a single attempt.
        let Some(this_try) = request.try_clone() else {
            return check(request.send().await.context("request failed")?).await;
        };
        let wait = match this_try.send().await {
            Ok(response) if response.status().is_success() => return Ok(response),
            Ok(response) => match retry.after_status(attempt, response.status(), retry_after(&response)) {
                Some(wait) => wait,
                None => return check(response).await,
            },
            Err(error) => match retry.after_failure(attempt) {
                Some(wait) => wait,
                None => return Err(anyhow!(error)).context("request failed"),
            },
        };
        tokio::time::sleep(wait).await;
        attempt += 1;
    }
}

/// Turns an unsuccessful response into an error.
async fn check(response: reqwest::Response) -> anyhow::Result<reqwest::Response> {
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    let body = response.text().await.unwrap_or_default();
    // 529 is Anthropic's own code, which has no standard name.
    let name = status.canonical_reason().unwrap_or(if status.as_u16() == 529 { "Overloaded" } else { "Error" });
    Err(anyhow::anyhow!("{} {name}: {}", status.as_u16(), error_message(&body)))
}

/// Pulls the human-readable message out of a JSON error body, falling back to the raw text.
fn error_message(body: &str) -> String {
    serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|json| json["error"]["message"].as_str().map(str::to_owned))
        .unwrap_or_else(|| body.trim().to_owned())
}
