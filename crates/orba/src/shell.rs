//! The frame of an app: a sidebar to move between pages, the page itself,
//! a command palette, and a status line.
//!
//! An app is a list of pages. Each page is any view: a chat, a table, an
//! editor, a dashboard. Pages are built the first time they are opened and
//! kept, so switching away and back loses nothing.
//!
//! ```no_run
//! use orba::chat::ChatShell;
//! use orba::kit::AppContext as _;
//! use orba::shell::AppShell;
//!
//! # fn main() -> anyhow::Result<()> {
//! orba::Orba::new("Studio").local_data("studio")?.run(|window, cx| {
//!     AppShell::new("Studio", window, cx)
//!         .page("chat", "Chat", |window, cx| cx.new(|cx| ChatShell::new(window, cx)).into())
//!         .with_settings()
//! });
//! # Ok(())
//! # }
//! ```

use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, StyledExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::Registry;
use crate::icons::{Icon, Lucide};
use crate::app::{CommandPalette, Route, ToggleSidebar};
use crate::models::ActiveModel;
use crate::settings::SettingsPage;

type BuildPage = Rc<dyn Fn(&mut Window, &mut App) -> AnyView>;

/// Something any part of the app shows at the right of the status line: a figure or a state
/// ("$0.42/h", "3 syncing"), with an icon, that may open something when clicked. Set with
/// [`set_status_item`].
///
/// ```no_run
/// # use orba::kit::*;
/// # use orba::icons::Lucide;
/// # fn show(cx: &mut App) {
/// let item = orba::shell::StatusItem::new("$0.42/h").icon(Lucide::Wallet).tooltip("About $307 a month").on_click(|_, cx| orba::app::navigate("cost", None, cx));
/// orba::shell::set_status_item("cost", Some(item), cx);
/// # }
/// ```
#[derive(Clone)]
pub struct StatusItem {
    text: SharedString,
    icon: Option<Lucide>,
    tooltip: Option<SharedString>,
    on_click: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
}

impl StatusItem {
    pub fn new(text: impl Into<SharedString>) -> Self {
        Self { text: text.into(), icon: None, tooltip: None, on_click: None }
    }

    pub fn icon(mut self, icon: Lucide) -> Self {
        self.icon = Some(icon);
        self
    }

    /// What it means, shown when hovered.
    pub fn tooltip(mut self, tooltip: impl Into<SharedString>) -> Self {
        self.tooltip = Some(tooltip.into());
        self
    }

    pub fn on_click(mut self, run: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(run));
        self
    }
}

/// The status items shown, in the order they were first set.
#[derive(Default)]
struct StatusItems(Vec<(SharedString, StatusItem)>);

impl Global for StatusItems {}

/// Shows `item` in the status line as `id`, in place of what `id` showed before; `None` takes
/// it away.
pub fn set_status_item(id: impl Into<SharedString>, item: Option<StatusItem>, cx: &mut App) {
    let id = id.into();
    let items = &mut cx.default_global::<StatusItems>().0;
    match (items.iter().position(|(shown, _)| *shown == id), item) {
        (Some(at), Some(item)) => items[at].1 = item,
        (Some(at), None) => {
            items.remove(at);
        }
        (None, Some(item)) => items.push((id, item)),
        (None, None) => {}
    }
}

/// The text of the status item shown as `id`, if any (for tests).
pub fn status_item_text(id: &str, cx: &App) -> Option<SharedString> {
    cx.try_global::<StatusItems>()?.0.iter().find(|(shown, _)| shown == id).map(|(_, item)| item.text.clone())
}

struct Page {
    id: SharedString,
    title: SharedString,
    /// A heading the page is listed under, if any.
    group: Option<SharedString>,
    /// Listed at the foot of the sidebar, apart from the app's own pages.
    pinned: bool,
    /// Opened by its route only, never listed (a page about one thing,
    /// reached from where that thing is shown).
    hidden: bool,
    /// The asset path of the icon shown beside the title, if any.
    icon: Option<SharedString>,
    build: BuildPage,
}

/// Something the command palette can do.
#[derive(Clone)]
struct PaletteItem {
    title: SharedString,
    /// Quieter text after the title: where an entry from a source is.
    detail: Option<SharedString>,
    run: Rc<dyn Fn(&mut AppShell, &mut Window, &mut Context<AppShell>)>,
}

