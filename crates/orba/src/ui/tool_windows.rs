use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gpui_kit::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::{ActiveTheme as _, Icon, Selectable as _, Sizable as _, StyledExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde::{Deserialize, Serialize};

use super::layout::{height, space};
use crate::icons::Lucide;
use crate::locale::t;

/// An edge of the window tool windows dock to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    Left,
    Right,
    Bottom,
    Top,
}

impl Side {
    const ALL: [Side; 4] = [Side::Left, Side::Right, Side::Bottom, Side::Top];

    fn name(self) -> &'static str {
        match self {
            Side::Left => "left",
            Side::Right => "right",
            Side::Bottom => "bottom",
            Side::Top => "top",
        }
    }

    /// Whether the side runs across the window, so its two halves sit
    /// side by side rather than one above the other.
    fn across(self) -> bool {
        matches!(self, Side::Bottom | Side::Top)
    }
}

/// Where on a side a tool window docks: each side has two places, so two
/// tool windows can show on one side at once, as in JetBrains' IDEs. On
/// the left and right the first place is the upper half; at the bottom
/// and top it is the left half.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
#[non_exhaustive]
pub struct Place {
    pub side: Side,
    /// The second half of the side: lower, or right.
    pub second: bool,
}

impl Place {
    pub const fn new(side: Side) -> Self {
        Self { side, second: false }
    }

    /// The second half of a side: the lower half of the left or right,
    /// the right half of the bottom or top.
    pub const fn second(side: Side) -> Self {
        Self { side, second: true }
    }

    fn all() -> impl Iterator<Item = Place> {
        Side::ALL.into_iter().flat_map(|side| [Place::new(side), Place::second(side)])
    }

    fn key(self) -> String {
        format!("{}{}", self.side.name(), if self.second { "2" } else { "" })
    }

    fn label(self) -> SharedString {
        t(&format!("orba.workbench.place.{}", self.key()))
    }
}

impl From<Side> for Place {
    fn from(side: Side) -> Self {
        Place::new(side)
    }
}

impl From<Place> for String {
    fn from(place: Place) -> String {
        place.key()
    }
}

impl TryFrom<String> for Place {
    type Error = String;

    fn try_from(key: String) -> Result<Self, String> {
        Place::all().find(|place| place.key() == key).ok_or_else(|| format!("no place called {key}"))
    }
}

type Build = Rc<dyn Fn(&mut Window, &mut App) -> AnyView>;

/// A panel of an IDE-like window: a project tree, a terminal, a list of
/// problems. It has a button on the strip at the window's edge, docks to
/// a place on the left, the right, the bottom or the top, and the user
/// can open and hide it, move it, or float it in a window of its own.
pub struct ToolWindow {
    id: SharedString,
    title: SharedString,
    icon: Icon,
    place: Place,
    open: bool,
    build: Build,
    actions: Option<Rc<dyn Fn(&mut Window, &mut App) -> Vec<AnyElement>>>,
}

impl ToolWindow {
    /// `id` names the tool window in what is remembered and in tests; do
    /// not change it once the app has users. `place` is a [`Side`], or a
    /// [`Place`] for the second half of one. `build` makes its view the
    /// first time it is opened.
    pub fn new<V: Render + 'static>(id: impl Into<SharedString>, title: impl Into<SharedString>, icon: impl Into<Icon>, place: impl Into<Place>, build: impl Fn(&mut Window, &mut Context<V>) -> V + 'static) -> Self {
        let build = Rc::new(build);
        Self {
            id: id.into(),
            title: title.into(),
            icon: icon.into(),
            place: place.into(),
            open: false,
            build: Rc::new(move |window, cx| {
                let build = build.clone();
                cx.new(|cx| build(window, cx)).into()
            }),
            actions: None,
        }
    }

    /// A tool window that shows a view the app already has, such as a part
    /// of a page drawn by a small view that reads the page.
    pub fn of_view(id: impl Into<SharedString>, title: impl Into<SharedString>, icon: impl Into<Icon>, place: impl Into<Place>, view: impl Into<AnyView>) -> Self {
        let view = view.into();
        Self { id: id.into(), title: title.into(), icon: icon.into(), place: place.into(), open: false, build: Rc::new(move |_, _| view.clone()), actions: None }
    }

    /// Buttons in the tool window's header, before its menu and Hide:
    /// Clear for a console, Refresh for a list. Drawn each frame.
    pub fn actions(mut self, actions: impl Fn(&mut Window, &mut App) -> Vec<AnyElement> + 'static) -> Self {
        self.actions = Some(Rc::new(actions));
        self
    }

    /// Opens it the first time the app runs. Afterwards whether it is
    /// open is what the user left.
    pub fn open_at_first(mut self) -> Self {
        self.open = true;
        self
    }
}

