use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, bail};
use futures::channel::mpsc;
use futures::future::{BoxFuture, join_all};
use futures::stream::BoxStream;
use futures::{FutureExt as _, StreamExt as _};
use serde_json::json;

use crate::{
    ChatMessage, ChatModel, Event, Part, Request, Role, StopReason, Tool, ToolCall, ToolResult, Usage, runtime,
};

/// Decides whether a tool call that needs approval may run, typically by asking the user.
pub trait Approver: Send + Sync + 'static {
    fn approve(&self, call: &ToolCall) -> BoxFuture<'static, bool>;
}

impl<F, Fut> Approver for F
where
    F: Fn(&ToolCall) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = bool> + Send + 'static,
{
    fn approve(&self, call: &ToolCall) -> BoxFuture<'static, bool> {
        self(call).boxed()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum AgentEvent {
    /// Reply text to append.
    Text(String),
    /// The model began a tool call; its input is still streaming.
    ToolCallStarted { id: String, name: String },
    /// A tool call is complete and about to be approved and run.
    ToolCall(ToolCall),
    ToolResult(ToolResult),
    /// A piece of the model's reasoning, to show while it works.
    Thinking(String),
    /// What one model call of the run consumed, sent when that call ends.
    Usage(Usage),
    /// How full the conversation's memory is and what it has cost, from
    /// an agent that keeps count itself. Each one replaces the last.
    Context(ContextUse),
    /// The run ended normally. `messages` is the whole conversation, including
    /// everything the run added; keep it for the next run.
    Done { messages: Vec<ChatMessage> },
}

/// How much of its memory a conversation has filled, as told by an agent
/// that runs its own turns. See [`AgentEvent::Context`].
#[derive(Clone, Debug, PartialEq)]
pub struct ContextUse {
    /// Tokens in the conversation's memory now.
    pub used: u64,
    /// The most it holds.
    pub size: u64,
    /// What the conversation has cost so far, if the agent says: an
    /// amount and the currency it is in, such as `USD`.
    pub cost: Option<(f64, String)>,
}

/// Something that can be typed after a `/` to a model that takes such
/// commands. See [`ChatModel::commands`](crate::ChatModel::commands).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Command {
    /// Without the `/`.
    pub name: String,
    pub description: String,
    /// What to type after the name, if it takes anything.
    pub hint: Option<String>,
}

/// The events of one agent run. Dropping the stream stops the run after the
/// step in progress.
pub type AgentStream = BoxStream<'static, anyhow::Result<AgentEvent>>;

/// Runs a model in a loop, executing the tools it calls until it gives a final reply.
#[derive(Clone)]
pub struct Agent {
    model: Arc<dyn ChatModel>,
    tools: Vec<Tool>,
    approver: Option<Arc<dyn Approver>>,
    max_turns: usize,
    conversation: Option<String>,
    tool_timeout: Option<Duration>,
    max_tool_output: usize,
    system: Option<String>,
}

impl Agent {
    pub fn new(model: Arc<dyn ChatModel>) -> Self {
        Self {
            model,
            tools: Vec::new(),
            approver: None,
            max_turns: 25,
            conversation: None,
            tool_timeout: Some(Duration::from_secs(120)),
            max_tool_output: 50_000,
            system: None,
        }
    }

    /// Instructions sent with every request of the run, after any the model
    /// was built with: what the app is, what the user is looking at.
    pub fn system(mut self, system: impl Into<String>) -> Self {
        let system = system.into();
        self.system = (!system.trim().is_empty()).then_some(system);
        self
    }

    pub fn tool(mut self, tool: Tool) -> Self {
        self.tools.push(tool);
        self
    }

    pub fn tools(mut self, tools: impl IntoIterator<Item = Tool>) -> Self {
        self.tools.extend(tools);
        self
    }

    /// Sets who approves calls to tools marked [`Tool::requires_approval`].
    pub fn approver(mut self, approver: impl Approver) -> Self {
        self.approver = Some(Arc::new(approver));
        self
    }

    /// The most model turns one run may take before it stops with an error.
    pub fn max_turns(mut self, max_turns: usize) -> Self {
        self.max_turns = max_turns;
        self
    }

    /// How long one tool call may run before it is abandoned and reported
    /// to the model as failed: two minutes unless set, `None` for no limit.
    /// Time spent waiting for the user's approval does not count.
    pub fn tool_timeout(mut self, timeout: Option<Duration>) -> Self {
        self.tool_timeout = timeout;
        self
    }

    /// The most characters of a tool's output the model is sent, 50,000
    /// unless set. Longer output is cut and marked as cut. Everything a tool
    /// returns is paid for again on every later turn, so one oversized
    /// result can dominate the cost of a whole conversation.
    pub fn max_tool_output(mut self, characters: usize) -> Self {
        self.max_tool_output = characters;
        self
    }

    /// Names the chat this run belongs to, so an Orba server can add up its
    /// usage. See [`Request::conversation`].
    pub fn conversation(mut self, id: impl Into<String>) -> Self {
        self.conversation = Some(id.into());
        self
    }

