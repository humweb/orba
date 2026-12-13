//! The settings page, and the app's own preferences.
//!
//! [`SettingsPage`] is the page [`AppShell::with_settings`] adds: a menu
//! of pages at the side with a search box, and on each page groups of
//! rows, a label and its help on the left and the control on the right.
//! Orba supplies General (language), Model and Appearance. An app adds
//! pages of its own, or groups on General, from a plugin:
//!
//! ```
//! use orba::settings::{Setting, SettingGroup, SettingItem, SettingPage};
//! use orba::{Plugin, Registry};
//!
//! /// Kept under this key; `true` until the user says otherwise.
//! const AUTOSAVE: Setting<bool> = Setting::new("notes.autosave", || true);
//! const FONT_SIZE: Setting<f64> = Setting::new("notes.font_size", || 14.0);
//!
//! struct Notes;
//!
//! impl Plugin for Notes {
//!     fn id(&self) -> &'static str {
//!         "notes"
//!     }
//!
//!     fn register(&self, registry: &mut Registry) {
//!         registry.settings_page("editor", |_cx| {
//!             SettingPage::new("Editor").group(
//!                 SettingGroup::new()
//!                     .title("Writing")
//!                     .item(SettingItem::new("Save as you type", AUTOSAVE.switch()).description("Changes are kept without pressing Save."))
//!                     .item(SettingItem::new("Text size", FONT_SIZE.number(10.0, 28.0, 1.0))),
//!             )
//!         });
//!     }
//! }
//! ```
//!
//! Anywhere in the app, `AUTOSAVE.get(cx)` reads the value. A change made
//! on the page is saved at once and every window is redrawn; there is no
//! Save button. (The model's form has one, because a model's key must be
//! checked before it is used.)
//!
//! [`AppShell::with_settings`]: crate::shell::AppShell::with_settings

use std::marker::PhantomData;
use std::rc::Rc;

use gpui_kit::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
pub use gpui_kit::component::setting::{NumberFieldOptions, SettingField, SettingGroup, SettingItem, SettingPage};
use gpui_kit::component::setting::{SelectIndex, Settings as SettingsView};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, StyledExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::density::{self, Density};
use crate::icons::Lucide;
use crate::locale::{self, t};
use crate::models::{self, AppSecrets, AppSettings, MODEL_SETTING, ModelChoice, ProviderSpec};
use crate::theme::{self, Appearance};
use crate::ui::{segmented, select, space};

pub use crate::theme::APPEARANCE_SETTING as THEME_SETTING;

/// One of the app's preferences: where it is kept and what it is until
/// the user changes it. Declare each as a constant and use it everywhere
/// the value is read, so the key and the default are written once.
///
/// The value is kept in the app's settings store
/// ([`Orba::local_data`](crate::Orba::local_data)); an app without one
/// keeps it for the session only.
#[non_exhaustive]
pub struct Setting<T> {
    /// The key the value is stored under. Start it with the app's name,
    /// such as `notes.autosave`; keys starting `orba.` are Orba's own.
    pub key: &'static str,
    default: fn() -> T,
    kind: PhantomData<T>,
}

impl<T> Clone for Setting<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for Setting<T> {}

/// Says that a [`Setting`] changed. Watch it with
/// `cx.observe_global::<orba::settings::Changed>(..)` to act on a change
/// rather than just draw the new value.
#[derive(Default)]
#[non_exhaustive]
pub struct Changed {
    /// The key of the setting that changed last.
    pub key: &'static str,
}

impl Global for Changed {}

impl<T: Serialize + DeserializeOwned + 'static> Setting<T> {
    pub const fn new(key: &'static str, default: fn() -> T) -> Self {
        Self { key, default, kind: PhantomData }
    }

    /// The value now: what the user chose, else the default.
    pub fn get(&self, cx: &App) -> T {
        cx.try_global::<AppSettings>().and_then(|settings| settings.0.get::<T>(self.key).ok().flatten()).unwrap_or_else(self.default)
    }

    /// The value kept in `settings`, else the default: for code that runs
    /// without the app (a command-line mode, see [`crate::LocalStores`]).
    pub fn read(&self, settings: &orba_data::Settings) -> T {
        settings.get::<T>(self.key).ok().flatten().unwrap_or_else(self.default)
    }

    /// The value the setting has until the user changes it.
    pub fn default_value(&self) -> T {
        (self.default)()
    }

    /// Changes the value, saves it and redraws every window.
    pub fn set(&self, value: T, cx: &mut App) {
        // An app with no settings store still lets its settings be
        // changed; they last until it quits.
        if cx.try_global::<AppSettings>().is_none() {
            cx.set_global(AppSettings(orba_data::Settings::in_memory()));
        }
        if let Err(error) = cx.global::<AppSettings>().0.set(self.key, &value) {
            eprintln!("orba: the setting `{}` was not saved: {error:#}", self.key);
        }
        cx.set_global(Changed { key: self.key });
        cx.refresh_windows();
    }

    /// Goes back to the default.
    pub fn reset(&self, cx: &mut App) {
        self.set((self.default)(), cx);
    }
}

