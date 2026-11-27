//! Coding agents that run as their own program, used as a chat model.
//!
//! Claude Code, Codex, Gemini CLI and others can be driven by another app
//! over the [Agent Client Protocol](https://agentclientprotocol.com), the
//! same way the Zed editor drives them. The agent is started as a child
//! process and keeps its own tools, its own sign-in and its own judgement
//! about what to do; this crate shows what it does and asks the user when
//! it wants permission.
//!
//! ```no_run
//! use forge_acp::AcpAgent;
//! use forge_ai::{Agent, ChatMessage};
//!
//! // Uses the Claude Code the user is already signed in to.
//! let claude = AcpAgent::claude_code().cwd("/path/to/project");
//! let events = Agent::new(std::sync::Arc::new(claude)).run(vec![ChatMessage::user("What does this project do?")]);
//! ```
//!
//! An [`AcpAgent`] is a [`ChatModel`], so it goes anywhere a model does:
//! a chat view shows its replies, its reasoning, each tool it uses, and
//! the approve and decline buttons when it asks to change something.
//!
//! The agent's slash commands are offered as the user types `/`, and how
//! full its memory is and what the conversation has cost are reported as
//! it goes. Its model and mode can be chosen where it offers a choice:
//!
//! ```
//! # use forge_acp::AcpAgent;
//! let agent = AcpAgent::opencode().model("openai/gpt-5.4-mini").mode("plan");
//! ```
//!
//! Version 1 of the protocol is spoken unless [`AcpAgent::protocol`] asks
//! for version 2, which agents offer as a preview.
//!
//! Any other agent that speaks the protocol is one line:
//!
//! ```
//! # use forge_acp::AcpAgent;
//! let agent = AcpAgent::new("My agent", "my-agent").arg("--acp");
//! ```

mod link;
#[doc(hidden)]
pub mod fake;

use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash as _, Hasher as _};
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::Duration;

use anyhow::{anyhow, bail};
use forge_ai::{AgentEvent, AgentStream, ChatMessage, ChatModel, Command, ContextUse, Event, EventStream, Finish, Part, Request, Role, StopReason, ToolCall, ToolResult, Turn, runtime};
use futures::channel::{mpsc, oneshot};
use futures::stream::FuturesUnordered;
use futures::{FutureExt as _, Stream, StreamExt as _};
use serde_json::{Value, json};

use link::{Inbound, Known, Link};

/// An agent that runs as its own program and is spoken to over the Agent
/// Client Protocol. See the [crate docs](crate).
///
/// The program is started the first time it is needed and kept running.
/// Clones share it.
#[derive(Clone)]
pub struct AcpAgent {
    label: String,
    program: String,
    args: Vec<String>,
    env: Vec<(String, String)>,
    cwd: Option<PathBuf>,
    through_shell: bool,
    version: u64,
    /// Settings to choose in each new session: which one, and its value.
    wanted: Vec<(Setting, String)>,
    shared: Arc<Shared>,
}

/// Which of an agent's settings is meant.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Setting {
    /// The one of this kind, such as `model` or `mode`.
    Kind(&'static str),
    /// The one with this id, as the agent names it.
    Id(String),
}

/// One of an agent's settings, as it describes it. See [`AcpAgent::options`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentOption {
    /// The agent's name for the setting, used to change it.
    pub id: String,
    /// What to call it.
    pub name: String,
    /// What kind of setting it is, if the agent says: `model`, `mode`,
    /// `thought_level` and so on.
    pub kind: Option<String>,
    /// Its value now. `true` or `false` for a switch.
    pub current: String,
    /// The values it can take, each with what to call it. Empty for a switch.
    pub choices: Vec<(String, String)>,
}

#[derive(Default)]
struct Shared {
    /// The running program, once started.
    link: tokio::sync::Mutex<Option<Arc<Link>>>,
    /// The agent's session for each conversation, found by what the
    /// conversation looked like when its last turn ended.
    sessions: Mutex<HashMap<u64, (usize, String)>>,
    /// What the agent has said of its commands and settings.
    known: Arc<Known>,
}

impl AcpAgent {
    /// An agent started by running `program`. `label` is what the user sees.
    pub fn new(label: impl Into<String>, program: impl Into<String>) -> Self {
        Self { label: label.into(), program: program.into(), args: Vec::new(), env: Vec::new(), cwd: None, through_shell: true, version: 1, wanted: Vec::new(), shared: Arc::default() }
    }

