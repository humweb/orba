use std::rc::Rc;

use gpui_kit::component::resizable::{h_resizable, resizable_panel, v_resizable};
use gpui_kit::component::{ActiveTheme as _, StyledExt as _};
use gpui_kit::*;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use super::tabs::{TabCommand, TabLabel, TabStrip, Tabs};

/// Names one group of tabs in an [`EditorArea`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct GroupId(pub u64);

/// How the groups are laid out: one group, or groups side by side or one
/// above another, nested as the user split them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Node {
    Group(GroupId),
    Split { down: bool, children: Vec<Node> },
}

impl Node {
    fn contains(&self, group: GroupId) -> bool {
        match self {
            Node::Group(id) => *id == group,
            Node::Split { children, .. } => children.iter().any(|child| child.contains(group)),
        }
    }

    /// Puts `new` beside `at`: after it in the split it is in if that one
    /// runs the same way, else in a new split of the two.
    fn split(&mut self, at: GroupId, new: GroupId, down: bool) -> bool {
        match self {
            Node::Group(id) if *id == at => {
                *self = Node::Split { down, children: vec![Node::Group(at), Node::Group(new)] };
                true
            }
            Node::Group(_) => false,
            Node::Split { down: same, children } => {
                if *same == down
                    && let Some(place) = children.iter().position(|child| *child == Node::Group(at))
                {
                    children.insert(place + 1, Node::Group(new));
                    return true;
                }
                children.iter_mut().any(|child| child.split(at, new, down))
            }
        }
    }

    /// Takes a group out, folding a split left with one part into it.
    fn remove(&mut self, group: GroupId) {
        if let Node::Split { children, .. } = self {
            children.retain(|child| *child != Node::Group(group));
            for child in children.iter_mut() {
                child.remove(group);
            }
            if children.len() == 1 {
                *self = children.remove(0);
            }
        }
    }

    fn first(&self) -> GroupId {
        match self {
            Node::Group(id) => *id,
            Node::Split { children, .. } => children[0].first(),
        }
    }
}

/// The documents of an editor-like app in groups of tabs that the user
/// can split side by side or one above another, as an IDE does: Split
/// right from a tab's menu opens it again in a new group beside, Split
/// and move right moves it there, a tab dragged onto another group moves
/// to it, and a group whose last tab closes goes away.
///
/// The view keeps the documents; `K` names one, such as a path. Each
/// group's tabs are a [`Tabs`].
///
/// ```
/// use orba::ui::{EditorArea, TabCommand};
///
/// let mut area: EditorArea<&str> = EditorArea::new("editor");
/// area.open("main.rs");
/// area.open("lib.rs");
/// // Split right: lib.rs is now open in a second group beside the first.
/// let first = area.active_group();
/// area.apply(first, &TabCommand::Split { index: 1, down: false, moved: false }, |_| true, |_| false);
/// assert_eq!(area.group_count(), 2);
/// assert_eq!(area.active(), Some(&"lib.rs"));
/// // Closing the second group's only tab closes the group.
/// let second = area.active_group();
/// area.apply(second, &TabCommand::Close(0), |_| true, |_| false);
/// assert_eq!(area.group_count(), 1);
/// ```
#[derive(Clone, Debug)]
pub struct EditorArea<K> {
    id: SharedString,
    groups: Vec<(GroupId, Tabs<K>)>,
    layout: Node,
    active: GroupId,
    next: u64,
}

impl<K: PartialEq + Clone> EditorArea<K> {
    /// `id` names the area's elements: each group's tab strip is the id
    /// with `-` and the group's number after it (`editor-0`).
    pub fn new(id: impl Into<SharedString>) -> Self {
        Self { id: id.into(), groups: vec![(GroupId(0), Tabs::new())], layout: Node::Group(GroupId(0)), active: GroupId(0), next: 1 }
    }

    /// The id of a group's tab strip, for tests: `("editor-1", 0)` is the
    /// first tab of group 1.
    pub fn strip_id(&self, group: GroupId) -> SharedString {
        format!("{}-{}", self.id, group.0).into()
    }

    fn group_of_strip(&self, strip: &str) -> Option<GroupId> {
        let number = strip.strip_prefix(self.id.as_ref())?.strip_prefix('-')?.parse::<u64>().ok()?;
        self.groups.iter().map(|(id, _)| *id).find(|id| id.0 == number)
    }

    fn tabs_mut(&mut self, group: GroupId) -> Option<&mut Tabs<K>> {
        self.groups.iter_mut().find(|(id, _)| *id == group).map(|(_, tabs)| tabs)
    }

