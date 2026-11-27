use std::sync::Arc;

use forge_ai::{Agent, AgentEvent, Tool, ToolCall, ToolResult};
use forge_data::ChatStore;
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
/// Longest tool input or output, in characters, shown on a tool card.
const TOOL_PREVIEW_LENGTH: usize = 600;

fn preview(text: &str) -> SharedString {
    match text.char_indices().nth(TOOL_PREVIEW_LENGTH) {
        Some((end, _)) => format!("{}…", &text[..end]).into(),
        None => text.to_owned().into(),
    }
}

#[derive(Clone)]
enum Row {
    Message {
        role: Role,
        text: Entity<TextViewState>,
        /// Source text, kept for saving and for rebuilding the conversation.
        content: String,
    },
    Tool(ToolRow),
}

#[derive(Clone)]
struct ToolRow {
    id: String,
    name: SharedString,
    /// The call's input, once it has finished streaming.
    input: Option<SharedString>,
    /// The tool's output and whether it failed, once it has run.
    result: Option<(SharedString, bool)>,
}

/// A complete chat view: virtualized history, streaming replies, tool calls
/// shown as cards, and a composer.
pub struct ChatShell {
    model: Option<Arc<dyn ChatModel>>,
    tools: Vec<Tool>,
    store: Option<ChatStore>,
    /// The saved conversation being shown. Created on the first message.
    conversation: Option<i64>,
    /// The last failure to load or save history, shown above the composer.
    storage_error: Option<SharedString>,
    rows: Vec<Row>,
    /// The conversation as the model sees it, including tool calls and
    /// provider blocks that have no row of their own.
    transcript: Vec<ChatMessage>,
    scroller: Entity<MessageScrollerState>,
    input: Entity<InputState>,
    /// The in-flight reply. Dropping it cancels the run.
    reply: Option<Task<()>>,
    /// Index of the first row belonging to the in-flight reply.
    reply_start: usize,
    /// Whether the in-flight run has already handed back its full transcript.
    transcript_synced: bool,
    _subscriptions: Vec<Subscription>,
}