    /// An agent started by a whole command line, such as `opencode acp`,
    /// read the way the user's shell reads it.
    pub fn command_line(label: impl Into<String>, line: impl Into<String>) -> Self {
        let mut agent = Self::new(label, line);
        agent.args = vec!["\0line".into()];
        agent
    }

    /// Claude Code, through its adapter, using the sign-in Claude Code
    /// already has on this computer. Needs Node.js.
    pub fn claude_code() -> Self {
        Self::new("Claude Code", "npx").args(["-y", "@agentclientprotocol/claude-agent-acp"])
    }

    /// OpenAI's Codex, through its adapter. Needs Node.js and a Codex sign-in.
    pub fn codex() -> Self {
        Self::new("Codex", "npx").args(["-y", "@zed-industries/codex-acp"])
    }

    /// Google's Gemini CLI, which must be installed and signed in.
    pub fn gemini() -> Self {
        Self::new("Gemini CLI", "gemini").arg("--acp")
    }

    /// OpenCode, which must be installed.
    pub fn opencode() -> Self {
        Self::new("OpenCode", "opencode").arg("acp")
    }

    pub fn arg(mut self, arg: impl Into<String>) -> Self {
        self.args.push(arg.into());
        self
    }

    pub fn args(mut self, args: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.args.extend(args.into_iter().map(Into::into));
        self
    }

    /// Sets a variable in the agent's environment.
    pub fn env(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.env.push((name.into(), value.into()));
        self
    }

    /// The folder the agent works in: where it reads, writes and runs
    /// things. The user's home folder unless set.
    pub fn cwd(mut self, folder: impl Into<PathBuf>) -> Self {
        self.cwd = Some(folder.into());
        self
    }

    /// Starts the program itself rather than through the user's shell.
    /// The shell is the default because an app opened from the Dock or
    /// Start menu does not otherwise see programs installed for the
    /// user, such as `npx`. Windows always starts the program itself.
    pub fn direct(mut self) -> Self {
        self.through_shell = false;
        self
    }

    /// The newest version of the protocol to speak: 1, which is the
    /// default, or 2, which agents offer as a preview. An agent that only
    /// has the older one is spoken to in that.
    pub fn protocol(mut self, version: u16) -> Self {
        self.version = u64::from(version.clamp(1, 2));
        self
    }

    /// The model the agent should use, by the name or the label the agent
    /// gives it. A turn fails, saying what there is, if the agent offers
    /// no such model.
    pub fn model(mut self, model: impl Into<String>) -> Self {
        self.want(Setting::Kind("model"), model.into());
        self
    }

    /// The mode the agent should work in, such as one that only plans.
    pub fn mode(mut self, mode: impl Into<String>) -> Self {
        self.want(Setting::Kind("mode"), mode.into());
        self
    }

    /// Any other setting the agent offers, by its id. See [`options`](Self::options).
    pub fn option(mut self, id: impl Into<String>, value: impl Into<String>) -> Self {
        self.want(Setting::Id(id.into()), value.into());
        self
    }

    fn want(&mut self, setting: Setting, value: String) {
        self.wanted.retain(|(kept, _)| *kept != setting);
        if !value.trim().is_empty() {
            self.wanted.push((setting, value.trim().to_owned()));
        }
    }

