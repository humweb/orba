use std::collections::HashSet;
use std::rc::Rc;

use gpui_kit::TestSupportExt as _;
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenu};
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, StyledExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::icons::Lucide;
use crate::locale::t;

/// One thing in a tree: a folder or a leaf. Build the whole tree each
/// time the data changes; [`TreeState`] keeps what is open between.
#[derive(Clone)]
pub struct TreeItem {
    id: SharedString,
    label: SharedString,
    detail: Option<SharedString>,
    count: Option<usize>,
    icon: Option<Icon>,
    icon_color: Option<Hsla>,
    badge: Option<(SharedString, Option<Hsla>)>,
    children: Vec<TreeItem>,
    folder: bool,
    open_icon: Option<Icon>,
    closed_in_filter: bool,
    heading: bool,
}

impl TreeItem {
    /// `id` must be different for every item in the tree and stay the
    /// same while the thing is the same, as it is what is remembered,
    /// selected and reported: a record's id, a path.
    pub fn new(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self { id: id.into(), label: label.into(), detail: None, count: None, icon: None, icon_color: None, badge: None, children: Vec::new(), folder: false, open_icon: None, closed_in_filter: false, heading: false }
    }

    /// Quieter text after the label: a type, a method, a size.
    pub fn detail(mut self, detail: impl Into<SharedString>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    /// A number at the end of the row, such as how many it holds.
    pub fn count(mut self, count: usize) -> Self {
        self.count = Some(count);
        self
    }

    pub fn icon(mut self, icon: impl Into<Icon>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    /// A folder's two icons: one while it is closed, one while open.
    pub fn icons(mut self, closed: impl Into<Icon>, open: impl Into<Icon>) -> Self {
        self.icon = Some(closed.into());
        self.open_icon = Some(open.into());
        self
    }

    /// Makes a filter pass this item's own name by, so it shows only for
    /// what matches inside it. For a folder that is only a heading, such
    /// as "Tables": typing "tab" should not show every table.
    pub fn heading(mut self) -> Self {
        self.heading = true;
        self
    }

    /// Leaves this folder as the user has it while a filter is typed,
    /// instead of opening it to show what matched inside. For a folder
    /// that is itself the thing looked for, such as a table whose
    /// columns are its children.
    pub fn closed_while_filtering(mut self) -> Self {
        self.closed_in_filter = true;
        self
    }

    /// The icon's colour, when it carries meaning. It is muted otherwise.
    pub fn icon_color(mut self, color: Hsla) -> Self {
        self.icon_color = Some(color);
        self
    }

    /// A few letters in the code font before the label, in place of an
    /// icon, coloured if `color` is given: an HTTP method (`GET` in
    /// green), a type (`int`). They are not searched by the filter.
    pub fn badge(mut self, text: impl Into<SharedString>, color: Option<Hsla>) -> Self {
        self.badge = Some((text.into(), color));
        self
    }

    /// The items inside this one, which makes it a folder.
    pub fn children(mut self, children: impl IntoIterator<Item = TreeItem>) -> Self {
        self.children = children.into_iter().collect();
        self.folder = true;
        self
    }

    /// Makes this a folder even while it holds nothing.
    pub fn folder(mut self) -> Self {
        self.folder = true;
        self
    }
}

/// A row of a tree as drawn: an item and how deep it is.
#[derive(Clone)]
#[non_exhaustive]
pub struct TreeRow {
    pub id: SharedString,
    pub depth: usize,
    pub label: SharedString,
    pub detail: Option<SharedString>,
    pub count: Option<usize>,
    pub icon: Option<Icon>,
    pub icon_color: Option<Hsla>,
    /// Short text before the label, and its colour: see [`TreeItem::badge`].
    pub badge: Option<(SharedString, Option<Hsla>)>,
    /// Whether it is a folder, and so has a chevron.
    pub folder: bool,
    pub open: bool,
    /// Held open by the filter being typed: it cannot be closed until the
    /// filter is cleared, so clicking it does not change what is kept.
    pub held_open: bool,
}

/// What a tree keeps between redraws: which folders are open, what is
/// selected, and the filter being typed.
///
/// ```
/// use orba::ui::{TreeItem, TreeState};
///
/// let items = [TreeItem::new("users", "Users").children([TreeItem::new("users/ada", "Ada"), TreeItem::new("users/linus", "Linus")]), TreeItem::new("readme", "Read me")];
/// let mut tree = TreeState::new();
/// // Folders start closed.
/// assert_eq!(tree.rows(&items).len(), 2);
/// tree.toggle("users");
/// assert_eq!(tree.rows(&items).len(), 4);
/// // A filter keeps what matches and the folders above it, opened.
/// tree.toggle("users");
/// tree.set_filter("lin");
/// let shown: Vec<String> = tree.rows(&items).iter().map(|row| row.label.to_string()).collect();
/// assert_eq!(shown, ["Users", "Linus"]);
/// ```
#[derive(Clone, Debug, Default)]
pub struct TreeState {
    /// The folders that are not as [`Self::open_by_default`] says.
    toggled: HashSet<SharedString>,
    open_by_default: bool,
    filter: String,
    selected: Option<SharedString>,
    remembered_as: Option<String>,
    /// Whether anything was recalled, as opposed to this being the
    /// first time the tree is shown.
    recalled: bool,
    labels_only: bool,
}

impl TreeState {
    /// A tree whose folders start closed.
    pub fn new() -> Self {
        Self::default()
    }

    /// Makes folders start open.
    pub fn open_by_default(mut self) -> Self {
        self.open_by_default = true;
        self
    }

    /// Keeps which folders are open between runs of the app, under `key`.
    pub fn remembered(mut self, key: impl Into<String>, cx: &App) -> Self {
        let key = key.into();
        let toggled: Option<Vec<String>> = crate::memory::recall(&key, cx);
        self.recalled = toggled.is_some();
        self.toggled = toggled.unwrap_or_default().into_iter().map(SharedString::from).collect();
        self.remembered_as = Some(key);
        self
    }

    /// Opens these folders the first time the tree is shown. After that
    /// the user's own choice is what is remembered, including having
    /// closed them. Call it after [`Self::remembered`].
    pub fn open_at_first<I: Into<SharedString>>(mut self, folders: impl IntoIterator<Item = I>) -> Self {
        if !self.recalled {
            for folder in folders {
                self.set_open(folder, true);
            }
        }
        self
    }

    /// Makes the filter look at labels only, not at the quieter detail
    /// text beside them.
    pub fn filter_labels_only(mut self) -> Self {
        self.labels_only = true;
        self
    }

    pub fn is_open(&self, id: &str) -> bool {
        self.open_by_default != self.toggled.contains(id)
    }

    /// Opens a closed folder, or closes an open one. Call
    /// [`Self::remember`] afterwards if the tree is remembered.
    pub fn toggle(&mut self, id: impl Into<SharedString>) {
        let id = id.into();
        if !self.toggled.remove(&id) {
            self.toggled.insert(id);
        }
    }

    /// Opens or closes a folder.
    pub fn set_open(&mut self, id: impl Into<SharedString>, open: bool) {
        let id = id.into();
        if self.is_open(&id) != open {
            self.toggle(id);
        }
    }

    /// Writes which folders are open, if [`Self::remembered`] was asked for.
    pub fn remember(&self, cx: &mut App) {
        if let Some(key) = &self.remembered_as {
            let mut toggled: Vec<String> = self.toggled.iter().map(|id| id.to_string()).collect();
            toggled.sort();
            crate::memory::remember(key, &toggled, cx);
        }
    }

    /// Shows only items whose label or detail contains this text, in any
    /// case, with the folders above them. An empty filter shows all.
    pub fn set_filter(&mut self, filter: impl Into<String>) {
        self.filter = filter.into().trim().to_lowercase();
    }

    pub fn filter(&self) -> &str {
        &self.filter
    }

    pub fn select(&mut self, id: Option<SharedString>) {
        self.selected = id;
    }

    pub fn selected(&self) -> Option<&SharedString> {
        self.selected.as_ref()
    }

    /// The rows to draw for these items: every item inside an open
    /// folder, in order, each with its depth.
    pub fn rows(&self, items: &[TreeItem]) -> Vec<TreeRow> {
        let mut rows = Vec::new();
        for item in items {
            self.add(item, 0, &mut rows);
        }
        rows
    }

    /// Adds an item and what shows inside it. Returns whether anything
    /// was added, which with a filter is whether it or something inside
    /// it matched.
    fn add(&self, item: &TreeItem, depth: usize, rows: &mut Vec<TreeRow>) -> bool {
        let filtering = !self.filter.is_empty();
        let matches = !filtering || (!item.heading && item.label.to_lowercase().contains(&self.filter)) || (!item.heading && !self.labels_only && item.detail.as_ref().is_some_and(|detail| detail.to_lowercase().contains(&self.filter)));
        let at = rows.len();
        // While filtering, every folder on the way to a match is open.
        let held_open = item.folder && filtering && !item.closed_in_filter;
        let open = held_open || (item.folder && self.is_open(&item.id));
        let icon = if open { item.open_icon.clone().or(item.icon.clone()) } else { item.icon.clone() };
        rows.push(TreeRow { id: item.id.clone(), depth, label: item.label.clone(), detail: item.detail.clone(), count: item.count, icon, icon_color: item.icon_color, badge: item.badge.clone(), folder: item.folder, open, held_open });
        let mut inside = false;
        if open {
            for child in &item.children {
                // A folder that matches shows all it holds.
                inside |= if matches && filtering { self.without_filter().add(child, depth + 1, rows) } else { self.add(child, depth + 1, rows) };
            }
        }
        if matches || inside {
            true
        } else {
            rows.truncate(at);
            false
        }
    }

    fn without_filter(&self) -> Self {
        Self { filter: String::new(), ..self.clone() }
    }
}

type OnRow = Rc<dyn Fn(&SharedString, &mut Window, &mut App)>;
type OnMove = Rc<dyn Fn(&SharedString, &SharedString, &mut Window, &mut App)>;
type CanDrag = Rc<dyn Fn(&SharedString) -> bool>;

/// A row being dragged onto a folder: which tree and item, and what the
/// pointer carries (its label).
#[derive(Clone, Debug)]
pub struct DraggedRow {
    pub tree: SharedString,
    pub id: SharedString,
    pub label: SharedString,
}

impl Render for DraggedRow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        div().px_2().py_1().rounded(theme.radius).border_1().border_color(theme.border).bg(theme.popover).text_sm().shadow_md().child(self.label.clone())
    }
}
type RowMenu = Rc<dyn Fn(&SharedString, PopupMenu, &mut Window, &mut App) -> PopupMenu>;

