use std::rc::Rc;

use gpui_kit::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, StyledExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde::Serialize;
use serde::de::DeserializeOwned;

use super::layout::{height, space};
use crate::icons::Lucide;
use crate::locale::t;

/// The open documents of a view and which one is showing: the part of
/// document tabs that is easy to get subtly wrong. `K` names a document,
/// such as its id; the view keeps the documents themselves.
///
/// ```
/// use orba::ui::Tabs;
///
/// let mut tabs: Tabs<&str> = Tabs::new();
/// tabs.open("a");
/// tabs.open("b");
/// // Opening what is already open shows it instead of opening it twice.
/// tabs.open("a");
/// assert_eq!((tabs.len(), tabs.active()), (2, Some(&"a")));
/// // A new document opens beside the one showing.
/// tabs.open("c");
/// assert_eq!(tabs.keys(), ["a", "c", "b"]);
/// // Closing the one showing shows its neighbour.
/// tabs.close(1);
/// assert_eq!(tabs.active(), Some(&"b"));
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tabs<K> {
    keys: Vec<K>,
    /// Beside `keys`: whether each tab is pinned. Pinned tabs come first
    /// and are left open by Close others, Close all and the like.
    pinned: Vec<bool>,
    active: Option<usize>,
}

impl<K> Default for Tabs<K> {
    fn default() -> Self {
        Self { keys: Vec::new(), pinned: Vec::new(), active: None }
    }
}

/// Something done to the tabs of a [`TabStrip`]: what its buttons, its
/// menu and dragging ask for. A view hands it to [`Tabs::apply`], which
/// does all of them but the splits and Copy path; an [`EditorArea`]
/// does the splits as well.
///
/// [`EditorArea`]: super::EditorArea
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TabCommand {
    /// Show the tab at this place.
    Select(usize),
    Close(usize),
    /// Close all but this tab and the pinned ones.
    CloseOthers(usize),
    /// Close all but the pinned tabs.
    CloseAll,
    /// Close the tabs with no unsaved changes, but the pinned ones.
    CloseUnmodified,
    /// Close the tabs before this one, but the pinned ones.
    CloseLeft(usize),
    /// Close the tabs after this one, but the pinned ones.
    CloseRight(usize),
    /// Copy where this tab's document is (its path or address). The view
    /// knows what that is, so it does this itself.
    CopyPath(usize),
    /// Open this tab's document in a new group beside or under this one,
    /// keeping it here too unless `moved`.
    Split { index: usize, down: bool, moved: bool },
    Pin(usize),
    Unpin(usize),
    /// A tab was dragged to the place `to` of this strip, from the place
    /// `from` of the strip called `from_strip` (this one or another).
    Moved { from_strip: SharedString, from: usize, to: usize },
    /// A tab was dropped by the right or bottom edge of this group, which
    /// asks for a new group there holding it. From an [`EditorArea`](super::EditorArea).
    SplitFrom { from_strip: SharedString, from: usize, down: bool },
}

/// The key context of a group of tabs, in which Cmd-W closes a tab
/// ([`CloseTab`](crate::app::CloseTab)) rather than the window. An
/// [`EditorArea`](super::EditorArea) sets it; a view with tabs of its
/// own sets it with `.key_context(TABS_CONTEXT)` and handles `CloseTab`.
pub const TABS_CONTEXT: &str = "OrbaTabs";

impl<K: PartialEq> Tabs<K> {
    pub fn new() -> Self {
        Self::default()
    }

    /// Where unpinned tabs start: just after the pinned ones.
    fn first_unpinned(&self) -> usize {
        self.pinned.iter().take_while(|pinned| **pinned).count()
    }

    fn insert_at(&mut self, index: usize, key: K, pinned: bool) {
        self.keys.insert(index, key);
        self.pinned.insert(index, pinned);
    }

