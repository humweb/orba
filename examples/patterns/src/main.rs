//! The reference app for Orba's design guide (`docs/design.md`): each page
//! shows one of the patterns the guide describes, built only from the
//! shared pieces, in English and Spanish.
//!
//! - Overview: a page header with actions, figures, sections.
//! - Contact form: fields, choices, validation, a confirmed delete.
//! - States: empty, waiting and failed.
//! - Settings: the app's own page and a group on General.

use orba::icons::Lucide;
use orba::kit::*;
use orba::locale::{plural, t};
use orba::settings::{Setting, SettingGroup, SettingItem, SettingPage};
use orba::shell::AppShell;
use orba::ui::alert::Alert;
use orba::ui::button::{Button, ButtonVariants as _};
use orba::ui::form::{field, v_form};
use orba::ui::input::{Input, InputEvent, InputState};
use orba::ui::switch::Switch;
use orba::ui::{ActiveTheme as _, EmptyState, Loading, Page, Section, Stat, StyledExt as _, Tone, dot, segmented, select, space, width};
use orba::{Orba, Plugin, Registry};

/// The app's preferences: where each is kept, and what it is at first.
const AUTOSAVE: Setting<bool> = Setting::new("patterns.autosave", || true);
const PAGE_SIZE: Setting<f64> = Setting::new("patterns.page_size", || 50.0);
const SORT: Setting<String> = Setting::new("patterns.sort", || "name".into());
const REOPEN: Setting<bool> = Setting::new("patterns.reopen", || true);

struct Patterns;

impl Plugin for Patterns {
    fn id(&self) -> &'static str {
        "patterns"
    }

    fn register(&self, registry: &mut Registry) {
        // A page of the app's own in Settings.
        registry.settings_page("projects", |_| {
            SettingPage::new(t("patterns.settings.page")).icon(Lucide::FolderKanban).group(
                SettingGroup::new()
                    .title(t("patterns.settings.defaults"))
                    .item(SettingItem::new(t("patterns.settings.autosave"), AUTOSAVE.switch()).description(t("patterns.settings.autosave_help")))
                    .item(SettingItem::new(t("patterns.settings.page_size"), PAGE_SIZE.number(10.0, 500.0, 10.0)).description(t("patterns.settings.page_size_help")))
                    .item(SettingItem::new(t("patterns.settings.sort"), SORT.dropdown([("name", t("patterns.settings.sort_name")), ("recent", t("patterns.settings.sort_recent"))]))),
            )
        });
        // One preference that does not need a page: a group on General.
        registry.general_settings(|_| SettingGroup::new().title(t("patterns.settings.startup")).item(SettingItem::new(t("patterns.settings.reopen"), REOPEN.switch())));
    }
}

struct Overview;

impl Render for Overview {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _ = window;
        let recent = [("Atlas", 5 * 60), ("Harbor", 3 * 3600), ("Meridian", 2 * 86_400)];
        let now = std::time::SystemTime::now();
        Page::new(t("patterns.overview.title"))
            .description(t("patterns.overview.description"))
            .action(Button::new("export").label(t("patterns.overview.export")).on_click(|_, window, cx| {
                orba::files::save_as("projects.csv", || "name\nAtlas\nHarbor\nMeridian\n", window, cx);
            }))
            // The main action is last and the only primary button.
            .action(Button::new("new").primary().label(t("patterns.overview.new")))
            .child(
                div()
                    .h_flex()
                    .gap(space::XXL)
                    .child(Stat::new(t("patterns.overview.projects"), orba::locale::number(12_480)))
                    .child(Stat::new(t("patterns.overview.passing"), "128").tone(Tone::Success))
                    .child(Stat::new(t("patterns.overview.failing"), "3").tone(Tone::Danger))
                    .child(Stat::new(t("patterns.overview.storage"), orba::format::bytes(3_400_000_000))),
            )
            .child(Section::new(t("patterns.overview.recent")).description(t("patterns.overview.recent_help")).children(recent.map(|(name, seconds)| {
                let when = orba::format::ago(now - std::time::Duration::from_secs(seconds));
                div().h_flex().items_center().gap(space::SM).text_sm().child(dot(Tone::Success, cx)).child(orba::t!("patterns.overview.updated", name = name, when = when))
            })))
            .child(div().text_sm().text_color(cx.theme().muted_foreground).child(plural("patterns.overview.count", 3)))
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Person,
    Company,
}

struct Contact {
    name: Entity<InputState>,
    email: Entity<InputState>,
    kind: Kind,
    region: String,
    notes: bool,
    /// Whether Save has been pressed: errors are shown only after that,
    /// not while the user is still typing for the first time.
    tried: bool,
}

impl Contact {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let name = cx.new(|cx| InputState::new(window, cx));
        let email = cx.new(|cx| InputState::new(window, cx).placeholder("name@example.com"));
        // Errors clear as soon as the field is put right.
        for input in [&name, &email] {
            cx.subscribe(input, |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            })
            .detach();
        }
        Self { name, email, kind: Kind::Person, region: "eu".into(), notes: true, tried: false }
    }

    fn name_error(&self, cx: &App) -> Option<SharedString> {
        (self.tried && self.name.read(cx).value().trim().is_empty()).then(|| t("patterns.contact.name_missing"))
    }

    fn email_error(&self, cx: &App) -> Option<SharedString> {
        let email = self.email.read(cx).value();
        (self.tried && !(email.contains('@') && email.contains('.'))).then(|| t("patterns.contact.email_invalid"))
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.tried = true;
        if self.name_error(cx).is_none() && self.email_error(cx).is_none() {
            orba::notify::success(orba::t!("patterns.contact.saved", name = self.name.read(cx).value()), window, cx);
        }
        cx.notify();
    }
}