/// Draws the rows of a tree: indented by depth, a chevron on folders, an
/// icon, the label, quieter detail and a count, at the row height the
/// user's density asks for.
///
/// ```
/// use orba::kit::*;
/// use orba::ui::{TreeItem, TreeState, TreeView};
///
/// struct Files {
///     tree: TreeState,
/// }
///
/// impl Render for Files {
///     fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
///         let items = [TreeItem::new("src", "src").children([TreeItem::new("src/main.rs", "main.rs")])];
///         TreeView::new("files", self.tree.rows(&items), self.tree.selected().cloned())
///             .on_select(cx.listener(|this, id: &SharedString, _, cx| {
///                 this.tree.select(Some(id.clone()));
///                 cx.notify();
///             }))
///             .on_toggle(cx.listener(|this, id: &SharedString, _, cx| {
///                 this.tree.toggle(id.clone());
///                 this.tree.remember(cx);
///                 cx.notify();
///             }))
///     }
/// }
/// ```
///
/// Clicking a folder's chevron opens or closes it. Clicking a row selects
/// it, and for a folder opens or closes it too. A test clicks the row of
/// the item `src` in the tree `files` with `window.click("files-src", cx)`
/// and its chevron with `window.click("files-src-toggle", cx)`.
#[derive(IntoElement)]
pub struct TreeView {
    id: SharedString,
    rows: Vec<TreeRow>,
    selected: Option<SharedString>,
    on_select: Option<OnRow>,
    on_toggle: Option<OnRow>,
    on_open: Option<OnRow>,
    menu: Option<RowMenu>,
    empty: SharedString,
    toggle_on_click: bool,
    scroll: Option<UniformListScrollHandle>,
    on_move: Option<(CanDrag, OnMove)>,
}