    /// The agent's settings as it last described them: empty until it has
    /// started a session, and for agents that offer none.
    pub fn options(&self) -> Vec<AgentOption> {
        self.shared.known.options.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).iter().filter_map(option_from).collect()
    }

    /// Chooses the wanted settings in a session just started. `made` is
    /// what the agent said when it started it.
    async fn settle(&self, link: &Link, session: &str, made: &Value) -> anyhow::Result<()> {
        let known = link.known();
        known.options_from(&made["configOptions"]);
        if made.get("availableCommands").is_some() {
            known.commands_from(&made["availableCommands"]);
        }
        for (setting, value) in &self.wanted {
            let options = self.options();
            let found = options.iter().find(|option| match setting {
                Setting::Kind(kind) => option.kind.as_deref() == Some(kind) || (option.kind.is_none() && option.id == *kind),
                Setting::Id(id) => option.id == *id,
            });
            let what = match setting {
                Setting::Kind(kind) => (*kind).to_owned(),
                Setting::Id(id) => format!("setting `{id}`"),
            };
            // What the agent said under older names for the same things.
            let older = |list: &str, id: &str| -> Vec<(String, String)> {
                made[list][if list == "modes" { "availableModes" } else { "availableModels" }].as_array().into_iter().flatten().filter_map(|entry| Some((entry[id].as_str()?.to_owned(), entry["name"].as_str().unwrap_or_default().to_owned()))).collect()
            };
            let choices = match (found, setting) {
                (Some(option), _) => option.choices.clone(),
                (None, Setting::Kind("mode")) => older("modes", "id"),
                (None, Setting::Kind("model")) => older("models", "modelId"),
                _ => Vec::new(),
            };
            if found.is_none() && choices.is_empty() {
                bail!("{} does not offer a choice of {what}", self.label);
            }
            // A switch takes true or false; anything else, one of its values,
            // given as the agent names it or as it labels it.
            let switch = found.is_some_and(|option| option.choices.is_empty());
            let chosen = if switch {
                value.to_lowercase()
            } else {
                match choices.iter().find(|(id, name)| id == value || name.eq_ignore_ascii_case(value)) {
                    Some((id, _)) => id.clone(),
                    None => {
                        let some: Vec<&str> = choices.iter().take(12).map(|(id, _)| id.as_str()).collect();
                        bail!("{} has no {what} called `{value}`. It offers: {}{}", self.label, some.join(", "), if choices.len() > some.len() { ", and more" } else { "" });
                    }
                }
            };
            let answer = match (found, setting) {
                (Some(option), _) => {
                    let mut ask = json!({ "sessionId": session, "configId": option.id, "value": if switch { json!(chosen == "true") } else { json!(chosen) } });
                    if switch {
                        ask["type"] = "boolean".into();
                    } else if link.version() >= 2 {
                        ask["type"] = "id".into();
                    }
                    link.request("session/set_config_option", ask).await
                }
                (None, Setting::Kind("mode")) => link.request("session/set_mode", json!({ "sessionId": session, "modeId": chosen })).await,
                (None, _) => link.request("session/set_model", json!({ "sessionId": session, "modelId": chosen })).await,
            };
            let answer = answer.map_err(|error| anyhow!("{} would not set its {what} to `{value}`: {error:#}", self.label))?;
            known.options_from(&answer["configOptions"]);
        }
        Ok(())
    }

    fn folder(&self) -> PathBuf {
        self.cwd.clone().or_else(|| std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from)).unwrap_or_else(|| PathBuf::from("/"))
    }

    /// The running program, starting it if it is not running.
    async fn link(&self) -> anyhow::Result<Arc<Link>> {
        let mut held = self.shared.link.lock().await;
        if let Some(link) = held.as_ref().filter(|link| link.alive()) {
            return Ok(link.clone());
        }
        // Whatever sessions the last one held went with it.
        self.shared.sessions.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clear();
        let line = (self.args.first().map(String::as_str) == Some("\0line")).then(|| self.program.clone());
        let link = Link::start(&self.label, &self.program, if line.is_some() { &[] } else { &self.args }, line.as_deref(), &self.env, &self.folder(), self.through_shell, self.version, self.shared.known.clone()).await?;
        *held = Some(link.clone());
        Ok(link)
    }

    async fn drive(&self, turn: Turn, tx: &mpsc::UnboundedSender<anyhow::Result<AgentEvent>>, mut stopped: oneshot::Receiver<()>) -> anyhow::Result<()> {
        // A failed send means the stream was dropped: the stop signal follows.
        let emit = |event: AgentEvent| drop(tx.unbounded_send(Ok(event)));
        let Turn { mut messages, approver } = turn;
        let Some(asked) = messages.last().filter(|message| message.role == Role::User).cloned() else {
            bail!("there is no message from the user to send to {}", self.label);
        };
        let earlier = &messages[..messages.len() - 1];

        let link = self.link().await?;
        // The agent remembers the conversation itself. If it has the one
        // this turn continues, only the new message is sent.
        let known = self.shared.sessions.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).remove(&fingerprint(earlier));
        let (session, fresh) = match known.filter(|(generation, _)| *generation == link.generation()) {
            Some((_, session)) => (session, false),
            None => {
                let made = link.request("session/new", json!({ "cwd": self.folder(), "mcpServers": [] })).await.map_err(|error| link.explain(error))?;
                let session = made["sessionId"].as_str().ok_or_else(|| anyhow!("{} did not name its session", self.label))?.to_owned();
                self.settle(&link, &session, &made).await?;
                (session, true)
            }
        };

        let mut prompt = Vec::new();
        if fresh && !earlier.is_empty() {
            // A conversation begun elsewhere, or before the agent was
            // restarted: it is told what was said.
            prompt.push(json!({ "type": "text", "text": recap(earlier) }));
        }
        prompt.extend(blocks(&asked, link.takes_images()));

        let mut inbound = link.listen(&session);
        let mut answer = Box::pin(link.request("session/prompt", json!({ "sessionId": session, "prompt": prompt })).fuse());
        let mut asking: FuturesUnordered<futures::future::BoxFuture<'static, (Value, Vec<Value>, bool)>> = FuturesUnordered::new();
        let mut waiting: Vec<Value> = Vec::new();
        let mut reply = Reply::default();
        let mut stopping = false;
        // In version 1 the answer to the prompt ends the turn. In version
        // 2 it only says the prompt was taken, and the turn ends when the
        // agent reports that it is idle.
        let ends_with_answer = link.version() < 2;
        let mut answered = false;
        let mut working = false;

        let stop = loop {
            tokio::select! {
                result = &mut answer, if !answered => {
                    let result = result.map_err(|error| link.explain(error))?;
                    answered = true;
                    if ends_with_answer {
                        break result;
                    }
                }
                _ = &mut stopped, if !stopping => {
                    stopping = true;
                    // Whatever was being asked is no longer wanted.
                    asking.clear();
                    for id in waiting.drain(..) {
                        link.respond(id, json!({ "outcome": { "outcome": "cancelled" } })).await;
                    }
                    link.notify("session/cancel", json!({ "sessionId": session })).await;
                }
                // A turn that will not stop is abandoned, not waited on for ever.
                _ = tokio::time::sleep(Duration::from_secs(15)), if stopping => break json!({ "stopReason": "cancelled" }),
                Some((id, options, approved)) = asking.next(), if !asking.is_empty() => {
                    // Unless the agent stopped waiting in the meantime.
                    if waiting.contains(&id) {
                        waiting.retain(|waiting| *waiting != id);
                        link.respond(id, json!({ "outcome": choice(&options, approved) })).await;
                    }
                }
                incoming = inbound.next() => match incoming {
                    Some(Inbound::Update(update)) if update["sessionUpdate"] == "state_update" => {
                        // Idle ends the turn, once the turn has begun: an
                        // idle left over from before the prompt does not.
                        match update["state"].as_str() {
                            Some("idle") if !ends_with_answer && (answered || working) => break update,
                            Some("idle") => {}
                            _ => working = true,
                        }
                    }
                    Some(Inbound::Update(update)) if !stopping => reply.update(&update, &emit),
                    Some(Inbound::Permission { id, params }) if !stopping => {
                        // The card for the tool goes up before the question about it.
                        let tool = subject(&params, &id);
                        reply.update(&tool, &emit);
                        let call = reply.call(tool["toolCallId"].as_str().unwrap_or_default());
                        let options: Vec<Value> = params["options"].as_array().cloned().unwrap_or_default();
                        match &approver {
                            Some(approver) => {
                                let decision = approver.approve(&call);
                                waiting.push(id.clone());
                                asking.push(async move { (id, options, decision.await) }.boxed());
                            }
                            // Nobody to ask: not allowed.
                            None => link.respond(id, json!({ "outcome": choice(&options, false) })).await,
                        }
                    }
                    Some(Inbound::Permission { id, .. }) => link.respond(id, json!({ "outcome": { "outcome": "cancelled" } })).await,
                    Some(Inbound::Withdrawn(id)) => {
                        if waiting.contains(&id) {
                            waiting.retain(|waiting| *waiting != id);
                            link.respond(id, json!({ "outcome": { "outcome": "cancelled" } })).await;
                        }
                    }
                    Some(Inbound::Update(_)) => {}
                    None => bail!("{}", link.explain(anyhow!("{} stopped running", self.label))),
                },
            }
        };
        // Updates sent just before the answer may still be on their way.
        while let Ok(Inbound::Update(update)) = inbound.try_recv() {
            reply.update(&update, &emit);
        }
        link.forget(&session);

        match stop["stopReason"].as_str().unwrap_or("end_turn") {
            "cancelled" => return Ok(()),
            "max_tokens" => bail!("{}'s reply was cut off at its output limit", self.label),
            "max_turn_requests" => bail!("{} stopped after taking as many steps as it allows in one turn", self.label),
            "refusal" => bail!("{} declined to continue", self.label),
            "error" => bail!("{}: {}", self.label, stop["error"]["message"].as_str().unwrap_or("the turn failed")),
            _ => {}
        }
        messages.extend(reply.finish());
        self.shared.sessions.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).insert(fingerprint(&messages), (link.generation(), session));
        emit(AgentEvent::Done { messages });
        Ok(())
    }
}