/// An entry an app's [palette source](add_palette_source) offers: a title
/// the search matches, a quieter detail beside it, and what choosing it does.
pub struct PaletteEntry {
    pub title: SharedString,
    pub detail: Option<SharedString>,
    pub run: Rc<dyn Fn(&mut Window, &mut App)>,
}

impl PaletteEntry {
    pub fn new(title: impl Into<SharedString>, run: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        Self { title: title.into(), detail: None, run: Rc::new(run) }
    }

    /// Quieter text after the title, such as where the thing is.
    pub fn detail(mut self, detail: impl Into<SharedString>) -> Self {
        self.detail = Some(detail.into());
        self
    }
}

/// Whether the shell's sidebar is collapsed, for the app's own sidebar sections.
#[derive(Default)]
struct SidebarCollapsed(bool);

impl gpui_kit::Global for SidebarCollapsed {}

/// Whether the shell's sidebar is collapsed to a rail of icons: a sidebar
/// [section](AppShell::section) draws icons only then.
pub fn sidebar_collapsed(cx: &App) -> bool {
    cx.try_global::<SidebarCollapsed>().is_some_and(|collapsed| collapsed.0)
}

type PaletteSource = Rc<dyn Fn(&str, &App) -> Vec<PaletteEntry>>;

/// The palette's sources, as apps added them.
#[derive(Default)]
struct PaletteSources(Vec<PaletteSource>);

impl gpui_kit::Global for PaletteSources {}

/// Adds entries to the command palette that depend on what is open: the
/// objects of the document shown, the records of a table. `source` is given
/// what has been typed (in lower case) each time it changes and returns the
/// entries to offer; the palette keeps those whose title has every word
/// typed. Keep it quick: it runs on every keystroke.
///
/// ```
/// use orba::kit::*;
/// use orba::shell::{PaletteEntry, add_palette_source};
///
/// fn register(cx: &mut App) {
///     add_palette_source(cx, |_query, _cx| vec![PaletteEntry::new("Open report.csv", |_, _| println!("open")).detail("Documents")]);
/// }
/// ```
pub fn add_palette_source(cx: &mut App, source: impl Fn(&str, &App) -> Vec<PaletteEntry> + 'static) {
    cx.default_global::<PaletteSources>().0.push(Rc::new(source));
}

struct Palette {
    query: Entity<InputState>,
    /// What had the keyboard before the palette opened. It gets it back
    /// when the palette closes, before a command runs, so the command's
    /// action reaches the page that handles it.
    restore: Option<FocusHandle>,
    _subscription: Subscription,
}