impl Setting<bool> {
    /// A switch for a row of a settings page.
    pub fn switch(self) -> SettingField<bool> {
        SettingField::switch(move |cx| self.get(cx), move |value, cx| self.set(value, cx)).default_value((self.default)())
    }
}

impl Setting<bool> {
    /// A checkbox for a row of a settings page: for an option that is one
    /// of several under a heading, where a switch would be too heavy.
    pub fn checkbox(self) -> SettingField<bool> {
        SettingField::checkbox(move |cx| self.get(cx), move |value, cx| self.set(value, cx)).default_value((self.default)())
    }
}

impl Setting<String> {
    /// A text box for a row of a settings page.
    pub fn input(self) -> SettingField<SharedString> {
        SettingField::input(move |cx| self.get(cx).into(), move |value: SharedString, cx| self.set(value.to_string(), cx)).default_value((self.default)())
    }

    /// A dropdown for a row of a settings page. Each option is the value
    /// that is stored and the text that is shown.
    pub fn dropdown<V: Into<SharedString>, L: Into<SharedString>>(self, options: impl IntoIterator<Item = (V, L)>) -> SettingField<SharedString> {
        let options = options.into_iter().map(|(value, label)| (value.into(), label.into())).collect();
        SettingField::dropdown(options, move |cx| self.get(cx).into(), move |value: SharedString, cx| self.set(value.to_string(), cx)).default_value((self.default)())
    }
}

impl Setting<f64> {
    /// A number box with steppers for a row of a settings page.
    pub fn number(self, min: f64, max: f64, step: f64) -> SettingField<f64> {
        SettingField::number_input(NumberFieldOptions { min, max, step }, move |cx| self.get(cx), move |value, cx| self.set(value, cx)).default_value((self.default)())
    }
}

/// Builds a page of settings each time the settings are drawn, so its
/// text follows the language.
pub(crate) type BuildPage = (SharedString, Rc<dyn Fn(&App) -> SettingPage>);
pub(crate) type BuildGroup = Rc<dyn Fn(&App) -> SettingGroup>;

/// Applies saved settings when the app starts: the appearance, and the
/// chosen model. A model that cannot be built yet, say because its key was
/// removed, is left for the settings page to report.
pub(crate) fn apply_saved(cx: &mut App) {
    theme::apply_saved(cx);
    crate::locale::apply_saved(cx);
    crate::scale::apply(cx);
    let _ = models::activate_saved(cx);
}

/// The settings page. Needs the app to have been given
/// [`settings`](crate::Orba::settings) and [`secrets`](crate::Orba::secrets),
/// or simply [`local_data`](crate::Orba::local_data).
pub struct SettingsPage {
    providers: Vec<ProviderSpec>,
    /// The id of the provider selected in the form.
    provider: String,
    model: Entity<InputState>,
    address: Entity<InputState>,
    /// What the user is typing as a new credential. Never filled from the
    /// store: a saved credential is only ever reported as present.
    secret: Entity<InputState>,
    has_secret: bool,
    /// The outcome of the last save, and whether it was a failure.
    status: Option<(SharedString, bool)>,
    /// The page to show, and how many times one has been asked for: the
    /// view is made afresh for each, as it keeps its own place otherwise.
    wanted: Option<SharedString>,
    asked: usize,
    /// The theme editor on the Themes page.
    editor: Entity<theme::ThemeEditor>,
    _route: Subscription,
}