    /// Shows the document, opening a tab for it beside the one showing
    /// if it has none. Returns its place.
    pub fn open(&mut self, key: K) -> usize {
        let index = match self.keys.iter().position(|open| *open == key) {
            Some(index) => index,
            None => {
                let index = self.active.map_or(self.keys.len(), |active| active + 1).max(self.first_unpinned());
                self.insert_at(index, key, false);
                index
            }
        };
        self.active = Some(index);
        index
    }

    /// [`Self::open`], but a document with no tab yet gets one after all
    /// the others instead of beside the one showing.
    pub fn open_at_end(&mut self, key: K) -> usize {
        let index = self.keys.iter().position(|open| *open == key).unwrap_or_else(|| {
            self.insert_at(self.keys.len(), key, false);
            self.keys.len() - 1
        });
        self.active = Some(index);
        index
    }

    /// Puts a tab for the document at `index` (as dropped from another
    /// group) and shows it. One already open is moved there instead.
    pub fn insert(&mut self, index: usize, key: K) -> usize {
        if let Some(open) = self.position(&key) {
            self.close(open);
        }
        let index = index.clamp(self.first_unpinned(), self.keys.len());
        self.insert_at(index, key, false);
        self.active = Some(index);
        index
    }

    /// Moves the tab at `from` to the place `to`, keeping pinned tabs
    /// before the others. The tab showing stays the one showing.
    pub fn move_tab(&mut self, from: usize, to: usize) {
        if from >= self.keys.len() {
            return;
        }
        let showing = self.active.map(|active| active == from);
        let key = self.keys.remove(from);
        let pinned = self.pinned.remove(from);
        let edge = self.first_unpinned();
        let to = if pinned { to.min(edge) } else { to.clamp(edge, self.keys.len()) };
        let showing_key_index = self.active.filter(|_| showing == Some(false)).map(|active| if active > from { active - 1 } else { active });
        self.insert_at(to, key, pinned);
        self.active = match showing {
            Some(true) => Some(to),
            Some(false) => showing_key_index.map(|active| if active >= to { active + 1 } else { active }),
            None => None,
        };
    }

    /// Closes the tab at `index` and returns what it held. If it was the
    /// one showing, the tab that takes its place is shown, or the one
    /// before if it was last.
    pub fn close(&mut self, index: usize) -> Option<K> {
        if index >= self.keys.len() {
            return None;
        }
        let closed = self.keys.remove(index);
        self.pinned.remove(index);
        self.active = match self.active {
            _ if self.keys.is_empty() => None,
            Some(active) if active > index => Some(active - 1),
            Some(active) => Some(active.min(self.keys.len() - 1)),
            None => None,
        };
        Some(closed)
    }

    /// Closes every tab for which `close` returns true, and returns what
    /// they held. The view passes its own rule, such as closing all but
    /// the tab that was right-clicked and any with unsaved changes. If the
    /// one showing is closed, its nearest neighbour left is shown, as
    /// [`Self::close`] does.
    pub fn close_where(&mut self, mut close: impl FnMut(usize, &K) -> bool) -> Vec<K> {
        let showing = self.active;
        let mut closed = Vec::new();
        let mut kept = Vec::new();
        let mut kept_pinned = Vec::new();
        let mut active = None;
        // How many kept tabs were before the one showing: where the tab
        // after it now is.
        let mut before_showing = 0;
        let pinned = std::mem::take(&mut self.pinned);
        for (index, key) in std::mem::take(&mut self.keys).into_iter().enumerate() {
            if close(index, &key) {
                closed.push(key);
            } else {
                if showing == Some(index) {
                    active = Some(kept.len());
                }
                if showing.is_some_and(|showing| index < showing) {
                    before_showing += 1;
                }
                kept.push(key);
                kept_pinned.push(pinned.get(index).copied().unwrap_or(false));
            }
        }
        self.keys = kept;
        self.pinned = kept_pinned;
        // The one showing was closed: show the tab that was after it, or
        // the one before if none was.
        self.active = active.or_else(|| self.keys.len().checked_sub(1).map(|last| before_showing.min(last)));
        closed
    }

