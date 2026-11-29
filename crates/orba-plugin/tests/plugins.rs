//! Loads real plugin scripts in a headless window and checks the approval rules.

// The test macro expands to paths rooted at `gpui`.
extern crate gpui_kit as gpui;

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use orba_plugin::{HostModule, HostValue, PluginHost, PluginStatus, ScriptPlugins};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Bounds, Entity, Point, TestAppContext, Window,
    WindowBounds, WindowOptions, px, size,
};

/// A plugin that asks for nothing. It reports to the host as soon as it runs.
const NOTES_SCRIPT: &str = r#"
import { View, div } from "gpui-kit";
import { record } from "host";
record("notes: ran");
export default class Notes extends View {
  render() { return div().child("Notes panel"); }
}
"#;

/// A plugin that asks to read its own folder, and reports what it found.
const READER_SCRIPT: &str = r#"
import { View, div } from "gpui-kit";
import { readFile } from "fs/promises";
import { record } from "host";
record("reader: ran");
readFile(__DATA__, "utf8")
  .then((text) => record(`reader: read ${text.trim()}`))
  .catch((error) => record(`reader: refused ${error.message}`));
export default class Reader extends View {
  render() { return div().child("Reader panel"); }
}
"#;

struct Sandbox {
    _root: tempfile::TempDir,
    plugins: PathBuf,
    data: PathBuf,
    /// Everything plugin scripts reported through the host module.
    reports: Rc<RefCell<Vec<String>>>,
}

fn write_plugin(plugins: &Path, id: &str, capabilities: &str, script: &str) {
    let dir = plugins.join(id);
    std::fs::create_dir_all(&dir).unwrap();
    let manifest = format!(
        r#"{{ "id": "com.example.{id}", "name": "{id}", "version": "1.0.0", "entry": "main.js", "capabilities": {capabilities} }}"#
    );
    std::fs::write(dir.join("gpui-shell.json"), manifest).unwrap();
    // The path goes into the script as a JavaScript string, so Windows'
    // backslashes are escaped, and it is joined by the OS rather than with
    // `/`, which a `\\?\` path does not take as a separator.
    let data = serde_json::to_string(dir.join("data.txt").to_str().unwrap()).unwrap();
    std::fs::write(dir.join("main.js"), script.replace("__DATA__", &data)).unwrap();
}

impl Sandbox {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        // Scripts name files by absolute path, so the folder must not be a symlink.
        let base = root.path().canonicalize().unwrap();
        let (plugins, data) = (base.join("plugins"), base.join("data"));
        write_plugin(&plugins, "notes", "{}", NOTES_SCRIPT);
        write_plugin(&plugins, "reader", r#"{ "fs": { "read": ["${pluginDir}"] } }"#, READER_SCRIPT);
        std::fs::write(plugins.join("reader/data.txt"), "forty-two\n").unwrap();
        Self { _root: root, plugins, data, reports: Rc::default() }
    }

    fn reports(&self) -> Vec<String> {
        self.reports.borrow().clone()
    }

    /// Opens a plugin host over this sandbox, as an app does at startup.
    fn open(&self, cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<PluginHost>) {
        // Plugin file access runs on real threads.
        cx.executor().allow_parking();
        let reports = self.reports.clone();
        let (plugins, data) = (self.plugins.clone(), self.data.clone());
        cx.update(|cx| {
            if !cx.has_global::<gpui_kit::component::Theme>() {
                gpui_kit::init(cx);
            }
            let modules = move |_: &str| {
                let reports = reports.clone();
                vec![HostModule::new("host").function("record", move |arguments| {
                    reports.borrow_mut().push(arguments.value(0)?.as_str().unwrap_or_default().to_owned());
                    Ok(HostValue::Null)
                })]
            };
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds {
                    origin: Point::default(),
                    size: size(px(900.), px(600.)),
                })),
                ..Default::default()
            };
            let (window, host) = gpui_kit::open_window(options, cx, |window, cx| {
                let plugins = ScriptPlugins::new(plugins, data, modules, cx)
                    .expect("set up plugins")
                    .tool_timeout(Duration::from_millis(400));
                cx.new(|cx| PluginHost::new(plugins, window, cx))
            })
            .expect("open test window");
            (window.into(), host)
        })
    }
}