/// What is kept between runs: where each tool window is, which is open
/// in each place, which float, and how big each side is.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Layout {
    places: HashMap<String, Place>,
    open: HashMap<String, Option<String>>,
    sizes: HashMap<Side, f32>,
    #[serde(default)]
    floating: Vec<String>,
}

/// What a side's edge carries while it is dragged.
#[derive(Clone)]
struct Resize(Side);

/// What a tool window's button carries while it is dragged to another
/// place.
#[derive(Clone)]
struct Moving {
    tool: SharedString,
    title: SharedString,
}

struct MovePreview(SharedString);

impl Render for MovePreview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div().px(space::MD).py(space::XS).rounded(cx.theme().radius).border_1().border_color(cx.theme().border).bg(cx.theme().background).text_sm().shadow_md().child(self.0.clone())
    }
}

struct Empty;

impl Render for Empty {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// The window a floating tool window is shown in.
struct Floating {
    tools: WeakEntity<ToolWindows>,
    key: SharedString,
    id: SharedString,
    title: SharedString,
    view: AnyView,
}

impl Render for Floating {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (tools, id) = (self.tools.clone(), self.id.clone());
        div()
            .size_full()
            .v_flex()
            .bg(theme.background)
            .text_color(theme.foreground)
            .child(
                div()
                    .flex_none()
                    .h(height::BAR)
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .px(space::MD)
                    .border_b_1()
                    .border_color(theme.border)
                    .child(div().text_xs().font_semibold().text_color(theme.muted_foreground).child(self.title.clone()))
                    .child(Button::new(SharedString::from(format!("{}-dock-{}", self.key, self.id))).ghost().xsmall().icon(Lucide::PanelBottomClose).tooltip(t("orba.workbench.dock")).on_click(move |_, _, cx| {
                        let _ = tools.update(cx, |tools, cx| tools.dock(&id, cx));
                    })),
            )
            .child(div().flex_1().min_h_0().child(self.view.clone()))
    }
}