    /// The tabs of a group.
    pub fn tabs(&self, group: GroupId) -> Option<&Tabs<K>> {
        self.groups.iter().find(|(id, _)| *id == group).map(|(_, tabs)| tabs)
    }

    /// Every group and its tabs, in the order they were made.
    pub fn groups(&self) -> impl Iterator<Item = (GroupId, &Tabs<K>)> {
        self.groups.iter().map(|(id, tabs)| (*id, tabs))
    }

    pub fn group_count(&self) -> usize {
        self.groups.len()
    }

    /// The group the user worked in last: where [`Self::open`] opens.
    pub fn active_group(&self) -> GroupId {
        self.active
    }

    /// The document showing in the active group.
    pub fn active(&self) -> Option<&K> {
        self.tabs(self.active)?.active()
    }

    /// Whether any group has a tab for the document. When a tab closes,
    /// let the document go only if this is false.
    pub fn is_open(&self, key: &K) -> bool {
        self.groups.iter().any(|(_, tabs)| tabs.position(key).is_some())
    }

    /// Shows the document: where it already has a tab, that group becomes
    /// the active one; otherwise it opens in the active group.
    pub fn open(&mut self, key: K) {
        if let Some((group, tabs)) = self.groups.iter_mut().find(|(_, tabs)| tabs.position(&key).is_some()) {
            tabs.open(key);
            self.active = *group;
            return;
        }
        let active = self.active;
        if let Some(tabs) = self.tabs_mut(active) {
            tabs.open(key);
        }
    }

    /// Does what a group's tab strip asks, including the splits and tabs
    /// dragged from one group to another, and returns the documents that
    /// are no longer open in any group. `may_close` and `modified` are as
    /// for [`Tabs::apply`].
    pub fn apply(&mut self, group: GroupId, command: &TabCommand, may_close: impl Fn(&K) -> bool, modified: impl Fn(&K) -> bool) -> Vec<K> {
        if self.tabs(group).is_none() {
            return Vec::new();
        }
        self.active = group;
        let closed = match command {
            TabCommand::Split { index, down, moved } => {
                let Some(key) = self.tabs(group).and_then(|tabs| tabs.keys().get(*index).cloned()) else { return Vec::new() };
                let new = GroupId(self.next);
                self.next += 1;
                let mut tabs = Tabs::new();
                tabs.open(key);
                self.groups.push((new, tabs));
                self.layout.split(group, new, *down);
                if *moved {
                    self.tabs_mut(group).map(|tabs| tabs.close(*index));
                }
                self.active = new;
                Vec::new()
            }
            TabCommand::Moved { from_strip, from, to } => {
                match self.group_of_strip(from_strip) {
                    Some(source) if source != group => {
                        if let Some(key) = self.tabs_mut(source).and_then(|tabs| tabs.close(*from)) {
                            self.tabs_mut(group).map(|tabs| tabs.insert(*to, key));
                        }
                    }
                    Some(_) => {
                        self.tabs_mut(group).map(|tabs| tabs.move_tab(*from, *to));
                    }
                    None => {}
                }
                Vec::new()
            }
            other => self.tabs_mut(group).map(|tabs| tabs.apply(other, &may_close, &modified)).unwrap_or_default(),
        };
        self.drop_empty_groups();
        closed.into_iter().filter(|key| !self.is_open(key)).collect()
    }

    /// Takes away groups with no tabs, but always keeps one.
    fn drop_empty_groups(&mut self) {
        let empty: Vec<GroupId> = self.groups.iter().filter(|(_, tabs)| tabs.is_empty()).map(|(id, _)| *id).collect();
        for group in empty {
            if self.groups.len() == 1 {
                break;
            }
            self.groups.retain(|(id, _)| *id != group);
            self.layout.remove(group);
        }
        if !self.layout.contains(self.active) {
            self.active = self.layout.first();
        }
    }

    /// Closes every tab of the document, in every group, as when it is
    /// deleted.
    pub fn close_everywhere(&mut self, key: &K) {
        for (_, tabs) in &mut self.groups {
            tabs.close_where(|_, open| open == key);
        }
        self.drop_empty_groups();
    }