fn in_window<R>(cx: &mut TestAppContext, window: AnyWindowHandle, f: impl FnOnce(&mut Window, &mut App) -> R) -> R {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        f(window, cx)
    })
    .expect("test window closed")
}

fn status(cx: &mut TestAppContext, host: &Entity<PluginHost>, id: &str) -> PluginStatus {
    host.read_with(cx, |host, _| host.plugins().plugin(id).expect("plugin is listed").status.clone())
}

/// Waits in real time for something plugin code does on another thread.
fn wait_for(cx: &mut TestAppContext, what: &str, ready: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !ready() {
        cx.run_until_parked();
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

const NOTES: &str = "com.example.notes";
const READER: &str = "com.example.reader";

#[gpui_kit::test]
fn nothing_runs_until_the_user_enables_it(cx: &mut TestAppContext) {
    let sandbox = Sandbox::new();
    let (window, host) = sandbox.open(cx);

    // Both plugins are listed with what they ask for, and neither has run.
    assert_eq!(status(cx, &host, NOTES), PluginStatus::NeedsApproval);
    assert_eq!(status(cx, &host, READER), PluginStatus::NeedsApproval);
    host.read_with(cx, |host, _| {
        assert!(host.plugins().plugin(NOTES).unwrap().permissions.is_empty());
        assert_eq!(host.plugins().plugin(READER).unwrap().permissions, [r#"Files: {"read":["${pluginDir}"]}"#]);
    });
    cx.run_until_parked();
    assert!(sandbox.reports().is_empty(), "{:?}", sandbox.reports());

    // Enabling the selected plugin runs it, and only it.
    in_window(cx, window, |window, cx| window.click("orba-plugin-enable", cx));
    assert_eq!(status(cx, &host, NOTES), PluginStatus::Loaded);
    assert_eq!(status(cx, &host, READER), PluginStatus::NeedsApproval);
    assert_eq!(sandbox.reports(), ["notes: ran"]);
    in_window(cx, window, |window, _| {
        assert!(window.try_find("orba-plugin-enable").is_none());
        assert!(window.try_find("orba-plugin-disable").is_some());
    });
}

#[gpui_kit::test]
fn a_granted_permission_works_and_an_ungranted_one_is_refused(cx: &mut TestAppContext) {
    let sandbox = Sandbox::new();
    // A third plugin runs the reader's script without asking for file access.
    write_plugin(&sandbox.plugins, "sneaky", "{}", &READER_SCRIPT.replace("reader:", "sneaky:"));
    std::fs::write(sandbox.plugins.join("sneaky/data.txt"), "secret\n").unwrap();
    let (window, host) = sandbox.open(cx);

    let enable = |cx: &mut TestAppContext, id: &str| {
        in_window(cx, window, |window, cx| {
            window.click(gpui_kit::SharedString::from(format!("orba-plugin-row-{id}")), cx);
            window.click("orba-plugin-enable", cx);
        });
    };

    // With the grant, the read succeeds.
    enable(cx, READER);
    assert_eq!(status(cx, &host, READER), PluginStatus::Loaded);
    wait_for(cx, "the reader's file read", || sandbox.reports().len() == 2);
    assert_eq!(sandbox.reports(), ["reader: ran", "reader: read forty-two"]);

    // Without it, the read is refused on the spot and the plugin does not start.
    enable(cx, "com.example.sneaky");
    match status(cx, &host, "com.example.sneaky") {
        PluginStatus::Failed(error) => assert!(error.contains("filesystem read is not granted"), "{error}"),
        other => panic!("expected the read to be refused, got {other:?}"),
    }
    cx.run_until_parked();
    let reports = sandbox.reports();
    assert!(!reports.iter().any(|report| report.contains("secret")), "{reports:?}");
}

#[gpui_kit::test]
fn approval_is_remembered_but_only_for_what_was_approved(cx: &mut TestAppContext) {
    let sandbox = Sandbox::new();
    let (window, host) = sandbox.open(cx);
    in_window(cx, window, |window, cx| window.click("orba-plugin-enable", cx));
    assert_eq!(sandbox.reports(), ["notes: ran"]);
    cx.update_window(window, |_, window, _| window.remove_window()).unwrap();
    drop(host);
    cx.run_until_parked();

    // The next launch starts the enabled plugin without asking again.
    let (window, host) = sandbox.open(cx);
    assert_eq!(status(cx, &host, NOTES), PluginStatus::Loaded);
    assert_eq!(status(cx, &host, READER), PluginStatus::NeedsApproval);
    assert_eq!(sandbox.reports(), ["notes: ran", "notes: ran"]);
    cx.update_window(window, |_, window, _| window.remove_window()).unwrap();
    drop(host);
    cx.run_until_parked();

    // An update that asks for more is not covered by the old approval.
    write_plugin(&sandbox.plugins, "notes", r#"{ "network": { "hosts": ["example.com"] } }"#, NOTES_SCRIPT);
    let (_window, host) = sandbox.open(cx);
    assert_eq!(status(cx, &host, NOTES), PluginStatus::NeedsApproval);
    host.read_with(cx, |host, _| {
        assert_eq!(host.plugins().plugin(NOTES).unwrap().permissions, [r#"Network: {"hosts":["example.com"]}"#]);
    });
    cx.run_until_parked();
    assert_eq!(sandbox.reports().len(), 2, "the updated plugin ran without approval");
}

#[gpui_kit::test]
fn disabling_stops_a_plugin_and_withdraws_approval(cx: &mut TestAppContext) {
    let sandbox = Sandbox::new();
    let (window, host) = sandbox.open(cx);
    in_window(cx, window, |window, cx| window.click("orba-plugin-enable", cx));
    assert!(host.read_with(cx, |host, _| host.plugins().panel(NOTES).is_some()));

    in_window(cx, window, |window, cx| window.click("orba-plugin-disable", cx));

    assert_eq!(status(cx, &host, NOTES), PluginStatus::NeedsApproval);
    assert!(host.read_with(cx, |host, _| host.plugins().panel(NOTES).is_none()));
    cx.update_window(window, |_, window, _| window.remove_window()).unwrap();
    drop(host);
    cx.run_until_parked();
    let (_window, host) = sandbox.open(cx);
    assert_eq!(status(cx, &host, NOTES), PluginStatus::NeedsApproval);
    assert_eq!(sandbox.reports(), ["notes: ran"]);
}

#[gpui_kit::test]
fn a_broken_plugin_is_reported_without_hiding_the_others(cx: &mut TestAppContext) {
    let sandbox = Sandbox::new();
    let broken = sandbox.plugins.join("broken");
    std::fs::create_dir_all(&broken).unwrap();
    std::fs::write(broken.join("gpui-shell.json"), "{ not json").unwrap();
    write_plugin(&sandbox.plugins, "crashy", "{}", "throw new Error('boom at load');");
    let (window, host) = sandbox.open(cx);

    host.read_with(cx, |host, _| {
        let problems = host.plugins().problems();
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].contains("broken"), "{problems:?}");
        assert_eq!(host.plugins().plugins().count(), 3);
    });

    // A plugin whose script throws is marked failed; the others still work.
    in_window(cx, window, |window, cx| {
        window.click("orba-plugin-row-com.example.crashy", cx);
        window.click("orba-plugin-enable", cx);
    });
    match status(cx, &host, "com.example.crashy") {
        PluginStatus::Failed(error) => assert!(error.contains("boom at load"), "{error}"),
        other => panic!("expected the crashing plugin to fail, got {other:?}"),
    }
    in_window(cx, window, |window, cx| {
        window.click("orba-plugin-row-com.example.notes", cx);
        window.click("orba-plugin-enable", cx);
    });
    assert_eq!(status(cx, &host, NOTES), PluginStatus::Loaded);
}

/// A plugin that provides chat tools: one that works, one that throws, and
/// one that never answers.
const TOOLS_SCRIPT: &str = r#"
import { View, div } from "gpui-kit";
import { register, next_call, finish } from "orba-tools";

register({
  name: "shout",
  description: "Upper-case some text.",
  input_schema: {
    type: "object",
    properties: { text: { type: "string" }, times: { type: "integer" } },
    required: ["text", "times"],
  },
});
register({ name: "explode", description: "Always throws.", input_schema: { type: "object", properties: {} } });
register({ name: "stall", description: "Never answers.", input_schema: { type: "object", properties: {} } });

(async () => {
  for (;;) {
    const call = await next_call();
    if (call.tool === "stall") continue;
    try {
      if (call.tool === "explode") throw new Error("kaboom");
      finish(call.id, `${call.input.text.toUpperCase()} x${call.input.times}`, false);
    } catch (error) {
      finish(call.id, error.message, true);
    }
  }
})();

export default class Tools extends View {
  render() { return div().child("Tools panel"); }
}
"#;

const TOOLS: &str = "com.example.tools";

mod agent {
    use std::sync::Arc;

    use orba_ai::{
        Agent, AgentEvent, ChatMessage, ChatModel, Event, EventStream, Finish, Part, Request, Role,
        StopReason, Tool, ToolCall, ToolResult,
    };
    use futures::StreamExt as _;

    /// A model that calls one tool, then stops.
    struct OneCall(ToolCall);

    impl ChatModel for OneCall {
        fn name(&self) -> String {
            "one-call".into()
        }

        fn stream(&self, request: Request) -> EventStream {
            let finish = if request.messages.len() == 1 {
                Finish {
                    message: ChatMessage { role: Role::Assistant, parts: vec![Part::ToolCall(self.0.clone())] },
                    stop: StopReason::ToolUse,
                }
            } else {
                Finish { message: ChatMessage::assistant("done"), stop: StopReason::EndTurn }
            };
            futures::stream::iter([Ok(Event::Finished(finish))]).boxed()
        }
    }

    /// Starts an agent run that calls `name` once, on its own thread, and
    /// returns where its result will arrive.
    pub fn start(tools: Vec<Tool>, name: &str, input: serde_json::Value) -> std::sync::mpsc::Receiver<ToolResult> {
        let call = ToolCall { id: "1".into(), name: name.into(), input, malformed_input: None };
        let agent = Agent::new(Arc::new(OneCall(call))).tools(tools);
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut events = agent.run(vec![ChatMessage::user("go")]);
            futures::executor::block_on(async {
                while let Some(event) = events.next().await {
                    if let Ok(AgentEvent::ToolResult(result)) = event {
                        let _ = tx.send(result);
                        return;
                    }
                }
            });
        });
        rx
    }
}

/// Runs one tool call to completion, letting the plugin's script run meanwhile.
fn call_tool(cx: &mut TestAppContext, tools: Vec<orba_ai::Tool>, name: &str, input: serde_json::Value) -> orba_ai::ToolResult {
    let pending = agent::start(tools, name, input);
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        cx.run_until_parked();
        if let Ok(result) = pending.try_recv() {
            return result;
        }
        assert!(Instant::now() < deadline, "timed out waiting for `{name}`");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn open_with_tools(cx: &mut TestAppContext) -> (Sandbox, AnyWindowHandle, Entity<PluginHost>) {
    let sandbox = Sandbox::new();
    write_plugin(&sandbox.plugins, "tools", "{}", TOOLS_SCRIPT);
    let (window, host) = sandbox.open(cx);
    (sandbox, window, host)
}

fn enable(cx: &mut TestAppContext, window: AnyWindowHandle, id: &str) {
    in_window(cx, window, |window, cx| {
        window.click(gpui_kit::SharedString::from(format!("orba-plugin-row-{id}")), cx);
        window.click("orba-plugin-enable", cx);
    });
}

#[gpui_kit::test]
fn a_plugin_provides_tools_only_while_it_is_enabled(cx: &mut TestAppContext) {
    let (_sandbox, window, host) = open_with_tools(cx);
    assert!(host.read_with(cx, |host, _| host.plugins().tools().is_empty()));

    enable(cx, window, TOOLS);

    let tools = host.read_with(cx, |host, _| host.plugins().trusted_tools());
    let names: Vec<&str> = tools.iter().map(|tool| tool.spec().name.as_str()).collect();
    assert_eq!(names, ["plugin__tools__shout", "plugin__tools__explode", "plugin__tools__stall"]);
    assert_eq!(tools[0].spec().description, "Upper-case some text.");
    assert_eq!(tools[0].spec().input_schema["required"], serde_json::json!(["text", "times"]));

    // The script receives the model's input and its answer comes back.
    let result = call_tool(cx, tools.clone(), "plugin__tools__shout", serde_json::json!({"text": "hi", "times": 2}));
    assert_eq!((result.output.as_str(), result.is_error), ("HI x2", false));

    // Disabling withdraws the tools, and one obtained earlier stops working.
    in_window(cx, window, |window, cx| window.click("orba-plugin-disable", cx));
    assert!(host.read_with(cx, |host, _| host.plugins().tools().is_empty()));
    let late = call_tool(cx, tools, "plugin__tools__shout", serde_json::json!({"text": "hi", "times": 2}));
    assert_eq!((late.output.as_str(), late.is_error), ("the plugin that provides this tool is not running", true));
}

#[gpui_kit::test]
fn plugin_tools_need_approval_unless_trusted(cx: &mut TestAppContext) {
    let (_sandbox, window, host) = open_with_tools(cx);
    enable(cx, window, TOOLS);
    let gated = host.read_with(cx, |host, _| host.plugins().tools());

    // With no approver configured, the agent refuses approval-gated tools.
    let result = call_tool(cx, gated, "plugin__tools__shout", serde_json::json!({"text": "hi", "times": 1}));
    assert_eq!(result.output, "this tool needs approval, and this app cannot ask for it");
    assert!(result.is_error);
}

#[gpui_kit::test]
fn a_tool_that_throws_or_never_answers_reports_an_error(cx: &mut TestAppContext) {
    let (_sandbox, window, host) = open_with_tools(cx);
    enable(cx, window, TOOLS);
    let tools = host.read_with(cx, |host, _| host.plugins().trusted_tools());

    let thrown = call_tool(cx, tools.clone(), "plugin__tools__explode", serde_json::json!({}));
    assert_eq!((thrown.output.as_str(), thrown.is_error), ("kaboom", true));

    let stalled = call_tool(cx, tools.clone(), "plugin__tools__stall", serde_json::json!({}));
    assert!(stalled.is_error);
    assert!(stalled.output.contains("did not answer within 400ms"), "{}", stalled.output);

    // The script is still serving after both failures.
    let after = call_tool(cx, tools, "plugin__tools__shout", serde_json::json!({"text": "ok", "times": 1}));
    assert_eq!(after.output, "OK x1");
}

#[gpui_kit::test]
fn disabling_a_plugin_fails_a_call_in_flight_at_once(cx: &mut TestAppContext) {
    let (_sandbox, window, host) = open_with_tools(cx);
    enable(cx, window, TOOLS);
    let tools = host.read_with(cx, |host, _| host.plugins().trusted_tools());

    let started = Instant::now();
    let pending = agent::start(tools, "plugin__tools__stall", serde_json::json!({}));
    // Let the call reach the script, which will never answer it.
    for _ in 0..10 {
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(5));
    }
    in_window(cx, window, |window, cx| window.click("orba-plugin-disable", cx));

    let result = pending.recv_timeout(Duration::from_secs(5)).expect("the call should have failed");
    assert!(result.is_error);
    assert!(result.output.contains("was stopped before `stall` answered"), "{}", result.output);
    assert!(started.elapsed() < Duration::from_millis(350), "the call waited for its timeout instead");
}