impl TreeView {
    pub fn new(id: impl Into<SharedString>, rows: Vec<TreeRow>, selected: Option<SharedString>) -> Self {
        Self { id: id.into(), rows, selected, on_select: None, on_toggle: None, on_open: None, menu: None, empty: t("orba.tree.no_matches"), toggle_on_click: true, scroll: None, on_move: None }
    }

    /// Lets rows be dragged onto folders: the rows `can_drag` says yes to
    /// are picked up, and dropping one on a folder (of this tree) calls
    /// `on_move` with the row's id and the folder's.
    pub fn on_move(mut self, can_drag: impl Fn(&SharedString) -> bool + 'static, on_move: impl Fn(&SharedString, &SharedString, &mut Window, &mut App) + 'static) -> Self {
        self.on_move = Some((Rc::new(can_drag), Rc::new(on_move)));
        self
    }

    /// Lets the app scroll the tree, say to bring the selected row into
    /// view: keep a `UniformListScrollHandle` in the view and call
    /// `handle.scroll_to_item(index, ScrollStrategy::Center)` with the
    /// row's place in the rows given to [`TreeView::new`].
    pub fn track_scroll(mut self, handle: &UniformListScrollHandle) -> Self {
        self.scroll = Some(handle.clone());
        self
    }

    /// Called with an item's id when its row is clicked.
    pub fn on_select(mut self, on_select: impl Fn(&SharedString, &mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Rc::new(on_select));
        self
    }

