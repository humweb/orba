//! Lets a plugin's script provide tools the chat model can call.
//!
//! Rust cannot call into a script directly, so the script pulls: it registers
//! its tools, then waits on `next_call()` for the model to use one and
//! answers with `finish()`. A plugin does this through the `forge-tools`
//! module:
//!
//! ```js
//! import { register, next_call, finish } from "forge-tools";
//!
//! register({
//!   name: "shout",
//!   description: "Upper-case some text.",
//!   input_schema: { type: "object", properties: { text: { type: "string" } }, required: ["text"] },
//! });
//!
//! export default class Panel extends View {
//!   init(_props, cx) {
//!     // The task's own `cx` stays valid across each wait. A `cx` kept from
//!     // `render` or an event handler does not, and using one later throws.
//!     cx.spawn(async (cx) => {
//!       for (;;) {
//!         const call = await next_call();
//!         try {
//!           finish(call.id, call.input.text.toUpperCase(), false);
//!         } catch (error) {
//!           finish(call.id, String(error), true);
//!         }
//!       }
//!     });
//!   }
//! }
//! ```
//!
//! The input arrives exactly as the model produced it; the script must check
//! it before use.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{anyhow, bail};
use forge_ai::Tool;
use futures::StreamExt as _;
use futures::channel::{mpsc, oneshot};
use gpui_shell::{HostError, HostModule, HostValue};
use serde_json::Value;

/// The longest tool name model providers accept.
const MAX_TOOL_NAME: usize = 64;

struct Registered {
    name: String,
    description: String,
    input_schema: Value,
}

/// One call from the model, waiting for the script to pick it up.
struct Call {
    id: u64,
    tool: String,
    input: Value,
}

type Answer = oneshot::Sender<Result<String, String>>;

/// What the bridge holds for one running plugin.
struct PluginTools {
    registered: Vec<Registered>,
    calls: mpsc::UnboundedSender<Call>,
    /// Shared with the script's `next_call`, which takes one call at a time.
    queue: Arc<futures::lock::Mutex<mpsc::UnboundedReceiver<Call>>>,
    /// Calls the script has not answered yet. Dropping one fails its caller.
    pending: HashMap<u64, Answer>,
}

/// Connects tools registered by plugin scripts to the agent loop.
#[derive(Clone)]
pub struct ToolBridge {
    plugins: Arc<Mutex<HashMap<String, PluginTools>>>,
    next_id: Arc<AtomicU64>,
    call_timeout: Duration,
}

impl Default for ToolBridge {
    fn default() -> Self {
        Self {
            plugins: Arc::default(),
            next_id: Arc::default(),
            call_timeout: Duration::from_secs(60),
        }
    }
}

impl ToolBridge {
    pub fn new() -> Self {
        Self::default()
    }