/// The root view of an app with more than one screen.
pub struct AppShell {
    title: SharedString,
    pages: Vec<Page>,
    /// Pages already built, by index.
    views: HashMap<usize, AnyView>,
    active: usize,
    /// The page that was showing when the app last quit, until the first
    /// frame, by when the pages have been added and it can be shown.
    restore: Option<SharedString>,
    collapsed: bool,
    /// The pointer is over the collapsed sidebar's mark, which then shows
    /// the icon for opening the sidebar.
    mark_hovered: bool,
    palette: Option<Palette>,
    status: Option<SharedString>,
    /// The app's own sections of the sidebar, under the pages.
    sections: Vec<(SharedString, AnyView)>,
    focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl AppShell {
    pub fn new(title: impl Into<SharedString>, _: &mut Window, cx: &mut Context<Self>) -> Self {
        // The status line names the model in use, which can change.
        let model_changes = cx.observe_global::<ActiveModel>(|_, cx| cx.notify());
        // Anything in the app can send the user to a page by setting the route.
        let route_changes = cx.observe_global::<Route>(|this, cx| {
            let wanted = cx.global::<Route>().page.clone();
            if let Some(index) = this.pages.iter().position(|page| page.id == wanted) {
                this.active = index;
                this.restore = None;
                this.remember_page(cx);
                cx.notify();
            }
        });
        Self {
            title: title.into(),
            pages: Vec::new(),
            views: HashMap::new(),
            active: 0,
            restore: crate::memory::recall(LAST_PAGE, cx),
            collapsed: crate::memory::recall(SIDEBAR_HIDDEN, cx).unwrap_or(false),
            mark_hovered: false,
            palette: None,
            status: None,
            sections: Vec::new(),
            focus: cx.focus_handle(),
            _subscriptions: vec![model_changes, route_changes, cx.observe_global::<StatusItems>(|_, cx| cx.notify())],
        }
    }

    /// Adds a page. `build` runs the first time the page is opened.
    pub fn page(
        mut self,
        id: impl Into<SharedString>,
        title: impl Into<SharedString>,
        build: impl Fn(&mut Window, &mut App) -> AnyView + 'static,
    ) -> Self {
        self.pages.push(Page { id: id.into(), title: title.into(), group: None, pinned: false, hidden: false, icon: None, build: Rc::new(build) });
        self
    }

    /// Leaves the page just added out of the sidebar: it opens only when
    /// the app sends the user there with [`crate::app::navigate`], such as
    /// a settings page for one of the things the app lists. It is not
    /// reopened at the next start either.
    pub fn hidden(mut self) -> Self {
        if let Some(page) = self.pages.last_mut() {
            page.hidden = true;
        }
        self
    }

    /// Gives the page just added an icon, such as `Lucide::Database`. With
    /// icons, a collapsed sidebar shows them instead of initials.
    pub fn icon(mut self, icon: impl crate::icons::IconNamed) -> Self {
        if let Some(page) = self.pages.last_mut() {
            page.icon = Some(icon.path());
        }
        self
    }

    /// Gives the page just added an icon from one of the app's own
    /// [`IconSet`](crate::icons::IconSet)s.
    pub fn custom_icon(mut self, name: &str) -> Self {
        if let Some(page) = self.pages.last_mut() {
            page.icon = Some(format!("icons/{name}.svg").into());
        }
        self
    }

    /// Adds a page listed under a heading. Pages sharing a heading are
    /// shown together.
    pub fn page_in(
        mut self,
        group: impl Into<SharedString>,
        id: impl Into<SharedString>,
        title: impl Into<SharedString>,
        build: impl Fn(&mut Window, &mut App) -> AnyView + 'static,
    ) -> Self {
        self.pages.push(Page { id: id.into(), title: title.into(), group: Some(group.into()), pinned: false, hidden: false, icon: None, build: Rc::new(build) });
        self
    }

    /// Adds a section of the app's own to the sidebar, under the pages:
    /// pinned items, recent documents. `view` draws it; `title` heads it
    /// while the sidebar is open. When the sidebar is collapsed to icons the
    /// view is still drawn, in the narrow rail: read
    /// [`sidebar_collapsed`] in it to draw icons only.
    ///
    /// ```
    /// # use orba::kit::*;
    /// # use orba::shell::AppShell;
    /// struct Pinned;
    /// impl Render for Pinned {
    ///     fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
    ///         div().child("report.csv")
    ///     }
    /// }
    /// # fn build(window: &mut Window, cx: &mut Context<AppShell>) -> AppShell {
    /// let pinned = cx.new(|_| Pinned);
    /// AppShell::new("Notes", window, cx).section("Pinned", pinned)
    /// # }
    /// ```
    pub fn section(mut self, title: impl Into<SharedString>, view: impl Into<AnyView>) -> Self {
        self.sections.push((title.into(), view.into()));
        self
    }

    /// Whether the sidebar is collapsed to a rail of icons.
    pub fn is_collapsed(&self) -> bool {
        self.collapsed
    }

    /// Adds Orba's settings page at the foot of the sidebar, where the
    /// user picks a model provider and enters its key.
    pub fn with_settings(mut self) -> Self {
        let build: BuildPage = Rc::new(|window, cx| cx.new(|cx| SettingsPage::new(window, cx)).into());
        self.pages.push(Page { id: "settings".into(), title: "orba.settings.title".into(), group: None, pinned: true, hidden: false, icon: Some(crate::icons::IconNamed::path(crate::icons::IconName::Settings)), build });
        self
    }

    /// The id of the page on screen.
    pub fn active_page(&self) -> Option<SharedString> {
        self.pages.get(self.active).map(|page| page.id.clone())
    }

    /// Remembers the page showing, to open on it next time. Settings is
    /// not remembered: an app that opens on its settings looks broken.
    fn remember_page(&self, cx: &mut App) {
        if let Some(page) = self.pages.get(self.active).filter(|page| !page.pinned && !page.hidden) {
            crate::memory::remember(LAST_PAGE, &page.id.to_string(), cx);
        }
    }

    /// Shows the page with this id. Returns whether there is one.
    pub fn open_page(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(index) = self.pages.iter().position(|page| page.id.as_ref() == id) else { return false };
        self.active = index;
        self.restore = None;
        self.remember_page(cx);
        self.view(index, window, cx);
        // Arriving by the sidebar or the palette carries nothing for the
        // page to show. A route already pointing here is left alone, so a
        // parameter set by `navigate` survives the shell following it.
        if crate::app::route(cx).page.as_ref() != id {
            crate::app::navigate(id.to_owned(), None, cx);
        }
        cx.notify();
        true
    }

    /// Sets the text at the right of the status line, such as "Synced" or
    /// "Offline". `None` clears it.
    pub fn set_status(&mut self, status: Option<SharedString>, cx: &mut Context<Self>) {
        self.status = status;
        cx.notify();
    }

    fn view(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyView> {
        if !self.views.contains_key(&index) {
            let build = self.pages.get(index)?.build.clone();
            let view = build(window, cx);
            self.views.insert(index, view);
        }
        self.views.get(&index).cloned()
    }

    /// Everything the palette offers: every page listed, then every
    /// command plugins registered.
    fn palette_items(&self, cx: &App) -> Vec<PaletteItem> {
        let mut items: Vec<PaletteItem> = self
            .pages
            .iter()
            .filter(|page| !page.hidden)
            .map(|page| {
                let id = page.id.clone();
                PaletteItem {
                    title: crate::t!("orba.shell.go_to", page = crate::locale::text(&page.title)),
                    detail: None,
                    run: Rc::new(move |shell, window, cx| {
                        shell.open_page(&id, window, cx);
                    }),
                }
            })
            .collect();
        if let Some(registry) = cx.try_global::<Registry>() {
            for command in registry.commands() {
                let run = command.run.clone();
                items.push(PaletteItem { title: crate::locale::text(&command.title), detail: None, run: Rc::new(move |_, window, cx| run(window, cx)) });
            }
            // Commands that are also in a menu: the palette does what the
            // menu item would.
            for command in registry.menu_commands() {
                let action = command.action.boxed_clone();
                items.push(PaletteItem { title: crate::locale::text(&command.title), detail: None, run: Rc::new(move |_, window, cx| window.dispatch_action(action.boxed_clone(), cx)) });
            }
        }
        if let Some(sources) = cx.try_global::<PaletteSources>() {
            let query = self.palette.as_ref().map(|palette| palette.query.read(cx).value().trim().to_lowercase()).unwrap_or_default();
            for source in &sources.0 {
                for entry in source(&query, cx) {
                    let run = entry.run.clone();
                    items.push(PaletteItem { title: entry.title, detail: entry.detail, run: Rc::new(move |_, window, cx| run(window, cx)) });
                }
            }
        }
        items
    }

    /// The palette's items that match what has been typed, best first.
    fn palette_matches(&self, cx: &App) -> Vec<PaletteItem> {
        let query = self.palette.as_ref().map(|palette| palette.query.read(cx).value().trim().to_lowercase()).unwrap_or_default();
        let words: Vec<&str> = query.split_whitespace().collect();
        self.palette_items(cx)
            .into_iter()
            .filter(|item| {
                let title = item.title.to_lowercase();
                words.iter().all(|word| title.contains(word))
            })
            .collect()
    }

    /// Opens the command palette, or closes it if it is open.
    pub fn toggle_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(palette) = self.palette.take() {
            window.focus(palette.restore.as_ref().unwrap_or(&self.focus), cx);
            cx.notify();
            return;
        }
        let restore = window.focused(cx);
        let query = cx.new(|cx| InputState::new(window, cx).placeholder(crate::locale::t("orba.shell.palette_placeholder")));
        query.update(cx, |query, cx| query.focus(window, cx));
        let subscription = cx.subscribe_in(&query, window, |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::PressEnter { .. } => this.run_palette_item(0, window, cx),
            InputEvent::Change => cx.notify(),
            _ => {}
        });
        self.palette = Some(Palette { query, restore, _subscription: subscription });
        cx.notify();
    }

