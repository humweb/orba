//! Choosing one of a few things, with the control bound to a value.

use gpui_kit::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonGroup, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{Disableable as _, Icon, Selectable as _, Sizable, Size, StyledExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::component::IndexPath;
use gpui_kit::component::select::{SearchableVec, Select as KitSelect, SelectEvent, SelectItem, SelectState};

use super::state::Tone;

/// One option of a [`segmented`] control or a [`select`]: a value and the
/// text shown for it, and optionally a coloured mark, an icon, a group it
/// belongs to, or being switched off.
///
/// A pair `(value, "Text")` is a choice, so plain lists need not name
/// this type:
///
/// ```
/// use orba::ui::{Choice, Tone};
///
/// let plain: Choice<u8> = (1, "One").into();
/// let marked = Choice::new("prod", "Production").tone(Tone::Danger);
/// let off = Choice::new("pretty", "Pretty").disabled(true);
/// let grouped = Choice::new("get", "GetUser").group("UserService");
/// # let _ = (plain, marked, off, grouped);
/// ```
pub struct Choice<T> {
    value: T,
    label: SharedString,
    tone: Option<Tone>,
    icon: Option<Icon>,
    group: Option<SharedString>,
    disabled: bool,
}

impl<T> Choice<T> {
    pub fn new(value: T, label: impl Into<SharedString>) -> Self {
        Self { value, label: label.into(), tone: None, icon: None, group: None, disabled: false }
    }

    /// A small round mark of this tone's colour before the text.
    pub fn tone(mut self, tone: Tone) -> Self {
        self.tone = Some(tone);
        self
    }

    /// An icon before the text.
    pub fn icon(mut self, icon: impl Into<Icon>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    /// The heading this option is listed under in a [`select`]. Options
    /// of one group must be next to each other.
    pub fn group(mut self, group: impl Into<SharedString>) -> Self {
        self.group = Some(group.into());
        self
    }

    /// Shows the option but does not let it be chosen.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

impl<T, L: Into<SharedString>> From<(T, L)> for Choice<T> {
    fn from((value, label): (T, L)) -> Self {
        Self::new(value, label)
    }
}

/// What is drawn for an option, apart from its value.
#[derive(Clone)]
struct Shown {
    label: SharedString,
    tone: Option<Tone>,
    icon: Option<Icon>,
    group: Option<SharedString>,
    disabled: bool,
}

impl Shown {
    /// The mark or icon and the text, as one row.
    /// The option as drawn: its mark, then its label, cut short with "…"
    /// when there is no room for all of it.
    fn row(&self, cx: &App) -> Div {
        div()
            .h_flex()
            .min_w_0()
            .items_center()
            .gap_1p5()
            .when_some(self.tone, |this, tone| this.child(super::state::dot(tone, cx)))
            .when_some(self.icon.clone(), |this, icon| this.child(icon.small()))
            .child(div().min_w_0().truncate().child(self.label.clone()))
    }

    fn plain(&self) -> bool {
        self.tone.is_none() && self.icon.is_none()
    }
}

fn split<T>(options: impl IntoIterator<Item = impl Into<Choice<T>>>) -> (Vec<T>, Vec<Shown>) {
    options
        .into_iter()
        .map(|option| {
            let Choice { value, label, tone, icon, group, disabled } = option.into();
            (value, Shown { label, tone, icon, group, disabled })
        })
        .unzip()
}

/// A segmented control: every option visible, one selected. For two to
/// five short options; use [`select`] for more.
///
/// `on_change` is given the option chosen; in a view, pass
/// `cx.listener(|this, value: &T, _, cx| ...)`.
///
/// ```
/// use orba::kit::*;
/// use orba::ui::segmented;
///
/// #[derive(Clone, Copy, PartialEq)]
/// enum Unit { Metric, Imperial }
///
/// struct Prefs { unit: Unit }
///
/// impl Render for Prefs {
///     fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
///         segmented("unit", [(Unit::Metric, "Metric"), (Unit::Imperial, "Imperial")], &self.unit, cx.listener(|this, unit: &Unit, _, cx| {
///             this.unit = *unit;
///             cx.notify();
///         }))
///     }
/// }
/// ```
pub fn segmented<T: PartialEq + 'static>(
    id: impl Into<SharedString>,
    options: impl IntoIterator<Item = impl Into<Choice<T>>>,
    current: &T,
    on_change: impl Fn(&T, &mut Window, &mut App) + 'static,
) -> ButtonGroup {
    let id: SharedString = id.into();
    let (values, shown) = split(options);
    let selected = values.iter().position(|value| value == current);
    // Each option's id is the control's id with the option's place in the
    // list, so a test can click `("unit", 1)`.
    let buttons = shown.into_iter().enumerate().map(|(index, option)| {
        let button = Button::new(ElementId::NamedInteger(id.clone(), index as u64)).selected(Some(index) == selected).disabled(option.disabled);
        let button = match (option.tone, option.icon.clone()) {
            (None, None) => button,
            (None, Some(icon)) => button.icon(icon),
            // A coloured mark: always beside the words, never instead.
            (Some(tone), _) => button.child(TonedDot(tone)),
        };
        button.label(option.label)
    });
    ButtonGroup::new(id.clone()).outline().children(buttons).on_click(move |clicked: &Vec<usize>, window, cx| {
        if let Some(value) = clicked.first().and_then(|index| values.get(*index)) {
            on_change(value, window, cx);
        }
    })
}

/// A tone's dot as an element that can be built without the app at hand.
#[derive(IntoElement)]
struct TonedDot(Tone);

impl RenderOnce for TonedDot {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        super::state::dot(self.0, cx)
    }
}

/// A dropdown: shows the current option and opens a list of all of them.
/// For more than five options, or where room is short.
///
/// ```
/// use orba::kit::*;
/// use orba::ui::select;
///
/// struct Prefs { zone: String }
///
/// impl Render for Prefs {
///     fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
///         let zones = ["UTC", "Europe/Paris", "Asia/Tokyo"].map(|zone| (zone.to_string(), zone));
///         select("zone", zones, &self.zone, cx.listener(|this, zone: &String, _, cx| {
///             this.zone = zone.clone();
///             cx.notify();
///         }))
///     }
/// }
/// ```
pub fn select<T: PartialEq + 'static>(
    id: impl Into<SharedString>,
    options: impl IntoIterator<Item = impl Into<Choice<T>>>,
    current: &T,
    on_change: impl Fn(&T, &mut Window, &mut App) + 'static,
) -> Select {
    let (values, shown) = split(options);
    let selected = values.iter().position(|value| value == current);
    let values = Rc::new(values);
    Select {
        id: id.into(),
        options: Rc::new(shown),
        selected,
        placeholder: None,
        size: Size::default(),
        fill: false,
        ghost: false,
        disabled: false,
        searchable: false,
        extra: Vec::new(),
        style: StyleRefinement::default(),
        on_change: Rc::new(move |index, window, cx| {
            if let Some(value) = values.get(index) {
                on_change(value, window, cx);
            }
        }),
    }
}

