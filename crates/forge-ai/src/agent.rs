use std::sync::Arc;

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
    /// What one model call of the run consumed, sent when that call ends.
    Usage(Usage),
    /// The run ended normally. `messages` is the whole conversation, including
    /// everything the run added; keep it for the next run.
    Done { messages: Vec<ChatMessage> },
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
}

impl Agent {
    pub fn new(model: Arc<dyn ChatModel>) -> Self {
        Self { model, tools: Vec::new(), approver: None, max_turns: 25, conversation: None }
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

    /// Names the chat this run belongs to, so a Forge server can add up its
    /// usage. See [`Request::conversation`].
    pub fn conversation(mut self, id: impl Into<String>) -> Self {
        self.conversation = Some(id.into());
        self
    }

    /// Continues `messages` until the model gives a final reply.
    pub fn run(&self, messages: Vec<ChatMessage>) -> AgentStream {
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
                ..Request::default()
            });
            let mut finish = None;
            let mut usage = None;
            while let Some(event) = stream.next().await {
                match event? {
                    Event::Text(text) => emit!(AgentEvent::Text(text)),
                    Event::ToolCallStarted { id, name } => emit!(AgentEvent::ToolCallStarted { id, name }),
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
            (tool.handler)(call.input.clone()).await.map_err(|error| format!("{error:#}"))
        }
        .await;
        let (output, is_error) = match outcome {
            Ok(output) => (output, false),
            Err(error) => (error, true),
        };
        ToolResult { call_id: call.id.clone(), output, is_error }
    }
}
