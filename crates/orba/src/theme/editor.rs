//! The theme editor: start from any theme, change its main colours, its
//! corner rounding, fonts and density, and watch the whole app change as
//! you go. Saving writes the theme into the themes folder, where every
//! Orba app on the computer finds it; a theme that comes with the app is
//! never changed, only copied.
//!
//! The settings page shows it on its Themes page. An app can show it
//! anywhere else: `cx.new(|cx| ThemeEditor::new(window, cx))`.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::color_picker::{ColorPicker, ColorPickerEvent, ColorPickerState};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, Colorize as _, Sizable as _, ThemeMode, h_flex, v_flex};
use gpui_kit::component::Disableable as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{Value, json};

use crate::density::Density;
use crate::locale::t;
use crate::ui::{Notice, select, space};

/// A colour the editor offers: the key a theme file gives it under
/// `colors`, and the name GPUI Kit's worked-out colours give it.
struct Colour {
    key: &'static str,
    field: &'static str,
}

const fn colour(key: &'static str, field: &'static str) -> Colour {
    Colour { key, field }
}

/// The colours offered, in groups. The rest follow from these (a hover
/// from its colour) or keep the starting theme's.
const GROUPS: [(&str, &[Colour]); 4] = [
    (
        "orba.themes.group.surfaces",
        &[
            colour("background", "background"),
            colour("foreground", "foreground"),
            colour("muted.background", "muted"),
            colour("muted.foreground", "muted_foreground"),
            colour("border", "border"),
            colour("popover.background", "popover"),
        ],
    ),
    (
        "orba.themes.group.accents",
        &[
            colour("primary.background", "primary"),
            colour("primary.foreground", "primary_foreground"),
            colour("secondary.background", "secondary"),
            colour("accent.background", "accent"),
            colour("accent.foreground", "accent_foreground"),
            colour("ring", "ring"),
            colour("selection.background", "selection"),
            colour("link", "link"),
        ],
    ),
    (
        "orba.themes.group.chrome",
        &[
            colour("sidebar.background", "sidebar"),
            colour("sidebar.foreground", "sidebar_foreground"),
            colour("title_bar.background", "title_bar"),
            colour("tab_bar.background", "tab_bar"),
            colour("list.active.background", "list_active"),
        ],
    ),
    (
        "orba.themes.group.states",
        &[colour("danger.background", "danger"), colour("success.background", "success"), colour("warning.background", "warning"), colour("info.background", "info")],
    ),
];

/// The corner roundings offered, in pixels.
const RADII: [u64; 8] = [0, 2, 4, 6, 8, 10, 12, 16];