    /// Does what a [`TabCommand`] asks, but the splits and Copy path, and
    /// returns the documents whose tabs closed. Pinned tabs are left by
    /// all but Close on the tab itself.
    ///
    /// `may_close` is the view's own rule, asked of every tab a command
    /// would close: return false for one with unsaved work that should
    /// stay. `modified` says which tabs hold unsaved changes, for Close
    /// unmodified.
    pub fn apply(&mut self, command: &TabCommand, may_close: impl Fn(&K) -> bool, modified: impl Fn(&K) -> bool) -> Vec<K> {
        let pinned = self.pinned.clone();
        let unpinned = |index: usize| !pinned.get(index).copied().unwrap_or(false);
        match command {
            TabCommand::Select(index) => {
                self.select(*index);
                Vec::new()
            }
            TabCommand::Close(index) => match self.keys.get(*index) {
                Some(key) if may_close(key) => self.close(*index).into_iter().collect(),
                _ => Vec::new(),
            },
            TabCommand::CloseOthers(keep) => self.close_where(|index, key| index != *keep && unpinned(index) && may_close(key)),
            TabCommand::CloseAll => self.close_where(|index, key| unpinned(index) && may_close(key)),
            TabCommand::CloseUnmodified => self.close_where(|index, key| unpinned(index) && !modified(key) && may_close(key)),
            TabCommand::CloseLeft(of) => self.close_where(|index, key| index < *of && unpinned(index) && may_close(key)),
            TabCommand::CloseRight(of) => self.close_where(|index, key| index > *of && unpinned(index) && may_close(key)),
            TabCommand::Pin(index) => {
                self.set_pinned(*index, true);
                Vec::new()
            }
            TabCommand::Unpin(index) => {
                self.set_pinned(*index, false);
                Vec::new()
            }
            TabCommand::Moved { from, to, .. } => {
                self.move_tab(*from, *to);
                Vec::new()
            }
            TabCommand::CopyPath(_) | TabCommand::Split { .. } | TabCommand::SplitFrom { .. } => Vec::new(),
        }
    }

    /// Pins or unpins the tab at `index`. A pinned tab moves to the end of
    /// the pinned ones; an unpinned one to just after them.
    pub fn set_pinned(&mut self, index: usize, pinned: bool) {
        if self.pinned.get(index).is_none_or(|now| *now == pinned) {
            return;
        }
        let showing = self.active == Some(index);
        let to = if pinned { self.first_unpinned() } else { self.first_unpinned() - 1 };
        self.pinned[index] = pinned;
        let key = self.keys.remove(index);
        self.pinned.remove(index);
        let previous_active = self.active.filter(|_| !showing).map(|active| if active > index { active - 1 } else { active });
        self.insert_at(to, key, pinned);
        self.active = if showing { Some(to) } else { previous_active.map(|active| if active >= to { active + 1 } else { active }) };
    }

    pub fn is_pinned(&self, index: usize) -> bool {
        self.pinned.get(index).copied().unwrap_or(false)
    }

    /// Shows the tab at `index`.
    pub fn select(&mut self, index: usize) {
        if index < self.keys.len() {
            self.active = Some(index);
        }
    }

    /// Shows the next tab, going round to the first after the last.
    pub fn next(&mut self) {
        if let Some(active) = self.active {
            self.active = Some((active + 1) % self.keys.len());
        }
    }

    /// Shows the tab before, going round to the last before the first.
    pub fn previous(&mut self) {
        if let Some(active) = self.active {
            self.active = Some((active + self.keys.len() - 1) % self.keys.len());
        }
    }

    /// The document showing.
    pub fn active(&self) -> Option<&K> {
        self.keys.get(self.active?)
    }

    pub fn active_index(&self) -> Option<usize> {
        self.active
    }

    /// The open documents, in the order of their tabs.
    pub fn keys(&self) -> &[K] {
        &self.keys
    }

    pub fn position(&self, key: &K) -> Option<usize> {
        self.keys.iter().position(|open| open == key)
    }

    pub fn len(&self) -> usize {
        self.keys.len()
    }

    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }
}

