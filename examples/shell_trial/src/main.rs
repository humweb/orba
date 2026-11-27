//! Trial: can gpui-shell carry Forge's runtime plugin tier?
//!
//! A Rust host mounts a JavaScript panel beside its own UI. The script calls
//! Rust functions the host exports, the host pushes its own state changes
//! into the script, and the script's attempt to read a file is refused
//! because no capability was granted.

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

use forge::kit::component::button::{Button, ButtonVariants as _};
use forge::kit::component::{ActiveTheme as _, StyledExt as _};
use forge::kit::*;
use gpui_shell::{HostModule, HostValue, ScriptView, ShellRuntime};

#[derive(Default)]
struct Shared {
    count: u32,
    log: Vec<String>,
}

struct Host {
    shared: Rc<RefCell<Shared>>,
    /// The mounted plugin, or why it could not be loaded.
    panel: Result<Entity<ScriptView>, SharedString>,
    /// The script VM; dropping it would unload the plugin.
    _runtime: Option<Rc<ShellRuntime>>,
    _subscriptions: Vec<Subscription>,
}

impl Host {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let shared = Rc::new(RefCell::new(Shared::default()));
        let mut subscriptions = Vec::new();
        let (panel, runtime) = match load_plugin(&shared, window, cx) {
            Ok((panel, runtime)) => {
                // The script changing its state may also have changed ours
                // (through `log`), so redraw the host with it.
                subscriptions.push(cx.observe(&panel, |_, _, cx| cx.notify()));
                (Ok(panel), Some(runtime))
            }
            Err(error) => (Err(format!("{error:#}").into()), None),
        };
        Self { shared, panel, _runtime: runtime, _subscriptions: subscriptions }
    }

    fn increment(&mut self, cx: &mut Context<Self>) {
        self.shared.borrow_mut().count += 1;
        // Rust changed state the script reads, so the script must render again;
        // a plain repaint would replay its old description.
        if let Ok(panel) = &self.panel {
            panel.update(cx, |panel, cx| panel.refresh(cx));
        }
        cx.notify();
    }
}

fn load_plugin(
    shared: &Rc<RefCell<Shared>>,
    window: &mut Window,
    cx: &mut App,
) -> anyhow::Result<(Entity<ScriptView>, Rc<ShellRuntime>)> {
    gpui_shell::init(cx);
    let for_count = shared.clone();
    let for_log = shared.clone();
    let module = HostModule::new("forge")
        .function("app_name", |_| Ok(HostValue::from("Forge")))
        .function("count", move |_| Ok(HostValue::Number(for_count.borrow().count as f64)))
        .function("log", move |arguments| {
            let message = arguments.value(0)?.as_str().unwrap_or("(not a string)").to_owned();
            for_log.borrow_mut().log.push(message);
            Ok(HostValue::Null)
        });
    gpui_shell::export_module(module).map_err(|error| anyhow::anyhow!("{error:?}"))?;

    let runtime = gpui_shell::components::new_isolated_runtime()?;
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("plugin");
    let loaded = runtime.load_application(&directory, "main.js")?;
    let panel = runtime.mount_application(&loaded, window, cx)?;
    Ok((panel, runtime))
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let shared = self.shared.borrow();
        let host_side = div()
            .v_flex()
            .w(px(360.))
            .h_full()
            .gap_3()
            .p_4()
            .border_r_1()
            .border_color(cx.theme().border)
            .child(div().text_lg().child("Rust host"))
            .child(format!("Counter owned by Rust: {}", shared.count))
            .child(
                Button::new("host-increment")
                    .primary()
                    .label("Increment in Rust")
                    .on_click(cx.listener(|this, _, _, cx| this.increment(cx))),
            )
            .child(div().text_sm().text_color(cx.theme().muted_foreground).child("Messages from the plugin:"))
            .children(shared.log.iter().map(|line| div().text_sm().child(line.clone())));

        let plugin_side = match &self.panel {
            Ok(panel) => div().flex_1().h_full().child(panel.clone()),
            Err(error) => div()
                .flex_1()
                .p_4()
                .text_color(cx.theme().danger)
                .child(format!("Plugin failed to load: {error}")),
        };

        div()
            .h_flex()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(host_side)
            .child(plugin_side)
    }
}

fn main() {
    forge::Forge::new("Forge + JavaScript plugin").run(Host::new);
}
