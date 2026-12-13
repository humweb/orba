use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use orba_ai::{Agent, AgentEvent, Attachment, Command, ContextUse, Part, Tool, ToolCall, ToolResult, Usage};
use orba_data::{ChatStore, Conversation, TokenCounts};
use futures::channel::{mpsc, oneshot};
use futures::{StreamExt as _, stream};
use gpui_kit::component::bubble::{Bubble, BubbleContent};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::message::{Message, MessageAlignment, MessageContent};
use gpui_kit::component::message_scroller::{MessageScroller, MessageScrollerState};
use gpui_kit::component::text::{TextView, TextViewState};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, StyledExt as _};
use gpui_kit::TestSupportExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::{ChatMessage, ChatModel, Role, attach};
use crate::Registry;

/// The app-wide chat history store, set by [`crate::Orba::chat_history`].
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
    /// Files the user attached to the message that follows.
    Files(Vec<FileRow>),
    /// The model's reasoning, folded away until the user opens it.
    Thinking { text: String, open: bool },
}

#[derive(Clone)]
struct FileRow {
    name: SharedString,
    /// Set for images, which are shown rather than named.
    image: Option<Arc<Image>>,
}

impl FileRow {
    fn new(file: &Attachment) -> Self {
        let format = match file.media_type.as_str() {
            "image/png" => Some(ImageFormat::Png),
            "image/jpeg" => Some(ImageFormat::Jpeg),
            "image/gif" => Some(ImageFormat::Gif),
            "image/webp" => Some(ImageFormat::Webp),
            _ => None,
        };
        Self {
            name: file.name.clone().unwrap_or_else(|| "attachment".into()).into(),
            image: format.map(|format| Arc::new(Image::from_bytes(format, file.bytes()))),
        }
    }
}

/// A change to saved history, applied off the UI thread in the order made.
enum Write {
    Message { conversation: i64, message: ChatMessage },
    Usage { conversation: i64, used: TokenCounts },
}

impl Write {
    fn conversation(&self) -> i64 {
        match self {
            Write::Message { conversation, .. } | Write::Usage { conversation, .. } => *conversation,
        }
    }

    fn apply(self, store: &ChatStore) -> anyhow::Result<()> {
        match self {
            // Turning a message into text is done here, off the UI thread:
            // with a file attached it is megabytes of work.
            Write::Message { conversation, message } => {
                let parts = serde_json::to_string(&message)?;
                store.append_message(conversation, role_name(message.role), &message.text(), Some(&parts)).map(|_| ())
            }
            Write::Usage { conversation, used } => store.add_usage(conversation, used),
        }
    }
}

/// A token count short enough for a status line: `950`, `12.3k`, `1.2M`.
fn compact(count: u64) -> String {
    match count {
        0..1_000 => count.to_string(),
        1_000..1_000_000 => format!("{:.1}k", count as f64 / 1_000.0),
        _ => format!("{:.1}M", count as f64 / 1_000_000.0),
    }
}

/// What a chat has used, for the line above the conversation.
fn usage_label(usage: &Usage) -> Option<String> {
    let prompt = usage.input_tokens + usage.cache_read_tokens + usage.cache_write_tokens;
    if prompt + usage.output_tokens == 0 {
        return None;
    }
    let mut label = crate::t!("orba.chat.usage", input = compact(prompt), output = compact(usage.output_tokens)).to_string();
    // Cached input costs a fraction of the rest, so a high share is good news.
    if usage.cache_read_tokens > 0 {
        label.push_str(&crate::t!("orba.chat.usage_cached", percent = usage.cache_read_tokens * 100 / prompt));
    }
    Some(label)
}

/// How full an agent's memory is and what the chat has cost, for the
/// same line. Agents that run their own turns report this instead of
/// token counts.
fn context_label(context: &ContextUse) -> String {
    let mut label = crate::t!("orba.chat.context", used = compact(context.used), size = compact(context.size)).to_string();
    if context.size > 0 {
        label.push_str(&format!(" ({}%)", context.used * 100 / context.size));
    }
    if let Some((amount, currency)) = &context.cost {
        label.push_str(&match currency.as_str() {
            "USD" => format!(" \u{b7} ${amount:.2}"),
            other => format!(" \u{b7} {amount:.2} {other}"),
        });
    }
    label
}

