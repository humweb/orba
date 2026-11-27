use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, StyledExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::TestSupportExt as _;
use gpui_kit::*;

use crate::{PluginStatus, ScriptPlugins};

/// Emitted when a plugin is enabled or disabled, which changes the tools
/// that [`ScriptPlugins::tools`] returns.
pub struct PluginsChanged;

impl EventEmitter<PluginsChanged> for PluginHost {}

/// A ready-made view for an app's plugins: a list of what is installed, a
/// permission prompt for anything not yet enabled, and the selected plugin's
/// own panel once it is running.
pub struct PluginHost {
    plugins: ScriptPlugins,
    selected: Option<String>,
    /// The last failure to enable or disable a plugin.
    error: Option<SharedString>,
}

impl PluginHost {
    /// Scans `plugins` and shows the first one found.
    pub fn new(mut plugins: ScriptPlugins, window: &mut Window, cx: &mut Context<Self>) -> Self {
        plugins.scan(window, cx);
        let selected = plugins.plugins().next().map(|info| info.id.clone());
        Self { plugins, selected, error: None }
    }

    pub fn plugins(&self) -> &ScriptPlugins {
        &self.plugins
    }

    pub fn select(&mut self, id: &str, cx: &mut Context<Self>) {
        self.selected = Some(id.to_owned());
        cx.notify();
    }

    /// Enables a plugin with the permissions shown for it, and starts it.
    pub fn enable(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.error = self.plugins.approve(id, window, cx).err().map(|error| format!("{error:#}").into());
        cx.emit(PluginsChanged);
        cx.notify();
    }

    /// Stops a plugin and withdraws the user's approval.
    pub fn disable(&mut self, id: &str, cx: &mut Context<Self>) {
        self.error = self.plugins.revoke(id).err().map(|error| format!("{error:#}").into());
        cx.emit(PluginsChanged);
        cx.notify();
    }
}

impl Render for PluginHost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let selected = self.selected.clone();

        let rows = self.plugins.plugins().map(|info| {
            let id = info.id.clone();
            let is_selected = selected.as_deref() == Some(info.id.as_str());
            let status = match &info.status {
                PluginStatus::NeedsApproval => "Not enabled",
                PluginStatus::Loaded => "Running",
                PluginStatus::Failed(_) => "Failed",
            };
            div()
                .id(SharedString::from(format!("forge-plugin-row-{id}")))
                .test_support()
                .role(Role::Button)
                .aria_label(info.name.clone())
                .aria_selected(is_selected)
                .v_flex()
                .px_2()
                .py_1p5()
                .rounded(theme.radius)
                .cursor_pointer()
                .when(is_selected, |this| this.bg(theme.sidebar_accent))
                .hover(|this| this.bg(theme.sidebar_accent))
                .on_click(cx.listener(move |this, _, _, cx| this.select(&id, cx)))
                .child(div().text_sm().font_medium().child(info.name.clone()))
                .child(div().text_xs().text_color(theme.muted_foreground).child(status))
        });
        let problems = self.plugins.problems().iter().map(|problem| {
            div().px_2().text_xs().text_color(theme.danger).child(problem.clone())
        });
        let sidebar = div()
            .id("forge-plugin-list")
            .v_flex()
            .flex_none()
            .w(px(240.))
            .h_full()
            .gap_1()
            .p_2()
            .overflow_y_scroll()
            .border_r_1()
            .border_color(theme.border)
            .bg(theme.sidebar)
            .children(rows)
            .children(problems);

        let content = match selected.as_deref().and_then(|id| self.plugins.plugin(id)) {
            None => div().p_6().text_color(theme.muted_foreground).child("No plugins are installed."),
            Some(info) => {
                let id = info.id.clone();
                let header = div()
                    .h_flex()
                    .justify_between()
                    .px_4()
                    .py_2()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(
                        div()
                            .h_flex()
                            .gap_2()
                            .child(div().font_semibold().child(info.name.clone()))
                            .child(div().text_sm().text_color(theme.muted_foreground).child(info.version.clone())),
                    )
                    .when(info.status == PluginStatus::Loaded, |this| {
                        let id = id.clone();
                        this.child(
                            Button::new("forge-plugin-disable")
                                .label("Disable")
                                .on_click(cx.listener(move |this, _, _, cx| this.disable(&id, cx))),
                        )
                    });
                let body = match &info.status {
                    PluginStatus::Loaded => match self.plugins.panel(&info.id) {
                        Some(panel) => div().flex_1().min_h_0().child(panel),
                        None => div().p_6().child("This plugin has no panel."),
                    },
                    PluginStatus::Failed(error) => div()
                        .p_6()
                        .text_color(theme.danger)
                        .child(format!("This plugin could not start: {error}")),
                    PluginStatus::NeedsApproval => {
                        let request = if info.permissions.is_empty() {
                            div().child("It asks for no access to your files, network or system.")
                        } else {
                            div()
                                .v_flex()
                                .gap_1()
                                .child("It asks for access to:")
                                .children(info.permissions.iter().map(|line| {
                                    div().pl_3().text_sm().child(format!("• {line}"))
                                }))
                        };
                        let id = id.clone();
                        div()
                            .v_flex()
                            .items_start()
                            .gap_3()
                            .p_6()
                            .child("This plugin is installed but not enabled. Its code has not run.")
                            .child(request)
                            .child(
                                Button::new("forge-plugin-enable")
                                    .primary()
                                    .label("Enable plugin")
                                    .on_click(cx.listener(move |this, _, window, cx| this.enable(&id, window, cx))),
                            )
                    }
                };
                div().v_flex().size_full().child(header).child(body)
            }
        };

        div()
            .h_flex()
            .size_full()
            .bg(theme.background)
            .text_color(theme.foreground)
            .child(sidebar)
            .child(
                div()
                    .v_flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(div().flex_1().min_h_0().child(content))
                    .when_some(self.error.clone(), |this, error| {
                        this.child(div().px_4().py_2().text_sm().text_color(theme.danger).child(error))
                    }),
            )
    }
}