/// The frame of an IDE-like window: tool windows docked around the main
/// content at the left, right, bottom and top, with a strip of buttons
/// down each edge to open and hide them, as JetBrains' IDEs have.
///
/// - Clicking a tool window's button opens it, or hides it if it is
///   showing. Each side has two places (upper and lower, or left and
///   right), and one tool window shows in each, so two can share a side.
/// - Right-clicking the button, or the menu in the tool window's header,
///   moves it to another place, floats it in a window of its own, or
///   hides it. Dragging its button onto another part of a strip moves it
///   there: the left strip holds the left side's places at its top and
///   the bottom's at its foot, the right strip the right side's and the
///   top's.
/// - Each side's size is dragged by its edge.
/// - Where each tool window is, which are open or floating and the sizes
///   are kept between runs under the key given to [`ToolWindows::new`].
///
/// ```
/// use orba::icons::Lucide;
/// use orba::kit::*;
/// use orba::ui::{Place, Side, ToolWindow, ToolWindows};
///
/// struct Note(&'static str);
/// impl Render for Note {
///     fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
///         div().child(self.0)
///     }
/// }
///
/// fn ide(window: &mut Window, cx: &mut App) -> Entity<ToolWindows> {
///     let editor = cx.new(|_| Note("The documents"));
///     cx.new(|cx| {
///         ToolWindows::new("ide", cx)
///             .tool(ToolWindow::new("project", "Project", Lucide::FolderTree, Side::Left, |_, _| Note("Files")).open_at_first())
///             // The lower half of the left side, under the project.
///             .tool(ToolWindow::new("structure", "Structure", Lucide::ListTree, Place::second(Side::Left), |_, _| Note("Outline")))
///             .tool(ToolWindow::new("terminal", "Terminal", Lucide::SquareTerminal, Side::Bottom, |_, _| Note("$")))
///             .center(editor)
///     })
/// }
/// ```
///
/// Ids for tests, for a `ToolWindows` made with the key `ide`: a tool
/// window's button is `"ide-button-project-press"` (inside
/// `"ide-button-project"`, which is what is dragged), the header of an
/// open one `"ide-panel-project"`, its Hide button `"ide-hide-project"`,
/// its menu `"ide-options-project"` with items `"ide-menu-project-<place>"`
/// (`left`, `left2`, `right`, `right2`, `bottom`, `bottom2`, `top`, `top2`),
/// `"ide-menu-project-float"` and `"ide-menu-project-hide"`; the parts of
/// the strips where buttons are dropped are `"ide-strip-<place>"`, a
/// side's edge `"ide-edge-<side>"`, and a floating window's Dock button
/// `"ide-dock-project"`.
pub struct ToolWindows {
    key: SharedString,
    tools: Vec<ToolWindow>,
    layout: Layout,
    /// Whether anything was recalled: if not, tool windows open as their
    /// [`ToolWindow::open_at_first`] says.
    recalled: bool,
    views: HashMap<SharedString, AnyView>,
    /// The windows of the tool windows floating now.
    windows: HashMap<SharedString, AnyWindowHandle>,
    /// Tool windows that were floating when the app last quit, to be put
    /// back in windows of their own on the first frame.
    to_float: HashSet<String>,
    center: AnyView,
    _released: Vec<Subscription>,
}

impl ToolWindows {
    /// `key` names what is kept between runs and the elements' ids.
    pub fn new(key: impl Into<SharedString>, cx: &mut Context<Self>) -> Self {
        let key = key.into();
        let kept: Option<Layout> = crate::memory::recall(&format!("{key}.layout"), cx);
        let to_float = kept.as_ref().map(|kept| kept.floating.iter().cloned().collect()).unwrap_or_default();
        Self {
            recalled: kept.is_some(),
            layout: kept.unwrap_or_default(),
            key,
            tools: Vec::new(),
            views: HashMap::new(),
            windows: HashMap::new(),
            to_float,
            center: cx.new(|_| Empty).into(),
            _released: Vec::new(),
        }
    }

    /// Whether a layout from an earlier run was found: false the first
    /// time the app shows these tool windows.
    pub fn recalled(&self) -> bool {
        self.recalled
    }

    /// Adds a tool window. Where the user moved it last time wins over the
    /// place it is given here.
    pub fn tool(mut self, tool: ToolWindow) -> Self {
        let id = tool.id.to_string();
        self.layout.places.entry(id.clone()).or_insert(tool.place);
        if !self.recalled && tool.open {
            let place = self.layout.places[&id];
            self.layout.open.insert(place.key(), Some(id));
        }
        self.tools.push(tool);
        self
    }

    /// What fills the middle: the documents, usually an [`EditorArea`](super::EditorArea)
    /// in a view of the app's own.
    pub fn center(mut self, view: impl Into<AnyView>) -> Self {
        self.center = view.into();
        self
    }

    /// The place a tool window docks to.
    pub fn place_of(&self, id: &str) -> Option<Place> {
        self.layout.places.get(id).copied()
    }

    /// The side a tool window docks to.
    pub fn side_of(&self, id: &str) -> Option<Side> {
        self.place_of(id).map(|place| place.side)
    }

    /// Whether a tool window is showing, docked or floating.
    pub fn is_open(&self, id: &str) -> bool {
        self.is_floating(id) || self.place_of(id).is_some_and(|place| self.showing(place) == Some(id))
    }

    /// Whether a tool window is in a window of its own.
    pub fn is_floating(&self, id: &str) -> bool {
        self.layout.floating.iter().any(|floating| floating == id)
    }

    fn showing(&self, place: Place) -> Option<&str> {
        self.layout.open.get(&place.key()).and_then(|open| open.as_deref())
    }