    fn run_palette_item(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.palette_matches(cx).into_iter().nth(index) else { return };
        let restore = self.palette.take().and_then(|palette| palette.restore);
        window.focus(restore.as_ref().unwrap_or(&self.focus), cx);
        (item.run)(self, window, cx);
        cx.notify();
    }

    fn nav_item(&self, index: usize, page: &Page, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let selected = index == self.active;
        let id = page.id.clone();
        // Collapsed, a page is its icon, or its initial if it has none.
        let icon_color = if selected { cx.theme().primary } else { cx.theme().muted_foreground };
        let spacing = crate::density::spacing(cx);
        let icon = page.icon.clone().map(|path| crate::icons::Icon::default().path(path).size(spacing.icon).text_color(icon_color));
        let label: Option<SharedString> = match (self.collapsed, icon.is_some()) {
            (false, _) => Some(crate::locale::text(&page.title)),
            (true, true) => None,
            (true, false) => Some(crate::locale::text(&page.title).chars().next().map(|initial| initial.to_string()).unwrap_or_default().into()),
        };
        div()
            .id(SharedString::from(format!("orba-nav-{id}")))
            .test_support()
            .role(gpui_kit::Role::Button)
            .aria_label(crate::locale::text(&page.title))
            .aria_selected(selected)
            .relative()
            .h_flex()
            .items_center()
            .gap_2()
            .px(spacing.pad_x)
            .flex_none()
            .h(spacing.row + crate::scale::scaled(px(4.), cx))
            .rounded(cx.theme().radius)
            .text_size(spacing.text)
            .text_color(if selected { cx.theme().sidebar_foreground } else { cx.theme().muted_foreground })
            .when(self.collapsed, |this| this.justify_center())
            .when(selected, |this| this.bg(cx.theme().sidebar_accent).font_medium())
            .hover(|this| this.bg(cx.theme().sidebar_accent).text_color(cx.theme().sidebar_foreground))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.open_page(&id, window, cx);
            }))
            .children(icon)
            // The label's line is as tall as the icon beside it, so the two
            // centre together rather than the text sitting low in a taller line.
            .children(label.map(|label| div().truncate().line_height(spacing.icon + crate::scale::scaled(px(2.), cx)).child(label)))
    }
}