/// The commands to offer for what has been typed: those whose names
/// begin with it, while it is a `/` and the start of a name and nothing more.
fn matching(commands: Vec<Command>, typed: &str) -> Vec<Command> {
    let Some(start) = typed.strip_prefix('/').filter(|start| !start.contains(char::is_whitespace)) else { return Vec::new() };
    commands.into_iter().filter(|command| command.name.starts_with(start)).take(8).collect()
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
    /// Approval requests that arrived ahead of the reply events leading up
    /// to them, held until the call itself has been shown.
    early_approvals: HashMap<String, (ToolCall, oneshot::Sender<bool>)>,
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
    /// Tokens the open conversation has used, across every session.
    usage: Usage,
    /// How full the agent's memory is, if the model is an agent that says.
    context: Option<ContextUse>,
    /// Files waiting to go out with the next message.
    pending_files: Vec<Attachment>,
    /// Why the last file could not be attached, shown above the composer.
    attach_error: Option<SharedString>,
    /// The conversation whose title is being edited, and its field.
    renaming: Option<(i64, Entity<InputState>)>,
    /// The conversation the user has asked to delete but not yet confirmed.
    confirming_delete: Option<i64>,
    /// Feeds the task that writes history off the UI thread.
    writes: Option<mpsc::UnboundedSender<Write>>,
    pending_writes: usize,
    /// Conversations deleted here, whose late writes are expected to fail.
    deleted: HashSet<i64>,
    _writer: Option<Task<()>>,
    _rename_subscription: Option<Subscription>,
    _subscriptions: Vec<Subscription>,
    /// Instructions sent with every message, after the model's own.
    system: Option<String>,
    /// Prompts offered as buttons while the conversation is empty.
    suggestions: Vec<SharedString>,
}