impl ChatModel for AcpAgent {
    fn name(&self) -> String {
        self.label.clone()
    }

    /// One turn as a plain model would give it: the agent's text, with
    /// what it did along the way left out. Anything it asks permission
    /// for is declined, since there is nobody to ask.
    fn stream(&self, request: Request) -> EventStream {
        let Some(events) = self.run(Turn { messages: request.messages, approver: None }) else { return futures::stream::empty().boxed() };
        events
            .filter_map(|event| async move {
                match event {
                    Ok(AgentEvent::Text(text)) => Some(Ok(Event::Text(text))),
                    Ok(AgentEvent::Thinking(text)) => Some(Ok(Event::Thinking(text))),
                    Ok(AgentEvent::Done { messages }) => {
                        let said: String = messages.iter().rev().take_while(|message| message.role != Role::User || message.parts.iter().all(|part| matches!(part, Part::ToolResult(_)))).filter(|message| message.role == Role::Assistant).map(ChatMessage::text).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("");
                        Some(Ok(Event::Finished(Finish { message: ChatMessage::assistant(said), stop: StopReason::EndTurn })))
                    }
                    Ok(_) => None,
                    Err(error) => Some(Err(error)),
                }
            })
            .boxed()
    }

    fn commands(&self) -> Vec<Command> {
        self.shared.known.commands.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone()
    }