/// Where the shell remembers the page last shown and the sidebar's state.
const LAST_PAGE: &str = "orba.shell.page";
const SIDEBAR_HIDDEN: &str = "orba.shell.sidebar_hidden";

impl AppShell {
    /// The items parts of the app put in the status line.
    fn status_items(&self, cx: &App) -> Vec<AnyElement> {
        let Some(items) = cx.try_global::<StatusItems>() else { return Vec::new() };
        let hover = cx.theme().foreground;
        items
            .0
            .iter()
            .map(|(id, item)| {
                let mut shown = div().id(ElementId::Name(format!("orba-status-{id}").into())).test_support().h_flex().items_center().gap_1().aria_label(item.text.clone()).children(item.icon.map(|icon| Icon::new(icon).xsmall())).child(item.text.clone());
                if let Some(tooltip) = item.tooltip.clone() {
                    shown = shown.tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tooltip.clone()).build(window, cx));
                }
                if let Some(run) = item.on_click.clone() {
                    shown = shown.cursor_pointer().hover(move |s| s.text_color(hover)).on_click(move |_, window, cx| run(window, cx));
                }
                shown.into_any_element()
            })
            .collect()
    }
}

impl Render for AppShell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(index) = self.restore.take().and_then(|last| self.pages.iter().position(|page| page.id == last)) {
            self.active = index;
        }
        let content = self.view(self.active, window, cx);
        let muted = cx.theme().muted_foreground;
        // The app's sections draw themselves for the sidebar as it is; they redraw when it changes.
        if sidebar_collapsed(cx) != self.collapsed {
            cx.set_global(SidebarCollapsed(self.collapsed));
            for (_, view) in &self.sections {
                App::notify(cx, view.entity_id());
            }
        }

        // Pages in the order added, each heading shown once.
        let mut nav = div().v_flex().flex_1().min_h_0().gap(crate::density::spacing(cx).gap);
        let mut heading: Option<SharedString> = None;
        for (index, page) in self.pages.iter().enumerate().filter(|(_, page)| !page.pinned && !page.hidden) {
            if page.group != heading {
                heading = page.group.clone();
                if let (Some(group), false) = (&heading, self.collapsed) {
                    nav = nav.child(div().px_2().pt_3().pb_1().text_xs().font_semibold().text_color(muted).child(crate::locale::text(group).to_uppercase()));
                }
            }
            nav = nav.child(self.nav_item(index, page, cx));
        }
        for (index, (title, view)) in self.sections.iter().enumerate() {
            if !self.collapsed {
                nav = nav.child(div().px_2().pt_3().pb_1().text_xs().font_semibold().text_color(muted).child(crate::locale::text(title).to_uppercase()));
            }
            nav = nav.child(div().id(("orba-shell-section", index)).test_support().child(view.clone()));
        }
        let pinned = div()
            .v_flex()
            .gap_1()
            .children(self.pages.iter().enumerate().filter(|(_, page)| page.pinned).map(|(index, page)| self.nav_item(index, page, cx)));

        // The app's mark: its initial on its accent colour.
        let initial: String = self.title.chars().next().map(|initial| initial.to_uppercase().collect()).unwrap_or_default();
        let make_mark = |id: &'static str| {
            div()
                .id(id)
                .test_support()
                .flex_none()
                .size(rems(1.375))
                .rounded(cx.theme().radius)
                .bg(cx.theme().primary)
                .text_color(cx.theme().primary_foreground)
                .text_xs()
                .font_bold()
                .flex()
                .items_center()
                .justify_center()
                .child(initial.clone())
        };
        let mark = make_mark("orba-shell-mark");
        let mark_collapsed = make_mark("orba-shell-mark");

        let sidebar = div()
            .id("orba-shell-sidebar")
            .v_flex()
            .flex_none()
            .w({
                let look = crate::look::look(cx);
                let target = if self.collapsed { look.sidebar_collapsed } else { look.sidebar_width };
                // Folds and unfolds rather than jumping (at once when the system asks for less motion).
                let width = gpui_kit::base::motion::transition("orba-shell-sidebar-width", target / px(1.), gpui_kit::base::motion::Transition::new(std::time::Duration::from_millis(180)), window, cx);
                px(width)
            })
            .overflow_hidden()
            .h_full()
            .gap_2()
            .p_2()
            .border_r_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().sidebar)
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px_1()
                    .py_1()
                    .when(!self.collapsed, |this| {
                        this.child(div().h_flex().min_w_0().gap_2().items_center().child(mark).child(div().text_sm().font_semibold().truncate().child(self.title.clone()))).child(
                            Button::new("orba-shell-collapse").ghost().xsmall().icon(Lucide::PanelLeftClose).tooltip(crate::locale::t("orba.shell.hide_sidebar")).on_click(cx.listener(|this, _, _, cx| {
                                this.collapsed = true;
                                crate::memory::remember(SIDEBAR_HIDDEN, &true, cx);
                                cx.notify();
                            })),
                        )
                    })
                    .when(self.collapsed, |this| {
                        // Collapsed, the mark stays where it was and opens
                        // the sidebar; under the pointer it shows that icon.
                        let hovered = self.mark_hovered;
                        this.justify_center().child(
                            div()
                                .id("orba-shell-collapse")
                                .test_support()
                                .role(gpui_kit::Role::Button)
                                .aria_label(crate::locale::t("orba.shell.show_sidebar"))
                                .size(rems(1.75))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(cx.theme().radius)
                                .hover(|style| style.bg(cx.theme().sidebar_accent))
                                .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                                    this.mark_hovered = *hovered;
                                    cx.notify();
                                }))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.collapsed = false;
                                    crate::memory::remember(SIDEBAR_HIDDEN, &false, cx);
                                    this.mark_hovered = false;
                                    cx.notify();
                                }))
                                .child(if hovered { Icon::new(Lucide::PanelLeftOpen).small().into_any_element() } else { mark_collapsed.into_any_element() }),
                        )
                    }),
            )
            .when(!self.collapsed, |this| {
                // Looks like a search field, as that is what it opens.
                let shortcut = if cfg!(target_os = "macos") { "\u{2318}K" } else { "Ctrl K" };
                this.child(
                    div()
                        .id("orba-shell-palette")
                        .test_support()
                        .role(gpui_kit::Role::Button)
                        .aria_label(crate::locale::t("orba.shell.search_commands"))
                        .h_flex()
                        .items_center()
                        .gap_2()
                        .px_2()
                        .py_1()
                        .rounded(cx.theme().radius)
                        .border_1()
                        .border_color(cx.theme().input)
                        .bg(cx.theme().background)
                        .text_sm()
                        .text_color(muted)
                        .hover(|this| this.border_color(cx.theme().ring))
                        .on_click(cx.listener(|this, _, window, cx| this.toggle_palette(window, cx)))
                        .child(Icon::new(Lucide::Search).xsmall())
                        .child(div().flex_1().child(crate::locale::t("orba.shell.search")))
                        .child(div().px_1().rounded_sm().border_1().border_color(cx.theme().border).text_xs().child(shortcut)),
                )
            })
            .child(nav)
            .child(pinned);

        let model = cx.try_global::<ActiveModel>().and_then(|active| active.0.as_ref().map(|model| model.name()));
        // Only an app where a model can be chosen says that none has been.
        let offers_models = self.pages.iter().any(|page| page.pinned && page.id.as_ref() == "settings");
        let model_line = match &model {
            Some(model) => crate::t!("orba.shell.model", model = model).to_string(),
            None if offers_models => crate::locale::t("orba.shell.no_model").to_string(),
            None => String::new(),
        };
        let status_bar = div()
            .h_flex()
            .items_center()
            .justify_between()
            .h(crate::ui::height::STATUS)
            .px_3()
            .border_t_1()
            .border_color(cx.theme().status_bar_border)
            .bg(cx.theme().status_bar)
            .text_xs()
            .text_color(muted)
            .child(
                div()
                    .id("orba-shell-model")
                    .test_support()
                    .aria_label(model.clone().unwrap_or_default())
                    .h_flex()
                    .items_center()
                    .gap_1p5()
                    .when(!model_line.is_empty(), |this| this.child(Icon::new(Lucide::Sparkles).xsmall().text_color(if model.is_some() { cx.theme().primary } else { muted })))
                    .child(model_line),
            )
            .child(
                div().h_flex().items_center().gap_3().children(self.status_items(cx)).children(self.status.clone().map(|status| div().id("orba-shell-status").test_support().aria_label(status.clone()).child(status))),
            );

        let palette = self.palette.as_ref().map(|palette| {
            let matches = self.palette_matches(cx);
            div()
                .id("orba-palette-backdrop")
                .absolute()
                .inset_0()
                .flex()
                .justify_center()
                .pt(rems(6.))
                .bg(cx.theme().background.opacity(0.6))
                // A click outside the palette closes it.
                .on_click(cx.listener(|this, _, window, cx| this.toggle_palette(window, cx)))
                .child(
                    div()
                        .id("orba-palette")
                        .test_support()
                        .v_flex()
                        .gap_1()
                        .w(rems(32.5))
                        .max_h(rems(26.25))
                        .p_2()
                        .rounded(cx.theme().radius)
                        .border_1()
                        .border_color(cx.theme().border)
                        .bg(cx.theme().popover)
                        .shadow_lg()
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(Input::new(&palette.query).id("orba-palette-input"))
                        .child(div().id("orba-palette-list").v_flex().overflow_y_scroll().children(matches.iter().enumerate().map(
                            |(index, item)| {
                                div()
                                    .id(("orba-palette-item", index as u64))
                                    .test_support()
                                    .role(gpui_kit::Role::Button)
                                    .aria_label(item.title.clone())
                                    .px_2()
                                    .py_1p5()
                                    .rounded(cx.theme().radius)
                                    .text_sm()
                                    // Enter runs the first match.
                                    .when(index == 0, |this| this.bg(cx.theme().accent))
                                    .hover(|this| this.bg(cx.theme().accent))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        cx.stop_propagation();
                                        this.run_palette_item(index, window, cx);
                                    }))
                                    .h_flex()
                                    .gap_2()
                                    .child(item.title.clone())
                                    .children(item.detail.clone().map(|detail| div().truncate().text_color(muted).child(detail)))
                            },
                        )))
                        .when(matches.is_empty(), |this| {
                            this.child(div().id("orba-palette-empty").test_support().px_2().py_1p5().text_sm().text_color(muted).child(crate::locale::t("orba.shell.no_match")))
                        }),
                )
        });

        div()
            .id("orba-shell")
            .track_focus(&self.focus)
            // A press anywhere in the window that no control takes focuses the shell (GPUI gives the
            // focus to the nearest element tracking a handle), so Cmd-C copies selected text.
            .relative()
            .h_flex()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            // From the menu bar or its shortcut, Cmd-K or Ctrl-K.
            .on_action(cx.listener(|this, _: &CommandPalette, window, cx| this.toggle_palette(window, cx)))
            .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| {
                this.collapsed = !this.collapsed;
                crate::memory::remember(SIDEBAR_HIDDEN, &this.collapsed, cx);
                cx.notify();
            }))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let keystroke = &event.keystroke;
                if keystroke.key == "escape" && this.palette.is_some() {
                    this.toggle_palette(window, cx);
                    cx.stop_propagation();
                }
            }))
            .child(sidebar)
            .child(
                div()
                    .v_flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(div().id("orba-shell-content").flex_1().min_h_0().children(content))
                    .child(status_bar),
            )
            .children(palette)
    }
}