    /// How big a side is: its width, or the height of the bottom or top.
    pub fn size(&self, side: Side) -> Pixels {
        self.layout.sizes.get(&side).copied().map(px).unwrap_or_else(|| {
            let look = crate::look::look_default();
            if side.across() { look.tool_across } else { look.tool_side }
        })
    }

    /// Sets how big a side is.
    pub fn set_size(&mut self, side: Side, size: Pixels, cx: &mut Context<Self>) {
        self.layout.sizes.insert(side, f32::from(size).max(120.));
        self.changed(cx);
    }

    /// Opens a tool window, hiding the one that showed in its place. A
    /// floating one is brought to the front.
    pub fn show(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(window) = self.windows.get(id) {
            let _ = window.update(cx, |_, window, _| window.activate_window());
            return;
        }
        if let Some(place) = self.place_of(id) {
            self.layout.open.insert(place.key(), Some(id.to_string()));
            self.changed(cx);
        }
    }

    /// Hides a tool window, closing its window if it floats.
    pub fn hide(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.is_floating(id) {
            self.layout.floating.retain(|floating| floating != id);
            if let Some(window) = self.windows.remove(id) {
                close_window(window, cx);
            }
            self.changed(cx);
            return;
        }
        if let Some(place) = self.place_of(id).filter(|place| self.showing(*place) == Some(id)) {
            self.layout.open.insert(place.key(), None);
            self.changed(cx);
        }
    }

    /// Opens a tool window, or hides it if it is showing: what its button
    /// does. Bind it to a shortcut with a [`MenuCommand`](crate::MenuCommand)
    /// whose action calls this.
    pub fn toggle(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.is_open(id) { self.hide(id, cx) } else { self.show(id, cx) }
    }

    /// Hides every docked tool window, leaving the main content the whole
    /// window. Floating ones stay.
    pub fn hide_all(&mut self, cx: &mut Context<Self>) {
        self.layout.open.clear();
        self.changed(cx);
    }

    /// Docks a tool window to another place. If it was showing, it shows
    /// there, in place of what showed there; if it was floating, it is
    /// docked.
    pub fn move_to(&mut self, id: &str, place: impl Into<Place>, cx: &mut Context<Self>) {
        let place = place.into();
        let Some(from) = self.place_of(id) else { return };
        let was_open = self.is_open(id);
        if self.is_floating(id) {
            self.layout.floating.retain(|floating| floating != id);
            if let Some(window) = self.windows.remove(id) {
                close_window(window, cx);
            }
        } else if was_open {
            self.layout.open.insert(from.key(), None);
        }
        self.layout.places.insert(id.to_string(), place);
        if was_open {
            self.layout.open.insert(place.key(), Some(id.to_string()));
        }
        self.changed(cx);
    }

    /// Takes a tool window out of its place into a window of its own.
    pub fn float(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.open_floating(id, window, cx);
        self.changed(cx);
    }

    fn open_floating(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.windows.contains_key(id) {
            return;
        }
        let Some(tool) = self.tools.iter().find(|tool| tool.id.as_ref() == id) else { return };
        let (id, title, build) = (tool.id.clone(), crate::locale::text(&tool.title), tool.build.clone());
        if let Some(place) = self.place_of(&id).filter(|place| self.showing(*place) == Some(id.as_ref())) {
            self.layout.open.insert(place.key(), None);
        }
        let view = match self.views.get(&id) {
            Some(view) => view.clone(),
            None => {
                let view = build(window, cx);
                self.views.insert(id.clone(), view.clone());
                view
            }
        };
        // A floating tool window opens smaller than the main window, in front of it.
        let bounds = WindowBounds::Windowed(Bounds::centered(None, size(px(640.), px(420.)), cx));
        let options = WindowOptions { titlebar: Some(TitlebarOptions { title: Some(title.clone()), ..Default::default() }), window_bounds: Some(bounds), focus: true, ..Default::default() };
        let (tools, key) = (cx.entity().downgrade(), self.key.clone());
        if let Ok((handle, floating)) = gpui_kit::open_window(options, cx, |_, cx| cx.new(|_| Floating { tools, key, id: id.clone(), title, view })) {
            self.track(handle.into(), &floating, id, cx);
        }
    }

