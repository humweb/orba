use std::sync::Arc;

use futures::StreamExt as _;
use gpui_kit::component::bubble::{Bubble, BubbleContent};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::message::{Message, MessageAlignment, MessageContent};
use gpui_kit::component::message_scroller::{MessageScroller, MessageScrollerState};
use gpui_kit::component::text::{TextView, TextViewState};
use gpui_kit::component::{ActiveTheme as _, StyledExt as _};
use gpui_kit::*;

use super::{ChatMessage, ChatModel, Role};
use crate::Registry;

struct Row {
    role: Role,
    text: Entity<TextViewState>,
    /// Source text, kept so the conversation can be sent back to the model.
    content: String,
}

/// A complete chat view: virtualized history, streaming replies and a composer.
pub struct ChatShell {
    model: Option<Arc<dyn ChatModel>>,
    rows: Vec<Row>,
    scroller: Entity<MessageScrollerState>,
    input: Entity<InputState>,
    /// The in-flight reply. Dropping it cancels the stream.
    reply: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl ChatShell {
    /// Creates a shell using the first model registered by a plugin.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let model = cx.try_global::<Registry>().and_then(|r| r.models().first().cloned());
        Self::build(model, window, cx)
    }

    /// Creates a shell bound to a specific model.
    pub fn with_model(
        model: Arc<dyn ChatModel>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::build(Some(model), window, cx)
    }

    fn build(
        model: Option<Arc<dyn ChatModel>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Message…"));
        let scroller = cx.new(|cx| MessageScrollerState::new(0, cx));
        let subscription =
            cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.send(window, cx);
                }
            });
        input.update(cx, |input, cx| input.focus(window, cx));
        Self {
            model,
            rows: Vec::new(),
            scroller,
            input,
            reply: None,
            _subscriptions: vec![subscription],
        }
    }

    pub fn is_streaming(&self) -> bool {
        self.reply.is_some()
    }

    /// Stops the in-flight reply, keeping what has streamed so far.
    pub fn stop(&mut self, cx: &mut Context<Self>) {
        self.reply = None;
        cx.notify();
    }

    fn push_row(&mut self, role: Role, content: &str, cx: &mut Context<Self>) {
        let text = cx.new(|cx| TextViewState::markdown(content, cx));
        self.rows.push(Row { role, text, content: content.to_string() });
        self.scroller.update(cx, |scroller, cx| {
            scroller.append(1, cx);
            scroller.scroll_to_end(cx);
        });
    }

    fn append_to_reply(&mut self, delta: &str, cx: &mut Context<Self>) {
        if let Some(row) = self.rows.last_mut() {
            row.content.push_str(delta);
            row.text.update(cx, |text, cx| text.push_str(delta, cx));
        }
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_streaming() {
            return;
        }
        let prompt = self.input.read(cx).value().trim().to_string();
        if prompt.is_empty() {
            return;
        }
        self.input.update(cx, |input, cx| input.set_value("", window, cx));
        self.push_row(Role::User, &prompt, cx);

        let Some(model) = self.model.clone() else {
            self.push_row(Role::Assistant, "*No chat model is registered.*", cx);
            return;
        };
        let history = self
            .rows
            .iter()
            .map(|row| ChatMessage { role: row.role, content: row.content.clone() })
            .collect();
        self.push_row(Role::Assistant, "", cx);

        let mut stream = model.stream(history);
        self.reply = Some(cx.spawn(async move |this, cx| {
            while let Some(item) = stream.next().await {
                let delta = match item {
                    Ok(delta) => delta,
                    Err(error) => format!("\n\n**Error:** {error}"),
                };
                if this.update(cx, |this, cx| this.append_to_reply(&delta, cx)).is_err() {
                    return;
                }
            }
            let _ = this.update(cx, |this, cx| {
                this.reply = None;
                cx.notify();
            });
        }));
        cx.notify();
    }
}

impl Render for ChatShell {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rows: Vec<(Role, Entity<TextViewState>)> =
            self.rows.iter().map(|row| (row.role, row.text.clone())).collect();
        let streaming = self.is_streaming();

        let history = MessageScroller::new("forge-chat", self.scroller.clone(), move |ix, _, _| {
            let (role, text) = &rows[ix];
            let body = TextView::new(text).selectable(true);
            match role {
                Role::User => Message::new().alignment(MessageAlignment::End).content(
                    MessageContent::new().bubble(Bubble::new().content(BubbleContent::new().child(body))),
                ),
                Role::Assistant => Message::new().content(MessageContent::new().child(body)),
            }
        })
        .flex_1()
        .min_h_0();

        let action = if streaming {
            Button::new("forge-chat-stop")
                .label("Stop")
                .on_click(cx.listener(|this, _, _, cx| this.stop(cx)))
        } else {
            Button::new("forge-chat-send")
                .primary()
                .label("Send")
                .on_click(cx.listener(|this, _, window, cx| this.send(window, cx)))
        };

        div()
            .v_flex()
            .size_full()
            .bg(cx.theme().background)
            .child(history)
            .child(
                div()
                    .h_flex()
                    .gap_2()
                    .p_3()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(div().flex_1().child(Input::new(&self.input).disabled(streaming)))
                    .child(action),
            )
    }
}