    fn run(&self, turn: Turn) -> Option<AgentStream> {
        let (tx, rx) = mpsc::unbounded();
        let (stop, stopped) = oneshot::channel();
        let agent = self.clone();
        runtime().spawn(async move {
            if let Err(error) = agent.drive(turn, &tx, stopped).await {
                let _ = tx.unbounded_send(Err(error));
            }
        });
        Some(Stoppable { events: rx, _stop: stop }.boxed())
    }
}

/// The events of a turn. Dropping it tells the agent to stop.
struct Stoppable {
    events: mpsc::UnboundedReceiver<anyhow::Result<AgentEvent>>,
    _stop: oneshot::Sender<()>,
}

impl Stream for Stoppable {
    type Item = anyhow::Result<AgentEvent>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.events.poll_next_unpin(cx)
    }
}

/// A number that is the same for the same conversation and, for
/// practical purposes, different for any other.
fn fingerprint(messages: &[ChatMessage]) -> u64 {
    let mut hasher = DefaultHasher::new();
    serde_json::to_string(messages).unwrap_or_default().hash(&mut hasher);
    hasher.finish()
}

/// What was said before, for an agent that was not there for it.
fn recap(messages: &[ChatMessage]) -> String {
    let mut text = String::from("For context, this is the conversation so far. Reply only to the message after it.\n");
    for message in messages {
        let said = message.text();
        if !said.trim().is_empty() {
            text.push_str(&format!("\n{}: {}\n", if message.role == Role::User { "User" } else { "Assistant" }, said.trim()));
        }
    }
    text.push_str("\nEnd of the conversation so far.");
    text
}

/// The user's message as the protocol's content blocks.
fn blocks(message: &ChatMessage, images: bool) -> Vec<Value> {
    let mut blocks = Vec::new();
    for part in &message.parts {
        match part {
            Part::Text(text) if !text.is_empty() => blocks.push(json!({ "type": "text", "text": text })),
            Part::File(file) if images && file.media_type.starts_with("image/") => blocks.push(json!({ "type": "image", "mimeType": file.media_type, "data": &*file.data })),
            // Better said than silently dropped.
            Part::File(file) => blocks.push(json!({ "type": "text", "text": format!("[A file was attached that this agent cannot be sent: {}]", file.name.as_deref().unwrap_or(&file.media_type)) })),
            _ => {}
        }
    }
    blocks
}

