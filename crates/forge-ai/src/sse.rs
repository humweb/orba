//! Server-sent events: an incremental parser and the request driver shared by
//! the HTTP providers.

use anyhow::{Context as _, anyhow, bail};
use futures::channel::{mpsc, oneshot};
use futures::future::{Either, select};
use futures::StreamExt as _;

use crate::http::{Retry, retry_after};
use crate::{Event, EventStream, runtime};

/// Splits a byte stream into SSE events, yielding each event's `data` payload.
///
/// Works on bytes so a multi-byte character split across network chunks is
/// only decoded once its line is complete.
#[derive(Default)]
pub struct SseParser {
    line: Vec<u8>,
    data: String,
}

impl SseParser {
    /// Feeds one network chunk, returning the data of every event it completes.
    pub fn feed(&mut self, chunk: &[u8]) -> Vec<String> {
        let mut events = Vec::new();
        for &byte in chunk {
            if byte != b'\n' {
                self.line.push(byte);
                continue;
            }
            let line = std::mem::take(&mut self.line);
            let line = String::from_utf8_lossy(&line);
            let line = line.strip_suffix('\r').unwrap_or(&line);
            if line.is_empty() {
                // A blank line ends the event.
                if !self.data.is_empty() {
                    events.push(std::mem::take(&mut self.data));
                }
            } else if let Some(value) = line.strip_prefix("data:") {
                if !self.data.is_empty() {
                    self.data.push('\n');
                }
                self.data.push_str(value.strip_prefix(' ').unwrap_or(value));
            }
            // `event:`, `id:`, `retry:` and comment lines carry nothing we need:
            // every provider repeats the event type inside the JSON payload.
        }
        events
    }
}

/// Sends `request` on the shared runtime and turns its SSE response into an
/// [`EventStream`], using `on_event` to interpret each event's data. When the
/// server closes the connection `on_event` is called once more with `None`,
/// its last chance to finish the turn. The stream ends after the first
/// [`Event::Finished`].
///
/// A request that fails before any of the reply has arrived is tried again
/// as `retry` allows. Once a reply has started it is never retried, since
/// the caller has already seen part of it.
pub(crate) fn stream_sse(
    request: reqwest::RequestBuilder,
    retry: Retry,
    mut on_event: impl FnMut(Option<&str>) -> anyhow::Result<Vec<Event>> + Send + 'static,
) -> EventStream {
    let (tx, rx) = mpsc::unbounded::<anyhow::Result<Event>>();
    // Held by the returned stream. Dropping the stream completes `cancelled`,
    // which stops the request even while the provider is sending nothing.
    let (cancel, cancelled) = oneshot::channel::<()>();
    let error_tx = tx.clone();
    runtime().spawn(async move {
        let run = async move {
            let mut attempt = 0;
            let response = loop {
                // A request whose body cannot be copied gets a single attempt.
                let (this_try, more) = match request.try_clone() {
                    Some(copy) => (copy, true),
                    None => break request.send().await.context("request failed")?,
                };
                let wait = match this_try.send().await {
                    Ok(response) if response.status().is_success() => break response,
                    Ok(response) => {
                        let status = response.status();
                        let wait = more.then(|| retry.after_status(attempt, status, retry_after(&response))).flatten();
                        match wait {
                            Some(wait) => wait,
                            None => {
                                let body = response.text().await.unwrap_or_default();
                                // 529 is Anthropic's own code, which has no standard name.
                                let name = status.canonical_reason().unwrap_or(if status.as_u16() == 529 { "Overloaded" } else { "Error" });
                                return Err(anyhow!("{} {name}: {}", status.as_u16(), error_message(&body)));
                            }
                        }
                    }
                    Err(error) => match retry.after_failure(attempt) {
                        Some(wait) => wait,
                        None => return Err(error).context("request failed"),
                    },
                };
                tokio::time::sleep(wait).await;
                attempt += 1;
            };
            let mut body = response.bytes_stream();
            let mut parser = SseParser::default();
            while let Some(chunk) = body.next().await {
                let chunk = chunk.context("connection lost mid-reply")?;
                for data in parser.feed(&chunk) {
                    for event in on_event(Some(&data))? {
                        let finished = matches!(event, Event::Finished(_));
                        // A failed send means the receiver was dropped: the
                        // reply was cancelled.
                        if tx.unbounded_send(Ok(event)).is_err() || finished {
                            return Ok(());
                        }
                    }
                }
            }
            for event in on_event(None)? {
                let finished = matches!(event, Event::Finished(_));
                if tx.unbounded_send(Ok(event)).is_err() || finished {
                    return Ok(());
                }
            }
            bail!("the connection closed before the reply finished")
        };
        // Leaving this task drops the response, which closes the connection.
        if let Either::Left((Err(error), _)) = select(Box::pin(run), cancelled).await {
            let _ = error_tx.unbounded_send(Err(error));
        }
    });
    rx.inspect(move |_| {
        let _ = &cancel;
    })
    .boxed()
}

/// Pulls the human-readable message out of a JSON error body, falling back to the raw text.
fn error_message(body: &str) -> String {
    serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|json| json["error"]["message"].as_str().map(str::to_owned))
        .unwrap_or_else(|| body.trim().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_events_split_across_chunks() {
        let mut parser = SseParser::default();
        assert!(parser.feed(b"event: a\ndata: {\"x\"").is_empty());
        assert_eq!(parser.feed(b":1}\n\ndata: two\r\n\r\n"), vec!["{\"x\":1}", "two"]);
    }

    #[test]
    fn keeps_multibyte_characters_split_across_chunks() {
        let bytes = "data: caf\u{e9} \u{1F980}\n\n".as_bytes();
        let mut parser = SseParser::default();
        let mut events = Vec::new();
        for byte in bytes {
            events.extend(parser.feed(&[*byte]));
        }
        assert_eq!(events, vec!["caf\u{e9} \u{1F980}"]);
    }

    #[test]
    fn joins_multiline_data_and_ignores_comments() {
        let mut parser = SseParser::default();
        assert_eq!(parser.feed(b": ping\n\ndata: a\ndata: b\n\n"), vec!["a\nb"]);
    }
}