    /// Notes a floating window, and what to do when the user closes it.
    fn track(&mut self, handle: AnyWindowHandle, floating: &Entity<Floating>, id: SharedString, cx: &mut Context<Self>) {
        let _ = handle.update(cx, |_, window, cx| {
            crate::theme::follow_system(window, cx);
            window.activate_window();
        });
        self.windows.insert(id.clone(), handle);
        if !self.is_floating(&id) {
            self.layout.floating.push(id.to_string());
        }
        // Closing the window hides the tool window.
        let released = cx.observe_release(floating, move |tools, _, cx| {
            if tools.windows.remove(&id).is_some() {
                tools.layout.floating.retain(|floating| floating.as_str() != id.as_ref());
                tools.changed(cx);
            }
        });
        self._released.push(released);
    }

    /// Puts a floating tool window back in its place, showing.
    pub fn dock(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(place) = self.place_of(id) else { return };
        self.layout.floating.retain(|floating| floating != id);
        if let Some(window) = self.windows.remove(id) {
            close_window(window, cx);
        }
        self.layout.open.insert(place.key(), Some(id.to_string()));
        self.changed(cx);
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        crate::memory::remember(&format!("{}.layout", self.key), &self.layout, cx);
        cx.notify();
    }

    /// The menu to move, float or hide a tool window, from its button or
    /// header. Each item has an id, for tests.
    fn menu(key: SharedString, this: WeakEntity<Self>, id: SharedString, place: Place, open: bool, floating: bool, mut menu: PopupMenu) -> PopupMenu {
        let tool_id = id.clone();
        let item = move |name: String, label: SharedString, run: Rc<dyn Fn(&mut ToolWindows, &mut Window, &mut Context<ToolWindows>)>| {
            let this = this.clone();
            let element_id: SharedString = format!("{key}-menu-{tool_id}-{name}").into();
            PopupMenuItem::element(move |_, _| div().id(element_id.clone()).test_support().aria_label(label.clone()).child(label.clone())).on_click(move |_, window, cx| {
                let run = run.clone();
                let _ = this.update(cx, |tools, cx| run(tools, window, cx));
            })
        };
        for other in Place::all().filter(|other| floating || *other != place) {
            let tool = id.clone();
            menu = menu.item(item(other.key(), other.label(), Rc::new(move |tools, _, cx| tools.move_to(&tool, other, cx))));
        }
        let tool = id.clone();
        menu = menu.separator();
        menu = if floating {
            menu.item(item("dock".into(), t("orba.workbench.dock"), Rc::new(move |tools, _, cx| tools.dock(&tool, cx))))
        } else {
            menu.item(item("float".into(), t("orba.workbench.float"), Rc::new(move |tools, window, cx| tools.float(&tool, window, cx))))
        };
        if open {
            let tool = id.clone();
            menu = menu.item(item("hide".into(), t("orba.workbench.hide"), Rc::new(move |tools, _, cx| tools.hide(&tool, cx))));
        }
        menu
    }

    fn button(&self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let tool = &self.tools[index];
        let (id, place, open, floating) = (tool.id.clone(), self.place_of(&tool.id).unwrap_or(tool.place), self.is_open(&tool.id), self.is_floating(&tool.id));
        let (this, key) = (cx.entity().downgrade(), self.key.clone());
        let moving = Moving { tool: tool.id.clone(), title: tool.title.clone() };
        div()
            .id(SharedString::from(format!("{}-button-{id}", self.key)))
            .child(
                Button::new(SharedString::from(format!("{}-button-{id}-press", self.key)))
                    .ghost()
                    .small()
                    .icon(tool.icon.clone())
                    .selected(open)
                    .tooltip(crate::locale::text(&tool.title))
                    .on_click(cx.listener({
                        let id = id.clone();
                        move |tools, _, _, cx| tools.toggle(&id, cx)
                    })),
            )
            .test_support()
            .aria_label(crate::locale::text(&tool.title))
            .aria_selected(open)
            .on_drag(moving, |moving, _, _, cx| cx.new(|_| MovePreview(crate::locale::text(&moving.title))))
            .context_menu(move |menu, _, _| Self::menu(key.clone(), this.clone(), id.clone(), place, open, floating, menu))
            .into_any_element()
    }