/// A row in a section of the app's own in the sidebar ([`AppShell::section`]): pinned things, open
/// documents, connections. Drawn like the sidebar's pages: what it is (an icon, an avatar) with
/// an optional status dot on it, its name, marked when it is the one shown, and a button that
/// shows under the pointer (unpin, close). With the sidebar collapsed, only the leading part.
///
/// ```
/// use orba::kit::*;
/// use orba::shell::SidebarItem;
/// use orba::ui::Tone;
///
/// let row = SidebarItem::new(("connection", 0usize), "Production").status(Tone::Success).current(true).on_click(|_, _, _| {});
/// ```
#[derive(IntoElement)]
pub struct SidebarItem {
    id: ElementId,
    label: SharedString,
    leading: Option<AnyElement>,
    status: Option<crate::ui::Tone>,
    current: bool,
    action: Option<AnyElement>,
    on_click: Option<Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>>,
}

impl SidebarItem {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self { id: id.into(), label: label.into(), leading: None, status: None, current: false, action: None, on_click: None }
    }

    /// What comes before the name: an icon, an avatar (about 20 pixels square).
    pub fn leading(mut self, leading: impl IntoElement) -> Self {
        self.leading = Some(leading.into_any_element());
        self
    }

    /// A dot on the leading part: connected, connecting, failed…
    pub fn status(mut self, tone: crate::ui::Tone) -> Self {
        self.status = Some(tone);
        self
    }

    /// Whether it is what the window shows now.
    pub fn current(mut self, current: bool) -> Self {
        self.current = current;
        self
    }

    /// A button at the end of the row, shown under the pointer. Its click shouldn't also click
    /// the row: call `cx.stop_propagation()` in it.
    pub fn action(mut self, action: impl IntoElement) -> Self {
        self.action = Some(action.into_any_element());
        self
    }

    pub fn on_click(mut self, on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Box::new(on_click));
        self
    }
}