/// The widest a dropdown's list of options grows.
const MENU_MAX_WIDTH: f32 = 640.;

/// The dropdown [`select`] makes. It is as wide as its text unless told
/// otherwise, and can be made smaller for a toolbar:
/// `select(..).small()`, `select(..).fill()`, `select(..).placeholder("Choose…")`.
#[derive(IntoElement)]
pub struct Select {
    id: SharedString,
    options: Rc<Vec<Shown>>,
    selected: Option<usize>,
    placeholder: Option<SharedString>,
    size: Size,
    fill: bool,
    ghost: bool,
    disabled: bool,
    searchable: bool,
    extra: Vec<(SharedString, Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>)>,
    style: StyleRefinement,
    on_change: Rc<dyn Fn(usize, &mut Window, &mut App)>,
}

impl Select {
    /// What the dropdown says while the current value is none of its
    /// options, such as "Choose a collection…".
    pub fn placeholder(mut self, placeholder: impl Into<SharedString>) -> Self {
        self.placeholder = Some(placeholder.into());
        self
    }

    /// Makes the dropdown as wide as the room it is given, to line up
    /// with the text boxes of a form.
    pub fn fill(mut self) -> Self {
        self.fill = true;
        self
    }

    /// Draws the dropdown without its outline, for a toolbar or a status
    /// bar where a boxed control would be too heavy.
    pub fn ghost(mut self) -> Self {
        self.ghost = true;
        self
    }