    /// The part of a strip where the buttons of one place are, and where
    /// a button dropped docks its tool window to that place.
    fn zone(&self, place: Place, cx: &mut Context<Self>) -> AnyElement {
        let here: Vec<usize> = (0..self.tools.len()).filter(|index| self.place_of(&self.tools[*index].id) == Some(place)).collect();
        let buttons: Vec<AnyElement> = here.into_iter().map(|index| self.button(index, cx)).collect();
        let mark = cx.theme().primary;
        div()
            .id(SharedString::from(format!("{}-strip-{}", self.key, place.key())))
            .test_support()
            .w_full()
            .v_flex()
            .items_center()
            .gap(space::XS)
            .py(space::XS)
            .min_h(rems(1.5))
            .children(buttons)
            .drag_over::<Moving>(move |style, _, _, _| style.bg(mark.opacity(0.12)))
            .on_drop(cx.listener(move |tools, moving: &Moving, _, cx| tools.move_to(&moving.tool.clone(), place, cx)))
            .into_any_element()
    }

    /// One open tool window: its header and its view.
    fn pane(&mut self, place: Place, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let id: SharedString = self.showing(place)?.to_string().into();
        let tool = self.tools.iter().find(|tool| tool.id == id)?;
        let (title, build, actions) = (crate::locale::text(&tool.title), tool.build.clone(), tool.actions.clone());
        let view = match self.views.get(&id) {
            Some(view) => view.clone(),
            None => {
                let view = build(window, cx);
                self.views.insert(id.clone(), view.clone());
                view
            }
        };
        let actions = actions.map(|actions| actions(window, cx)).unwrap_or_default();
        let theme = cx.theme();
        let (border, muted) = (theme.border, theme.muted_foreground);
        let (this, key) = (cx.entity().downgrade(), self.key.clone());
        let header = div()
            .id(SharedString::from(format!("{}-panel-{id}", self.key)))
            .test_support()
            .aria_label(title.clone())
            .flex_none()
            .h(height::BAR)
            .h_flex()
            .items_center()
            .justify_between()
            .px(space::MD)
            .border_b_1()
            .border_color(border)
            .child(div().text_xs().font_semibold().text_color(muted).child(title))
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap(space::XS)
                    .children(actions)
                    .child(Button::new(SharedString::from(format!("{}-options-{id}", self.key))).ghost().xsmall().icon(Lucide::EllipsisVertical).tooltip(t("orba.workbench.options")).dropdown_menu({
                        let (this, id) = (this.clone(), id.clone());
                        move |menu, _, _| Self::menu(key.clone(), this.clone(), id.clone(), place, true, false, menu)
                    }))
                    .child(Button::new(SharedString::from(format!("{}-hide-{id}", self.key))).ghost().xsmall().icon(Lucide::Minus).tooltip(t("orba.workbench.hide")).on_click(cx.listener({
                        let id = id.clone();
                        move |tools, _, _, cx| tools.hide(&id, cx)
                    }))),
            );
        Some(div().size_full().flex_1().min_w_0().min_h_0().v_flex().child(header).child(div().flex_1().min_h_0().child(view)).into_any_element())
    }

    /// An open side: its one or two tool windows and the edge that
    /// resizes it.
    fn side(&mut self, side: Side, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let first = self.pane(Place::new(side), window, cx);
        let second = self.pane(Place::second(side), window, cx);
        if first.is_none() && second.is_none() {
            return None;
        }
        let border = cx.theme().border;
        let both = first.is_some() && second.is_some();
        let halves = div()
            .size_full()
            .map(|this| if side.across() { this.h_flex() } else { this.v_flex() })
            .children(first)
            .when(both, |this| this.child(if side.across() { div().w(px(1.)).h_full().bg(border) } else { div().h(px(1.)).w_full().bg(border) }))
            .children(second);
        let edge = div()
            .id(SharedString::from(format!("{}-edge-{}", self.key, side.name())))
            .test_support()
            .absolute()
            .hover(|this| this.bg(border))
            .on_drag(Resize(side), |_, _, _, cx| cx.new(|_| Empty));
        let edge = match side {
            Side::Left => edge.top_0().bottom_0().right(px(-2.)).w(px(4.)).cursor_col_resize(),
            Side::Right => edge.top_0().bottom_0().left(px(-2.)).w(px(4.)).cursor_col_resize(),
            Side::Bottom => edge.left_0().right_0().top(px(-2.)).h(px(4.)).cursor_row_resize(),
            Side::Top => edge.left_0().right_0().bottom(px(-2.)).h(px(4.)).cursor_row_resize(),
        };
        let size = self.size(side);
        let frame = div().relative().flex_none().bg(cx.theme().background).border_color(border).child(halves).child(edge);
        Some(
            match side {
                Side::Left => frame.w(size).h_full().border_r_1(),
                Side::Right => frame.w(size).h_full().border_l_1(),
                Side::Bottom => frame.h(size).w_full().border_t_1(),
                Side::Top => frame.h(size).w_full().border_b_1(),
            }
            .into_any_element(),
        )
    }
}