    /// Continues `messages` until the model gives a final reply.
    pub fn run(&self, messages: Vec<ChatMessage>) -> AgentStream {
        // A model that is itself an agent runs the turn with its own tools.
        if let Some(stream) = self.model.run(crate::Turn { messages: messages.clone(), approver: self.approver.clone() }) {
            return stream;
        }
        let (tx, rx) = mpsc::unbounded();
        let agent = self.clone();
        runtime().spawn(async move {
            if let Err(error) = agent.drive(messages, &tx).await {
                let _ = tx.unbounded_send(Err(error));
            }
        });
        rx.boxed()
    }

    async fn drive(
        &self,
        mut messages: Vec<ChatMessage>,
        tx: &mpsc::UnboundedSender<anyhow::Result<AgentEvent>>,
    ) -> anyhow::Result<()> {
        // A failed send means the stream was dropped: stop quietly.
        macro_rules! emit {
            ($event:expr) => {
                if tx.unbounded_send(Ok($event)).is_err() {
                    return Ok(());
                }
            };
        }
        let specs: Vec<_> = self.tools.iter().map(|tool| tool.spec.clone()).collect();

        for _ in 0..self.max_turns {
            let mut stream = self.model.stream(Request {
                messages: messages.clone(),
                tools: specs.clone(),
                conversation: self.conversation.clone(),
                system: self.system.clone(),
                ..Request::default()
            });
            let mut finish = None;
            let mut usage = None;
            while let Some(event) = stream.next().await {
                match event? {
                    Event::Text(text) => emit!(AgentEvent::Text(text)),
                    Event::ToolCallStarted { id, name } => emit!(AgentEvent::ToolCallStarted { id, name }),
                    Event::Thinking(text) => emit!(AgentEvent::Thinking(text)),
                    Event::Usage(latest) => usage = Some(latest),
                    // Already part of the finished message.
                    Event::Opaque(_) => {}
                    Event::Finished(done) => finish = Some(done),
                }
            }
            if let Some(usage) = usage {
                emit!(AgentEvent::Usage(usage));
            }
            let finish = finish.ok_or_else(|| anyhow!("the model's reply ended without finishing"))?;
            let calls: Vec<ToolCall> = finish.message.tool_calls().cloned().collect();

            match finish.stop {
                // A cut-off reply can hold a truncated tool call that still
                // parses, so nothing from this turn is run or kept.
                StopReason::MaxTokens => bail!("the reply was cut off at the output limit"),
                StopReason::Pause => {
                    messages.push(finish.message);
                    continue;
                }
                StopReason::EndTurn | StopReason::ToolUse => messages.push(finish.message),
            }
            if calls.is_empty() {
                emit!(AgentEvent::Done { messages });
                return Ok(());
            }

            for call in &calls {
                emit!(AgentEvent::ToolCall(call.clone()));
            }
            // Calls from one turn are independent, so they run together. All of
            // their results go back in a single message.
            let results = join_all(calls.iter().map(|call| self.execute(call))).await;
            for result in &results {
                emit!(AgentEvent::ToolResult(result.clone()));
            }
            messages.push(ChatMessage {
                role: Role::User,
                parts: results.into_iter().map(Part::ToolResult).collect(),
            });
        }
        bail!("stopped after {} turns without a final reply", self.max_turns)
    }

    /// Cuts output that is longer than the model should be sent, keeping
    /// the start and saying how much is missing.
    fn fit(&self, output: String) -> String {
        let total = output.chars().count();
        if total <= self.max_tool_output {
            return output;
        }
        let kept: String = output.chars().take(self.max_tool_output).collect();
        format!("{kept}\n\n[Output cut: the first {} of {total} characters are shown.]", self.max_tool_output)
    }

    /// Runs one tool call. Every failure becomes an error result for the model
    /// rather than ending the run, so it can correct itself.
    async fn execute(&self, call: &ToolCall) -> ToolResult {
        let outcome: Result<String, String> = async {
            if let Some(raw) = &call.malformed_input {
                return Err(json!({ "INVALID_JSON": raw }).to_string());
            }
            let Some(tool) = self.tools.iter().find(|tool| tool.spec.name == call.name) else {
                return Err(format!("there is no tool named `{}`", call.name));
            };
            if tool.requires_approval {
                let approved = match &self.approver {
                    Some(approver) => approver.approve(call).await,
                    None => return Err("this tool needs approval, and this app cannot ask for it".into()),
                };
                if !approved {
                    return Err("the user declined this tool call".into());
                }
            }
            // A tool that panics must not take the whole run down with it.
            let Ok(started) = catch_unwind(AssertUnwindSafe(|| (tool.handler)(call.input.clone()))) else {
                return Err("the tool crashed".into());
            };
            let running = AssertUnwindSafe(started).catch_unwind();
            let finished = match self.tool_timeout {
                Some(limit) => match tokio::time::timeout(limit, running).await {
                    Ok(finished) => finished,
                    Err(_) => return Err(format!("the tool did not finish within {} seconds", limit.as_secs())),
                },
                None => running.await,
            };
            match finished {
                Ok(result) => result.map(|output| self.fit(output)).map_err(|error| format!("{error:#}")),
                Err(_) => Err("the tool crashed".into()),
            }
        }
        .await;
        let (output, is_error) = match outcome {
            Ok(output) => (output, false),
            Err(error) => (error, true),
        };
        ToolResult { call_id: call.id.clone(), output, is_error }
    }
}