/// The option to pick for a yes or a no: for this once if that is
/// offered, since the buttons the user pressed promised no more.
fn choice(options: &[Value], approved: bool) -> Value {
    let wanted: [&str; 2] = if approved { ["allow_once", "allow_always"] } else { ["reject_once", "reject_always"] };
    let found = wanted.iter().find_map(|kind| options.iter().find(|option| option["kind"] == *kind));
    match found.and_then(|option| option.get("optionId")) {
        Some(id) => json!({ "outcome": "selected", "optionId": id }),
        // Nothing offered says what was meant, so nothing is chosen.
        None => json!({ "outcome": "cancelled" }),
    }
}

/// One of the agent's settings, from the way either version describes it.
fn option_from(option: &Value) -> Option<AgentOption> {
    let id = option["configId"].as_str().or(option["id"].as_str())?.to_owned();
    // Choices come as a plain list or gathered under headings.
    let mut choices = Vec::new();
    for entry in option["options"].as_array().into_iter().flatten() {
        let inner = entry["options"].as_array();
        for choice in inner.map_or_else(|| vec![entry], |inner| inner.iter().collect()) {
            if let Some(value) = choice["value"].as_str() {
                choices.push((value.to_owned(), choice["name"].as_str().unwrap_or(value).to_owned()));
            }
        }
    }
    let current = match &option["currentValue"] {
        Value::String(value) => value.clone(),
        Value::Bool(on) => on.to_string(),
        _ => String::new(),
    };
    Some(AgentOption { name: option["name"].as_str().unwrap_or(&id).to_owned(), kind: option["category"].as_str().map(str::to_owned), current, choices, id })
}

/// What a request for permission is about, as an update to the tool it
/// concerns, so that the tool is shown before the question. The two
/// versions of the protocol describe it differently.
fn subject(params: &Value, request: &Value) -> Value {
    let mut tool = match (&params["toolCall"], params["subject"]["type"].as_str()) {
        (call, _) if call.is_object() => call.clone(),
        (_, Some("tool_call")) => params["subject"]["toolCall"].clone(),
        // Something that is not a tool it has announced, such as a command.
        _ => {
            let about = &params["subject"];
            json!({ "toolCallId": about["toolCallId"].as_str().map_or_else(|| format!("permission-{request}"), str::to_owned), "rawInput": about })
        }
    };
    if let Some(fields) = tool.as_object_mut() {
        fields.insert("sessionUpdate".into(), "tool_call_update".into());
        // Version 2 puts what is being asked beside the tool, not in it.
        // It names the tool only if the tool has no name of its own yet.
        if let Some(title) = params["title"].as_str().filter(|_| !fields.get("title").is_some_and(Value::is_string)) {
            fields.insert("askedAs".into(), title.into());
        }
    }
    tool
}

/// One use of a tool, as far as the agent has described it.
#[derive(Default)]
struct Used {
    title: String,
    input: Value,
    content: Value,
    output: Value,
    /// What was last shown, so that it is shown again only when it changes.
    shown: Option<(String, Value)>,
    done: bool,
}

/// What the agent has said and done this turn.
#[derive(Default)]
struct Reply {
    tools: HashMap<String, Used>,
    /// The conversation's new messages, built as events arrive.
    messages: Vec<ChatMessage>,
    said: Vec<Part>,
    results: Vec<Part>,
    /// The text shown so far of each message the agent has named, so
    /// that a message sent again whole is not shown twice.
    shown: HashMap<String, String>,
}

impl Reply {
    fn call(&self, id: &str) -> ToolCall {
        let used = self.tools.get(id);
        ToolCall { id: id.to_owned(), name: used.map(|used| used.title.clone()).filter(|title| !title.is_empty()).unwrap_or_else(|| "Tool".into()), input: used.map(|used| used.input.clone()).filter(|input| !input.is_null()).unwrap_or_else(|| json!({})), malformed_input: None }
    }

