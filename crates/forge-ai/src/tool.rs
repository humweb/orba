use std::future::Future;
use std::sync::Arc;

use anyhow::anyhow;
use futures::FutureExt as _;
use futures::future::BoxFuture;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde::de::DeserializeOwned;
use serde_json::Value;

/// How a tool is described to the model.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ToolSpec {
    pub name: String,
    /// Tells the model what the tool does and when to call it.
    pub description: String,
    /// JSON Schema for the tool's input object.
    pub input_schema: Value,
}

type Handler = Arc<dyn Fn(Value) -> BoxFuture<'static, anyhow::Result<String>> + Send + Sync>;

/// A function the model can call.
#[derive(Clone)]
pub struct Tool {
    pub(crate) spec: ToolSpec,
    pub(crate) requires_approval: bool,
    pub(crate) handler: Handler,
}

/// Input type for tools that take no arguments.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct NoArgs {}

impl Tool {
    /// A tool whose input is the type `A`. The schema shown to the model is
    /// generated from `A`, and input that does not deserialize into `A` is
    /// rejected and reported back to the model without calling `run`.
    pub fn new<A, F, Fut>(name: impl Into<String>, description: impl Into<String>, run: F) -> Self
    where
        A: DeserializeOwned + JsonSchema,
        F: Fn(A) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = anyhow::Result<String>> + Send + 'static,
    {
        let mut schema = serde_json::to_value(schemars::schema_for!(A)).unwrap_or_default();
        if let Some(object) = schema.as_object_mut() {
            // Metadata about the Rust type, not part of the input contract.
            object.remove("$schema");
            object.remove("title");
            object.entry("type").or_insert_with(|| "object".into());
            object.entry("properties").or_insert_with(|| Value::Object(Default::default()));
        }
        Self::raw(name, description, schema, move |input| match serde_json::from_value::<A>(input) {
            Ok(args) => run(args).boxed(),
            Err(error) => futures::future::ready(Err(anyhow!("invalid input: {error}"))).boxed(),
        })
    }

    /// A tool with a hand-written schema. `run` receives the input exactly as
    /// the model produced it and must validate it itself.
    pub fn raw<F, Fut>(
        name: impl Into<String>,
        description: impl Into<String>,
        input_schema: Value,
        run: F,
    ) -> Self
    where
        F: Fn(Value) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = anyhow::Result<String>> + Send + 'static,
    {
        Self {
            spec: ToolSpec { name: name.into(), description: description.into(), input_schema },
            requires_approval: false,
            handler: Arc::new(move |input| run(input).boxed()),
        }
    }

    /// Marks the tool as having side effects: each call must be approved
    /// through the agent's [`crate::Approver`] before it runs, and is refused
    /// if the agent has none.
    pub fn requires_approval(mut self, requires_approval: bool) -> Self {
        self.requires_approval = requires_approval;
        self
    }

    pub fn spec(&self) -> &ToolSpec {
        &self.spec
    }
}