impl SettingsPage {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let providers = models::providers(cx);
        let first = providers.first().map(|spec| spec.id.clone()).unwrap_or_default();
        // A saved provider that this version no longer offers falls back to the first.
        let choice = models::saved_choice(cx).filter(|choice| providers.iter().any(|spec| spec.id == choice.provider));
        let choice = choice.unwrap_or_else(|| ModelChoice::new(first));
        let field = |text: &str, window: &mut Window, cx: &mut Context<Self>| {
            let state = cx.new(|cx| InputState::new(window, cx));
            state.update(cx, |state, cx| state.set_value(text.to_owned(), window, cx));
            state
        };
        let model = field(&choice.model, window, cx);
        let address = field(&choice.address, window, cx);
        let secret = cx.new(|cx| InputState::new(window, cx).masked(true));
        // `navigate("settings", Some("appearance"), cx)` opens that page.
        let route = cx.observe_global::<crate::app::Route>(|this, cx| {
            let route = crate::app::route(cx);
            if let (true, Some(page)) = (route.page.as_ref() == "settings", route.param) {
                this.open(page, cx);
            }
        });
        let wanted = Some(crate::app::route(cx)).filter(|route| route.page.as_ref() == "settings").and_then(|route| route.param);
        let editor = cx.new(|cx| theme::ThemeEditor::new(window, cx));
        // Zed's themes, offered for import on the Themes page.
        if theme::zed_themes(cx).is_none() {
            theme::look_for_zed_themes(theme::zed_folders(), cx).detach();
        }
        cx.set_global(EditorHandle(editor.downgrade()));
        let mut this = Self { providers, provider: choice.provider, model, address, secret, has_secret: false, status: None, wanted, asked: 0, editor, _route: route };
        this.refresh_secret(cx);
        this
    }

    /// The theme editor on the Themes page.
    pub fn theme_editor(&self) -> &Entity<theme::ThemeEditor> {
        &self.editor
    }

    /// Shows one of the pages: `general`, `model`, `appearance`, `themes`, or the
    /// name a page of the app's own was added with. From elsewhere in the app, use
    /// `orba::app::navigate("settings", Some("appearance"), cx)`.
    pub fn open(&mut self, page: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.wanted = Some(page.into());
        self.asked += 1;
        cx.notify();
    }

    fn spec(&self) -> Option<&ProviderSpec> {
        self.providers.iter().find(|spec| spec.id == self.provider)
    }

    fn refresh_secret(&mut self, cx: &App) {
        self.has_secret = match (self.spec().and_then(ProviderSpec::secret_name), cx.try_global::<AppSecrets>()) {
            (Some(name), Some(secrets)) => secrets.0.get(&name).ok().flatten().is_some_and(|secret| !secret.is_empty()),
            _ => false,
        };
    }

    fn choose(&mut self, provider: String, cx: &mut Context<Self>) {
        self.provider = provider;
        self.status = None;
        self.refresh_secret(cx);
        cx.notify();
    }

    /// Saves the form: the credential to the credential store, the rest to
    /// settings, and switches the app to the chosen model.
    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let outcome = (|| {
            let settings = cx.try_global::<AppSettings>().map(|settings| settings.0.clone());
            let settings = anyhow::Context::context(settings, "this app has no settings store")?;
            let secrets = cx.try_global::<AppSecrets>().map(|secrets| secrets.0.clone());
            let secrets = anyhow::Context::context(secrets, "this app has no credential store")?;

            let typed = self.secret.read(cx).unmask_value().trim().to_string();
            if let (Some(name), false) = (self.spec().and_then(ProviderSpec::secret_name), typed.is_empty()) {
                secrets.set(&name, &typed)?;
            }
            let choice = ModelChoice {
                provider: self.provider.clone(),
                model: self.model.read(cx).value().trim().to_string(),
                address: self.address.read(cx).value().trim().to_string(),
            };
            // Built before it is saved, so a choice that cannot work is
            // reported here and the app keeps the model it had.
            let model = choice.build(&self.providers, secrets.as_ref())?;
            settings.set(MODEL_SETTING, &choice)?;
            anyhow::Ok(model)
        })();
        // The typed credential is dropped from the form either way.
        self.secret.update(cx, |secret, cx| secret.set_value("", window, cx));
        self.refresh_secret(cx);
        self.status = Some(match outcome {
            Ok(model) => {
                let name = model.name();
                cx.set_global(models::ActiveModel(Some(model)));
                (crate::t!("orba.settings.model.saved", model = name), false)
            }
            Err(error) => (format!("{error:#}").into(), true),
        });
        cx.notify();
    }

    fn forget_secret(&mut self, cx: &mut Context<Self>) {
        let Some(spec) = self.spec().cloned() else { return };
        let removed = match (spec.secret_name(), cx.try_global::<AppSecrets>()) {
            (Some(name), Some(secrets)) => secrets.0.delete(&name),
            _ => Ok(()),
        };
        self.refresh_secret(cx);
        self.status = Some(match removed {
            Ok(()) => {
                let called = spec.credential.unwrap_or_default();
                (crate::t!("orba.settings.model.credential_removed", provider = spec.label, credential = called), false)
            }
            Err(error) => (format!("{error:#}").into(), true),
        });
        cx.notify();
    }
}

