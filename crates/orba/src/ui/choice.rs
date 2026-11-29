//! Choosing one of a few things, with the control bound to a value.

use gpui_kit::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonGroup};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{Selectable as _, Sizable as _};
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
    ButtonGroup::new(id.clone()).outline().small().children(buttons).on_click(move |clicked: &Vec<usize>, window, cx| {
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
) -> AnyElement
where
    T: PartialEq + 'static,
    L: Into<SharedString>,
{
    let id: SharedString = id.into();
    let options: Rc<Vec<(T, SharedString)>> = Rc::new(options.into_iter().map(|(value, label)| (value, label.into())).collect());
    let selected = options.iter().position(|(value, _)| value == current);
    let label = selected.map(|index| options[index].1.clone()).unwrap_or_default();
    let on_change = Rc::new(on_change);
    Button::new(id.clone()).outline().small().label(label).dropdown_caret(true).dropdown_menu(move |mut menu, _, _| {
        for index in 0..options.len() {
            let (options, on_change) = (options.clone(), on_change.clone());
            let (label, id) = (options[index].1.clone(), id.clone());
            // Each option's id is the control's id with the option's place
            // in the list, so a test can click `("zone", 2)` once the
            // list is open.
            let item = PopupMenuItem::element(move |_, _| div().id(ElementId::NamedInteger(id.clone(), index as u64)).test_support().aria_label(label.clone()).child(label.clone()));
            menu = menu.item(item.checked(Some(index) == selected).on_click(move |_, window, cx| {
                on_change(&options[index].0, window, cx);
            }));
        }
        menu
    })
    .into_any_element()
}