    /// Called with a folder's id when it should open or close.
    pub fn on_toggle(mut self, on_toggle: impl Fn(&SharedString, &mut Window, &mut App) + 'static) -> Self {
        self.on_toggle = Some(Rc::new(on_toggle));
        self
    }

    /// Whether clicking a folder's row opens or closes it, as well as
    /// selecting it. It does unless this is given `false`, which leaves
    /// opening and closing to the chevron: for a tree whose folders are
    /// themselves things to open, such as a table with its columns.
    pub fn toggle_on_click(mut self, toggle: bool) -> Self {
        self.toggle_on_click = toggle;
        self
    }

    /// Called with an item's id when its row is double-clicked.
    pub fn on_open(mut self, on_open: impl Fn(&SharedString, &mut Window, &mut App) + 'static) -> Self {
        self.on_open = Some(Rc::new(on_open));
        self
    }

    /// Builds the menu for a right-click on a row, given the item's id.
    pub fn menu(mut self, menu: impl Fn(&SharedString, PopupMenu, &mut Window, &mut App) -> PopupMenu + 'static) -> Self {
        self.menu = Some(Rc::new(menu));
        self
    }

    /// What to say when there are no rows: by default, "No matches".
    pub fn empty(mut self, text: impl Into<SharedString>) -> Self {
        self.empty = text.into();
        self
    }
}

impl RenderOnce for TreeView {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let spacing = crate::density::spacing(cx);
        let theme = cx.theme();
        let look = RowLook {
            muted: theme.muted_foreground,
            radius: theme.radius,
            hover: theme.accent,
            chosen: theme.list_active,
            chosen_text: theme.foreground,
            mono: theme.mono_font_family.clone(),
            spacing,
        };
        let Self { id, rows, selected, on_select, on_toggle, on_open, menu, empty, toggle_on_click, scroll, on_move } = self;
        if rows.is_empty() {
            return div().px(spacing.pad_x).py(spacing.pad_y).text_size(spacing.text).text_color(look.muted).child(empty).into_any_element();
        }
        // Only the rows in view are built, each time the list is drawn: a
        // tree of thousands scrolls as smoothly as one of ten. Rows are all
        // one height, which is what lets the list work out which are in view.
        // The tree fills a box with a height (`flex_1().min_h_0()`, or a
        // fixed one) and scrolls itself; in a box whose height follows its
        // content, it is as tall as its rows and draws them all, as before.
        let count = rows.len();
        let rows = Rc::new(rows);
        let calls = RowCalls { tree: id.clone(), selected, on_select, on_toggle, on_open, menu, toggle_on_click, on_move, drop_color: theme.drop_target };
        let list = uniform_list(SharedString::from(format!("{id}-rows")), count, move |range, _, _| {
            range.filter_map(|index| rows.get(index)).map(|row| div().flex_none().pb(look.spacing.gap).child(draw_row(row, &look, &calls))).collect::<Vec<_>>()
        })
        .with_sizing_behavior(ListSizingBehavior::Infer)
        .size_full();
        match scroll {
            Some(scroll) => list.track_scroll(&scroll).into_any_element(),
            None => list.into_any_element(),
        }
    }
}

/// The colours and sizes every row of a tree is drawn with.
struct RowLook {
    muted: Hsla,
    radius: Pixels,
    hover: Hsla,
    chosen: Hsla,
    chosen_text: Hsla,
    mono: SharedString,
    spacing: crate::density::Spacing,
}

/// What a tree's rows do when clicked, shared by every row drawn.
struct RowCalls {
    tree: SharedString,
    selected: Option<SharedString>,
    on_select: Option<OnRow>,
    on_toggle: Option<OnRow>,
    on_open: Option<OnRow>,
    menu: Option<RowMenu>,
    toggle_on_click: bool,
    on_move: Option<(CanDrag, OnMove)>,
    drop_color: Hsla,
}