impl RenderOnce for SidebarItem {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let collapsed = sidebar_collapsed(cx);
        let theme = cx.theme();
        let (accent, foreground, muted) = (theme.sidebar_accent, theme.sidebar_foreground, theme.muted_foreground);
        let group = SharedString::from("orba-sidebar-item");
        let leading = div()
            .relative()
            .size(px(20.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .children(self.leading)
            .children(self.status.map(|tone| div().absolute().bottom_0().right_0().child(crate::ui::dot(tone, cx))));
        div()
            .id(self.id)
            .test_support()
            .role(gpui_kit::Role::Button)
            .aria_label(self.label.clone())
            .aria_selected(self.current)
            .group(group.clone())
            .h_flex()
            .gap_2()
            .px_2()
            .py_1()
            .items_center()
            .rounded(theme.radius)
            .cursor_pointer()
            .text_sm()
            .text_color(if self.current { foreground } else { muted })
            .when(self.current, |row| row.bg(accent).font_medium())
            .hover(move |row| row.bg(accent).text_color(foreground))
            .when(collapsed, |row| row.justify_center())
            .when_some(self.on_click, |row, on_click| row.on_click(on_click))
            .child(leading)
            .when(!collapsed, |row| {
                row.child(div().flex_1().min_w_0().truncate().child(self.label)).children(self.action.map(|action| div().invisible().group_hover(group, |d| d.visible()).child(action)))
            })
    }
}