    /// How long a script has to answer one call. One minute by default.
    pub fn call_timeout(mut self, timeout: Duration) -> Self {
        self.call_timeout = timeout;
        self
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, PluginTools>> {
        self.plugins.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The `forge-tools` module for one plugin. Creating it starts that
    /// plugin with no tools, discarding anything a previous run registered.
    pub(crate) fn host_module(&self, plugin: &str) -> HostModule {
        let (calls, queue) = mpsc::unbounded();
        let queue = Arc::new(futures::lock::Mutex::new(queue));
        self.lock().insert(
            plugin.to_owned(),
            PluginTools { registered: Vec::new(), calls, queue: queue.clone(), pending: HashMap::new() },
        );

        let (for_register, for_finish) = (self.clone(), self.clone());
        let (register_plugin, finish_plugin) = (plugin.to_owned(), plugin.to_owned());
        HostModule::new("forge-tools")
            .declarations(
                "export function register(tool: { name: string, description: string, input_schema: object }): void;\n\
                 export function next_call(): Promise<{ id: number, tool: string, input: any }>;\n\
                 export function finish(id: number, output: string, is_error: boolean): void;",
            )
            .function("register", move |arguments| {
                let spec = to_json(arguments.value(0)?);
                let name = spec["name"].as_str().filter(|name| !name.is_empty());
                let name = name.ok_or_else(|| HostError::new("register: the tool needs a `name`"))?.to_owned();
                let mut plugins = for_register.lock();
                let Some(tools) = plugins.get_mut(&register_plugin) else {
                    return Err(HostError::new("register: this plugin is no longer running"));
                };
                if tools.registered.iter().any(|tool| tool.name == name) {
                    return Err(HostError::new(format!("register: `{name}` is already registered")));
                }
                tools.registered.push(Registered {
                    name,
                    description: spec["description"].as_str().unwrap_or_default().to_owned(),
                    input_schema: match &spec["input_schema"] {
                        schema @ Value::Object(_) => schema.clone(),
                        _ => serde_json::json!({ "type": "object", "properties": {} }),
                    },
                });
                Ok(HostValue::Null)
            })
            .async_function("next_call", move |_| {
                let queue = queue.clone();
                Ok(Box::pin(async move {
                    // Ends only when the plugin is stopped, which drops the
                    // sender; the script is being torn down by then.
                    match queue.lock().await.next().await {
                        Some(call) => Ok(to_host(&serde_json::json!({
                            "id": call.id,
                            "tool": call.tool,
                            "input": call.input,
                        }))),
                        None => Err(HostError::new("this plugin is no longer running")),
                    }
                }))
            })
            .function("finish", move |arguments| {
                let id = arguments.value(0)?.as_number().unwrap_or(-1.0) as u64;
                let output = match arguments.value(1)? {
                    HostValue::Str(text) => text.clone(),
                    other => to_json(other).to_string(),
                };
                let failed = arguments.get(2).and_then(HostValue::as_bool).unwrap_or(false);
                let answer = for_finish.lock().get_mut(&finish_plugin).and_then(|tools| tools.pending.remove(&id));
                // No waiter means the call already timed out or was answered.
                if let Some(answer) = answer {
                    let _ = answer.send(if failed { Err(output) } else { Ok(output) });
                }
                Ok(HostValue::Null)
            })
    }

    /// Forgets a stopped plugin. Calls it had not answered fail at once.
    pub(crate) fn remove(&self, plugin: &str) {
        self.lock().remove(plugin);
    }

    /// The tools of every running plugin, as `plugin__<plugin>__<tool>`.
    pub(crate) fn tools(&self, requires_approval: bool) -> Vec<Tool> {
        let plugins = self.lock();
        let mut ids: Vec<&String> = plugins.keys().collect();
        ids.sort();
        ids.into_iter()
            .flat_map(|plugin| plugins[plugin].registered.iter().map(move |tool| (plugin, tool)))
            .map(|(plugin, tool)| {
                let (bridge, plugin, remote) = (self.clone(), plugin.clone(), tool.name.clone());
                Tool::raw(tool_name(&plugin, &remote), tool.description.clone(), tool.input_schema.clone(), move |input| {
                    let (bridge, plugin, remote) = (bridge.clone(), plugin.clone(), remote.clone());
                    async move { bridge.call(&plugin, remote, input).await }
                })
                .requires_approval(requires_approval)
            })
            .collect()
    }

    async fn call(&self, plugin: &str, tool: String, input: Value) -> anyhow::Result<String> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (answer, answered) = oneshot::channel();
        {
            let mut plugins = self.lock();
            let Some(tools) = plugins.get_mut(plugin) else {
                bail!("the plugin that provides this tool is not running");
            };
            tools.pending.insert(id, answer);
            let _ = tools.calls.unbounded_send(Call { id, tool: tool.clone(), input });
        }
        let outcome = tokio::time::timeout(self.call_timeout, answered).await;
        match outcome {
            Ok(Ok(Ok(output))) => Ok(output),
            Ok(Ok(Err(error))) => Err(anyhow!("{error}")),
            // The answer channel was dropped: the plugin was stopped.
            Ok(Err(_)) => Err(anyhow!("the plugin was stopped before `{tool}` answered")),
            Err(_) => {
                if let Some(tools) = self.lock().get_mut(plugin) {
                    tools.pending.remove(&id);
                }
                Err(anyhow!("`{tool}` did not answer within {:?}", self.call_timeout))
            }
        }
    }
}

/// The model-side name of a plugin's tool: unique across plugins and limited
/// to the characters and length providers accept.
fn tool_name(plugin: &str, tool: &str) -> String {
    let clean = |text: &str| -> String {
        text.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect()
    };
    // Ids are reverse-domain names; the last part is the readable one.
    let short = plugin.rsplit('.').next().unwrap_or(plugin);
    let mut name = format!("plugin__{}__{}", clean(short), clean(tool));
    name.truncate(MAX_TOOL_NAME);
    name
}

fn to_json(value: &HostValue) -> Value {
    match value {
        HostValue::Null => Value::Null,
        HostValue::Bool(flag) => Value::Bool(*flag),
        // Scripts have one number type; whole numbers go back out as integers
        // so they still satisfy an `integer` schema.
        HostValue::Number(number) if number.fract() == 0.0 && number.abs() < 9.0e15 => Value::from(*number as i64),
        HostValue::Number(number) => serde_json::Number::from_f64(*number).map(Value::Number).unwrap_or(Value::Null),
        HostValue::Str(text) => Value::String(text.clone()),
        HostValue::Array(items) => Value::Array(items.iter().map(to_json).collect()),
        HostValue::Object(fields) => Value::Object(fields.iter().map(|(key, value)| (key.clone(), to_json(value))).collect()),
    }
}

fn to_host(value: &Value) -> HostValue {
    match value {
        Value::Null => HostValue::Null,
        Value::Bool(flag) => HostValue::Bool(*flag),
        Value::Number(number) => HostValue::Number(number.as_f64().unwrap_or_default()),
        Value::String(text) => HostValue::Str(text.clone()),
        Value::Array(items) => HostValue::Array(items.iter().map(to_host).collect()),
        Value::Object(map) => HostValue::Object(map.iter().map(|(key, value)| (key.clone(), to_host(value))).collect()),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn values_survive_the_trip_to_a_script_and_back() {
        let value = json!({"text": "hi", "count": 3, "ratio": 0.5, "tags": ["a", null, true], "nested": {"deep": -7}});
        assert_eq!(to_json(&to_host(&value)), value);
    }

    #[test]
    fn tool_names_use_the_short_plugin_name_and_stay_in_bounds() {
        assert_eq!(tool_name("com.example.dice", "roll"), "plugin__dice__roll");
        assert_eq!(tool_name("my plugin", "do it!"), "plugin__my_plugin__do_it_");
        assert_eq!(tool_name("com.example.x", &"t".repeat(100)).len(), 64);
    }
}
