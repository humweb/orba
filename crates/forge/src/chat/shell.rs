use std::collections::HashMap;
use std::sync::Arc;

use forge_ai::{Agent, AgentEvent, Part, Tool, ToolCall, ToolResult, Usage};
use forge_data::{ChatStore, Conversation};
use futures::channel::{mpsc, oneshot};
use futures::{StreamExt as _, stream};
use gpui_kit::component::bubble::{Bubble, BubbleContent};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::message::{Message, MessageAlignment, MessageContent};
use gpui_kit::component::message_scroller::{MessageScroller, MessageScrollerState};
use gpui_kit::component::text::{TextView, TextViewState};
use gpui_kit::component::{ActiveTheme as _, StyledExt as _};
use gpui_kit::TestSupportExt as _;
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
    /// Whether the run is paused until the user approves or declines this call.
    awaiting_approval: bool,
    /// Whether the reply ended before this call got a result.
    stopped: bool,
}

/// What the reply task waits on: the agent's progress, or its request for
/// the user to approve a tool call.
enum Incoming {
    Event(anyhow::Result<AgentEvent>),
    Approval(ToolCall, oneshot::Sender<bool>),
}

/// A complete chat view: virtualized history, streaming replies, tool calls
/// shown as cards, and a composer.
pub struct ChatShell {
    model: Option<Arc<dyn ChatModel>>,
    tools: Vec<Tool>,
    /// Tools supplied after creation, such as those of plugins enabled later.
    extra_tools: Vec<Tool>,
    store: Option<ChatStore>,
    /// The saved conversation being shown. Created on the first message.
    conversation: Option<i64>,
    /// Saved conversations, most recently used first, for the sidebar.
    conversations: Vec<Conversation>,
    /// The last failure to load or save history, shown above the composer.
    storage_error: Option<SharedString>,
    /// Answers owed to the agent for tool calls awaiting approval, by call id.
    /// Dropping one declines the call.
    approvals: HashMap<String, oneshot::Sender<bool>>,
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
    /// How many transcript messages existed when the in-flight reply began.
    reply_transcript_start: usize,
    /// Whether the in-flight run has already handed back its full transcript.
    transcript_synced: bool,
    /// Tokens used by replies in this view since it was opened or cleared.
    usage: Usage,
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
            extra_tools: Vec::new(),
            store,
            conversation: None,
            conversations: Vec::new(),
            storage_error: None,
            approvals: HashMap::new(),
            rows: Vec::new(),
            transcript: Vec::new(),
            scroller,
            input,
            reply: None,
            reply_start: 0,
            reply_transcript_start: 0,
            transcript_synced: false,
            usage: Usage::default(),
            _subscriptions: vec![subscription],
        };
        this.refresh_conversations();
        if let Some(latest) = this.conversations.first().map(|conversation| conversation.id) {
            this.load(latest, cx);
        }
        this
    }

    fn refresh_conversations(&mut self) {
        let Some(store) = &self.store else { return };
        match store.conversations() {
            Ok(conversations) => self.conversations = conversations,
            Err(error) => self.storage_error = Some(format!("Could not load history: {error:#}").into()),
        }
    }

    /// Replaces the view with a saved conversation.
    fn load(&mut self, id: i64, cx: &mut Context<Self>) {
        let Some(store) = self.store.clone() else { return };
        match store.messages(id) {
            Ok(messages) => {
                self.clear(cx);
                self.conversation = Some(id);
                for stored in messages {
                    // Rows saved before full messages were kept hold text only.
                    let message = stored
                        .parts
                        .as_deref()
                        .and_then(|parts| serde_json::from_str::<ChatMessage>(parts).ok())
                        .unwrap_or_else(|| ChatMessage {
                            role: if stored.role == "user" { Role::User } else { Role::Assistant },
                            parts: vec![Part::Text(stored.content)],
                        });
                    self.show_message(&message, cx);
                    self.transcript.push(message);
                }
                // A conversation that was cut off mid-tool has no result to show.
                for row in &mut self.rows {
                    if let Row::Tool(tool) = row {
                        tool.stopped = tool.result.is_none();
                    }
                }
            }
            Err(error) => self.storage_error = Some(format!("Could not load history: {error:#}").into()),
        }
    }

    /// Switches to a saved conversation, stopping any reply in progress.
    pub fn open_conversation(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        if self.conversation == Some(id) {
            return;
        }
        if self.is_streaming() {
            self.stop(cx);
        }
        self.load(id, cx);
        self.input.update(cx, |input, cx| input.focus(window, cx));
        cx.notify();
    }

    fn clear(&mut self, cx: &mut Context<Self>) {
        self.conversation = None;
        self.usage = Usage::default();
        self.rows.clear();
        self.transcript.clear();
        self.scroller.update(cx, |scroller, cx| scroller.reset(0, cx));
    }

    /// Saves one message in full, creating the conversation on its first message.
    fn save(&mut self, message: &ChatMessage) {
        let Some(store) = &self.store else { return };
        let text = message.text();
        let saved = (|| {
            let conversation = match self.conversation {
                Some(id) => id,
                None => {
                    let title: String = text.chars().take(TITLE_LENGTH).collect();
                    let id = store.create_conversation(title.trim())?.id;
                    self.conversation = Some(id);
                    id
                }
            };
            let parts = serde_json::to_string(message)?;
            store.append_message(conversation, role_name(message.role), &text, Some(&parts))
        })();
        self.storage_error = saved.err().map(|error| format!("Could not save history: {error:#}").into());
        // Saving reorders the list, and may have added a conversation to it.
        if self.storage_error.is_none() {
            self.refresh_conversations();
        }
    }

    /// Adds the rows for a message that is already complete, such as one
    /// loaded from history: its text, and a card for each tool call.
    fn show_message(&mut self, message: &ChatMessage, cx: &mut Context<Self>) {
        for part in &message.parts {
            match part {
                Part::Text(text) if !text.is_empty() => self.push_message_row(message.role, text, cx),
                Part::ToolCall(call) => {
                    let shown = match &call.malformed_input {
                        Some(raw) => raw.clone(),
                        None => serde_json::to_string_pretty(&call.input).unwrap_or_default(),
                    };
                    self.update_tool_row(&call.id, &call.name, cx, |tool| tool.input = Some(preview(&shown)));
                }
                Part::ToolResult(result) => {
                    let output = preview(&result.output);
                    self.update_tool_row(&result.call_id, "tool", cx, |tool| tool.result = Some((output, result.is_error)));
                }
                // Empty text and provider blocks have nothing to show.
                Part::Text(_) | Part::Opaque(_) | Part::File(_) => {}
            }
        }
    }

    /// Clears the view and starts a fresh conversation. Saved ones are kept.
    pub fn new_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_streaming() {
            self.stop(cx);
        }
        self.clear(cx);
        self.input.update(cx, |input, cx| input.focus(window, cx));
        cx.notify();
    }

    /// Replaces the tools available on top of those plugins registered at
    /// startup. Takes effect from the next message.
    ///
    /// Changing the set of tools part-way through a conversation makes the
    /// provider read the whole conversation again at full price, since its
    /// cache is keyed on the tools. Prefer changing them between chats.
    pub fn set_extra_tools(&mut self, tools: Vec<Tool>) {
        self.extra_tools = tools;
    }

    /// Tokens used by replies since this conversation was opened or started.
    /// Usage from before it was last opened is not included.
    pub fn usage(&self) -> Usage {
        self.usage
    }

    pub fn is_streaming(&self) -> bool {
        self.reply.is_some()
    }

    /// The conversation as the model sees it, including tool calls and results.
    pub fn messages(&self) -> &[ChatMessage] {
        &self.transcript
    }

    /// The saved conversation being shown, once its first message is saved.
    pub fn conversation_id(&self) -> Option<i64> {
        self.conversation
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
        let row = ToolRow {
            id: id.to_owned(),
            name: name.to_owned().into(),
            input: None,
            result: None,
            awaiting_approval: false,
            stopped: false,
        };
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
                    tool.awaiting_approval = false;
                });
            }
            Ok(AgentEvent::Thinking(_)) => {}
            Ok(AgentEvent::Usage(usage)) => {
                self.usage.add(&usage);
                cx.notify();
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

    /// Pauses on a tool call until the user approves or declines it on its card.
    fn request_approval(&mut self, call: ToolCall, answer: oneshot::Sender<bool>, cx: &mut Context<Self>) {
        self.update_tool_row(&call.id, &call.name, cx, |tool| tool.awaiting_approval = true);
        self.approvals.insert(call.id, answer);
        self.scroller.update(cx, |scroller, cx| scroller.scroll_to_end(cx));
        cx.notify();
    }

    /// Answers a pending approval request from the tool card's buttons.
    fn resolve_approval(&mut self, call_id: &str, approved: bool, cx: &mut Context<Self>) {
        if let Some(answer) = self.approvals.remove(call_id) {
            // The agent only stops listening if the run has already ended.
            let _ = answer.send(approved);
        }
        self.update_tool_row(call_id, "tool", cx, |tool| tool.awaiting_approval = false);
        cx.notify();
    }

    /// Wraps up a finished, failed or stopped reply: saves its text and keeps
    /// the transcript consistent for the next request.
    fn end_reply(&mut self) {
        // Anything still awaiting approval is declined by dropping its answer.
        self.approvals.clear();
        for row in &mut self.rows {
            if let Row::Tool(tool) = row {
                tool.awaiting_approval = false;
                tool.stopped = tool.result.is_none();
            }
        }
        // A run that did not finish never handed back its transcript. Keep
        // only its text: a tool call without its result would make the next
        // request invalid.
        if !self.transcript_synced {
            let texts: Vec<String> = self.rows[self.reply_start.min(self.rows.len())..]
                .iter()
                .filter_map(|row| match row {
                    Row::Message { role: Role::Assistant, content, .. } if !content.is_empty() => Some(content.clone()),
                    _ => None,
                })
                .collect();
            if !texts.is_empty() {
                self.transcript.push(ChatMessage::assistant(texts.join("\n\n")));
            }
        }
        let added: Vec<ChatMessage> =
            self.transcript[self.reply_transcript_start.min(self.transcript.len())..].to_vec();
        for message in &added {
            self.save(message);
        }
        self.reply_transcript_start = self.transcript.len();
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
        let message = ChatMessage::user(prompt);
        self.save(&message);
        self.transcript.push(message);
        self.reply_start = self.rows.len();
        self.reply_transcript_start = self.transcript.len();
        self.transcript_synced = false;

        let Some(model) = self.model.clone() else {
            self.push_message_row(Role::Assistant, "*No chat model is registered.*", cx);
            return;
        };
        // The agent runs off the UI thread, so it asks for approval by sending
        // the call here along with a channel for the answer.
        let (ask, questions) = mpsc::unbounded();
        let mut agent = Agent::new(model).tools(self.tools.clone()).tools(self.extra_tools.clone());
        // Lets a Forge server add up this chat's usage.
        let key = self.conversation.zip(self.store.as_ref()).and_then(|(id, store)| store.conversation_key(id).ok());
        if let Some(key) = key {
            agent = agent.conversation(key);
        }
        let agent = agent.approver(move |call: &ToolCall| {
            let (answer, decision) = oneshot::channel();
            let _ = ask.unbounded_send((call.clone(), answer));
            // A dropped answer means the reply was stopped: decline.
            async move { decision.await.unwrap_or(false) }
        });
        let events = agent.run(self.transcript.clone()).map(Incoming::Event);
        // The agent owns the only sender, so `questions` ends when its run does.
        drop(agent);
        let questions = questions.map(|(call, answer)| Incoming::Approval(call, answer));
        let mut incoming = stream::select(events, questions);
        self.reply = Some(cx.spawn(async move |this, cx| {
            while let Some(item) = incoming.next().await {
                let handled = this.update(cx, |this, cx| match item {
                    Incoming::Event(event) => this.on_agent_event(event, cx),
                    Incoming::Approval(call, answer) => this.request_approval(call, answer, cx),
                });
                if handled.is_err() {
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

fn tool_card(tool: &ToolRow, shell: &WeakEntity<ChatShell>, cx: &App) -> impl IntoElement {
    let theme = cx.theme();
    let (status, status_color) = match &tool.result {
        None if tool.awaiting_approval => ("Needs approval", theme.foreground),
        None if tool.stopped => ("Stopped", theme.muted_foreground),
        None => ("Running…", theme.muted_foreground),
        Some((_, false)) => ("Done", theme.muted_foreground),
        Some((_, true)) => ("Failed", theme.danger),
    };
    let decide = |approved: bool| {
        let shell = shell.clone();
        let id = tool.id.clone();
        move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
            let _ = shell.update(cx, |shell, cx| shell.resolve_approval(&id, approved, cx));
        }
    };
    div()
        .id(SharedString::from(format!("forge-chat-tool-{}", tool.id)))
        .test_support()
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
        .when(tool.awaiting_approval, |this| {
            this.child(
                div()
                    .h_flex()
                    .gap_2()
                    .pt_1()
                    .child(
                        Button::new(SharedString::from(format!("approve-{}", tool.id)))
                            .primary()
                            .label("Allow")
                            .on_click(decide(true)),
                    )
                    .child(
                        Button::new(SharedString::from(format!("decline-{}", tool.id)))
                            .label("Decline")
                            .on_click(decide(false)),
                    ),
            )
        })
}

impl Render for ChatShell {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = self.rows.clone();
        let streaming = self.is_streaming();
        let shell = cx.entity().downgrade();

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
                Row::Tool(tool) => div().px_3().py_1().child(tool_card(tool, &shell, cx)).into_any_element(),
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

        let sidebar = self.store.is_some().then(|| {
            let current = self.conversation;
            div()
                .id("forge-chat-conversations")
                .v_flex()
                .flex_none()
                .w(px(240.))
                .h_full()
                .gap_1()
                .p_2()
                .overflow_y_scroll()
                .border_r_1()
                .border_color(cx.theme().border)
                .bg(cx.theme().sidebar)
                .children(self.conversations.iter().map(|conversation| {
                    let id = conversation.id;
                    div()
                        .id(("forge-chat-conversation", id as u64))
                        .test_support()
                        .role(gpui_kit::Role::Button)
                        .aria_label(conversation.title.clone())
                        .aria_selected(current == Some(id))
                        .px_2()
                        .py_1p5()
                        .rounded(cx.theme().radius)
                        .text_sm()
                        .truncate()
                        .cursor_pointer()
                        .when(current == Some(id), |this| this.bg(cx.theme().sidebar_accent).font_medium())
                        .hover(|this| this.bg(cx.theme().sidebar_accent))
                        .on_click(cx.listener(move |this, _, window, cx| this.open_conversation(id, window, cx)))
                        .child(SharedString::from(conversation.title.clone()))
                }))
        });

        let main = div()
            .v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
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
                    .child(div().flex_1().child(Input::new(&self.input).id("forge-chat-input").disabled(streaming)))
                    .child(action),
            );

        div()
            .h_flex()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .children(sidebar)
            .child(main)
    }
}
