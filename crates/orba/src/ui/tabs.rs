use std::rc::Rc;

use gpui_kit::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenuItem};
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
    active: Option<usize>,
}

impl<K> Default for Tabs<K> {
    fn default() -> Self {
        Self { keys: Vec::new(), active: None }
    }
}

impl<K: PartialEq> Tabs<K> {
    pub fn new() -> Self {
        Self::default()
    }

    /// Shows the document, opening a tab for it beside the one showing
    /// if it has none. Returns its place.
    pub fn open(&mut self, key: K) -> usize {
        let index = match self.keys.iter().position(|open| *open == key) {
            Some(index) => index,
            None => {
                let index = self.active.map_or(self.keys.len(), |active| active + 1);
                self.keys.insert(index, key);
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
            self.keys.push(key);
            self.keys.len() - 1
        });
        self.active = Some(index);
        index
    }

    /// Closes the tab at `index` and returns what it held. If it was the
    /// one showing, the tab that takes its place is shown, or the one
    /// before if it was last.
    pub fn close(&mut self, index: usize) -> Option<K> {
        if index >= self.keys.len() {
            return None;
        }
        let closed = self.keys.remove(index);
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
        let mut active = None;
        // How many kept tabs were before the one showing: where the tab
        // after it now is.
        let mut before_showing = 0;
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
            }
        }
        self.keys = kept;
        // The one showing was closed: show the tab that was after it, or
        // the one before if none was.
        self.active = active.or_else(|| self.keys.len().checked_sub(1).map(|last| before_showing.min(last)));
        closed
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
        Self { keys, active }
    }

    /// Keeps the open tabs under `key` for next time. Call it after
    /// anything that opens, closes or shows a tab.
    pub fn remember(&self, key: &str, cx: &mut App) {
        crate::memory::remember(key, &(self.keys.clone(), self.active), cx);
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
}

impl TabLabel {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self { title: title.into(), icon: None, unsaved: false, accent: None, badge: None }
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
    trailing: Vec<AnyElement>,
}

impl TabStrip {
    pub fn new(id: impl Into<SharedString>, labels: impl IntoIterator<Item = TabLabel>, active: Option<usize>) -> Self {
        Self { id: id.into(), labels: labels.into_iter().collect(), active, on_select: None, on_close: None, on_close_others: None, on_close_all: None, trailing: Vec::new() }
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

    /// Something at the end of the strip, after the tabs: a New button.
    pub fn trailing(mut self, element: impl IntoElement) -> Self {
        self.trailing.push(element.into_any_element());
        self
    }
}

impl RenderOnce for TabStrip {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let (border, muted, foreground, shown, hover, warning) = (theme.border, theme.muted_foreground, theme.foreground, theme.background, theme.accent, theme.warning);
        let mono = theme.mono_font_family.clone();
        let Self { id, labels, active, on_select, on_close, on_close_others, on_close_all, trailing } = self;
        let close_id: SharedString = format!("{id}-close").into();
        let tabs = labels.into_iter().enumerate().map(|(index, label)| {
            let selected = active == Some(index);
            let group: SharedString = format!("{id}-tab-{index}").into();
            let tab = div()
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
                .when_some(label.badge, |this, (text, color)| this.child(div().flex_none().text_size(px(10.)).font_semibold().font_family(mono.clone()).text_color(color.unwrap_or(muted)).child(text)))
                .child(div().max_w(px(180.)).truncate().child(label.title))
                .when_some(on_select.clone(), |this, on_select| this.on_click(move |_, window, cx| on_select(&index, window, cx)))
                .child(
                    // The close button, or in its place the mark for
                    // unsaved changes until the pointer is over the tab.
                    div()
                        .relative()
                        .size(px(20.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(label.unsaved, |this| this.child(div().absolute().size(px(7.)).rounded_full().bg(warning).group_hover(group.clone(), |this| this.opacity(0.))))
                        .when_some(on_close.clone(), |this, on_close| {
                            this.child(
                                div().when(label.unsaved || !selected, |this| this.opacity(0.).group_hover(group.clone(), |this| this.opacity(1.))).child(
                                    Button::new(ElementId::NamedInteger(close_id.clone(), index as u64)).ghost().xsmall().icon(Lucide::X).tooltip(t("orba.tabs.close")).on_click(move |_, window, cx| {
                                        // Closing a tab must not also select it.
                                        cx.stop_propagation();
                                        on_close(&index, window, cx);
                                    }),
                                ),
                            )
                        }),
                );
            let (on_close, on_close_others, on_close_all) = (on_close.clone(), on_close_others.clone(), on_close_all.clone());
            tab.context_menu(move |mut menu, _, _| {
                if let Some(on_close) = on_close.clone() {
                    menu = menu.item(PopupMenuItem::new(t("orba.tabs.close")).on_click(move |_, window, cx| on_close(&index, window, cx)));
                }
                if let Some(on_close_others) = on_close_others.clone() {
                    menu = menu.item(PopupMenuItem::new(t("orba.tabs.close_others")).on_click(move |_, window, cx| on_close_others(&index, window, cx)));
                }
                if let Some(on_close_all) = on_close_all.clone() {
                    menu = menu.item(PopupMenuItem::new(t("orba.tabs.close_all")).on_click(move |event, window, cx| on_close_all(event, window, cx)));
                }
                menu
            })
        });
        div()
            .flex_none()
            .h(height::BAR)
            .h_flex()
            .items_center()
            .border_b_1()
            .border_color(border)
            .child(div().id(SharedString::from(format!("{id}-strip"))).flex_1().min_w_0().h_full().h_flex().overflow_x_scroll().children(tabs))
            .when(!trailing.is_empty(), |this| this.child(div().flex_none().h_flex().items_center().gap(space::XS).px(space::SM).children(trailing)))
    }
}