    /// Text after tools have finished starts a new message, as it would
    /// from a model whose tools the app ran.
    fn settle(&mut self) {
        if self.results.is_empty() {
            return;
        }
        self.messages.push(ChatMessage { role: Role::Assistant, parts: std::mem::take(&mut self.said) });
        self.messages.push(ChatMessage { role: Role::User, parts: std::mem::take(&mut self.results) });
    }

    fn finish(mut self) -> Vec<ChatMessage> {
        self.settle();
        if !self.said.is_empty() || self.messages.is_empty() {
            self.messages.push(ChatMessage { role: Role::Assistant, parts: self.said });
        }
        self.messages
    }

    fn update(&mut self, update: &Value, emit: &impl Fn(AgentEvent)) {
        let text_of = |content: &Value| match content["type"].as_str() {
            Some("text") => content["text"].as_str().map(str::to_owned),
            Some("resource_link") => Some(format!("[{}]({})", content["name"].as_str().unwrap_or("link"), content["uri"].as_str().unwrap_or_default())),
            _ => None,
        };
        // A whole message, sent to replace what there was of it: what has
        // not been shown yet is the part to show.
        let rest_of = |shown: &mut HashMap<String, String>, kind: &str| -> Option<String> {
            let whole: String = match &update["content"] {
                Value::Array(blocks) => blocks.iter().filter_map(&text_of).collect(),
                block => text_of(block).unwrap_or_default(),
            };
            let key = format!("{kind}:{}", update["messageId"].as_str().unwrap_or_default());
            let had = shown.entry(key).or_default();
            let rest = match whole.strip_prefix(had.as_str()) {
                Some(rest) => rest.to_owned(),
                None => format!("\n{whole}"),
            };
            *had = whole;
            (!rest.is_empty()).then_some(rest)
        };
        let kind = update["sessionUpdate"].as_str().unwrap_or_default();
        // A piece of a named message is remembered as shown.
        if matches!(kind, "agent_message_chunk" | "agent_thought_chunk") {
            if let (Some(id), Some(text)) = (update["messageId"].as_str(), text_of(&update["content"])) {
                self.shown.entry(format!("{}:{id}", kind.trim_end_matches("_chunk"))).or_default().push_str(&text);
            }
        }
        match kind {
            "agent_message" => {
                if let Some(text) = rest_of(&mut self.shown, "agent_message") {
                    self.settle();
                    match self.said.last_mut() {
                        Some(Part::Text(said)) => said.push_str(&text),
                        _ => self.said.push(Part::Text(text.clone())),
                    }
                    emit(AgentEvent::Text(text));
                }
            }
            "agent_thought" => {
                if let Some(text) = rest_of(&mut self.shown, "agent_thought") {
                    emit(AgentEvent::Thinking(text));
                }
            }
            "usage_update" => {
                if let (Some(used), Some(size)) = (update["used"].as_u64(), update["size"].as_u64()) {
                    let cost = update["cost"]["amount"].as_f64().map(|amount| (amount, update["cost"]["currency"].as_str().unwrap_or("USD").to_owned()));
                    emit(AgentEvent::Context(ContextUse { used, size, cost }));
                }
            }
            "notice" => {
                let title = update["title"].as_str().unwrap_or_default();
                let more = update["description"].as_str().map(|more| format!(": {more}")).unwrap_or_default();
                emit(AgentEvent::Thinking(format!("\n{title}{more}\n")));
            }
            "tool_call_content_chunk" => {
                if let Some(used) = update["toolCallId"].as_str().and_then(|id| self.tools.get_mut(id)) {
                    match &mut used.content {
                        Value::Array(content) => content.push(update["content"].clone()),
                        content => *content = json!([update["content"]]),
                    }
                }
            }
            "agent_message_chunk" => {
                if let Some(text) = text_of(&update["content"]).filter(|text| !text.is_empty()) {
                    self.settle();
                    match self.said.last_mut() {
                        Some(Part::Text(said)) => said.push_str(&text),
                        _ => self.said.push(Part::Text(text.clone())),
                    }
                    emit(AgentEvent::Text(text));
                }
            }
            "agent_thought_chunk" => {
                if let Some(text) = text_of(&update["content"]) {
                    emit(AgentEvent::Thinking(text));
                }
            }
            "plan" | "plan_update" => {
                let entries = if kind == "plan" { &update["entries"] } else { &update["plan"]["entries"] };
                let steps: Vec<String> = entries
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|entry| {
                        let mark = match entry["status"].as_str() {
                            Some("completed") => "\u{2611}",
                            Some("in_progress") => "\u{25b6}",
                            _ => "\u{2610}",
                        };
                        format!("{mark} {}", entry["content"].as_str().unwrap_or_default())
                    })
                    .collect();
                if !steps.is_empty() {
                    emit(AgentEvent::Thinking(format!("\nPlan:\n{}\n", steps.join("\n"))));
                }
            }
            "tool_call" | "tool_call_update" => {
                let Some(id) = update["toolCallId"].as_str() else { return };
                let used = self.tools.entry(id.to_owned()).or_default();
                if let Some(title) = update["title"].as_str() {
                    used.title = title.to_owned();
                }
                if let Some(asked) = update["askedAs"].as_str().filter(|_| used.title.is_empty()) {
                    used.title = asked.to_owned();
                }
                for (field, kept) in [("rawInput", &mut used.input), ("content", &mut used.content), ("rawOutput", &mut used.output)] {
                    if update.get(field).is_some_and(|value| !value.is_null()) {
                        *kept = update[field].clone();
                    }
                }
                let showing = (used.title.clone(), used.input.clone());
                let changed = used.shown.as_ref() != Some(&showing);
                let status = update["status"].as_str().unwrap_or_default().to_owned();
                let finished = matches!(status.as_str(), "completed" | "failed" | "cancelled") && !used.done;
                if finished {
                    used.done = true;
                }
                let first = used.shown.is_none();
                used.shown = Some(showing);
                let output = finished.then(|| outcome(used));
                let call = self.call(id);
                if changed {
                    if first {
                        self.settle();
                        self.said.push(Part::ToolCall(call.clone()));
                    } else if let Some(Part::ToolCall(kept)) = self.said.iter_mut().chain(self.messages.iter_mut().flat_map(|message| &mut message.parts)).find(|part| matches!(part, Part::ToolCall(kept) if kept.id == id)) {
                        *kept = call.clone();
                    }
                    emit(AgentEvent::ToolCall(call));
                }
                if let Some(output) = output {
                    let result = ToolResult { call_id: id.to_owned(), output: if status == "cancelled" { "Cancelled.".to_owned() } else { output }, is_error: status != "completed" };
                    self.results.push(Part::ToolResult(result.clone()));
                    emit(AgentEvent::ToolResult(result));
                }
            }
            // Notes on the session itself: its title, its commands, how
            // full its memory is. Nothing a chat shows.
            _ => {}
        }
    }
}