    /// Draws the area: each group's tab strip and, under it, what `body`
    /// draws for the document showing in it.
    ///
    /// - `label` makes a tab's label from its document and whether it is
    ///   pinned.
    /// - `body` draws a document; `empty` draws a group with nothing open.
    /// - `on_command` is given the group and what its strip asked for: in
    ///   a view, `cx.listener(|this, (group, command): &(GroupId, TabCommand), _, cx| ..)`,
    ///   which passes them to [`Self::apply`].
    pub fn element(
        &self,
        label: impl Fn(&K, bool) -> TabLabel,
        mut body: impl FnMut(&K, &mut Window, &mut App) -> AnyElement,
        empty: impl Fn() -> AnyElement,
        on_command: impl Fn(&(GroupId, TabCommand), &mut Window, &mut App) + 'static,
        copy_path: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let on_command: Rc<dyn Fn(&(GroupId, TabCommand), &mut Window, &mut App)> = Rc::new(on_command);
        let mut draw_group = |group: GroupId, window: &mut Window, cx: &mut App| -> AnyElement {
            let Some(tabs) = self.tabs(group) else { return div().into_any_element() };
            let labels: Vec<TabLabel> = tabs.keys().iter().enumerate().map(|(index, key)| label(key, tabs.is_pinned(index))).collect();
            let command = on_command.clone();
            let strip = TabStrip::new(self.strip_id(group), labels, tabs.active_index()).splits().on_command(move |request, window, cx| command(&(group, request.clone()), window, cx));
            let strip = if copy_path { strip.copy_path() } else { strip };
            let content = match tabs.active() {
                Some(key) => body(key, window, cx),
                None => empty(),
            };
            let command = on_command.clone();
            let showing = tabs.active_index().unwrap_or(0);
            div()
                .size_full()
                .v_flex()
                .child(strip)
                // A click anywhere in a group makes it the one new
                // documents open in.
                .child(div().flex_1().min_h_0().child(content).on_mouse_down(MouseButton::Left, move |_, window, cx| command(&(group, TabCommand::Select(showing)), window, cx)))
                .into_any_element()
        };
        fn draw<K: PartialEq + Clone>(area: &EditorArea<K>, node: &Node, path: &str, draw_group: &mut dyn FnMut(GroupId, &mut Window, &mut App) -> AnyElement, window: &mut Window, cx: &mut App) -> AnyElement {
            match node {
                Node::Group(group) => draw_group(*group, window, cx),
                Node::Split { down, children } => {
                    let id: SharedString = format!("{}-split{path}", area.id).into();
                    let panels: Vec<_> = children.iter().enumerate().map(|(index, child)| resizable_panel().child(draw(area, child, &format!("{path}-{index}"), draw_group, window, cx))).collect();
                    let split = if *down { v_resizable(id) } else { h_resizable(id) };
                    split.children(panels).into_any_element()
                }
            }
        }
        let border = cx.theme().border;
        div().size_full().border_color(border).child(draw(self, &self.layout, "", &mut draw_group, window, cx)).into_any_element()
    }
}

/// What is kept of an area between runs.
#[derive(Serialize, Deserialize)]
struct Kept<K> {
    layout: Node,
    groups: Vec<(GroupId, Vec<K>, Option<usize>)>,
    active: GroupId,
    next: u64,
}

impl<K: PartialEq + Clone + Serialize + DeserializeOwned> EditorArea<K> {
    /// The groups and tabs as they were when the app last quit, kept
    /// under `key`, or one empty group. Pass the documents through the
    /// view's own check that each still exists ([`Self::close_everywhere`]).
    pub fn recall(id: impl Into<SharedString>, key: &str, cx: &App) -> Self {
        let mut area = Self::new(id);
        let Some(kept) = crate::memory::recall::<Kept<K>>(key, cx) else { return area };
        let groups: Vec<(GroupId, Tabs<K>)> = kept
            .groups
            .into_iter()
            .filter(|(group, _, _)| kept.layout.contains(*group))
            .map(|(group, keys, active)| {
                let mut tabs = Tabs::new();
                for key in keys {
                    tabs.open_at_end(key);
                }
                if let Some(active) = active {
                    tabs.select(active);
                }
                (group, tabs)
            })
            .collect();
        if groups.is_empty() {
            return area;
        }
        area.groups = groups;
        area.layout = kept.layout;
        area.next = kept.next;
        area.active = if area.layout.contains(kept.active) { kept.active } else { area.layout.first() };
        area.drop_empty_groups();
        area
    }

    /// Keeps the groups and tabs under `key` for next time. Pinned tabs
    /// are not kept as pinned.
    pub fn remember(&self, key: &str, cx: &mut App) {
        let kept = Kept { layout: self.layout.clone(), groups: self.groups.iter().map(|(group, tabs)| (*group, tabs.keys().to_vec(), tabs.active_index())).collect(), active: self.active, next: self.next };
        crate::memory::remember(key, &kept, cx);
    }
}