impl ChatShell {
    /// Creates a shell using the first model and all tools registered by
    /// plugins and, if the app has chat history, reloads the most recent
    /// conversation.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let store = cx.try_global::<ChatHistory>().map(|history| history.0.clone());
        Self::with_store(store, window, cx)
    }

    /// [`Self::new`] keeping its conversations in `store` instead of the
    /// app's history: one list of conversations per project, per server,
    /// per anything the app keeps apart. `None` keeps nothing.
    pub fn with_history(store: Option<ChatStore>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::with_store(store, window, cx)
    }

    fn with_store(store: Option<ChatStore>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (model, tools) = cx
            .try_global::<Registry>()
            .map(|registry| (registry.models().first().cloned(), registry.tools().to_vec()))
            .unwrap_or_default();
        // A model chosen in the app's settings takes precedence, now and
        // whenever the choice changes.
        let chosen = cx.try_global::<crate::models::ActiveModel>().and_then(|active| active.0.clone());
        let mut this = Self::build(chosen.or(model), tools, store, window, cx);
        this._subscriptions.push(cx.observe_global::<crate::models::ActiveModel>(|this, cx| {
            if let Some(model) = cx.global::<crate::models::ActiveModel>().0.clone() {
                this.model = Some(model);
                cx.notify();
            }
        }));
        this
    }

    /// Switches to a different model from the next message on. Switching
    /// part-way through a conversation makes the new model read all of it
    /// afresh at full price.
    pub fn set_model(&mut self, model: Arc<dyn ChatModel>, cx: &mut Context<Self>) {
        self.model = Some(model);
        cx.notify();
    }

    /// The name of the model the next message will go to.
    pub fn model_name(&self) -> Option<String> {
        self.model.as_ref().map(|model| model.name())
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
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(crate::locale::t("orba.chat.placeholder")));
        let scroller = cx.new(|cx| MessageScrollerState::new(0, cx));
        let subscription =
            cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
                match event {
                    InputEvent::PressEnter { .. } => this.send(window, cx),
                    // What is typed decides which commands are offered.
                    InputEvent::Change => cx.notify(),
                    _ => {}
                }
            });
        input.update(cx, |input, cx| input.focus(window, cx));

        // Saving waits on the disk, which can stall for long enough to drop
        // frames, so it happens on a background thread, one write at a time.
        let (writes, writer) = match store.clone() {
            Some(store) => {
                let (tx, mut rx) = mpsc::unbounded::<Write>();
                let writer = cx.spawn(async move |this, cx| {
                    while let Some(write) = rx.next().await {
                        let conversation = write.conversation();
                        let store = store.clone();
                        let result = cx.background_executor().spawn(async move { write.apply(&store) }).await;
                        let alive = this.update(cx, |this, cx| {
                            this.pending_writes = this.pending_writes.saturating_sub(1);
                            match result {
                                Err(_) if this.deleted.contains(&conversation) => {}
                                Err(error) => this.storage_error = Some(crate::t!("orba.chat.save_failed", error = format!("{error:#}"))),
                                // Saving reorders the list.
                                Ok(()) => this.refresh_conversations(),
                            }
                            cx.notify();
                        });
                        if alive.is_err() {
                            return;
                        }
                    }
                });
                (Some(tx), Some(writer))
            }
            None => (None, None),
        };
        let mut this = Self {
            model,
            tools,
            extra_tools: Vec::new(),
            store,
            conversation: None,
            conversations: Vec::new(),
            storage_error: None,
            approvals: HashMap::new(),
            early_approvals: HashMap::new(),
            rows: Vec::new(),
            transcript: Vec::new(),
            scroller,
            input,
            reply: None,
            reply_start: 0,
            reply_transcript_start: 0,
            transcript_synced: false,
            usage: Usage::default(),
            context: None,
            pending_files: Vec::new(),
            attach_error: None,
            renaming: None,
            confirming_delete: None,
            writes,
            pending_writes: 0,
            deleted: HashSet::new(),
            _writer: writer,
            _rename_subscription: None,
            _subscriptions: vec![subscription],
            system: None,
            suggestions: Vec::new(),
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
            Err(error) => self.storage_error = Some(crate::t!("orba.chat.load_failed", error = format!("{error:#}"))),
        }
    }

    /// Replaces the view with a saved conversation.
    fn load(&mut self, id: i64, cx: &mut Context<Self>) {
        let Some(store) = self.store.clone() else { return };
        match store.messages(id) {
            Ok(messages) => {
                self.clear(cx);
                self.conversation = Some(id);
                if let Ok(used) = store.usage(id) {
                    self.usage = Usage {
                        input_tokens: used.input,
                        output_tokens: used.output,
                        cache_read_tokens: used.cache_read,
                        cache_write_tokens: used.cache_write,
                    };
                }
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
            Err(error) => self.storage_error = Some(crate::t!("orba.chat.load_failed", error = format!("{error:#}"))),
        }
    }

    /// Switches to a saved conversation, stopping any reply in progress.
    pub fn open_conversation(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        if self.conversation == Some(id) || !self.conversations.iter().any(|conversation| conversation.id == id) {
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
        self.context = None;
        self.rows.clear();
        self.transcript.clear();
        self.scroller.update(cx, |scroller, cx| scroller.reset(0, cx));
    }

    /// Saves one message in full, creating the conversation on its first
    /// message. The conversation is created at once, since the reply needs
    /// its name; the message itself is written in the background.
    fn save(&mut self, message: &ChatMessage) {
        let Some(store) = self.store.clone() else { return };
        let text = message.text();
        let conversation = match self.conversation {
            Some(id) => id,
            None => {
                // A message that is only files is titled by the first of them.
                let named = message.files().next().and_then(|file| file.name.clone()).unwrap_or_else(|| crate::locale::t("orba.chat.attachment").to_string());
                let title: String = if text.trim().is_empty() { named } else { text.chars().take(TITLE_LENGTH).collect() };
                match store.create_conversation(title.trim()) {
                    Ok(created) => {
                        self.conversation = Some(created.id);
                        self.refresh_conversations();
                        created.id
                    }
                    Err(error) => {
                        self.storage_error = Some(crate::t!("orba.chat.save_failed", error = format!("{error:#}")));
                        return;
                    }
                }
            }
        };
        self.queue(Write::Message { conversation, message: message.clone() });
    }

    fn queue(&mut self, write: Write) {
        if let Some(writes) = &self.writes
            && writes.unbounded_send(write).is_ok()
        {
            self.pending_writes += 1;
        }
    }

    /// The kind of each row on screen, top to bottom, for tests.
    #[doc(hidden)]
    pub fn row_kinds(&self) -> Vec<&'static str> {
        self.rows
            .iter()
            .map(|row| match row {
                Row::Message { role: Role::User, .. } => "user",
                Row::Message { .. } => "reply",
                Row::Tool(_) => "tool",
                Row::Files(_) => "files",
                Row::Thinking { .. } => "thinking",
            })
            .collect()
    }

    /// Whether history changes are still being written to disk.
    pub fn is_saving(&self) -> bool {
        self.pending_writes > 0
    }

    /// Adds the rows for a message that is already complete, such as one
    /// loaded from history: its text, and a card for each tool call.
    fn show_message(&mut self, message: &ChatMessage, cx: &mut Context<Self>) {
        let files: Vec<FileRow> = message.files().map(FileRow::new).collect();
        if !files.is_empty() {
            self.push_row(Row::Files(files), cx);
        }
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
                Part::Opaque(block) if block["type"] == "thinking" => {
                    if let Some(text) = block["thinking"].as_str().filter(|text| !text.is_empty()) {
                        self.push_row(Row::Thinking { text: text.to_owned(), open: false }, cx);
                    }
                }
                // Empty text and other provider blocks have nothing to show,
                // and files were shown above.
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
    /// Instructions sent with every message from now on, after any the
    /// model was built with: what the app is, who the assistant should be,
    /// what the user is looking at. Agents that run their own turns (Claude
    /// Code and the like) take none.
    pub fn set_system(&mut self, system: Option<String>) {
        self.system = system.filter(|text| !text.trim().is_empty());
    }

    /// Prompts offered as buttons while the conversation is empty; a click
    /// sends one.
    pub fn set_suggestions(&mut self, suggestions: Vec<SharedString>, cx: &mut Context<Self>) {
        self.suggestions = suggestions;
        cx.notify();
    }

    /// Sends `text` as though it had been typed, unless a reply is still coming.
    pub fn send_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_streaming() {
            return;
        }
        self.input.update(cx, |input, cx| input.set_value(text.to_owned(), window, cx));
        self.send(window, cx);
    }

    /// The conversation as Markdown, to save or share: each turn under a
    /// heading, tool calls folded into `<details>` with what they returned.
    pub fn markdown(&self) -> String {
        transcript_markdown(&self.transcript)
    }

    pub fn set_extra_tools(&mut self, tools: Vec<Tool>) {
        self.extra_tools = tools;
    }

    /// Tokens the open conversation has used so far, including in earlier
    /// sessions when the app keeps chat history.
    /// How full the model's memory is and what this chat has cost, if
    /// the model is an agent that reports it.
    pub fn context(&self) -> Option<&ContextUse> {
        self.context.as_ref()
    }

    /// The commands offered for what is typed now: those the model takes
    /// after a `/` whose names begin with it.
    pub fn offered_commands(&self, cx: &App) -> Vec<Command> {
        let commands = self.model.as_ref().map(|model| model.commands()).unwrap_or_default();
        matching(commands, &self.input.read(cx).value())
    }

    /// Puts a command in the message box, ready for whatever it takes.
    fn take_command(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |input, cx| {
            input.set_value(format!("/{name} "), window, cx);
            input.focus(window, cx);
        });
        cx.notify();
    }

    pub fn usage(&self) -> Usage {
        self.usage
    }

    /// Adds a file to go out with the next message. A large image is scaled
    /// down first, since a model is billed for an image by its size.
    pub fn attach(&mut self, file: Attachment, cx: &mut Context<Self>) {
        self.attach_error = None;
        self.pending_files.push(attach::shrink(file));
        cx.notify();
    }

    /// Reads files from disk and attaches the ones a model can read. The
    /// reading happens in the background; a file that is the wrong kind or
    /// too large is reported above the composer.
    pub fn attach_paths(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        self.attach_error = None;
        cx.spawn(async move |this, cx| {
            for path in paths {
                let prepared = cx.background_executor().spawn(async move { attach::prepare(&path) }).await;
                let alive = this.update(cx, |this, cx| {
                    match prepared {
                        Ok(file) => this.pending_files.push(file),
                        Err(error) => this.attach_error = Some(format!("{error:#}").into()),
                    }
                    cx.notify();
                });
                if alive.is_err() {
                    return;
                }
            }
        })
        .detach();
    }

    /// Files attached but not yet sent.
    pub fn pending_files(&self) -> &[Attachment] {
        &self.pending_files
    }

    fn remove_pending_file(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < self.pending_files.len() {
            self.pending_files.remove(index);
        }
        cx.notify();
    }

    fn pick_files(&mut self, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: true, prompt: None });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picked.await {
                let _ = this.update(cx, |this, cx| this.attach_paths(paths, cx));
            }
        })
        .detach();
    }

    /// Starts editing a saved conversation's title in the sidebar.
    fn start_rename(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(title) = self.conversations.iter().find(|conversation| conversation.id == id).map(|c| c.title.clone()) else {
            return;
        };
        let field = cx.new(|cx| InputState::new(window, cx));
        field.update(cx, |field, cx| {
            field.set_value(title, window, cx);
            field.focus(window, cx);
        });
        self._rename_subscription = Some(cx.subscribe_in(&field, window, |this, field, event: &InputEvent, _, cx| match event {
            InputEvent::PressEnter { .. } => {
                let title = field.read(cx).value().trim().to_string();
                this.rename(&title, cx);
            }
            // Clicking away abandons the edit.
            InputEvent::Blur => this.cancel_rename(cx),
            _ => {}
        }));
        self.confirming_delete = None;
        self.renaming = Some((id, field));
        cx.notify();
    }

    fn cancel_rename(&mut self, cx: &mut Context<Self>) {
        self.renaming = None;
        self._rename_subscription = None;
        cx.notify();
    }

    /// Gives the conversation being renamed its new title. An empty title
    /// leaves the old one.
    fn rename(&mut self, title: &str, cx: &mut Context<Self>) {
        if let (Some((id, _)), Some(store), false) = (self.renaming.take(), &self.store, title.is_empty()) {
            match store.rename_conversation(id, title) {
                Ok(()) => self.refresh_conversations(),
                Err(error) => self.storage_error = Some(crate::t!("orba.chat.rename_failed", error = format!("{error:#}"))),
            }
        }
        self.cancel_rename(cx);
    }

    /// Deletes a saved conversation and its messages for good. If it is the
    /// one on screen, the view is cleared.
    pub fn delete_conversation(&mut self, id: i64, cx: &mut Context<Self>) {
        self.confirming_delete = None;
        let Some(store) = self.store.clone() else { return };
        if self.conversation == Some(id) {
            if self.is_streaming() {
                self.stop(cx);
            }
            self.clear(cx);
        }
        self.deleted.insert(id);
        match store.delete_conversation(id) {
            Ok(()) => self.refresh_conversations(),
            Err(error) => self.storage_error = Some(crate::t!("orba.chat.delete_failed", error = format!("{error:#}"))),
        }
        cx.notify();
    }

    fn toggle_thinking(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(Row::Thinking { open, .. }) = self.rows.get_mut(index) {
            *open = !*open;
            self.scroller.update(cx, |scroller, cx| scroller.remeasure_items(index..index + 1, cx));
        }
        cx.notify();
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
                if let Some((call, answer)) = self.early_approvals.remove(&id) {
                    self.request_approval(call, answer, cx);
                }
            }
            Ok(AgentEvent::ToolResult(ToolResult { call_id, output, is_error })) => {
                self.update_tool_row(&call_id, "tool", cx, |tool| {
                    tool.result = Some((preview(&output), is_error));
                    tool.awaiting_approval = false;
                });
            }
            Ok(AgentEvent::Thinking(delta)) => {
                let index = self.rows.len().saturating_sub(1);
                match self.rows.last_mut() {
                    Some(Row::Thinking { text, .. }) if index >= self.reply_start => {
                        text.push_str(&delta);
                        self.scroller.update(cx, |scroller, cx| scroller.remeasure_items(index..index + 1, cx));
                    }
                    _ => self.push_row(Row::Thinking { text: delta, open: false }, cx),
                }
            }
            Ok(AgentEvent::Usage(usage)) => {
                self.usage.add(&usage);
                if let Some(conversation) = self.conversation {
                    let used = TokenCounts {
                        input: usage.input_tokens,
                        output: usage.output_tokens,
                        cache_read: usage.cache_read_tokens,
                        cache_write: usage.cache_write_tokens,
                    };
                    self.queue(Write::Usage { conversation, used });
                }
            }
            Ok(AgentEvent::Context(context)) => self.context = Some(context),
            Ok(AgentEvent::Done { messages }) => {
                self.transcript = messages;
                self.transcript_synced = true;
            }
            // Shown under the reply without becoming part of the conversation,
            // so it is neither saved nor sent back to the model.
            Err(error) => {
                let note = format!("\n\n**{}** {error:#}", crate::locale::t("orba.chat.error"));
                let text = self.reply_row(cx).0.clone();
                text.update(cx, |text, cx| text.push_str(&note, cx));
            }
        }
        cx.notify();
    }

    /// Pauses on a tool call until the user approves or declines it on its card.
    ///
    /// The request comes straight from the agent, on a different path from
    /// the reply's events, and can overtake them when the model is fast. It
    /// waits its turn, so the card appears after the text that led to it.
    fn request_approval(&mut self, call: ToolCall, answer: oneshot::Sender<bool>, cx: &mut Context<Self>) {
        let shown = self.rows.iter().any(|row| matches!(row, Row::Tool(tool) if tool.id == call.id && tool.input.is_some()));
        if !shown {
            self.early_approvals.insert(call.id.clone(), (call, answer));
            return;
        }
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
        self.early_approvals.clear();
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
        if prompt.is_empty() && self.pending_files.is_empty() {
            return;
        }
        self.input.update(cx, |input, cx| input.set_value("", window, cx));
        self.attach_error = None;
        let files = std::mem::take(&mut self.pending_files);
        let message = if files.is_empty() { ChatMessage::user(prompt) } else { ChatMessage::user_with(prompt, files) };
        self.show_message(&message, cx);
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
        if let Some(system) = &self.system {
            agent = agent.system(system.clone());
        }
        // Lets an Orba server add up this chat's usage.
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
        None if tool.awaiting_approval => (crate::locale::t("orba.chat.tool.needs_approval"), theme.foreground),
        None if tool.stopped => (crate::locale::t("orba.chat.tool.stopped"), theme.muted_foreground),
        None => (crate::locale::t("orba.chat.tool.running"), theme.muted_foreground),
        Some((_, false)) => (crate::locale::t("orba.chat.tool.done"), theme.muted_foreground),
        Some((_, true)) => (crate::locale::t("orba.chat.tool.failed"), theme.danger),
    };
    let decide = |approved: bool| {
        let shell = shell.clone();
        let id = tool.id.clone();
        move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
            let _ = shell.update(cx, |shell, cx| shell.resolve_approval(&id, approved, cx));
        }
    };
    div()
        .id(SharedString::from(format!("orba-chat-tool-{}", tool.id)))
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
                            .label(crate::locale::t("orba.chat.allow"))
                            .on_click(decide(true)),
                    )
                    .child(
                        Button::new(SharedString::from(format!("decline-{}", tool.id)))
                            .label(crate::locale::t("orba.chat.decline"))
                            .on_click(decide(false)),
                    ),
            )
        })
}