impl ChatShell {
    /// Creates a shell using the first model and all tools registered by
    /// plugins and, if the app has chat history, reloads the most recent
    /// conversation.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (model, tools) = cx
            .try_global::<Registry>()
            .map(|registry| (registry.models().first().cloned(), registry.tools().to_vec()))
            .unwrap_or_default();
        let store = cx.try_global::<ChatHistory>().map(|history| history.0.clone());
        Self::build(model, tools, store, window, cx)
    }

    /// Creates a shell bound to a specific model, without tools or saved history.
    pub fn with_model(
        model: Arc<dyn ChatModel>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::build(Some(model), Vec::new(), None, window, cx)
    }

    fn build(
        model: Option<Arc<dyn ChatModel>>,
        tools: Vec<Tool>,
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
            tools,
            store,
            conversation: None,
            storage_error: None,
            rows: Vec::new(),
            transcript: Vec::new(),
            scroller,
            input,
            reply: None,
            reply_start: 0,
            transcript_synced: false,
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
                    self.push_message_row(role, &message.content, cx);
                    self.transcript.push(match role {
                        Role::User => ChatMessage::user(message.content),
                        Role::Assistant => ChatMessage::assistant(message.content),
                    });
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

    /// Clears the view and starts a fresh conversation. Saved ones are kept.
    pub fn new_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_streaming() {
            self.stop(cx);
        }
        self.conversation = None;
        self.rows.clear();
        self.transcript.clear();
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
            self.end_reply();
        }
        cx.notify();
    }

    fn push_row(&mut self, row: Row, cx: &mut Context<Self>) {
        self.rows.push(row);
        self.scroller.update(cx, |scroller, cx| {
            scroller.append(1, cx);
            scroller.scroll_to_end(cx);
        });
    }

    fn push_message_row(&mut self, role: Role, content: &str, cx: &mut Context<Self>) {
        let text = cx.new(|cx| TextViewState::markdown(content, cx));
        self.push_row(Row::Message { role, text, content: content.to_string() }, cx);
    }

    /// The assistant text row at the end of the list, adding one if the last
    /// row is something else (the user's message or a tool card).
    fn reply_row(&mut self, cx: &mut Context<Self>) -> (&Entity<TextViewState>, &mut String) {
        let ends_with_reply =
            matches!(self.rows.last(), Some(Row::Message { role: Role::Assistant, .. }));
        if !ends_with_reply || self.rows.len() <= self.reply_start {
            self.push_message_row(Role::Assistant, "", cx);
        }
        match self.rows.last_mut() {
            Some(Row::Message { text, content, .. }) => (text, content),
            _ => unreachable!("an assistant row was just ensured"),
        }
    }

    fn tool_row(&mut self, id: &str, name: &str, cx: &mut Context<Self>) -> usize {
        if let Some(index) = self.rows.iter().position(|row| matches!(row, Row::Tool(tool) if tool.id == id)) {
            return index;
        }
        let row = ToolRow { id: id.to_owned(), name: name.to_owned().into(), input: None, result: None };
        self.push_row(Row::Tool(row), cx);
        self.rows.len() - 1
    }

    fn update_tool_row(
        &mut self,
        id: &str,
        name: &str,
        cx: &mut Context<Self>,
        update: impl FnOnce(&mut ToolRow),
    ) {
        let index = self.tool_row(id, name, cx);
        if let Row::Tool(tool) = &mut self.rows[index] {
            update(tool);
        }
        // The card's height changed, so the list must measure it again.
        self.scroller.update(cx, |scroller, cx| {
            scroller.remeasure_items(index..index + 1, cx);
        });
    }

    fn on_agent_event(&mut self, event: anyhow::Result<AgentEvent>, cx: &mut Context<Self>) {
        match event {
            Ok(AgentEvent::Text(delta)) => {
                let (text, content) = self.reply_row(cx);
                content.push_str(&delta);
                let text = text.clone();
                text.update(cx, |text, cx| text.push_str(&delta, cx));
            }
            Ok(AgentEvent::ToolCallStarted { id, name }) => {
                self.tool_row(&id, &name, cx);
            }
            Ok(AgentEvent::ToolCall(ToolCall { id, name, input, malformed_input })) => {
                let shown = match malformed_input {
                    Some(raw) => raw,
                    None => serde_json::to_string_pretty(&input).unwrap_or_default(),
                };
                self.update_tool_row(&id, &name, cx, |tool| tool.input = Some(preview(&shown)));
            }
            Ok(AgentEvent::ToolResult(ToolResult { call_id, output, is_error })) => {
                self.update_tool_row(&call_id, "tool", cx, |tool| {
                    tool.result = Some((preview(&output), is_error));
                });
            }
            Ok(AgentEvent::Done { messages }) => {
                self.transcript = messages;
                self.transcript_synced = true;
            }
            // Shown under the reply without becoming part of the conversation,
            // so it is neither saved nor sent back to the model.
            Err(error) => {
                let note = format!("\n\n**Error:** {error:#}");
                let text = self.reply_row(cx).0.clone();
                text.update(cx, |text, cx| text.push_str(&note, cx));
            }
        }
        cx.notify();
    }

    /// Wraps up a finished, failed or stopped reply: saves its text and keeps
    /// the transcript consistent for the next request.
    fn end_reply(&mut self) {
        let texts: Vec<String> = self.rows[self.reply_start.min(self.rows.len())..]
            .iter()
            .filter_map(|row| match row {
                Row::Message { role: Role::Assistant, content, .. } if !content.is_empty() => Some(content.clone()),
                _ => None,
            })
            .collect();
        for text in &texts {
            self.save(Role::Assistant, text);
        }
        // A run that did not finish never handed back its transcript. Keep
        // only its text: a tool call without its result would make the next
        // request invalid.
        if !self.transcript_synced && !texts.is_empty() {
            self.transcript.push(ChatMessage::assistant(texts.join("\n\n")));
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
        self.push_message_row(Role::User, &prompt, cx);
        self.save(Role::User, &prompt);
        self.transcript.push(ChatMessage::user(prompt));
        self.reply_start = self.rows.len();
        self.transcript_synced = false;

        let Some(model) = self.model.clone() else {
            self.push_message_row(Role::Assistant, "*No chat model is registered.*", cx);
            return;
        };
        let mut events = Agent::new(model).tools(self.tools.clone()).run(self.transcript.clone());
        self.reply = Some(cx.spawn(async move |this, cx| {
            while let Some(event) = events.next().await {
                if this.update(cx, |this, cx| this.on_agent_event(event, cx)).is_err() {
                    return;
                }
            }
            let _ = this.update(cx, |this, cx| {
                this.reply = None;
                this.end_reply();
                cx.notify();
            });
        }));
        cx.notify();
    }
}

fn tool_card(tool: &ToolRow, cx: &App) -> Div {
    let theme = cx.theme();
    let (status, status_color) = match &tool.result {
        None => ("Running…", theme.muted_foreground),
        Some((_, false)) => ("Done", theme.muted_foreground),
        Some((_, true)) => ("Failed", theme.danger),
    };
    div()
        .v_flex()
        .gap_1()
        .p_3()
        .rounded(theme.radius)
        .border_1()
        .border_color(theme.border)
        .bg(theme.muted)
        .text_sm()
        .child(
            div()
                .h_flex()
                .justify_between()
                .child(div().font_semibold().child(tool.name.clone()))
                .child(div().text_xs().text_color(status_color).child(status)),
        )
        .when_some(tool.input.clone(), |this, input| {
            this.child(div().text_xs().text_color(theme.muted_foreground).child(input))
        })
        .when_some(tool.result.clone(), |this, (output, is_error)| {
            this.child(div().when(is_error, |this| this.text_color(theme.danger)).child(output))
        })
}

impl Render for ChatShell {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = self.rows.clone();
        let streaming = self.is_streaming();

        let history = MessageScroller::new("forge-chat", self.scroller.clone(), move |ix, _, cx| {
            match &rows[ix] {
                Row::Message { role: Role::User, text, .. } => Message::new()
                    .alignment(MessageAlignment::End)
                    .content(MessageContent::new().bubble(
                        Bubble::new().content(BubbleContent::new().child(TextView::new(text).selectable(true))),
                    ))
                    .into_any_element(),
                Row::Message { text, .. } => Message::new()
                    .content(MessageContent::new().child(TextView::new(text).selectable(true)))
                    .into_any_element(),
                Row::Tool(tool) => div().px_3().py_1().child(tool_card(tool, cx)).into_any_element(),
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