    /// Shows the current choice but does not open, while choosing makes no
    /// sense (a time range for a source that keeps only now).
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Puts a search box over the options, to narrow a long list (roles,
    /// time zones) by typing; Up, Down and Enter choose. The options are
    /// shown as text: groups, marks and the items added with [`Self::item`]
    /// are left out, and options are not reached by `(id, index)` in a test
    /// (type and press Enter instead).
    pub fn searchable(mut self, searchable: bool) -> Self {
        self.searchable = searchable;
        self
    }

    /// Adds an item under the options, below a line, that does something
    /// other than choose: "Manage environments…". Its id is the control's
    /// with `-item` and its place among such items. In a view, pass
    /// `cx.listener(|this, _, window, cx| ..)`.
    pub fn item(mut self, label: impl Into<SharedString>, run: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.extra.push((label.into(), Rc::new(run)));
        self
    }
}

impl Sizable for Select {
    fn with_size(mut self, size: impl Into<Size>) -> Self {
        self.size = size.into();
        self
    }
}

impl Styled for Select {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

/// An option in a searchable dropdown: its place in the list and its text.
#[derive(Clone)]
struct Searched {
    index: usize,
    label: SharedString,
    disabled: bool,
}

impl SelectItem for Searched {
    type Value = usize;

    fn title(&self) -> SharedString {
        self.label.clone()
    }

    fn value(&self) -> &usize {
        &self.index
    }

    fn disabled(&self) -> bool {
        self.disabled
    }
}

/// What a searchable dropdown keeps between frames: the list's state, the
/// options and choice it was last given, and what to do on a choice.
struct SearchState {
    list: Entity<SelectState<SearchableVec<Searched>>>,
    labels: Vec<(SharedString, bool)>,
    selected: Option<usize>,
    on_change: Rc<RefCell<Rc<dyn Fn(usize, &mut Window, &mut App)>>>,
    _subscription: Subscription,
}

fn searched(labels: &[(SharedString, bool)]) -> SearchableVec<Searched> {
    SearchableVec::new(labels.iter().enumerate().map(|(index, (label, disabled))| Searched { index, label: label.clone(), disabled: *disabled }).collect::<Vec<_>>())
}

impl RenderOnce for Select {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        if self.searchable {
            return self.render_searchable(window, cx).into_any_element();
        }
        self.render_menu(cx).into_any_element()
    }
}

impl Select {
    /// The dropdown as a list with a search box over it.
    fn render_searchable(self, window: &mut Window, cx: &mut App) -> Div {
        let Self { id, options, selected, placeholder, size, fill, disabled, style, on_change, .. } = self;
        let labels: Vec<(SharedString, bool)> = options.iter().map(|o| (o.label.clone(), o.disabled)).collect();
        let kept = window.use_keyed_state(ElementId::Name(format!("{id}-search").into()), cx, |window, cx| {
            let list = cx.new(|cx| SelectState::new(searched(&labels), selected.map(IndexPath::new), window, cx).searchable(true));
            let on_change: Rc<RefCell<Rc<dyn Fn(usize, &mut Window, &mut App)>>> = Rc::new(RefCell::new(on_change.clone()));
            let run = on_change.clone();
            let subscription = cx.subscribe_in(&list, window, move |_, _, event: &SelectEvent<SearchableVec<Searched>>, window, cx| {
                if let SelectEvent::Confirm(Some(index)) = event {
                    let run = run.borrow().clone();
                    run(*index, window, cx);
                }
            });
            SearchState { list, labels: labels.clone(), selected, on_change, _subscription: subscription }
        });
        // The options or the choice may have changed since the last frame.
        kept.update(cx, |kept, cx| {
            *kept.on_change.borrow_mut() = on_change;
            if kept.labels != labels {
                kept.labels = labels.clone();
                let items = searched(&labels);
                kept.list.update(cx, |list, cx| list.set_items(items, window, cx));
                kept.selected = None;
            }
            if kept.selected != selected {
                kept.selected = selected;
                kept.list.update(cx, |list, cx| list.set_selected_index(selected.map(IndexPath::new), window, cx));
            }
        });
        let list = kept.read(cx).list.clone();
        let control = KitSelect::new(&list)
            .id(ElementId::Name(id.clone()))
            .with_size(size)
            .placeholder(placeholder.unwrap_or_default())
            .search_placeholder(crate::locale::t("orba.select.search"))
            .highlight_matches(true)
            .menu_max_h(rems(20.))
            .disabled(disabled);
        let control = if fill { control.w_full() } else { control.min_w(rems(10.)) };
        let mut frame = if fill { div().w_full().child(control) } else { div().flex().child(control) };
        frame.style().refine(&style);
        frame
    }

