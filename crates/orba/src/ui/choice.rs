//! Choosing one of a few things, with the control bound to a value.

use gpui_kit::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonGroup};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{Selectable as _, Sizable, Size};
use gpui_kit::*;
use std::rc::Rc;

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
pub fn segmented<T, L>(
    id: impl Into<SharedString>,
    options: impl IntoIterator<Item = (T, L)>,
    current: &T,
    on_change: impl Fn(&T, &mut Window, &mut App) + 'static,
) -> ButtonGroup
where
    T: PartialEq + 'static,
    L: Into<SharedString>,
{
    let id: SharedString = id.into();
    let (values, labels): (Vec<T>, Vec<SharedString>) = options.into_iter().map(|(value, label)| (value, label.into())).unzip();
    let selected = values.iter().position(|value| value == current);
    // Each option's id is the control's id with the option's place in the
    // list, so a test can click `("unit", 1)`.
    let buttons = labels.into_iter().enumerate().map(|(index, label)| Button::new(ElementId::NamedInteger(id.clone(), index as u64)).label(label).selected(Some(index) == selected));
    ButtonGroup::new(id.clone()).outline().children(buttons).on_click(move |clicked: &Vec<usize>, window, cx| {
        if let Some(value) = clicked.first().and_then(|index| values.get(*index)) {
            on_change(value, window, cx);
        }
    })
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
pub fn select<T, L>(
    id: impl Into<SharedString>,
    options: impl IntoIterator<Item = (T, L)>,
    current: &T,
    on_change: impl Fn(&T, &mut Window, &mut App) + 'static,
) -> Select
where
    T: PartialEq + 'static,
    L: Into<SharedString>,
{
    let options: Vec<(T, SharedString)> = options.into_iter().map(|(value, label)| (value, label.into())).collect();
    let selected = options.iter().position(|(value, _)| value == current);
    let (values, labels): (Vec<T>, Vec<SharedString>) = options.into_iter().unzip();
    let values = Rc::new(values);
    Select {
        id: id.into(),
        labels: Rc::new(labels),
        selected,
        placeholder: None,
        size: Size::default(),
        fill: false,
        style: StyleRefinement::default(),
        on_change: Rc::new(move |index, window, cx| {
            if let Some(value) = values.get(index) {
                on_change(value, window, cx);
            }
        }),
    }
}

/// The dropdown [`select`] makes. It is as wide as its text unless told
/// otherwise, and can be made smaller for a toolbar:
/// `select(..).small()`, `select(..).fill()`, `select(..).placeholder("Choose…")`.
#[derive(IntoElement)]
pub struct Select {
    id: SharedString,
    labels: Rc<Vec<SharedString>>,
    selected: Option<usize>,
    placeholder: Option<SharedString>,
    size: Size,
    fill: bool,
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

impl RenderOnce for Select {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let Self { id, labels, selected, placeholder, size, fill, style, on_change } = self;
        let label = selected.map(|index| labels[index].clone()).or(placeholder).unwrap_or_default();
        let base = Button::new(id.clone()).outline().with_size(size).label(label).dropdown_caret(true);
        let base = if fill { base.w_full() } else { base };
        let button = base.dropdown_menu(move |mut menu, _, _| {
            for index in 0..labels.len() {
                let (label, id, on_change) = (labels[index].clone(), id.clone(), on_change.clone());
                // Each option's id is the control's id with the option's place
                // in the list, so a test can click `("zone", 2)` once the
                // list is open.
                let item = PopupMenuItem::element(move |_, _| div().id(ElementId::NamedInteger(id.clone(), index as u64)).test_support().aria_label(label.clone()).child(label.clone()));
                menu = menu.item(item.checked(Some(index) == selected).on_click(move |_, window, cx| on_change(index, window, cx)));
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