/// See the [module](self).
pub struct ThemeEditor {
    /// The theme the draft started from.
    base: String,
    /// The theme being made, as a theme file lists it.
    draft: Value,
    mode: ThemeMode,
    name: Entity<InputState>,
    font: Entity<InputState>,
    mono: Entity<InputState>,
    pickers: Vec<(&'static Colour, Entity<ColorPickerState>)>,
    /// Whether the app is showing the draft rather than the user's theme.
    editing: bool,
    /// The outcome of the last save, and whether it was a failure.
    status: Option<(SharedString, bool)>,
    _subscriptions: Vec<Subscription>,
}

impl ThemeEditor {
    /// An editor starting from the theme showing now.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let name = cx.new(|cx| InputState::new(window, cx));
        let font = cx.new(|cx| InputState::new(window, cx).placeholder(t("orba.themes.font_default")));
        let mono = cx.new(|cx| InputState::new(window, cx).placeholder(t("orba.themes.font_default")));
        let mut subscriptions = Vec::new();
        for (input, key) in [(&font, "font.family"), (&mono, "mono_font.family")] {
            subscriptions.push(cx.subscribe_in(input, window, move |this: &mut Self, input, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::Change) {
                    let text = input.read(cx).value().trim().to_owned();
                    this.change(key, (!text.is_empty()).then(|| json!(text)), window, cx);
                }
            }));
        }
        subscriptions.push(cx.subscribe(&name, |this: &mut Self, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.status = None;
                cx.notify();
            }
        }));
        let mut pickers = Vec::new();
        for (_, colours) in GROUPS {
            for colour in colours {
                let picker = cx.new(|cx| ColorPickerState::new(window, cx));
                subscriptions.push(cx.subscribe_in(&picker, window, move |this: &mut Self, _, event: &ColorPickerEvent, window, cx| {
                    if let ColorPickerEvent::Change(Some(value)) = event {
                        this.set_colour(colour.key, *value, window, cx);
                    }
                }));
                pickers.push((colour, picker));
            }
        }
        // A theme deleted or renamed on disk while it is the starting point
        // gives way to the one showing now.
        subscriptions.push(cx.observe_global_in::<super::Library>(window, |this: &mut Self, window, cx| {
            if !super::available(cx).iter().any(|theme| theme.name == this.base) {
                this.editing = false;
                let showing = super::selected(cx.theme().mode.is_dark(), cx);
                this.start_from(&showing, false, window, cx);
            } else {
                cx.notify();
            }
        }));
        let showing = super::selected(cx.theme().mode.is_dark(), cx);
        let mut this = Self { base: String::new(), draft: json!({}), mode: ThemeMode::Light, name, font, mono, pickers, editing: false, status: None, _subscriptions: subscriptions };
        this.start_from(&showing, false, window, cx);
        this
    }

    /// Sets the name the theme will be saved under.
    pub fn set_name(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.name.update(cx, |input, cx| input.set_value(name.to_owned(), window, cx));
    }

    /// The outcome of the last save, and whether it failed.
    pub fn status(&self) -> Option<(SharedString, bool)> {
        self.status.clone()
    }

    /// The name of the theme the draft started from.
    pub fn base(&self) -> &str {
        &self.base
    }

    /// Whether the app is showing the draft rather than the user's theme.
    pub fn is_editing(&self) -> bool {
        self.editing
    }

    /// Starts a new draft from a theme. A theme of the user's is edited
    /// under its own name; one that comes with the app is copied under a
    /// new one. `show` puts it on screen at once.
    pub fn start_from(&mut self, name: &str, show: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some((draft, mode)) = super::theme_value(name, cx) else { return };
        self.base = name.to_owned();
        self.draft = draft;
        self.mode = mode;
        self.status = None;
        let users = super::available(cx).into_iter().any(|theme| theme.name == name && theme.is_users());
        let new_name = if users { SharedString::from(name.to_owned()) } else { crate::t!("orba.themes.copy_name", name = name) };
        self.name.update(cx, |input, cx| input.set_value(new_name, window, cx));
        let text = |key: &str, draft: &Value| draft[key].as_str().unwrap_or_default().to_owned();
        let (font, mono) = (text("font.family", &self.draft), text("mono_font.family", &self.draft));
        self.font.update(cx, |input, cx| input.set_value(font, window, cx));
        self.mono.update(cx, |input, cx| input.set_value(mono, window, cx));
        if show {
            self.preview(window, cx);
        } else {
            self.sync_pickers(window, cx);
        }
        cx.notify();
    }

    /// Sets the pickers to the colours on screen, which are the draft's
    /// once it is showing, with what follows from it worked out.
    fn sync_pickers(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Ok(Value::Object(colours)) = serde_json::to_value(cx.theme().colors) else { return };
        for (colour, picker) in &self.pickers {
            if let Some(value) = colours.get(colour.field).and_then(|value| serde_json::from_value::<Hsla>(value.clone()).ok()) {
                picker.update(cx, |picker, cx| picker.set_value(value, window, cx));
            }
        }
    }

    /// The keys of the colours the editor offers, as a theme file names
    /// them under `colors`.
    pub fn colour_keys() -> impl Iterator<Item = &'static str> {
        GROUPS.iter().flat_map(|(_, colours)| colours.iter().map(|colour| colour.key))
    }

    /// Changes one of the theme's colours by its key in a theme file
    /// (`"primary.background"`), as picking it does, and shows the result.
    pub fn set_colour(&mut self, key: &str, value: Hsla, window: &mut Window, cx: &mut Context<Self>) {
        // What follows from this colour is worked out again from it,
        // rather than kept from the starting theme.
        if let Some(base) = key.strip_suffix(".background") {
            if let Some(colours) = self.draft["colors"].as_object_mut() {
                for derived in [format!("{base}.hover.background"), format!("{base}.active.background"), format!("button.{base}.background"), format!("button.{base}.hover.background"), format!("button.{base}.active.background")] {
                    colours.remove(&derived);
                }
            }
        } else if let Some(base) = key.strip_suffix(".foreground")
            && let Some(colours) = self.draft["colors"].as_object_mut()
        {
            colours.remove(&format!("button.{base}.foreground"));
        }
        if !self.draft["colors"].is_object() {
            self.draft["colors"] = json!({});
        }
        self.draft["colors"][key] = json!(value.to_hex());
        self.preview(window, cx);
    }

    /// Changes one of the theme's own values; `None` leaves it to the default.
    fn change(&mut self, key: &str, value: Option<Value>, window: &mut Window, cx: &mut Context<Self>) {
        if self.draft.get(key) == value.as_ref() {
            return;
        }
        match value {
            Some(value) => self.draft[key] = value,
            None => {
                if let Some(draft) = self.draft.as_object_mut() {
                    draft.remove(key);
                }
            }
        }
        self.preview(window, cx);
    }

    fn set_density(&mut self, density: Option<Density>, window: &mut Window, cx: &mut Context<Self>) {
        if !self.draft["orba"].is_object() {
            self.draft["orba"] = json!({});
        }
        match density {
            Some(density) => self.draft["orba"]["density"] = json!(density),
            None => {
                if let Some(orba) = self.draft["orba"].as_object_mut() {
                    orba.remove("density");
                }
            }
        }
        self.preview(window, cx);
    }

    /// Shows the draft across the app.
    fn preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match super::preview(&self.draft, window, cx) {
            Ok(()) => {
                self.editing = true;
                self.sync_pickers(window, cx);
            }
            Err(error) => self.status = Some((crate::ui::error_text(&error), true)),
        }
        cx.notify();
    }

    /// Saves the draft into the themes folder under the name typed, and
    /// uses it.
    pub fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.name.read(cx).value().trim().to_owned();
        if name.is_empty() {
            self.status = Some((t("orba.themes.name_needed"), true));
            cx.notify();
            return;
        }
        let mut theme = self.draft.clone();
        theme["name"] = json!(name);
        let saving = super::save(theme, cx);
        cx.spawn_in(window, async move |this, cx| {
            let saved = saving.await;
            let _ = this.update_in(cx, |this, window, cx| {
                match saved {
                    Ok(name) => {
                        if let Err(error) = super::select(&name, cx) {
                            this.status = Some((crate::ui::error_text(&error), true));
                        } else {
                            super::end_preview(window, cx);
                            this.editing = false;
                            this.base = name.clone();
                            this.status = Some((crate::t!("orba.themes.saved", name = name), false));
                        }
                    }
                    Err(error) => this.status = Some((crate::ui::error_text(&error), true)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Drops the changes and puts back the user's themes.
    pub fn discard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        super::end_preview(window, cx);
        self.editing = false;
        let base = self.base.clone();
        self.start_from(&base, false, window, cx);
    }

    fn row(label: SharedString, control: impl IntoElement) -> Div {
        h_flex().gap(space::SM).child(div().w(rems(10.)).flex_none().text_sm().child(label)).child(control)
    }
}

impl Render for ThemeEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let themes: Vec<(String, SharedString)> = super::available(cx).into_iter().map(|theme| (theme.name.clone(), SharedString::from(theme.name))).collect();
        let start = select("orba-theme-editor-base", themes, &self.base, cx.listener(|this, name: &String, window, cx| this.start_from(name, true, window, cx)));
        let mode = t(if self.mode.is_dark() { "orba.settings.appearance.dark" } else { "orba.settings.appearance.light" });
        let radius = self.draft["radius"].as_u64().unwrap_or(6);
        let radii = select("orba-theme-editor-radius", RADII.map(|radius| (radius, SharedString::from(format!("{radius} px")))), &radius, cx.listener(|this, radius: &u64, window, cx| this.change("radius", Some(json!(radius)), window, cx)));
        let density: Option<Density> = serde_json::from_value(self.draft["orba"]["density"].clone()).ok();
        let mut densities: Vec<(Option<Density>, SharedString)> = vec![(None, t("orba.themes.density_unset"))];
        densities.extend(Density::ALL.map(|density| (Some(density), density.name())));
        let densities = select("orba-theme-editor-density", densities, &density, cx.listener(|this, density: &Option<Density>, window, cx| this.set_density(*density, window, cx)));

        let groups = GROUPS.iter().map(|(title, colours)| {
            let rows = self.pickers.iter().filter(|(colour, _)| colours.iter().any(|offered| std::ptr::eq(offered, *colour))).map(|(colour, picker)| {
                let hex = picker.read(cx).value().map(|value| value.to_hex()).unwrap_or_default();
                h_flex()
                    .id(SharedString::from(format!("orba-theme-editor-{}", colour.key)))
                    .gap(space::SM)
                    .w(rems(15.))
                    // An edge, so a swatch the colour of the page can still be seen.
                    .child(div().flex_none().rounded(cx.theme().radius).border_1().border_color(cx.theme().border).child(ColorPicker::new(picker).small()))
                    .child(div().flex_1().text_sm().child(t(&format!("orba.themes.colour.{}", colour.field))))
                    .child(div().text_xs().text_color(cx.theme().muted_foreground).child(hex))
            });
            v_flex().gap(space::XS).child(div().text_xs().text_color(cx.theme().muted_foreground).child(t(title))).child(h_flex().flex_wrap().gap_x(space::LG).gap_y(space::XS).children(rows))
        });

        let users = super::available(cx).into_iter().any(|theme| theme.name == self.base && theme.is_users());
        let no_folder = super::folder(cx).is_none();
        v_flex()
            .id("orba-theme-editor")
            .w_full()
            .gap(space::MD)
            .child(Self::row(t("orba.themes.start_from"), h_flex().gap(space::SM).child(start).child(div().text_sm().text_color(cx.theme().muted_foreground).child(mode))))
            .child(Self::row(t("orba.themes.name"), div().w(rems(16.)).child(Input::new(&self.name).small())))
            .children(groups)
            .child(Self::row(t("orba.themes.radius"), radii))
            .child(Self::row(t("orba.themes.font"), div().w(rems(16.)).child(Input::new(&self.font).small())))
            .child(Self::row(t("orba.themes.mono_font"), div().w(rems(16.)).child(Input::new(&self.mono).small())))
            .child(Self::row(t("orba.settings.appearance.density"), densities))
            .when(no_folder, |this| this.child(Notice::warning("orba-theme-editor-no-folder", t("orba.themes.no_folder"))))
            .when_some(self.status.clone(), |this, (message, failed)| {
                this.child(if failed { Notice::error("orba-theme-editor-status", message) } else { Notice::success("orba-theme-editor-status", message) })
            })
            .child(
                h_flex()
                    .gap(space::SM)
                    .child(
                        Button::new("orba-theme-editor-save")
                            .primary()
                            .small()
                            .label(t(if users { "orba.themes.save" } else { "orba.themes.save_copy" }))
                            .disabled(no_folder)
                            .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
                    )
                    .child(Button::new("orba-theme-editor-discard").small().label(t("orba.themes.discard")).disabled(!self.editing).on_click(cx.listener(|this, _, window, cx| this.discard(window, cx))))
                    .when(self.editing, |this| this.child(div().text_xs().text_color(cx.theme().muted_foreground).child(t("orba.themes.live")))),
            )
    }
}