/// What a finished tool produced, as text.
fn outcome(used: &Used) -> String {
    let mut parts = Vec::new();
    for item in used.content.as_array().into_iter().flatten() {
        match item["type"].as_str() {
            Some("content") => {
                if let Some(text) = item["content"]["text"].as_str() {
                    parts.push(text.to_owned());
                }
            }
            // Version 2: the files touched, and the change as a patch.
            Some("diff") if item["changes"].is_array() => {
                let files: Vec<String> = item["changes"].as_array().into_iter().flatten().map(|change| format!("{} {}", change["operation"].as_str().unwrap_or("changed"), change["path"].as_str().unwrap_or("a file"))).collect();
                let patch: String = item["patch"]["text"].as_str().unwrap_or_default().lines().take(80).collect::<Vec<_>>().join("\n");
                parts.push(format!("{}\n{patch}", files.join("\n")).trim().to_owned());
            }
            Some("diff") => {
                let mut diff = format!("Changed {}", item["path"].as_str().unwrap_or("a file"));
                for (mark, text) in [("-", item["oldText"].as_str()), ("+", item["newText"].as_str())] {
                    for line in text.unwrap_or_default().lines().take(40) {
                        diff.push_str(&format!("\n{mark} {line}"));
                    }
                }
                parts.push(diff);
            }
            Some("terminal") => parts.push("(ran in a terminal)".to_owned()),
            _ => {}
        }
    }
    if parts.is_empty() && !used.output.is_null() {
        parts.push(match &used.output {
            Value::String(text) => text.clone(),
            other => serde_json::to_string_pretty(other).unwrap_or_default(),
        });
    }
    if parts.is_empty() { "Done.".to_owned() } else { parts.join("\n") }
}
