//! The reference app for Orba's design guide (`docs/design.md`): each page
//! shows one of the patterns the guide describes, built only from the
//! shared pieces, in English and Spanish.
//!
//! - Overview: a page header with actions, figures, sections.
//! - Contact form: fields, choices, validation, a confirmed delete.
//! - States: empty, waiting and failed.
//! - Workbench: a tree, document tabs, a key/value table, a drawer and a
//!   status bar, as an editor-like app arranges them.
//! - IDE: tool windows docked at the edges, which can be moved, hidden
//!   and resized, around groups of tabs split right or down.
//! - Settings: the app's own page and a group on General.

use orba::icons::Lucide;
use orba::kit::*;
use orba::locale::{plural, t};
use orba::settings::{Setting, SettingGroup, SettingItem, SettingPage};
use orba::shell::AppShell;
use orba::ui::button::{Button, ButtonVariants as _};
use orba::ui::form::{field, v_form};
use orba::ui::input::{Input, InputEvent, InputState};
use orba::ui::switch::Switch;
use orba::memory::Split;
use orba::ui::status_bar::StatusBar;
use orba::ui::{EditorArea, GroupId, Place, Side, TabCommand, ToolWindow, ToolWindows};
use orba::ui::{Choice, Drawer, Pair, Pairs, TabLabel, TabStrip, Tabs, TreeItem, TreeState, TreeView, h_resizable, resizable_panel};
use orba::ui::Sizable as _;
use orba::ui::{ActiveTheme as _, EmptyState, Loading, Notice, Page, Section, Stat, StyledExt as _, Tone, dot, segmented, select, space, width};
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
                    .child(Notice::error("states-error", t("patterns.states.failed_body")).title(t("patterns.states.failed_title")))
                    .child(Notice::warning("states-warning", t("patterns.states.warning_body"))),
            )
    }
}

/// An editor-like page: things in a tree at the side, each opened in a
/// tab, with a drawer under them and a status bar at the foot.
struct Workbench {
    tree: TreeState,
    tabs: Tabs<String>,
    side: Split,
    drawer: Split,
    console_open: bool,
    environment: &'static str,
    variables: Entity<Pairs>,
}

impl Workbench {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let variables = cx.new(|cx| Pairs::new(&[Pair::new("region", "eu-west-1"), Pair::new("token", "s3cret")], window, cx).secrets().mono());
        Self {
            // Which folders are open, which tabs, and the sizes of both
            // dividers come back the next time the app starts.
            tree: TreeState::new().open_by_default().remembered("patterns.tree", cx),
            tabs: Tabs::recall("patterns.tabs", cx),
            side: Split::new("patterns.side", cx),
            drawer: Split::new("patterns.drawer", cx),
            console_open: orba::memory::recall("patterns.console", cx).unwrap_or(true),
            environment: "dev",
            variables,
        }
    }

    fn items() -> Vec<TreeItem> {
        let request = |id: &'static str, name: &'static str, method: &'static str| TreeItem::new(id, name).icon(Lucide::FileText).detail(method);
        vec![
            TreeItem::new("users", "Users").icon(Lucide::Folder).count(3).children([request("users/list", "List users", "GET"), request("users/create", "Create user", "POST"), request("users/remove", "Remove user", "DELETE")]),
            TreeItem::new("orders", "Orders").icon(Lucide::Folder).count(2).children([request("orders/list", "List orders", "GET"), request("orders/refund", "Refund order", "POST")]),
        ]
    }
}

impl Render for Workbench {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tree = TreeView::new("bench-tree", self.tree.rows(&Self::items()), self.tabs.active().map(|open| SharedString::from(open.clone())))
            .on_toggle(cx.listener(|this, id: &SharedString, _, cx| {
                this.tree.toggle(id.clone());
                this.tree.remember(cx);
                cx.notify();
            }))
            // Clicking a leaf opens it in a tab, or shows the tab it has.
            .on_select(cx.listener(|this, id: &SharedString, _, cx| {
                if id.contains('/') {
                    this.tabs.open(id.to_string());
                    this.tabs.remember("patterns.tabs", cx);
                    cx.notify();
                }
            }));
        let labels = self.tabs.keys().iter().map(|id| TabLabel::new(id.rsplit('/').next().unwrap_or(id).to_string()).icon(Lucide::FileText).unsaved(id.ends_with("create")));
        let strip = TabStrip::new("bench-tabs", labels, self.tabs.active_index())
            .on_select(cx.listener(|this, index: &usize, _, cx| {
                this.tabs.select(*index);
                this.tabs.remember("patterns.tabs", cx);
                cx.notify();
            }))
            .on_close(cx.listener(|this, index: &usize, _, cx| {
                this.tabs.close(*index);
                this.tabs.remember("patterns.tabs", cx);
                cx.notify();
            }))
            .on_close_all(cx.listener(|this, _, _, cx| {
                this.tabs.close_where(|_, _| true);
                this.tabs.remember("patterns.tabs", cx);
                cx.notify();
            }));
        let document = match self.tabs.active() {
            Some(open) => div().p(space::LG).v_flex().gap(space::MD).child(div().text_sm().text_color(cx.theme().muted_foreground).child(open.clone())).child(self.variables.clone()).into_any_element(),
            None => EmptyState::new(Lucide::MousePointerClick, "Nothing open").description("Choose something in the list to open it here.").into_any_element(),
        };
        // An option can carry a coloured mark; the item under the line
        // does something other than choose.
        let environments = [Choice::new("dev", "Development").tone(Tone::Success), Choice::new("staging", "Staging").tone(Tone::Warning), Choice::new("prod", "Production").tone(Tone::Danger)];
        let environment = select("bench-env", environments, &self.environment, cx.listener(|this, chosen: &&'static str, _, cx| {
            this.environment = chosen;
            cx.notify();
        }))
        .ghost()
        .item("Manage environments…", |_, window, cx| orba::notify::info("Nothing to manage in an example.", window, cx));
        let main = h_resizable("bench-split")
            .with_state(self.side.state())
            .child(resizable_panel().size(self.side.size(0, width::SIDE_PANEL)).child(div().id("bench-side").size_full().overflow_y_scroll().p(space::SM).child(tree)))
            .child(resizable_panel().child(div().size_full().v_flex().child(strip).child(div().flex_1().min_h_0().child(document))));
        let console = Drawer::new("bench-console", "Console", &self.drawer)
            .open(self.console_open)
            .on_close(cx.listener(|this, _, _, cx| {
                this.console_open = false;
                orba::memory::remember("patterns.console", &false, cx);
                cx.notify();
            }))
            .main(main)
            .child(div().p(space::MD).text_sm().font_family(cx.theme().mono_font_family.clone()).child(format!("{}  ready", orba::format::time(std::time::SystemTime::now(), true))));
        let status = StatusBar::new()
            .left(environment)
            .left(div().text_xs().text_color(cx.theme().muted_foreground).child(plural("patterns.overview.count", self.tabs.len() as u64)))
            .right(Button::new("bench-console-toggle").ghost().xsmall().label("Console").on_click(cx.listener(|this, _, _, cx| {
                this.console_open = !this.console_open;
                orba::memory::remember("patterns.console", &this.console_open, cx);
                cx.notify();
            })));
        div().size_full().v_flex().child(div().flex_1().min_h_0().child(console)).child(status)
    }
}