fn draw_row(row: &TreeRow, look: &RowLook, calls: &RowCalls) -> AnyElement {
    let spacing = look.spacing;
    let muted = look.muted;
    let is_selected = calls.selected.as_ref() == Some(&row.id);
    let row_id: SharedString = format!("{}-{}", calls.tree, row.id).into();
    let mut chevron = div().id(SharedString::from(format!("{row_id}-toggle"))).test_support().flex_none().size(spacing.icon).flex().items_center().justify_center();
    if row.folder {
        chevron = chevron.child(Icon::new(if row.open { Lucide::ChevronDown } else { Lucide::ChevronRight }).xsmall().text_color(muted));
        if let Some(on_toggle) = calls.on_toggle.clone().filter(|_| !row.held_open) {
            let item = row.id.clone();
            chevron = chevron.on_click(move |_, window, cx| {
                // The chevron opens and closes without selecting.
                cx.stop_propagation();
                on_toggle(&item, window, cx);
            });
        }
    }
    let line = div()
        .id(row_id)
        .test_support()
        .role(Role::TreeItem)
        .aria_label(row.label.clone())
        .aria_selected(is_selected)
        .flex_none()
        .h(spacing.row)
        .h_flex()
        .items_center()
        .gap_1p5()
        .pl(spacing.pad_x + spacing.indent * row.depth as f32)
        .pr(spacing.pad_x)
        .rounded(look.radius)
        .text_size(spacing.text)
        .map(|this| if is_selected { this.bg(look.chosen).text_color(look.chosen_text) } else { this.hover(|this| this.bg(look.hover.opacity(0.5))) })
        .child(chevron)
        .when_some(row.icon.clone(), |this, icon| this.child(icon.text_color(row.icon_color.unwrap_or(muted)).with_size(spacing.icon)))
        .when_some(row.badge.clone(), |this, (text, color)| {
            this.child(div().flex_none().min_w(rems(2.)).text_size(rems(0.625)).font_semibold().font_family(look.mono.clone()).text_color(color.unwrap_or(muted)).child(text))
        })
        .child(div().flex_1().min_w_0().truncate().child(row.label.clone()))
        .when_some(row.detail.clone(), |this, detail| this.child(div().flex_shrink(1.).min_w_0().max_w(relative(0.5)).truncate().text_xs().text_color(muted).child(detail)))
        .when_some(row.count, |this, count| this.child(div().flex_none().text_xs().text_color(muted).child(crate::locale::number(count as i64))))
        .on_click({
            let (item, folder, on_select, on_toggle, on_open) = (row.id.clone(), row.folder && calls.toggle_on_click && !row.held_open, calls.on_select.clone(), calls.on_toggle.clone(), calls.on_open.clone());
            move |event: &ClickEvent, window, cx| {
                if event.click_count() >= 2 && on_open.is_some() {
                    if let Some(on_open) = &on_open {
                        on_open(&item, window, cx);
                    }
                    return;
                }
                if let Some(on_select) = &on_select {
                    on_select(&item, window, cx);
                }
                if let (true, Some(on_toggle)) = (folder, &on_toggle) {
                    on_toggle(&item, window, cx);
                }
            }
        });
    let line = match calls.on_move.clone() {
        Some((can_drag, on_move)) => {
            let dragged = DraggedRow { tree: calls.tree.clone(), id: row.id.clone(), label: row.label.clone() };
            let line = if can_drag(&row.id) { line.on_drag(dragged, |row, _, _, cx| cx.new(|_| row.clone())) } else { line };
            if row.folder {
                let (tree, folder, color) = (calls.tree.clone(), row.id.clone(), calls.drop_color);
                let same = tree.clone();
                line.drag_over::<DraggedRow>(move |style, dragged, _, _| if dragged.tree == same { style.bg(color) } else { style })
                    .on_drop(move |dragged: &DraggedRow, window, cx| {
                        if dragged.tree == tree && dragged.id != folder {
                            on_move(&dragged.id, &folder, window, cx);
                        }
                    })
            } else {
                line
            }
        }
        None => line,
    };
    match calls.menu.clone() {
        Some(menu) => {
            let item = row.id.clone();
            line.context_menu(move |popup, window, cx| menu(&item, popup, window, cx)).into_any_element()
        }
        None => line.into_any_element(),
    }
}