/// The width of a text box in a row of settings.
const FIELD: Rems = rems(17.5);

impl SettingsPage {
    /// General: the language, and whatever the app adds.
    fn general(&self, cx: &App) -> Option<SettingPage> {
        let mut groups = Vec::new();
        let languages = locale::available();
        if languages.len() > 1 {
            // The first option is "follow the system", stored as no choice.
            let mut options: Vec<(String, SharedString)> = vec![(String::new(), t("orba.settings.general.language_system"))];
            options.extend(languages.into_iter().map(|language| (language.code, language.name.into())));
            let field = SettingField::render(move |_, _, cx| {
                select("orba-settings-language", options.clone(), &locale::chosen(cx).unwrap_or_default(), |code: &String, _, cx| {
                    if let Err(error) = locale::set(Some(code.as_str()).filter(|code| !code.is_empty()), cx) {
                        eprintln!("orba: the language was not saved: {error:#}");
                    }
                })
            });
            groups.push(
                SettingGroup::new()
                    .title(t("orba.settings.general.language"))
                    .item(SettingItem::new(t("orba.settings.general.language"), field).description(t("orba.settings.general.language_help")).keywords(["language", "locale"])),
            );
        }
        if let Some(registry) = cx.try_global::<crate::Registry>() {
            groups.extend(registry.general_settings_built().iter().map(|build| build(cx)));
        }
        (!groups.is_empty()).then(|| SettingPage::new(t("orba.settings.general.title")).icon(Lucide::SlidersHorizontal).groups(groups))
    }

    /// Model: the provider, what it needs, and Save.
    fn model(&self, cx: &mut Context<Self>) -> SettingPage {
        let this = cx.entity();
        let mut group = SettingGroup::new().title(t("orba.settings.model.group"));

        let options: Vec<(String, SharedString)> = self.providers.iter().map(|spec| (spec.id.clone(), spec.label.clone().into())).collect();
        let provider = SettingField::render({
            let (this, current) = (this.clone(), self.provider.clone());
            move |_, _, _| {
                let this = this.clone();
                select("orba-settings-provider", options.clone(), &current, move |id: &String, _, cx| this.update(cx, |this, cx| this.choose(id.clone(), cx)))
            }
        });
        group = group.item(SettingItem::new(t("orba.settings.model.provider"), provider).description(t("orba.settings.model.provider_help")));

        let text_field = |state: &Entity<InputState>, id: &'static str| {
            let state = state.clone();
            SettingField::render(move |_, _, _| div().w(FIELD).child(Input::new(&state).id(id)))
        };
        if let Some(spec) = self.spec().cloned() {
            if spec.needs_nothing() {
                group = group.item(SettingItem::render(|_, _, cx| div().text_sm().text_color(cx.theme().muted_foreground).child(t("orba.settings.model.nothing_needed"))));
            } else {
                if spec.uses_model {
                    group = group.item(SettingItem::new(spec.model_label.clone(), text_field(&self.model, "orba-settings-model")).description(spec.model_hint.clone()));
                }
                group = group.item(SettingItem::new(spec.address_label.clone(), text_field(&self.address, "orba-settings-address")).description(spec.address_hint.clone()));
            }
            if let Some(called) = &spec.credential {
                let saved = self.has_secret;
                // Capitalised for use as a field label.
                let mut label = called.clone();
                if let Some(first) = label.get_mut(0..1) {
                    first.make_ascii_uppercase();
                }
                let (secret, this) = (self.secret.clone(), this.clone());
                let field = SettingField::render(move |_, _, _| {
                    let this = this.clone();
                    // The state is also given as a word, for tests and screen readers.
                    div()
                        .id("orba-settings-secret-state")
                        .test_support()
                        .aria_label(if saved { "saved" } else { "none" })
                        .h_flex()
                        .items_center()
                        .gap(space::SM)
                        .child(div().w(FIELD).child(Input::new(&secret).id("orba-settings-secret")))
                        .when(saved, |row| row.child(Button::new("orba-settings-forget").ghost().small().label(t("orba.action.remove")).on_click(move |_, _, cx| this.update(cx, |this, cx| this.forget_secret(cx)))))
                });
                let help = t(if saved { "orba.settings.model.credential_saved" } else { "orba.settings.model.credential_none" });
                group = group.item(SettingItem::new(label, field).description(help));
            }
        }

