use std::{thread, time::Duration};

use futures::{StreamExt as _, channel::mpsc};

use crate::{ChatMessage, ChatModel, ChatStream};

/// An offline model that streams a canned markdown reply. For demos and tests.
pub struct MockModel {
    /// Delay between deltas.
    pub delay: Duration,
}

impl Default for MockModel {
    fn default() -> Self {
        Self { delay: Duration::from_millis(15) }
    }
}

impl ChatModel for MockModel {
    fn name(&self) -> String {
        "mock".into()
    }

    fn stream(&self, messages: Vec<ChatMessage>) -> ChatStream {
        let prompt = messages.last().map(|m| m.content.clone()).unwrap_or_default();
        let reply = format!(
            "You said: **{prompt}**\n\nThis reply comes from `MockModel`, so no network is involved.\n\n\
             ```rust\nfn main() {{\n    println!(\"hello from forge\");\n}}\n```\n\n\
             - Streaming goes through the same `ChatModel` trait real providers use.\n\
             - Swap the model by registering a different one in a plugin.\n"
        );
        let delay = self.delay;
        let (tx, rx) = mpsc::unbounded();
        thread::spawn(move || {
            let chars: Vec<char> = reply.chars().collect();
            for piece in chars.chunks(4) {
                // A send error means the receiver was dropped: the reply was cancelled.
                if tx.unbounded_send(Ok(piece.iter().collect::<String>())).is_err() {
                    return;
                }
                thread::sleep(delay);
            }
        });
        rx.boxed()
    }
}