/// The line under a field that says what is wrong with it.
fn field_error(message: Option<SharedString>, cx: &App) -> Option<Div> {
    message.map(|message| div().text_sm().text_color(cx.theme().danger).child(message))
}

impl Render for Contact {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let kinds = [(Kind::Person, t("patterns.contact.person")), (Kind::Company, t("patterns.contact.company"))];
        let regions = [("eu", "Europe"), ("na", "North America"), ("sa", "South America"), ("af", "Africa"), ("as", "Asia"), ("oc", "Oceania")].map(|(code, name)| (code.to_string(), name));
        let name = self.name.read(cx).value().to_string();
        let form = v_form()
            .child(field().label(t("patterns.contact.name")).required(true).child(div().v_flex().gap(space::XS).child(Input::new(&self.name).id("contact-name")).children(field_error(self.name_error(cx), cx))))
            .child(
                field()
                    .label(t("patterns.contact.email"))
                    .required(true)
                    .description(t("patterns.contact.email_help"))
                    .child(div().v_flex().gap(space::XS).child(Input::new(&self.email).id("contact-email")).children(field_error(self.email_error(cx), cx))),
            )
            // Two or three options: all visible.
            .child(field().label(t("patterns.contact.kind")).child(segmented("contact-kind", kinds, &self.kind, cx.listener(|this, kind: &Kind, _, cx| {
                this.kind = *kind;
                cx.notify();
            }))))
            // More than five: a dropdown.
            .child(field().label(t("patterns.contact.region")).child(select("contact-region", regions, &self.region, cx.listener(|this, region: &String, _, cx| {
                this.region = region.clone();
                cx.notify();
            }))))
            .child(field().label(t("patterns.contact.notes")).description(t("patterns.contact.notes_help")).child(Switch::new("contact-notes").checked(self.notes).on_click(cx.listener(|this, on: &bool, _, cx| {
                this.notes = *on;
                cx.notify();
            }))));
        Page::new(t("patterns.contact.title"))
            .description(t("patterns.contact.description"))
            .narrow()
            .child(
                Section::new(t("patterns.contact.details"))
                    .child(div().max_w(width::FORM).child(form))
                    // The primary action sits at the start of the form's
                    // foot, under the fields it submits.
                    .child(div().h_flex().child(Button::new("contact-save").primary().label(t("patterns.contact.save")).on_click(cx.listener(|this, _, window, cx| this.save(window, cx))))),
            )
            .child(
                // Destructive actions are apart from the rest, say what
                // they do, and ask first.
                Section::new(t("patterns.contact.danger")).description(t("patterns.contact.danger_help")).child(div().h_flex().child(
                    Button::new("contact-delete").danger().label(t("patterns.contact.delete")).on_click(move |_, window, cx| {
                        let name = if name.is_empty() { t("patterns.contact.title").to_string() } else { name.clone() };
                        orba::dialog::confirm_delete(name.clone(), window, cx, move |window, cx| {
                            orba::notify::info(orba::t!("patterns.contact.deleted", name = name), window, cx);
                        });
                    }),
                )),
            )
    }
}

struct States;

impl Render for States {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let frame = |content: AnyElement| div().h(px(220.)).rounded(cx.theme().radius_lg).border_1().border_color(cx.theme().border).child(content);
        Page::new(t("patterns.states.title"))
            .description(t("patterns.states.description"))
            .narrow()
            .child(Section::new(t("patterns.states.empty")).child(frame(
                EmptyState::new(Lucide::FolderOpen, t("patterns.states.empty_title"))
                    .description(t("patterns.states.empty_help"))
                    .action(Button::new("states-new").primary().label(t("patterns.overview.new")))
                    .into_any_element(),
            )))
            .child(Section::new(t("patterns.states.loading")).child(frame(Loading::new(t("patterns.states.loading_label")).on_cancel(|_, _, _| {}).into_any_element())))
            .child(
                Section::new(t("patterns.states.failed"))
                    .child(Alert::error("states-error", t("patterns.states.failed_body")).title(t("patterns.states.failed_title")))
                    .child(Alert::warning("states-warning", t("patterns.states.warning_body"))),
            )
    }
}

fn main() -> anyhow::Result<()> {
    Orba::new("Patterns")
        .local_data("orba-patterns")?
        .translations("en", include_str!("../locales/en.toml"))
        .translations("es", include_str!("../locales/es.toml"))
        .plugin(Patterns)
        .run(|window, cx| {
            // Titles given as keys follow the language while the app runs.
            AppShell::new("Patterns", window, cx)
                .page("overview", "patterns.nav.overview", |_, cx| cx.new(|_| Overview).into())
                .icon(Lucide::LayoutDashboard)
                .page("contact", "patterns.nav.contact", |window, cx| cx.new(|cx| Contact::new(window, cx)).into())
                .icon(Lucide::ContactRound)
                .page("states", "patterns.nav.states", |_, cx| cx.new(|_| States).into())
                .icon(Lucide::CircleDashed)
                .with_settings()
        });
    Ok(())
}