        let status = self.status.clone();
        group = group.footer(move |_, cx| {
            let this = this.clone();
            div()
                .h_flex()
                .items_center()
                .gap(space::MD)
                .pt(space::SM)
                .child(Button::new("orba-settings-save").primary().label(t("orba.action.save")).on_click(move |_, window, cx| this.update(cx, |this, cx| this.save(window, cx))))
                .when_some(status.clone(), |row, (message, failed)| {
                    row.child(
                        div()
                            .id("orba-settings-status")
                            .test_support()
                            .aria_label(message.clone())
                            .text_sm()
                            .text_color(if failed { cx.theme().danger } else { cx.theme().muted_foreground })
                            .child(message),
                    )
                })
        });
        SettingPage::new(t("orba.settings.model.title")).icon(Lucide::Bot).group(group)
    }

    /// Appearance: light or dark, which theme, and how roomy.
    fn appearance(&self, cx: &App) -> SettingPage {
        let modes = [(Appearance::System, "orba.settings.appearance.system"), (Appearance::Light, "orba.settings.appearance.light"), (Appearance::Dark, "orba.settings.appearance.dark")];
        let mode = SettingField::render(move |_, _, cx| {
            segmented("orba-settings-mode", modes.map(|(mode, key)| (mode, t(key))), &theme::appearance(cx), |mode: &Appearance, window, cx| theme::set_appearance(*mode, Some(window), cx))
        });
        let mut look = SettingGroup::new()
            .title(t("orba.settings.appearance.theme"))
            .item(SettingItem::new(t("orba.settings.appearance.mode"), mode).description(t("orba.settings.appearance.mode_help")).keywords(["dark", "light", "theme"]));
        // A choice of theme is offered only where the app has more than one.
        let themes = theme::available(cx);
        for (dark, id, key) in [(false, "orba-settings-light-theme", "orba.settings.appearance.light_theme"), (true, "orba-settings-dark-theme", "orba.settings.appearance.dark_theme")] {
            let names: Vec<String> = themes.iter().filter(|theme| theme.dark == dark).map(|theme| theme.name.clone()).collect();
            if names.len() < 2 {
                continue;
            }
            let field = SettingField::render(move |_, _, cx| {
                select(id, names.clone().into_iter().map(|name| (name.clone(), name)), &theme::selected(dark, cx), |name: &String, _, cx| {
                    if let Err(error) = theme::select(name, cx) {
                        eprintln!("orba: the theme was not used: {error:#}");
                    }
                })
            });
            look = look.item(SettingItem::new(t(key), field));
        }

        let roomy = SettingField::render(|_, _, cx| {
            segmented("orba-settings-density", Density::ALL.map(|option| (option, option.name())), &density::current(cx), |option: &Density, _, cx| {
                if let Err(error) = density::set(*option, cx) {
                    eprintln!("orba: the density was not saved: {error:#}");
                }
            })
        });
        // The interface size: the system's, or a size of the user's own.
        let size = SettingField::render(|_, _, cx| {
            let system = crate::scale::system_percent();
            let mut options: Vec<(Option<u16>, SharedString)> = vec![(None, crate::t!("orba.settings.appearance.size_system", percent = system))];
            options.extend(crate::scale::SIZES.map(|percent| (Some(percent), SharedString::from(format!("{percent}%")))));
            select("orba-settings-size", options, &crate::scale::chosen(cx), |percent: &Option<u16>, _, cx| crate::scale::set(*percent, cx))
        });
        let layout = SettingGroup::new()
            .title(t("orba.settings.appearance.layout"))
            .item(SettingItem::new(t("orba.settings.appearance.size"), size).description(t("orba.settings.appearance.size_help")).keywords(["zoom", "font", "text size", "scale", "bigger"]))
            .item(SettingItem::new(t("orba.settings.appearance.density"), roomy).description(t("orba.settings.appearance.density_help")).keywords(["compact", "spacing", "rows"]));
        SettingPage::new(t("orba.settings.appearance.title")).icon(Lucide::Palette).group(look).group(layout)
    }

    /// Themes: every theme with where it comes from, importing, exporting
    /// and deleting them, and the theme editor.
    fn themes(&self) -> SettingPage {
        let list = SettingItem::render(|_, _, cx| themes_list(cx));
        let editor = self.editor.clone();
        let edit = SettingItem::render(move |_, _, _| editor.clone());
        SettingPage::new(t("orba.themes.title"))
            .icon(Lucide::SwatchBook)
            .group(SettingGroup::new().title(t("orba.themes.list")).description(t("orba.themes.list_help")).item(list))
            .group(SettingGroup::new().title(t("orba.themes.editor")).description(t("orba.themes.editor_help")).item(edit))
    }
}

