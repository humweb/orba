use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::{ActiveTheme as _, Icon, Selectable as _, Sizable as _, StyledExt as _};
use gpui_kit::*;
use serde::{Deserialize, Serialize};

use super::layout::{height, space};
use crate::icons::Lucide;
use crate::locale::t;

/// An edge of the window a tool window docks to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    Left,
    Right,
    Bottom,
}

impl Side {
    const ALL: [Side; 3] = [Side::Left, Side::Right, Side::Bottom];

    fn name(self) -> &'static str {
        match self {
            Side::Left => "left",
            Side::Right => "right",
            Side::Bottom => "bottom",
        }
    }

    fn move_label(self) -> SharedString {
        t(match self {
            Side::Left => "orba.workbench.move_left",
            Side::Right => "orba.workbench.move_right",
            Side::Bottom => "orba.workbench.move_bottom",
        })
    }
}

type Build = Rc<dyn Fn(&mut Window, &mut App) -> AnyView>;

/// A panel of an IDE-like window: a project tree, a terminal, a list of
/// problems. It has a button on the strip at the window's edge, docks to
/// the left, the right or the bottom, and the user can open and hide it
/// and move it to another side.
pub struct ToolWindow {
    id: SharedString,
    title: SharedString,
    icon: Icon,
    side: Side,
    open: bool,
    build: Build,
}

impl ToolWindow {
    /// `id` names the tool window in what is remembered and in tests; do
    /// not change it once the app has users. `build` makes its view the
    /// first time it is opened.
    pub fn new<V: Render + 'static>(id: impl Into<SharedString>, title: impl Into<SharedString>, icon: impl Into<Icon>, side: Side, build: impl Fn(&mut Window, &mut Context<V>) -> V + 'static) -> Self {
        let build = Rc::new(build);
        Self {
            id: id.into(),
            title: title.into(),
            icon: icon.into(),
            side,
            open: false,
            build: Rc::new(move |window, cx| {
                let build = build.clone();
                cx.new(|cx| build(window, cx)).into()
            }),
        }
    }

    /// Opens it the first time the app runs. Afterwards whether it is
    /// open is what the user left.
    pub fn open_at_first(mut self) -> Self {
        self.open = true;
        self
    }
}

/// What is kept between runs: where each tool window is, which is open
/// on each side, and how big each side is.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Layout {
    sides: HashMap<String, Side>,
    open: HashMap<Side, Option<String>>,
    sizes: HashMap<Side, f32>,
}

/// What a side's divider carries while it is dragged.
#[derive(Clone)]
struct Resize(Side);

/// What a tool window's button carries while it is dragged to another
/// side.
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

/// The frame of an IDE-like window: tool windows docked at the left, the
/// right and the bottom around the main content, with a strip of buttons
/// down each edge to open and hide them, as JetBrains' IDEs have.
///
/// - Clicking a tool window's button opens it, or hides it if it is the
///   one showing. One tool window shows on each side at a time.
/// - Right-clicking the button, or the menu in the tool window's header,
///   moves it to another side or hides it. So does dragging its button
///   onto another strip: the left strip's top for the left, its bottom for
///   the bottom, the right strip for the right.
/// - Each side's size is dragged by its edge.
/// - Where each tool window is, which are open and the sizes are kept
///   between runs under the key given to [`ToolWindows::new`].
///
/// ```
/// use orba::icons::Lucide;
/// use orba::kit::*;
/// use orba::ui::{Side, ToolWindow, ToolWindows};
///
/// struct Files;
/// impl Render for Files {
///     fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
///         div().child("The project's files")
///     }
/// }
///
/// struct Terminal;
/// impl Render for Terminal {
///     fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
///         div().child("$")
///     }
/// }
///
/// struct Editor;
/// impl Render for Editor {
///     fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
///         div().child("The document")
///     }
/// }
///
/// fn ide(window: &mut Window, cx: &mut App) -> Entity<ToolWindows> {
///     cx.new(|cx| {
///         ToolWindows::new("ide", cx)
///             .tool(ToolWindow::new("project", "Project", Lucide::FolderTree, Side::Left, |_, _| Files).open_at_first())
///             .tool(ToolWindow::new("terminal", "Terminal", Lucide::SquareTerminal, Side::Bottom, |_, _| Terminal))
///             .center(cx.new(|_| Editor))
///     })
/// }
/// ```
///
/// Ids for tests, for a `ToolWindows` made with the key `ide`: a tool
/// window's button is `"ide-button-project-press"` (inside `"ide-button-project"`, which is what is dragged), the header of an open one is
/// `"ide-panel-project"`, its Hide button `"ide-hide-project"`, and the
/// strips (where buttons are dropped) are `"ide-strip-left"`,
/// `"ide-strip-right"` and `"ide-strip-bottom"`.
pub struct ToolWindows {
    key: SharedString,
    tools: Vec<ToolWindow>,
    layout: Layout,
    /// Whether anything was recalled: if not, tool windows open as their
    /// [`ToolWindow::open_at_first`] says.
    recalled: bool,
    views: HashMap<SharedString, AnyView>,
    center: AnyView,
}