    /// The dropdown as a menu of its options.
    fn render_menu(self, cx: &mut App) -> Div {
        let Self { id, options, selected, placeholder, size, fill, ghost, disabled, extra, style, on_change, .. } = self;
        let chosen = selected.map(|index| options[index].clone());
        let base = Button::new(id.clone()).with_size(size).dropdown_caret(true);
        let base = if ghost { base.ghost() } else { base.outline() };
        // The button's name for a test or a screen reader is its text.
        let base = match &chosen {
            Some(option) if !option.plain() => base.child(option.row(cx)).accessibility_label(option.label.clone()),
            Some(option) => base.label(option.label.clone()),
            None => base.label(placeholder.unwrap_or_default()),
        };
        let base = if fill { base.w_full() } else { base };
        if disabled {
            let button = base.disabled(true);
            let mut frame = if fill { div().w_full().child(button) } else { div().flex().child(button) };
            frame.style().refine(&style);
            return frame;
        }
        let extra = Rc::new(extra);
        let button = base.dropdown_menu(move |mut menu, _, _| {
            // Wide enough for an address beside a name; longer options are cut short.
            menu = menu.max_w(px(MENU_MAX_WIDTH));
            let mut group: Option<SharedString> = None;
            for index in 0..options.len() {
                let option = options[index].clone();
                if option.group != group {
                    group = option.group.clone();
                    if let Some(heading) = &group {
                        menu = menu.item(PopupMenuItem::label(heading.clone()));
                    }
                }
                let (id, on_change) = (id.clone(), on_change.clone());
                // Each option's id is the control's id with the option's place
                // in the list, so a test can click `("zone", 2)` once the
                // list is open.
                let drawn = option.clone();
                let item = PopupMenuItem::element(move |_, cx| div().id(ElementId::NamedInteger(id.clone(), index as u64)).w_full().min_w_0().test_support().aria_label(drawn.label.clone()).child(drawn.row(cx)));
                menu = menu.item(item.checked(Some(index) == selected).disabled(option.disabled).on_click(move |_, window, cx| on_change(index, window, cx)));
            }
            if !extra.is_empty() {
                menu = menu.separator();
            }
            for index in 0..extra.len() {
                let (id, extra) = (id.clone(), extra.clone());
                let label = extra[index].0.clone();
                let item = PopupMenuItem::element(move |_, _| div().id(ElementId::NamedInteger(format!("{id}-item").into(), index as u64)).test_support().aria_label(label.clone()).child(label.clone()));
                let extra = extra.clone();
                menu = menu.item(item.on_click(move |event, window, cx| (extra[index].1)(event, window, cx)));
            }
            menu
        });
        // In a column a button stretches to the column's width; a
        // dropdown should not unless asked to.
        let mut frame = if fill { div().w_full().child(button) } else { div().flex().child(button) };
        frame.style().refine(&style);
        frame
    }
}