impl<K: PartialEq + Clone + Serialize + DeserializeOwned> Tabs<K> {
    /// The tabs that were open when the app last quit, kept under `key`.
    /// Pass what it returns through the view's own check that each
    /// document still exists ([`Self::close_where`]) before showing it.
    pub fn recall(key: &str, cx: &App) -> Self {
        let (keys, active): (Vec<K>, Option<usize>) = crate::memory::recall(key, cx).unwrap_or_default();
        let active = active.filter(|active| *active < keys.len()).or(keys.len().checked_sub(1));
        // Kept apart, so tabs remembered before pinning existed still come back.
        let pinned_count: usize = crate::memory::recall(&format!("{key}.pinned"), cx).unwrap_or(0);
        let pinned = (0..keys.len()).map(|index| index < pinned_count).collect();
        Self { keys, pinned, active }
    }

    /// Keeps the open tabs under `key` for next time. Call it after
    /// anything that opens, closes or shows a tab.
    pub fn remember(&self, key: &str, cx: &mut App) {
        crate::memory::remember(key, &(self.keys.clone(), self.active), cx);
        crate::memory::remember(&format!("{key}.pinned"), &self.first_unpinned(), cx);
    }
}

/// What a tab says: its title, and optionally an icon and a mark for
/// changes not yet saved.
pub struct TabLabel {
    title: SharedString,
    icon: Option<Icon>,
    unsaved: bool,
    accent: Option<Hsla>,
    badge: Option<(SharedString, Option<Hsla>)>,
    pinned: bool,
    copyable: bool,
}

impl TabLabel {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self { title: title.into(), icon: None, unsaved: false, accent: None, badge: None, pinned: false, copyable: true }
    }

    /// Marks the tab as pinned: a pin takes the close button's place, and
    /// its menu offers Unpin. Pass [`Tabs::is_pinned`].
    pub fn pinned(mut self, pinned: bool) -> Self {
        self.pinned = pinned;
        self
    }

    /// Leaves Copy Path out of this tab's menu, for a document with no
    /// path or address, in a strip that offers it for the others.
    pub fn no_path(mut self) -> Self {
        self.copyable = false;
        self
    }

    pub fn icon(mut self, icon: impl Into<Icon>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    /// A few letters in the code font before the title, in place of an
    /// icon, coloured if `color` is given: an HTTP method, a file type.
    pub fn badge(mut self, text: impl Into<SharedString>, color: Option<Hsla>) -> Self {
        self.badge = Some((text.into(), color));
        self
    }

    /// A colour that says something about the document, such as the
    /// environment it belongs to: drawn as a line along the top of the
    /// tab while it is the one showing.
    pub fn accent(mut self, color: Hsla) -> Self {
        self.accent = Some(color);
        self
    }

    /// Marks the tab as holding changes that are not saved: a dot takes
    /// the place of its close button until the pointer is over it.
    pub fn unsaved(mut self, unsaved: bool) -> Self {
        self.unsaved = unsaved;
        self
    }
}

type OnTab = Rc<dyn Fn(&usize, &mut Window, &mut App)>;

/// The strip of document tabs across the top of a view: each with its
/// icon, its title cut short if long, a mark for unsaved changes and a
/// close button, and Close, Close others and Close all on right-click.
///
/// The strip only draws and reports. Whether a tab may close (it may
/// hold unsaved work) is for the view to decide in `on_close`.
///
/// ```
/// use orba::icons::Lucide;
/// use orba::kit::*;
/// use orba::ui::{TabLabel, TabStrip, Tabs};
///
/// struct Editor {
///     tabs: Tabs<String>,
/// }
///
/// impl Render for Editor {
///     fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
///         let labels = self.tabs.keys().iter().map(|name| TabLabel::new(name.clone()).icon(Lucide::FileText));
///         TabStrip::new("docs", labels, self.tabs.active_index())
///             .on_select(cx.listener(|this, index: &usize, _, cx| {
///                 this.tabs.select(*index);
///                 cx.notify();
///             }))
///             .on_close(cx.listener(|this, index: &usize, _, cx| {
///                 this.tabs.close(*index);
///                 cx.notify();
///             }))
///     }
/// }
/// ```
///
/// A test clicks the tab at a place with `window.click(("docs", 1usize), cx)`
/// and its close button with `window.click(("docs-close", 1usize), cx)`.
#[derive(IntoElement)]
pub struct TabStrip {
    id: SharedString,
    labels: Vec<TabLabel>,
    active: Option<usize>,
    on_select: Option<OnTab>,
    on_close: Option<OnTab>,
    on_close_others: Option<OnTab>,
    on_close_all: Option<Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>>,
    on_command: Option<Rc<dyn Fn(&TabCommand, &mut Window, &mut App)>>,
    copy_path: bool,
    splits: bool,
    splits_move: bool,
    close_hint: bool,
    trailing: Vec<AnyElement>,
}