impl ToolWindows {
    /// `key` names what is kept between runs and the elements' ids.
    pub fn new(key: impl Into<SharedString>, cx: &mut Context<Self>) -> Self {
        let key = key.into();
        let kept: Option<Layout> = crate::memory::recall(&format!("{key}.layout"), cx);
        Self { recalled: kept.is_some(), layout: kept.unwrap_or_default(), key, tools: Vec::new(), views: HashMap::new(), center: cx.new(|_| Empty).into() }
    }

    /// Adds a tool window. Where the user moved it last time wins over the
    /// side it is given here.
    pub fn tool(mut self, tool: ToolWindow) -> Self {
        let id = tool.id.to_string();
        self.layout.sides.entry(id.clone()).or_insert(tool.side);
        if !self.recalled && tool.open {
            let side = self.layout.sides[&id];
            self.layout.open.insert(side, Some(id));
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

    /// The side a tool window is docked to.
    pub fn side_of(&self, id: &str) -> Option<Side> {
        self.layout.sides.get(id).copied()
    }

    /// Whether a tool window is showing.
    pub fn is_open(&self, id: &str) -> bool {
        self.side_of(id).is_some_and(|side| self.showing(side) == Some(id))
    }

    fn showing(&self, side: Side) -> Option<&str> {
        self.layout.open.get(&side).and_then(|open| open.as_deref())
    }

    /// How big a side is: its width, or the bottom's height.
    pub fn size(&self, side: Side) -> Pixels {
        px(self.layout.sizes.get(&side).copied().unwrap_or(match side {
            Side::Bottom => 240.,
            _ => 280.,
        }))
    }

    /// Sets how big a side is.
    pub fn set_size(&mut self, side: Side, size: Pixels, cx: &mut Context<Self>) {
        self.layout.sizes.insert(side, f32::from(size).max(120.));
        self.changed(cx);
    }

    /// Opens a tool window, hiding the one that showed on its side.
    pub fn show(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(side) = self.side_of(id) {
            self.layout.open.insert(side, Some(id.to_string()));
            self.changed(cx);
        }
    }

    /// Hides a tool window.
    pub fn hide(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(side) = self.side_of(id).filter(|side| self.showing(*side) == Some(id)) {
            self.layout.open.insert(side, None);
            self.changed(cx);
        }
    }

    /// Opens a tool window, or hides it if it is showing: what its button
    /// does. Bind it to a shortcut with a [`MenuCommand`](crate::MenuCommand)
    /// whose action calls this.
    pub fn toggle(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.is_open(id) { self.hide(id, cx) } else { self.show(id, cx) }
    }

    /// Hides every tool window, leaving the main content the whole window.
    pub fn hide_all(&mut self, cx: &mut Context<Self>) {
        self.layout.open.clear();
        self.changed(cx);
    }

    /// Docks a tool window to another side. If it was showing, it shows
    /// there, in place of what showed on that side.
    pub fn move_to(&mut self, id: &str, side: Side, cx: &mut Context<Self>) {
        let Some(from) = self.side_of(id) else { return };
        if from == side {
            return;
        }
        let was_open = self.is_open(id);
        if was_open {
            self.layout.open.insert(from, None);
        }
        self.layout.sides.insert(id.to_string(), side);
        if was_open {
            self.layout.open.insert(side, Some(id.to_string()));
        }
        self.changed(cx);
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        crate::memory::remember(&format!("{}.layout", self.key), &self.layout, cx);
        cx.notify();
    }

    /// The menu to move or hide a tool window, from its button or header.
    fn menu(this: WeakEntity<Self>, id: SharedString, side: Side, open: bool, mut menu: PopupMenu) -> PopupMenu {
        for other in Side::ALL.into_iter().filter(|other| *other != side) {
            let (this, id) = (this.clone(), id.clone());
            menu = menu.item(PopupMenuItem::new(other.move_label()).on_click(move |_, _, cx| {
                let _ = this.update(cx, |tools, cx| tools.move_to(&id, other, cx));
            }));
        }
        if open {
            let (this, id) = (this.clone(), id.clone());
            menu = menu.separator().item(PopupMenuItem::new(t("orba.workbench.hide")).on_click(move |_, _, cx| {
                let _ = this.update(cx, |tools, cx| tools.hide(&id, cx));
            }));
        }
        menu
    }

    fn button(&self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let tool = &self.tools[index];
        let (id, side, open) = (tool.id.clone(), self.side_of(&tool.id).unwrap_or(tool.side), self.is_open(&tool.id));
        let this = cx.entity().downgrade();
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
            .context_menu(move |menu, _, _| Self::menu(this.clone(), id.clone(), side, open, menu))
            .into_any_element()
    }

    /// A strip's part where buttons for one side are, and where a button
    /// dropped docks its tool window to that side.
    fn zone(&self, side: Side, cx: &mut Context<Self>) -> AnyElement {
        let on_side: Vec<usize> = (0..self.tools.len()).filter(|index| self.side_of(&self.tools[*index].id) == Some(side)).collect();
        let buttons: Vec<AnyElement> = on_side.into_iter().map(|index| self.button(index, cx)).collect();
        let mark = cx.theme().primary;
        div()
            .id(SharedString::from(format!("{}-strip-{}", self.key, side.name())))
            .test_support()
            .v_flex()
            .items_center()
            .gap(space::XS)
            .py(space::XS)
            .min_h(px(32.))
            .children(buttons)
            .drag_over::<Moving>(move |style, _, _, _| style.bg(mark.opacity(0.12)))
            .on_drop(cx.listener(move |tools, moving: &Moving, _, cx| tools.move_to(&moving.tool.clone(), side, cx)))
            .into_any_element()
    }

    /// An open tool window: its header and its view.
    fn panel(&mut self, side: Side, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let id: SharedString = self.showing(side)?.to_string().into();
        let tool = self.tools.iter().find(|tool| tool.id == id)?;
        let (title, build) = (crate::locale::text(&tool.title), tool.build.clone());
        let view = match self.views.get(&id) {
            Some(view) => view.clone(),
            None => {
                let view = build(window, cx);
                self.views.insert(id.clone(), view.clone());
                view
            }
        };
        let theme = cx.theme();
        let (border, muted) = (theme.border, theme.muted_foreground);
        let this = cx.entity().downgrade();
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
                    .child(Button::new(SharedString::from(format!("{}-options-{id}", self.key))).ghost().xsmall().icon(Lucide::EllipsisVertical).tooltip(t("orba.workbench.options")).dropdown_menu({
                        let (this, id) = (this.clone(), id.clone());
                        move |menu, _, _| Self::menu(this.clone(), id.clone(), side, true, menu)
                    }))
                    .child(Button::new(SharedString::from(format!("{}-hide-{id}", self.key))).ghost().xsmall().icon(Lucide::Minus).tooltip(t("orba.workbench.hide")).on_click(cx.listener({
                        let id = id.clone();
                        move |tools, _, _, cx| tools.hide(&id, cx)
                    }))),
            );
        let size = self.size(side);
        // The edge the user drags to make the side bigger or smaller.
        let edge = div().id(SharedString::from(format!("{}-edge-{}", self.key, side.name()))).absolute().bg(transparent_black()).hover(|this| this.bg(border)).on_drag(Resize(side), |_, _, _, cx| cx.new(|_| Empty));
        let edge = match side {
            Side::Left => edge.top_0().bottom_0().right(px(-2.)).w(px(4.)).cursor_col_resize(),
            Side::Right => edge.top_0().bottom_0().left(px(-2.)).w(px(4.)).cursor_col_resize(),
            Side::Bottom => edge.left_0().right_0().top(px(-2.)).h(px(4.)).cursor_row_resize(),
        };
        let frame = div().relative().flex_none().v_flex().bg(cx.theme().background).border_color(border).child(header).child(div().flex_1().min_h_0().child(view)).child(edge);
        Some(match side {
            Side::Left => frame.w(size).h_full().border_r_1(),
            Side::Right => frame.w(size).h_full().border_l_1(),
            Side::Bottom => frame.h(size).w_full().border_t_1(),
        }.into_any_element())
    }
}

impl Render for ToolWindows {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (border, stripe) = (theme.border, theme.sidebar);
        let (left, right, bottom) = (self.panel(Side::Left, window, cx), self.panel(Side::Right, window, cx), self.panel(Side::Bottom, window, cx));
        let strip = |zones: Vec<AnyElement>| div().flex_none().w(px(40.)).h_full().v_flex().justify_between().bg(stripe).children(zones);
        let left_strip = strip(vec![self.zone(Side::Left, cx), self.zone(Side::Bottom, cx)]).border_r_1().border_color(border);
        let right_strip = strip(vec![self.zone(Side::Right, cx)]).border_l_1().border_color(border);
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
                    .child(div().flex_1().min_h_0().h_flex().children(left).child(div().flex_1().min_w_0().h_full().child(self.center.clone())).children(right))
                    .children(bottom),
            )
            .child(right_strip)
            // While an edge is dragged, the side follows the pointer.
            .on_drag_move(cx.listener(|tools, event: &DragMoveEvent<Resize>, _, cx| {
                let side = event.drag(cx).0;
                let (bounds, at) = (event.bounds, event.event.position);
                let strip = px(40.);
                let size = match side {
                    Side::Left => at.x - bounds.left() - strip,
                    Side::Right => bounds.right() - strip - at.x,
                    Side::Bottom => bounds.bottom() - at.y,
                };
                let room = if side == Side::Bottom { bounds.size.height } else { bounds.size.width };
                tools.set_size(side, size.min(room * 0.7), cx);
            }))
    }
}