/// The list of themes on the Themes page, with what can be done to each.
fn themes_list(cx: &mut App) -> Div {
    use crate::ui::Notice;
    let showing = [theme::selected(false, cx), theme::selected(true, cx)];
    let folder = theme::folder(cx);
    let problems = theme::problems(cx);
    let rows = theme::available(cx).into_iter().enumerate().map(|(index, info)| {
        let source = match &info.source {
            theme::Source::BuiltIn => t("orba.themes.source_built_in"),
            theme::Source::App => t("orba.themes.source_app"),
            theme::Source::Folder(_) => t("orba.themes.source_yours"),
        };
        let mode = t(if info.dark { "orba.settings.appearance.dark" } else { "orba.settings.appearance.light" });
        let in_use = showing[info.dark as usize] == info.name;
        let name = info.name.clone();
        let (use_name, edit_name, export_name, delete_name) = (name.clone(), name.clone(), name.clone(), name.clone());
        let button = |id: &str, label: &str| Button::new((SharedString::from(format!("orba-themes-{id}")), index)).ghost().xsmall().label(t(label));
        h_flex()
            .id(("orba-themes-row", index))
            .w_full()
            .gap(space::SM)
            .py(space::XS)
            .child(div().flex_1().min_w_0().truncate().text_sm().child(name))
            .child(div().text_xs().text_color(cx.theme().muted_foreground).child(SharedString::from(format!("{mode} · {source}"))))
            .when(in_use, |row| row.child(div().text_xs().text_color(cx.theme().primary).child(t("orba.themes.in_use"))))
            .when(!in_use, |row| {
                row.child(button("use", "orba.themes.use").on_click(move |_, _, cx| {
                    if let Err(error) = theme::select(&use_name, cx) {
                        eprintln!("orba: the theme was not used: {error:#}");
                    }
                }))
            })
            .child(button("edit", "orba.themes.edit").on_click(move |_, window, cx| edit_theme(&edit_name, window, cx)))
            .child(button("export", "orba.themes.export").on_click(move |_, window, cx| match theme::export(&export_name, cx) {
                Ok(text) => crate::files::save_as(&format!("{export_name}.json"), move || text, window, cx),
                Err(error) => crate::notify::error(crate::ui::error_text(&error), window, cx),
            }))
            .when(info.is_users(), |row| {
                row.child(button("delete", "orba.action.delete").on_click(move |_, window, cx| {
                    let name = delete_name.clone();
                    crate::dialog::confirm_delete(&delete_name, window, cx, move |window, cx| {
                        let deleting = theme::delete(&name, cx);
                        window
                            .spawn(cx, async move |cx| {
                                if let Err(error) = deleting.await {
                                    let _ = cx.update(|window, cx| crate::notify::error(crate::ui::error_text(&error), window, cx));
                                }
                            })
                            .detach();
                    })
                }))
            })
    });
    let has_folder = folder.is_some();
    v_flex()
        .w_full()
        .gap(space::SM)
        .children(problems.into_iter().enumerate().map(|(index, problem)| {
            let file = problem.path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
            Notice::warning(("orba-themes-problem", index), problem.message).title(crate::t!("orba.themes.problem_title", file = file))
        }))
        .child(v_flex().w_full().children(rows))
        .child(
            h_flex()
                .gap(space::SM)
                .child(Button::new("orba-themes-import").small().label(t("orba.themes.import")).disabled(!has_folder).on_click(|_, window, cx| import_theme(window, cx)))
                .when(has_folder, |row| row.children(zed_choice(cx)))
                .when_some(folder, |row, folder: std::path::PathBuf| {
                    row.child(Button::new("orba-themes-folder").small().ghost().label(t("orba.themes.open_folder")).on_click(move |_, _, cx| cx.open_with_system(&folder)))
                }),
        )
        .when(!has_folder, |this| this.child(div().text_sm().text_color(cx.theme().muted_foreground).child(t("orba.themes.no_folder"))))
}