/// Closes a floating window once the event that asked for it is over:
/// the request may come from a click inside that very window.
fn close_window(window: AnyWindowHandle, cx: &mut App) {
    cx.defer(move |cx| {
        let _ = window.update(cx, |_, window, _| window.remove_window());
    });
}


impl Render for ToolWindows {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Tool windows that floated when the app last quit float again.
        if !self.to_float.is_empty() {
            let pending: Vec<String> = self.to_float.drain().collect();
            cx.defer_in(window, move |tools, window, cx| {
                for id in pending {
                    tools.open_floating(&id, window, cx);
                }
                cx.notify();
            });
        }
        let strip_width = crate::look::look(cx).tool_strip;
        let theme = cx.theme();
        let (border, stripe) = (theme.border, theme.sidebar);
        let (left, right, bottom, top) = (self.side(Side::Left, window, cx), self.side(Side::Right, window, cx), self.side(Side::Bottom, window, cx), self.side(Side::Top, window, cx));
        let divider = || div().w(rems(1.25)).h(px(1.)).bg(border).flex_none();
        let pair = |first: AnyElement, second: AnyElement| div().w_full().v_flex().items_center().child(first).child(divider()).child(second);
        let left_strip = div()
            .flex_none()
            .w(strip_width)
            .h_full()
            .v_flex()
            .justify_between()
            .bg(stripe)
            .border_r_1()
            .border_color(border)
            .child(pair(self.zone(Place::new(Side::Left), cx), self.zone(Place::second(Side::Left), cx)))
            .child(pair(self.zone(Place::new(Side::Bottom), cx), self.zone(Place::second(Side::Bottom), cx)));
        let right_strip = div()
            .flex_none()
            .w(strip_width)
            .h_full()
            .v_flex()
            .justify_between()
            .bg(stripe)
            .border_l_1()
            .border_color(border)
            .child(pair(self.zone(Place::new(Side::Right), cx), self.zone(Place::second(Side::Right), cx)))
            .child(pair(self.zone(Place::new(Side::Top), cx), self.zone(Place::second(Side::Top), cx)));
        div()
            .id(SharedString::from(format!("{}-tool-windows", self.key)))
            .size_full()
            .h_flex()
            .child(left_strip)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .v_flex()
                    .children(top)
                    .child(div().flex_1().min_h_0().h_flex().children(left).child(div().flex_1().min_w_0().h_full().child(self.center.clone())).children(right))
                    .children(bottom),
            )
            .child(right_strip)
            // While an edge is dragged, the side follows the pointer.
            .on_drag_move(cx.listener(move |tools, event: &DragMoveEvent<Resize>, _, cx| {
                let side = event.drag(cx).0;
                let (bounds, at) = (event.bounds, event.event.position);
                let size = match side {
                    Side::Left => at.x - bounds.left() - strip_width,
                    Side::Right => bounds.right() - strip_width - at.x,
                    Side::Bottom => bounds.bottom() - at.y,
                    Side::Top => at.y - bounds.top(),
                };
                let room = if side.across() { bounds.size.height } else { bounds.size.width };
                tools.set_size(side, size.min(room * 0.7), cx);
            }))
    }
}