/// The documents of the IDE page, in groups of tabs.
struct IdeEditor {
    area: EditorArea<String>,
}

impl Render for IdeEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let on_command = cx.listener(|this, (group, command): &(GroupId, TabCommand), window, cx| {
            if let TabCommand::CopyPath(index) = command {
                let path = this.area.tabs(*group).and_then(|tabs| tabs.keys().get(*index).cloned()).unwrap_or_default();
                cx.write_to_clipboard(ClipboardItem::new_string(path.clone()));
                orba::notify::info(format!("Copied {path}"), window, cx);
            }
            this.area.apply(*group, command, |_| true, |path| path.ends_with("create"));
            this.area.remember("patterns.ide.area", cx);
            cx.notify();
        });
        let muted = cx.theme().muted_foreground;
        div().size_full().child(self.area.element(
            |path, pinned| TabLabel::new(path.rsplit('/').next().unwrap_or(path).to_string()).icon(Lucide::FileText).pinned(pinned).unsaved(path.ends_with("create")),
            |path, _, _| div().p(space::LG).text_sm().font_family("monospace").child(format!("// {path}")).into_any_element(),
            move || div().size_full().flex().items_center().justify_center().text_sm().text_color(muted).child("Open a file from the Project tool window").into_any_element(),
            on_command,
            true,
            window,
            cx,
        ))
    }
}

/// The Project tool window: opens what is clicked in the editor.
struct ProjectTree {
    tree: TreeState,
    editor: Entity<IdeEditor>,
}

impl Render for ProjectTree {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let editor = self.editor.clone();
        div().p(space::SM).child(
            TreeView::new("ide-tree", self.tree.rows(&Workbench::items()), None)
                .on_toggle(cx.listener(|this, id: &SharedString, _, cx| {
                    this.tree.toggle(id.clone());
                    this.tree.remember(cx);
                    cx.notify();
                }))
                .on_select(move |id: &SharedString, _, cx| {
                    if id.contains('/') {
                        editor.update(cx, |editor, cx| {
                            editor.area.open(id.to_string());
                            editor.area.remember("patterns.ide.area", cx);
                            cx.notify();
                        });
                    }
                }),
        )
    }
}

/// A tool window with a line of text, standing in for a real one.
struct Note(&'static str);

impl Render for Note {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div().p(space::MD).text_sm().text_color(cx.theme().muted_foreground).child(self.0)
    }
}

fn ide(_: &mut Window, cx: &mut App) -> AnyView {
    let editor = cx.new(|cx| IdeEditor { area: EditorArea::recall("ide-editor", "patterns.ide.area", cx) });
    let tree_editor = editor.clone();
    cx.new(|cx| {
        ToolWindows::new("patterns-ide", cx)
            .tool(ToolWindow::new("project", "Project", Lucide::FolderTree, Side::Left, move |_, cx| ProjectTree { tree: TreeState::new().open_by_default().remembered("patterns.ide.tree", cx), editor: tree_editor.clone() }).open_at_first())
            .tool(ToolWindow::new("structure", "Structure", Lucide::ListTree, Place::second(Side::Left), |_, _| Note("The outline of the open file.")).open_at_first())
            .tool(ToolWindow::new("terminal", "Terminal", Lucide::SquareTerminal, Side::Bottom, |_, _| Note("$ cargo run")).open_at_first())
            .tool(ToolWindow::new("problems", "Problems", Lucide::TriangleAlert, Side::Bottom, |_, _| Note("No problems.")))
            .center(editor)
    })
    .into()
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
                .page("workbench", "Workbench", |window, cx| cx.new(|cx| Workbench::new(window, cx)).into())
                .icon(Lucide::PanelsTopLeft)
                .page("ide", "IDE", ide)
                .icon(Lucide::AppWindow)
                .with_settings()
        });
    Ok(())
}
