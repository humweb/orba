use std::sync::Arc;

use futures::StreamExt as _;
use gpui_kit::component::bubble::{Bubble, BubbleContent};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::message::{Message, MessageAlignment, MessageContent};
use gpui_kit::component::message_scroller::{MessageScroller, MessageScrollerState};
use gpui_kit::component::text::{TextView, TextViewState};
use gpui_kit::component::{ActiveTheme as _, StyledExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use forge_data::ChatStore;

use super::{ChatMessage, ChatModel, Role};
use crate::Registry;

/// The app-wide chat history store, set by [`crate::Forge::chat_history`].
pub struct ChatHistory(pub ChatStore);

impl Global for ChatHistory {}

fn role_name(role: Role) -> &'static str {
    match role {
        Role::User => "user",
        Role::Assistant => "assistant",
    }
}

/// Longest conversation title, in characters, taken from the first prompt.
const TITLE_LENGTH: usize = 60;

struct Row {
    role: Role,
    text: Entity<TextViewState>,
    /// Source text, kept so the conversation can be sent back to the model.
    content: String,
}

/// A complete chat view: virtualized history, streaming replies and a composer.
pub struct ChatShell {
    model: Option<Arc<dyn ChatModel>>,
    store: Option<ChatStore>,
    /// The saved conversation being shown. Created on the first message.
    conversation: Option<i64>,
    /// The last failure to load or save history, shown above the composer.
    storage_error: Option<SharedString>,
    rows: Vec<Row>,
    scroller: Entity<MessageScrollerState>,
    input: Entity<InputState>,
    /// The in-flight reply. Dropping it cancels the stream.
    reply: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl ChatShell {
    /// Creates a shell using the first model registered by a plugin and, if
    /// the app has chat history, reloads the most recent conversation.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let model = cx.try_global::<Registry>().and_then(|r| r.models().first().cloned());
        let store = cx.try_global::<ChatHistory>().map(|history| history.0.clone());
        Self::build(model, store, window, cx)
    }

    /// Creates a shell bound to a specific model, without saved history.
    pub fn with_model(
        model: Arc<dyn ChatModel>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::build(Some(model), None, window, cx)
    }

    fn build(
        model: Option<Arc<dyn ChatModel>>,
        store: Option<ChatStore>,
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
        let mut this = Self {
            model,
            store,
            conversation: None,
            storage_error: None,
            rows: Vec::new(),
            scroller,
            input,
            reply: None,
            _subscriptions: vec![subscription],
        };
        this.load_latest(cx);
        this
    }

    /// Shows the most recently used saved conversation, if there is one.
    fn load_latest(&mut self, cx: &mut Context<Self>) {
        let Some(store) = self.store.clone() else { return };
        let loaded = store.conversations().and_then(|conversations| match conversations.first() {
            Some(latest) => Ok(Some((latest.id, store.messages(latest.id)?))),
            None => Ok(None),
        });
        match loaded {
            Ok(Some((id, messages))) => {
                self.conversation = Some(id);
                for message in messages {
                    let role = if message.role == "user" { Role::User } else { Role::Assistant };
                    self.push_row(role, &message.content, cx);
                }
            }
            Ok(None) => {}
            Err(error) => self.storage_error = Some(format!("Could not load history: {error:#}").into()),
        }
    }

    /// Saves one message, creating the conversation on its first message.
    fn save(&mut self, role: Role, content: &str) {
        let Some(store) = &self.store else { return };
        let saved = (|| {
            let conversation = match self.conversation {
                Some(id) => id,
                None => {
                    let title: String = content.chars().take(TITLE_LENGTH).collect();
                    let id = store.create_conversation(title.trim())?.id;
                    self.conversation = Some(id);
                    id
                }
            };
            store.append(conversation, role_name(role), content)
        })();
        self.storage_error = saved.err().map(|error| format!("Could not save history: {error:#}").into());
    }

    /// Saves the assistant reply at the end of the list, once it is complete or stopped.
    fn save_reply(&mut self) {
        let reply = match self.rows.last() {
            Some(row) if row.role == Role::Assistant && !row.content.is_empty() => row.content.clone(),
            _ => return,
        };
        self.save(Role::Assistant, &reply);
    }

    /// Clears the view and starts a fresh conversation. Saved ones are kept.
    pub fn new_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_streaming() {
            self.stop(cx);
        }
        self.conversation = None;
        self.rows.clear();
        self.scroller.update(cx, |scroller, cx| scroller.reset(0, cx));
        self.input.update(cx, |input, cx| input.focus(window, cx));
        cx.notify();
    }

    pub fn is_streaming(&self) -> bool {
        self.reply.is_some()
    }

    /// Stops the in-flight reply, keeping what has streamed so far.
    pub fn stop(&mut self, cx: &mut Context<Self>) {
        if self.reply.take().is_some() {
            self.save_reply();
        }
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

    /// Shows a failure under the reply without making it part of the
    /// conversation, so it is neither saved nor sent back to the model.
    fn show_reply_error(&mut self, error: &anyhow::Error, cx: &mut Context<Self>) {
        if let Some(row) = self.rows.last() {
            let note = format!("\n\n**Error:** {error:#}");
            row.text.update(cx, |text, cx| text.push_str(&note, cx));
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
        self.save(Role::User, &prompt);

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
                let updated = this.update(cx, |this, cx| match item {
                    Ok(delta) => this.append_to_reply(&delta, cx),
                    Err(error) => this.show_reply_error(&error, cx),
                });
                if updated.is_err() {
                    return;
                }
            }
            let _ = this.update(cx, |this, cx| {
                this.reply = None;
                this.save_reply();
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

        let header = div()
            .h_flex()
            .justify_end()
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                Button::new("forge-chat-new")
                    .label("New chat")
                    .on_click(cx.listener(|this, _, window, cx| this.new_chat(window, cx))),
            );

        div()
            .v_flex()
            .size_full()
            .bg(cx.theme().background)
            .child(header)
            .child(history)
            .when_some(self.storage_error.clone(), |this, error| {
                this.child(div().px_3().py_1().text_sm().text_color(cx.theme().danger).child(error))
            })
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