/// A dropdown of the Zed themes on this computer, to import one family of
/// them; nothing where Zed has none.
fn zed_choice(cx: &App) -> Option<crate::ui::Select> {
    let found = theme::zed_themes(cx).filter(|found| !found.is_empty())?;
    // Two families of the same name (an extension's variants) are told
    // apart by their file names.
    let shared = |name: &str| found.iter().filter(|family| family.family == name).count() > 1;
    let options: Vec<(Option<usize>, SharedString)> = found
        .iter()
        .enumerate()
        .map(|(index, family)| {
            let count = locale::plural("orba.themes.zed_count", family.themes.len() as u64);
            let name = match family.path.file_stem() {
                Some(stem) if shared(&family.family) => format!("{} ({})", family.family, stem.to_string_lossy()),
                _ => family.family.clone(),
            };
            (Some(index), SharedString::from(format!("{name} · {count}")))
        })
        .collect();
    let paths: Vec<std::path::PathBuf> = found.into_iter().map(|family| family.path).collect();
    Some(
        select("orba-themes-zed", options, &None, move |index: &Option<usize>, window, cx| {
            if let Some(path) = index.and_then(|index| paths.get(index)) {
                import_path(path.clone(), window, cx);
            }
        })
        .small()
        .placeholder(t("orba.themes.import_zed")),
    )
}

/// Starts the editor on the Themes page from a theme.
fn edit_theme(name: &str, window: &mut Window, cx: &mut App) {
    if let Some(editor) = cx.try_global::<EditorHandle>().and_then(|handle| handle.0.upgrade()) {
        editor.update(cx, |editor, cx| editor.start_from(name, true, window, cx));
    }
}

/// The settings page's theme editor, for the Edit buttons in the list.
struct EditorHandle(WeakEntity<theme::ThemeEditor>);

impl Global for EditorHandle {}

/// Asks for a theme file and imports it into the themes folder.
fn import_theme(window: &mut Window, cx: &mut App) {
    crate::files::pick_file(window, cx, import_path);
}

/// Imports a theme file, Orba's or Zed's, and says how it went.
fn import_path(path: std::path::PathBuf, window: &mut Window, cx: &mut App) {
    let importing = theme::import(path, cx);
    window
        .spawn(cx, async move |cx| {
            let imported = importing.await;
            let _ = cx.update(|window, cx| match imported {
                Ok(names) => crate::notify::success(crate::t!("orba.themes.imported", names = names.join(", ")), window, cx),
                Err(error) => crate::notify::error(crate::ui::error_text(&error), window, cx),
            });
        })
        .detach();
}

impl Render for SettingsPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Each page with the name it can be opened by.
        let mut pages: Vec<(SharedString, SettingPage)> = Vec::new();
        pages.extend(self.general(cx).map(|page| ("general".into(), page)));
        pages.push(("model".into(), self.model(cx)));
        pages.push(("appearance".into(), self.appearance(cx)));
        pages.push(("themes".into(), self.themes()));
        if let Some(registry) = cx.try_global::<crate::Registry>() {
            let built: Vec<(SharedString, SettingPage)> = registry.settings_pages().iter().map(|(name, build)| (name.clone(), build(cx))).collect();
            pages.extend(built);
        }
        let start = self.wanted.as_ref().and_then(|wanted| pages.iter().position(|(name, _)| name.eq_ignore_ascii_case(wanted))).unwrap_or(0);
        let view = SettingsView::new(("orba-settings-view", self.asked))
            .default_selected_index(SelectIndex { page_ix: start, group_ix: None })
            .pages(pages.into_iter().map(|(_, page)| page));
        // Kept to a width at which a row's control is not far from its label.
        div().id("orba-settings").size_full().max_w(rems(67.5)).child(view)
    }
}