impl Render for ChatShell {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let streaming = self.is_streaming();
        let offered = if streaming { Vec::new() } else { self.offered_commands(cx) };
        let shell = cx.entity().downgrade();

        let history = MessageScroller::new("orba-chat", self.scroller.clone(), move |ix, _, cx| {
            // Only the rows on screen are asked for, so only they are
            // copied out, however long the conversation is.
            let Some(row) = shell.upgrade().and_then(|shell| shell.read(cx).rows.get(ix).cloned()) else {
                return div().into_any_element();
            };
            match &row {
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
                Row::Files(files) => div()
                    .h_flex()
                    .flex_wrap()
                    .justify_end()
                    .gap_2()
                    .px_3()
                    .py_1()
                    .children(files.iter().enumerate().map(|(file_ix, file)| {
                        let shown = div()
                            .id(("orba-chat-file", (ix * 1000 + file_ix) as u64))
                            .test_support()
                            .role(gpui_kit::Role::Image)
                            .aria_label(file.name.clone());
                        match &file.image {
                            Some(image) => shown.child(img(image.clone()).max_h(rems(11.25)).max_w(rems(17.5)).rounded(cx.theme().radius)),
                            None => shown
                                .px_2()
                                .py_1()
                                .rounded(cx.theme().radius)
                                .border_1()
                                .border_color(cx.theme().border)
                                .text_sm()
                                .child(file.name.clone()),
                        }
                    }))
                    .into_any_element(),
                Row::Thinking { text, open } => {
                    let toggle = {
                        let shell = shell.clone();
                        move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                            let _ = shell.update(cx, |shell, cx| shell.toggle_thinking(ix, cx));
                        }
                    };
                    div()
                        .v_flex()
                        .gap_1()
                        .px_3()
                        .py_1()
                        .text_color(cx.theme().muted_foreground)
                        .child(
                            div()
                                .id(("orba-chat-thinking", ix as u64))
                                .test_support()
                                .role(gpui_kit::Role::Button)
                                .aria_label(crate::locale::t("orba.chat.thinking"))
                                .text_xs()
                                .child(if *open { "\u{25be} Thinking" } else { "\u{25b8} Thinking" })
                                .on_click(toggle),
                        )
                        .when(*open, |this| {
                            this.child(
                                div()
                                    .id(("orba-chat-thinking-text", ix as u64))
                                    .test_support()
                                    .pl_3()
                                    .border_l_2()
                                    .border_color(cx.theme().border)
                                    .text_sm()
                                    .child(SharedString::from(text.clone())),
                            )
                        })
                        .into_any_element()
                }
            }
        })
        .flex_1()
        .min_h_0();

        let action = if streaming {
            Button::new("orba-chat-stop")
                .label(crate::locale::t("orba.chat.stop"))
                .on_click(cx.listener(|this, _, _, cx| this.stop(cx)))
        } else {
            Button::new("orba-chat-send")
                .primary()
                .label(crate::locale::t("orba.chat.send"))
                .on_click(cx.listener(|this, _, window, cx| this.send(window, cx)))
        };

        let header = div()
            .h_flex()
            .justify_between()
            .items_center()
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(div().children(usage_label(&self.usage).or_else(|| self.context.as_ref().map(context_label)).map(|label| {
                div()
                    .id("orba-chat-usage")
                    .test_support()
                    .aria_label(label.clone())
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(label)
            })))
            .child(
                Button::new("orba-chat-new")
                    .label(crate::locale::t("orba.chat.new"))
                    .on_click(cx.listener(|this, _, window, cx| this.new_chat(window, cx))),
            );

        let sidebar = self.store.is_some().then(|| {
            let current = self.conversation;
            div()
                .id("orba-chat-conversations")
                .v_flex()
                .flex_none()
                .w(rems(15.))
                .h_full()
                .gap_1()
                .p_2()
                .overflow_y_scroll()
                .border_r_1()
                .border_color(cx.theme().border)
                .bg(cx.theme().sidebar)
                .children(self.conversations.iter().map(|conversation| {
                    let id = conversation.id;
                    let selected = current == Some(id);
                    let row = div()
                        .id(("orba-chat-conversation", id as u64))
                        .test_support()
                        .role(gpui_kit::Role::Button)
                        .aria_label(conversation.title.clone())
                        .aria_selected(selected)
                        .v_flex()
                        .gap_1()
                        .px_2()
                        .py_1p5()
                        .rounded(cx.theme().radius)
                        .text_sm()
                        .when(selected, |this| this.bg(cx.theme().sidebar_accent).font_medium())
                        .hover(|this| this.bg(cx.theme().sidebar_accent))
                        .on_click(cx.listener(move |this, _, window, cx| this.open_conversation(id, window, cx)));
                    match &self.renaming {
                        Some((renaming, field)) if *renaming == id => {
                            return row.child(Input::new(field).id("orba-chat-rename-input").small());
                        }
                        _ => {}
                    }
                    let row = row.child(div().truncate().child(SharedString::from(conversation.title.clone())));
                    if self.confirming_delete == Some(id) {
                        // Deleting cannot be undone, so it takes a second click.
                        return row.child(
                            div()
                                .h_flex()
                                .gap_1()
                                .child(
                                    Button::new("orba-chat-delete-confirm")
                                        .danger()
                                        .xsmall()
                                        .label(crate::locale::t("orba.chat.delete_for_good"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.delete_conversation(id, cx);
                                        })),
                                )
                                .child(Button::new("orba-chat-delete-cancel").xsmall().label("Keep").on_click(cx.listener(
                                    |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.confirming_delete = None;
                                        cx.notify();
                                    },
                                ))),
                        );
                    }
                    // The open conversation offers its own controls.
                    row.when(selected, |this| {
                        this.child(
                            div()
                                .h_flex()
                                .gap_1()
                                .child(
                                    Button::new("orba-chat-rename")
                                        .ghost()
                                        .xsmall()
                                        .label(crate::locale::t("orba.chat.rename"))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            cx.stop_propagation();
                                            this.start_rename(id, window, cx);
                                        })),
                                )
                                .child(Button::new("orba-chat-delete").ghost().xsmall().label("Delete").on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.confirming_delete = Some(id);
                                        cx.notify();
                                    },
                                ))),
                        )
                    })
                }))
        });

        let main = div()
            .v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(header)
            .child(history)
            .when(self.rows.is_empty() && !self.suggestions.is_empty(), |this| {
                this.child(div().h_flex().flex_wrap().gap_2().px_3().pb_2().children(self.suggestions.iter().enumerate().map(|(index, text)| {
                    let prompt = text.clone();
                    Button::new(("orba-chat-suggestion", index as u64)).small().label(text.clone()).on_click(cx.listener(move |this, _, window, cx| this.send_text(&prompt, window, cx)))
                })))
            })
            .when_some(self.storage_error.clone(), |this, error| {
                this.child(div().px_3().py_1().text_sm().text_color(cx.theme().danger).child(error))
            })
            .when_some(self.attach_error.clone(), |this, error| {
                this.child(
                    div()
                        .id("orba-chat-attach-error")
                        .test_support()
                        .aria_label(error.clone())
                        .px_3()
                        .py_1()
                        .text_sm()
                        .text_color(cx.theme().danger)
                        .child(error),
                )
            })
            .when(!self.pending_files.is_empty(), |this| {
                this.child(div().h_flex().flex_wrap().gap_2().px_3().pt_2().children(self.pending_files.iter().enumerate().map(
                    |(index, file)| {
                        let name: SharedString = file.name.clone().unwrap_or_else(|| "attachment".into()).into();
                        div()
                            .id(("orba-chat-attachment", index as u64))
                            .test_support()
                            .aria_label(name.clone())
                            .h_flex()
                            .items_center()
                            .gap_1()
                            .pl_2()
                            .rounded(cx.theme().radius)
                            .border_1()
                            .border_color(cx.theme().border)
                            .text_sm()
                            .child(name)
                            .child(
                                Button::new(("orba-chat-attachment-remove", index as u64))
                                    .ghost()
                                    .xsmall()
                                    .label("\u{d7}")
                                    .on_click(cx.listener(move |this, _, _, cx| this.remove_pending_file(index, cx))),
                            )
                    },
                )))
            })
            // Typing a slash offers the commands the model takes.
            .when(!offered.is_empty(), |this| {
                this.child(div().id("orba-chat-commands").v_flex().mx_3().mb_1().p_1().rounded(cx.theme().radius).border_1().border_color(cx.theme().border).bg(cx.theme().popover).children(
                    offered.iter().enumerate().map(|(index, command)| {
                        let name = command.name.clone();
                        let label = format!("/{}", command.name);
                        div()
                            .id(("orba-chat-command", index))
                            .test_support()
                            .aria_label(label.clone())
                            .h_flex()
                            .gap_2()
                            .px_2()
                            .py_1()
                            .rounded_sm()
                            .text_sm()
                            .hover(|this| this.bg(cx.theme().accent))
                            .on_click(cx.listener(move |this, _, window, cx| this.take_command(&name, window, cx)))
                            .child(div().font_medium().child(label))
                            .children(command.hint.clone().map(|hint| div().text_color(cx.theme().muted_foreground).child(format!("<{hint}>"))))
                            .child(div().flex_1().truncate().text_color(cx.theme().muted_foreground).child(command.description.clone()))
                    }),
                ))
            })
            // Files dragged in from the desktop are attached.
            .on_drop(cx.listener(|this, dropped: &ExternalPaths, _, cx| this.attach_paths(dropped.paths().to_vec(), cx)))
            .child(
                div()
                    .h_flex()
                    .gap_2()
                    .p_3()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(
                        Button::new("orba-chat-attach")
                            .label(crate::locale::t("orba.chat.attach"))
                            .disabled(streaming)
                            .on_click(cx.listener(|this, _, _, cx| this.pick_files(cx))),
                    )
                    .child(
                        div()
                            .flex_1()
                            // Tab takes the first command offered.
                            .capture_action(cx.listener(|this, _: &gpui_kit::component::input::IndentInline, window, cx| {
                                if let Some(first) = this.offered_commands(cx).first() {
                                    let name = first.name.clone();
                                    this.take_command(&name, window, cx);
                                    cx.stop_propagation();
                                }
                            }))
                            .child(Input::new(&self.input).id("orba-chat-input").disabled(streaming)),
                    )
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

/// A conversation as Markdown: `## You` and `## Assistant` turns, tool
/// calls as `<details>` with their input and what they returned.
pub fn transcript_markdown(messages: &[ChatMessage]) -> String {
    // A fence longer than any run of backticks in what it holds.
    let fence = |text: &str| {
        let longest = text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
        "`".repeat(longest.max(2) + 1)
    };
    let mut out = String::new();
    let mut results: HashMap<&str, &ToolResult> = HashMap::new();
    for message in messages {
        for part in &message.parts {
            if let Part::ToolResult(result) = part {
                results.insert(result.call_id.as_str(), result);
            }
        }
    }
    for message in messages {
        let texts: Vec<&str> = message.parts.iter().filter_map(|part| if let Part::Text(text) = part { Some(text.as_str()) } else { None }).collect();
        let calls: Vec<&ToolCall> = message.parts.iter().filter_map(|part| if let Part::ToolCall(call) = part { Some(call) } else { None }).collect();
        if texts.iter().all(|t| t.trim().is_empty()) && calls.is_empty() {
            continue;
        }
        out.push_str(match message.role {
            Role::User => "## You\n\n",
            _ => "## Assistant\n\n",
        });
        for text in texts.iter().filter(|t| !t.trim().is_empty()) {
            out.push_str(text.trim());
            out.push_str("\n\n");
        }
        for call in calls {
            let input = serde_json::to_string_pretty(&call.input).unwrap_or_default();
            out.push_str(&format!("<details><summary>{}</summary>\n\n", call.name));
            let f = fence(&input);
            out.push_str(&format!("{f}json\n{input}\n{f}\n\n"));
            if let Some(result) = results.get(call.id.as_str()) {
                let f = fence(&result.output);
                let label = if result.is_error { "Failed:" } else { "Result:" };
                out.push_str(&format!("{label}\n\n{f}\n{}\n{f}\n\n", result.output.trim_end()));
            }
            out.push_str("</details>\n\n");
        }
    }
    out
}
