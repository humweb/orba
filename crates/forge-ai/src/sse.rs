//! Server-sent events: an incremental parser and the request driver shared by
//! the HTTP providers.

use std::ops::ControlFlow;

use anyhow::{Context as _, anyhow};
use futures::{StreamExt as _, channel::mpsc};

use crate::{ChatStream, runtime};

/// Splits a byte stream into SSE events, yielding each event's `data` payload.
///
/// Works on bytes so a multi-byte character split across network chunks is
/// only decoded once its line is complete.
#[derive(Default)]
pub(crate) struct SseParser {
    line: Vec<u8>,
    data: String,
}

impl SseParser {
    /// Feeds one network chunk, returning the data of every event it completes.
    pub(crate) fn feed(&mut self, chunk: &[u8]) -> Vec<String> {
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

/// What a provider extracted from one SSE event.
pub(crate) enum Step {
    /// Text to append to the reply.
    Delta(String),
    /// Nothing to show for this event.
    Skip,
    /// The reply is complete.
    Done,
}

/// Sends `request` on the shared runtime and turns its SSE response into a
/// [`ChatStream`], using `on_event` to interpret each event's data.
pub(crate) fn stream_sse(
    request: reqwest::RequestBuilder,
    mut on_event: impl FnMut(&str) -> anyhow::Result<Step> + Send + 'static,
) -> ChatStream {
    let (tx, rx) = mpsc::unbounded::<anyhow::Result<String>>();
    runtime().spawn(async move {
        let run = async {
            let response = request.send().await.context("request failed")?;
            let status = response.status();
            if !status.is_success() {
                let body = response.text().await.unwrap_or_default();
                return Err(anyhow!("{status}: {}", error_message(&body)));
            }
            let mut body = response.bytes_stream();
            let mut parser = SseParser::default();
            while let Some(chunk) = body.next().await {
                let chunk = chunk.context("connection lost mid-reply")?;
                for data in parser.feed(&chunk) {
                    match on_event(&data)? {
                        Step::Delta(text) => {
                            // The receiver was dropped: the reply was cancelled.
                            if tx.unbounded_send(Ok(text)).is_err() {
                                return Ok(ControlFlow::Break(()));
                            }
                        }
                        Step::Skip => {}
                        Step::Done => return Ok(ControlFlow::Break(())),
                    }
                }
            }
            Ok(ControlFlow::Continue(()))
        };
        // Returning from this task drops the response, which closes the connection.
        if let Err(error) = run.await {
            let _ = tx.unbounded_send(Err(error));
        }
    });
    rx.boxed()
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
