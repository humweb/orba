//! A ready-made settings page: the model provider and its credential, and
//! the app's appearance.

use gpui_kit::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, StyledExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::models::{self, AppSecrets, AppSettings, MODEL_SETTING, ModelChoice, ProviderSpec};
use crate::theme::{self, Appearance};

pub use crate::theme::APPEARANCE_SETTING as THEME_SETTING;

/// Applies saved settings when the app starts: the appearance, and the
/// chosen model. A model that cannot be built yet, say because its key was
/// removed, is left for the settings page to report.
pub(crate) fn apply_saved(cx: &mut App) {
    theme::apply_saved(cx);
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
        let mut this = Self { providers, provider: choice.provider, model, address, secret, has_secret: false, status: None };
        this.refresh_secret(cx);
        this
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
                (format!("Saved. Now using {name}.").into(), false)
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
                (format!("Your {} {called} was removed from this computer.", spec.label).into(), false)
            }
            Err(error) => (format!("{error:#}").into(), true),
        });
        cx.notify();
    }

    fn set_appearance(&mut self, appearance: Appearance, window: &mut Window, cx: &mut Context<Self>) {
        theme::set_appearance(appearance, Some(window), cx);
        cx.notify();
    }

    fn pick_theme(&mut self, name: &str, cx: &mut Context<Self>) {
        if let Err(error) = theme::select(name, cx) {
            self.status = Some((format!("{error:#}").into(), true));
        }
        cx.notify();
    }
}

fn section(title: &'static str, cx: &App) -> Div {
    div().v_flex().gap_3().child(div().text_sm().font_semibold().text_color(cx.theme().muted_foreground).child(title))
}

fn labelled(label: impl Into<SharedString>, control: impl IntoElement) -> Div {
    div().v_flex().gap_1().child(div().text_sm().child(label.into())).child(control)
}

impl Render for SettingsPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let spec = self.spec().cloned();

        let providers = div().h_flex().flex_wrap().gap_2().children(self.providers.iter().map(|option| {
            let id = option.id.clone();
            let button = Button::new(SharedString::from(format!("orba-settings-provider-{id}"))).label(option.label.clone());
            let button = if id == self.provider { button.primary() } else { button };
            button.on_click(cx.listener(move |this, _, _, cx| this.choose(id.clone(), cx)))
        }));

        let mut model = section("Model", cx).child(providers);
        if let Some(spec) = &spec {
            if spec.needs_nothing() {
                model = model.child(div().text_sm().text_color(muted).child("Nothing to set up. Nothing leaves this computer."));
            } else {
                if spec.uses_model {
                    model = model
                        .child(labelled(spec.model_label.clone(), Input::new(&self.model).id("orba-settings-model")))
                        .child(div().text_xs().text_color(muted).child(spec.model_hint.clone()));
                }
                model = model
                    .child(labelled(spec.address_label.clone(), Input::new(&self.address).id("orba-settings-address")))
                    .child(div().text_xs().text_color(muted).child(spec.address_hint.clone()));
            }
            if let Some(called) = &spec.credential {
                let saved = self.has_secret;
                // Capitalised for use as a field label.
                let mut label = called.clone();
                if let Some(first) = label.get_mut(0..1) {
                    first.make_ascii_uppercase();
                }
                model = model.child(labelled(label, Input::new(&self.secret).id("orba-settings-secret"))).child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .id("orba-settings-secret-state")
                                .test_support()
                                .aria_label(if saved { "saved" } else { "none" })
                                .text_xs()
                                .text_color(muted)
                                .child(if saved {
                                    "One is saved in this computer's credential store. Type a new one to replace it."
                                } else {
                                    "Kept in this computer's credential store, never in the app's files."
                                }),
                        )
                        .when(saved, |this| {
                            this.child(
                                Button::new("orba-settings-forget")
                                    .ghost()
                                    .xsmall()
                                    .label("Remove")
                                    .on_click(cx.listener(|this, _, _, cx| this.forget_secret(cx))),
                            )
                        }),
                );
            }
        }
        let model = model
            .child(
                div().h_flex().child(
                    Button::new("orba-settings-save").primary().label("Save").on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
                ),
            )
            .when_some(self.status.clone(), |this, (message, failed)| {
                this.child(
                    div()
                        .id("orba-settings-status")
                        .test_support()
                        .aria_label(message.clone())
                        .text_sm()
                        .when(failed, |this| this.text_color(cx.theme().danger))
                        .child(message),
                )
            });

        let chosen = theme::appearance(cx);
        let appearance_button = |id: &'static str, label: &'static str, appearance: Appearance| {
            let button = Button::new(id).label(label);
            let button = if appearance == chosen { button.primary() } else { button };
            button.on_click(cx.listener(move |this, _, window, cx| this.set_appearance(appearance, window, cx)))
        };
        let mut appearance = section("Appearance", cx).child(
            div()
                .h_flex()
                .gap_2()
                .child(appearance_button("orba-settings-system", "Match system", Appearance::System))
                .child(appearance_button("orba-settings-light", "Light", Appearance::Light))
                .child(appearance_button("orba-settings-dark", "Dark", Appearance::Dark)),
        );
        let density = crate::density::current(cx);
        appearance = appearance.child(labelled(
            "Density",
            div().h_flex().gap_2().children(crate::density::Density::ALL.into_iter().map(|option| {
                let button = Button::new(SharedString::from(format!("orba-settings-density-{}", option.label().to_lowercase()))).label(option.label());
                let button = if option == density { button.primary() } else { button };
                button.on_click(cx.listener(move |this, _, _, cx| {
                    if let Err(error) = crate::density::set(option, cx) {
                        this.status = Some((format!("{error:#}").into(), true));
                    }
                    cx.notify();
                }))
            })),
        ));
        // A choice of theme is offered only where the app has more than one.
        let themes = theme::available(cx);
        for (dark, label) in [(false, "Light theme"), (true, "Dark theme")] {
            let options: Vec<&theme::ThemeInfo> = themes.iter().filter(|theme| theme.dark == dark).collect();
            if options.len() < 2 {
                continue;
            }
            let current = theme::selected(dark, cx);
            appearance = appearance.child(labelled(
                label,
                div().h_flex().flex_wrap().gap_2().children(options.into_iter().map(|option| {
                    let name = option.name.clone();
                    let button = Button::new(SharedString::from(format!("orba-settings-theme-{name}"))).small().label(name.clone());
                    let button = if name == current { button.primary() } else { button };
                    button.on_click(cx.listener(move |this, _, _, cx| this.pick_theme(&name, cx)))
                })),
            ));
        }

        div()
            .id("orba-settings")
            .size_full()
            .overflow_y_scroll()
            .p_6()
            .child(div().v_flex().gap_8().max_w(px(560.)).child(div().text_xl().font_semibold().child("Settings")).child(model).child(appearance))
    }
}