/// What a tab carries while it is dragged: which strip it came from and
/// its place there.
#[derive(Clone)]
pub struct DraggedTab {
    pub strip: SharedString,
    pub index: usize,
    title: SharedString,
}

/// What follows the pointer while a tab is dragged.
struct DragPreview(SharedString);

impl Render for DragPreview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div().px(space::MD).py(space::XS).rounded(cx.theme().radius).border_1().border_color(cx.theme().border).bg(cx.theme().background).text_sm().shadow_md().child(self.0.clone())
    }
}

impl TabStrip {
    pub fn new(id: impl Into<SharedString>, labels: impl IntoIterator<Item = TabLabel>, active: Option<usize>) -> Self {
        Self { id: id.into(), labels: labels.into_iter().collect(), active, on_select: None, on_close: None, on_close_others: None, on_close_all: None, on_command: None, copy_path: false, splits: false, splits_move: false, close_hint: false, trailing: Vec::new() }
    }

    /// Called with a tab's place when it is clicked.
    pub fn on_select(mut self, on_select: impl Fn(&usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Rc::new(on_select));
        self
    }

    /// Called with a tab's place when its close button is pressed, or
    /// Close is chosen from its menu. Without this, tabs cannot be closed.
    pub fn on_close(mut self, on_close: impl Fn(&usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_close = Some(Rc::new(on_close));
        self
    }

    /// Called with the place of the tab to keep when Close others is
    /// chosen. Without this the menu does not offer it.
    pub fn on_close_others(mut self, on_close_others: impl Fn(&usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_close_others = Some(Rc::new(on_close_others));
        self
    }

    /// Called when Close all is chosen: in a view,
    /// `cx.listener(|this, _, window, cx| ..)`. Without this the menu does
    /// not offer it.
    pub fn on_close_all(mut self, on_close_all: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_close_all = Some(Rc::new(on_close_all));
        self
    }

    /// Hands every request to one place: clicks, closes, the whole tab
    /// menu (Close, Close others, Close all, Close unmodified, Close tabs
    /// to the left and right, Pin), and tabs dragged within the strip or
    /// onto it from another. With this the strip also offers a list of all
    /// its tabs at its end, and tabs can be dragged. Pass what arrives to
    /// [`Tabs::apply`]: in a view, `cx.listener(|this, command: &TabCommand, _, cx| ..)`.
    ///
    /// The older `on_select`, `on_close`, `on_close_others` and
    /// `on_close_all`, where given, are called instead for their parts.
    pub fn on_command(mut self, on_command: impl Fn(&TabCommand, &mut Window, &mut App) + 'static) -> Self {
        self.on_command = Some(Rc::new(on_command));
        self
    }

    /// Offers Copy path in the tab menu, for documents that are files or
    /// have an address. The view copies it on [`TabCommand::CopyPath`].
    pub fn copy_path(mut self) -> Self {
        self.copy_path = true;
        self
    }

    /// Offers Split right, Split and move right, Split down and Split and
    /// move down in the tab menu: for the tabs of an
    /// [`EditorArea`](super::EditorArea).
    pub fn splits(mut self) -> Self {
        self.splits = true;
        self
    }

    /// Offers only Split and Move Right and Split and Move Down: for tabs
    /// whose document can be shown in one place at a time.
    pub fn splits_move_only(mut self) -> Self {
        self.splits = true;
        self.splits_move = true;
        self
    }

    /// Shows Cmd-W beside Close in the tab menu, for a strip inside a view
    /// that closes a tab on [`CloseTab`](crate::app::CloseTab).
    pub fn close_shortcut(mut self) -> Self {
        self.close_hint = true;
        self
    }

    /// Something at the end of the strip, after the tabs: a New button.
    pub fn trailing(mut self, element: impl IntoElement) -> Self {
        self.trailing.push(element.into_any_element());
        self
    }
}

impl RenderOnce for TabStrip {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let (border, muted, foreground, shown, hover, warning, drop_mark) = (theme.border, theme.muted_foreground, theme.foreground, theme.background, theme.accent, theme.warning, theme.primary);
        let mono = theme.mono_font_family.clone();
        let Self { id, labels, active, on_select, on_close, on_close_others, on_close_all, on_command, copy_path, splits, splits_move, close_hint, trailing } = self;
        // Kept between frames, to know whether the tabs run past the
        // strip's end, and to bring the one showing into sight.
        let scroll = window.use_keyed_state(SharedString::from(format!("{id}-scroll")), cx, |_, _| ScrollHandle::new()).read(cx).clone();
        let overflowing = scroll.max_offset().x > px(0.);
        if let Some(active) = active {
            scroll.scroll_to_item(active);
        }
        let close_id: SharedString = format!("{id}-close").into();
        let count = labels.len();
        let tab_max_width = crate::look::look(cx).tab_max_width;
        // Each request goes to its own handler if the view gave one, else
        // to `on_command`.
        let select: Option<OnTab> = on_select.clone().or_else(|| on_command.clone().map(|command| Rc::new(move |index: &usize, window: &mut Window, cx: &mut App| command(&TabCommand::Select(*index), window, cx)) as OnTab));
        let close: Option<OnTab> = on_close.clone().or_else(|| on_command.clone().map(|command| Rc::new(move |index: &usize, window: &mut Window, cx: &mut App| command(&TabCommand::Close(*index), window, cx)) as OnTab));
        let titles: Vec<(SharedString, bool)> = labels.iter().map(|label| (label.title.clone(), label.pinned)).collect();
        let tabs = labels.into_iter().enumerate().map(|(index, label)| {
            let selected = active == Some(index);
            let pinned = label.pinned;
            let copy_path = copy_path && label.copyable;
            let group: SharedString = format!("{id}-tab-{index}").into();
            let mut tab = div()
                .id(ElementId::NamedInteger(id.clone(), index as u64))
                .test_support()
                .role(Role::Tab)
                .aria_label(label.title.clone())
                .aria_selected(selected)
                .group(group.clone())
                .relative()
                .when_some(label.accent.filter(|_| selected), |this, accent| this.child(div().absolute().top_0().left_0().right_0().h(px(2.)).bg(accent)))
                .flex_none()
                .h_full()
                .h_flex()
                .items_center()
                .gap(space::XS)
                .pl(space::MD)
                .pr(space::XS)
                .border_r_1()
                .border_color(border)
                .text_sm()
                .cursor_pointer()
                .map(|this| if selected { this.bg(shown).text_color(foreground) } else { this.text_color(muted).hover(|this| this.bg(hover.opacity(0.5))) })
                .when_some(label.icon, |this, icon| this.child(icon.small()))
                .when_some(label.badge, |this, (text, color)| this.child(div().flex_none().text_size(rems(0.625)).font_semibold().font_family(mono.clone()).text_color(color.unwrap_or(muted)).child(text)))
                .child(div().max_w(tab_max_width).truncate().child(label.title.clone()))
                .when_some(select.clone(), |this, select| this.on_click(move |_, window, cx| select(&index, window, cx)))
                .child(
                    // The close button, or in its place the pin of a pinned
                    // tab, or the mark for unsaved changes until the
                    // pointer is over the tab.
                    div()
                        .relative()
                        .size(px(20.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(pinned, |this| this.child(Icon::new(Lucide::Pin).xsmall().text_color(muted)))
                        .when(label.unsaved && !pinned, |this| this.child(div().absolute().size(px(7.)).rounded_full().bg(warning).group_hover(group.clone(), |this| this.opacity(0.))))
                        .when_some(close.clone().filter(|_| !pinned), |this, close| {
                            this.child(
                                div().when(label.unsaved || !selected, |this| this.opacity(0.).group_hover(group.clone(), |this| this.opacity(1.))).child(
                                    Button::new(ElementId::NamedInteger(close_id.clone(), index as u64)).ghost().xsmall().icon(Lucide::X).tooltip(t("orba.tabs.close")).on_click(move |_, window, cx| {
                                        // Closing a tab must not also select it.
                                        cx.stop_propagation();
                                        close(&index, window, cx);
                                    }),
                                ),
                            )
                        }),
                );
            if let Some(command) = on_command.clone() {
                // Dragged to another place in this strip or another strip.
                let dragged = DraggedTab { strip: id.clone(), index, title: label.title.clone() };
                let (strip, dropped) = (id.clone(), command.clone());
                tab = tab
                    .on_drag(dragged, |tab, _, _, cx| cx.new(|_| DragPreview(tab.title.clone())))
                    .drag_over::<DraggedTab>(move |style, _, _, _| style.border_l_2().border_color(drop_mark))
                    .on_drop(move |from: &DraggedTab, window, cx| {
                        let _ = &strip;
                        dropped(&TabCommand::Moved { from_strip: from.strip.clone(), from: from.index, to: index }, window, cx);
                    });
            }
            let (on_close, on_close_others, on_close_all, on_command) = (on_close.clone(), on_close_others.clone(), on_close_all.clone(), on_command.clone());
            let menu_id: SharedString = format!("{id}-menu").into();
            tab.context_menu(move |mut menu, _, _| {
                let Some(command) = on_command.clone() else {
                    // Without `on_command`, only what the view handles itself.
                    if let Some(on_close) = on_close.clone() {
                        menu = menu.item(PopupMenuItem::new(t("orba.tabs.close")).on_click(move |_, window, cx| on_close(&index, window, cx)));
                    }
                    if let Some(on_close_others) = on_close_others.clone() {
                        menu = menu.item(PopupMenuItem::new(t("orba.tabs.close_others")).on_click(move |_, window, cx| on_close_others(&index, window, cx)));
                    }
                    if let Some(on_close_all) = on_close_all.clone() {
                        menu = menu.item(PopupMenuItem::new(t("orba.tabs.close_all")).on_click(move |event, window, cx| on_close_all(event, window, cx)));
                    }
                    return menu;
                };
                // Each item's id is the strip's with `-menu-` and the item's
                // name: `docs-menu-close_right`.
                let menu_id = menu_id.clone();
                let item = move |label: &str, request: TabCommand| {
                    let command = command.clone();
                    let (text, id): (SharedString, SharedString) = (t(label), format!("{menu_id}-{}", label.rsplit('.').next().unwrap_or(label)).into());
                    // Close shows its shortcut where the view binds one.
                    let hint = (close_hint && label == "orba.tabs.close").then(|| crate::format::shortcut("cmd-w"));
                    PopupMenuItem::element(move |_, cx| {
                        div()
                            .id(id.clone())
                            .test_support()
                            .aria_label(text.clone())
                            .h_flex()
                            .justify_between()
                            .gap(space::XL)
                            .child(text.clone())
                            .when_some(hint.clone(), |this, hint| this.child(div().text_color(cx.theme().muted_foreground).child(hint)))
                    })
                    .on_click(move |_, window, cx| command(&request, window, cx))
                };
                menu = menu
                    .item(item("orba.tabs.close", TabCommand::Close(index)).disabled(pinned))
                    .item(item("orba.tabs.close_others", TabCommand::CloseOthers(index)).disabled(count < 2))
                    .item(item("orba.tabs.close_all", TabCommand::CloseAll))
                    .item(item("orba.tabs.close_unmodified", TabCommand::CloseUnmodified))
                    .item(item("orba.tabs.close_left", TabCommand::CloseLeft(index)).disabled(index == 0))
                    .item(item("orba.tabs.close_right", TabCommand::CloseRight(index)).disabled(index + 1 >= count));
                if copy_path {
                    menu = menu.separator().item(item("orba.tabs.copy_path", TabCommand::CopyPath(index)));
                }
                if splits && splits_move {
                    menu = menu
                        .separator()
                        .item(item("orba.tabs.split_move_right", TabCommand::Split { index, down: false, moved: true }).icon(Icon::new(Lucide::Columns2)))
                        .item(item("orba.tabs.split_move_down", TabCommand::Split { index, down: true, moved: true }).icon(Icon::new(Lucide::Rows2)));
                } else if splits {
                    menu = menu
                        .separator()
                        .item(item("orba.tabs.split_right", TabCommand::Split { index, down: false, moved: false }).icon(Icon::new(Lucide::Columns2)))
                        .item(item("orba.tabs.split_move_right", TabCommand::Split { index, down: false, moved: true }))
                        .item(item("orba.tabs.split_down", TabCommand::Split { index, down: true, moved: false }).icon(Icon::new(Lucide::Rows2)))
                        .item(item("orba.tabs.split_move_down", TabCommand::Split { index, down: true, moved: true }));
                }
                menu.separator().item(if pinned { item("orba.tabs.unpin", TabCommand::Unpin(index)) } else { item("orba.tabs.pin", TabCommand::Pin(index)) })
            })
        });
        // A list of every tab, when there are more than fit.
        let all = on_command.clone().filter(|_| count > 1 && overflowing).map(|command| {
            let list_id: SharedString = format!("{id}-all").into();
            Button::new(list_id.clone()).ghost().xsmall().icon(Lucide::ChevronDown).tooltip(t("orba.tabs.all")).dropdown_menu(move |mut menu, _, _| {
                for (index, (title, pinned)) in titles.iter().cloned().enumerate() {
                    let (command, list_id) = (command.clone(), list_id.clone());
                    let shown = title.clone();
                    let item = PopupMenuItem::element(move |_, _| div().id(ElementId::NamedInteger(list_id.clone(), index as u64)).test_support().aria_label(shown.clone()).child(shown.clone()));
                    let item = if pinned { item.icon(Icon::new(Lucide::Pin)) } else { item };
                    menu = menu.item(item.checked(active == Some(index)).on_click(move |_, window, cx| command(&TabCommand::Select(index), window, cx)));
                }
                menu
            })
        });
        // Dropped on the empty part of the strip: to the end.
        let end_drop = on_command.clone().map(|command| {
            move |from: &DraggedTab, window: &mut Window, cx: &mut App| command(&TabCommand::Moved { from_strip: from.strip.clone(), from: from.index, to: count }, window, cx)
        });
        div()
            .flex_none()
            .h(height::BAR)
            .h_flex()
            .items_center()
            .border_b_1()
            .border_color(border)
            .child(
                div()
                    .id(SharedString::from(format!("{id}-strip")))
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .h_flex()
                    .overflow_x_scroll()
                    .track_scroll(&scroll)
                    .children(tabs)
                    .when_some(end_drop, |this, end_drop| {
                        this.child(div().id(SharedString::from(format!("{id}-end"))).test_support().flex_1().h_full().min_w(px(24.)).drag_over::<DraggedTab>(move |style, _, _, _| style.bg(drop_mark.opacity(0.08))).on_drop(end_drop))
                    }),
            )
            .when(all.is_some() || !trailing.is_empty(), |this| this.child(div().flex_none().h_flex().items_center().gap(space::XS).px(space::SM).children(all).children(trailing)))
    }
}
