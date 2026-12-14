//! [`Picker`]: a button with what is chosen, opening a list to choose from:
//! one value, or several with "All" and "Only" (a dashboard's variables, the
//! clusters a view covers). Long lists can be filtered; the list says when
//! its options are still loading or could not be had.

use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::popover::Popover;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, StyledExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::icons::Lucide;

/// An option: its value, the text shown (the value unless given) and a
/// quieter hint after it ("not connected").
#[derive(Clone, Debug, PartialEq)]
pub struct PickOption {
    pub value: SharedString,
    pub label: Option<SharedString>,
    pub hint: Option<SharedString>,
}

impl PickOption {
    pub fn new(value: impl Into<SharedString>) -> Self {
        Self { value: value.into(), label: None, hint: None }
    }

    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn hint(mut self, hint: impl Into<SharedString>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    fn text(&self) -> SharedString {
        self.label.clone().unwrap_or_else(|| self.value.clone())
    }
}

/// What is chosen: every option, or these values.
#[derive(Clone, Debug, PartialEq)]
pub enum Picked {
    All,
    Values(Vec<SharedString>),
}

type OnValue = Rc<dyn Fn(&SharedString, &mut Window, &mut App)>;
type OnAll = Rc<dyn Fn(&mut Window, &mut App)>;

/// More options than this, and the list can be filtered.
const FILTER_FROM: usize = 8;

/// A button showing `label` and `summary` that opens the options:
///
/// ```
/// use orba::kit::*;
/// use orba::ui::picker::{PickOption, Picked, Picker};
///
/// fn namespaces() -> Picker {
///     Picker::new("ns", "Namespace", "2 selected")
///         .options(vec![PickOption::new("shop"), PickOption::new("auth"), PickOption::new("ops")])
///         .picked(Picked::Values(vec!["shop".into(), "auth".into()]))
///         .multiple(true)
///         .allow_all(true)
///         .on_toggle(|value, _, _| println!("toggle {value}"))
///         .on_only(|value, _, _| println!("only {value}"))
///         .on_all(|_, _| println!("all"))
/// }
/// ```
///
/// With one value at a time, choosing an option closes the list and calls
/// [`Picker::on_choose`]. A test opens it with `window.click("<id>", cx)`
/// and picks with `"<id>-option-<index>"`, `"<id>-only-<index>"` and
/// `"<id>-all"`.
#[derive(IntoElement)]
pub struct Picker {
    id: SharedString,
    label: SharedString,
    summary: SharedString,
    options: Vec<PickOption>,
    picked: Picked,
    multiple: bool,
    allow_all: bool,
    error: Option<SharedString>,
    loading: bool,
    on_toggle: Option<OnValue>,
    on_only: Option<OnValue>,
    on_all: Option<OnAll>,
    on_choose: Option<OnValue>,
}

impl Picker {
    pub fn new(id: impl Into<SharedString>, label: impl Into<SharedString>, summary: impl Into<SharedString>) -> Self {
        Self { id: id.into(), label: label.into(), summary: summary.into(), options: Vec::new(), picked: Picked::Values(Vec::new()), multiple: false, allow_all: false, error: None, loading: false, on_toggle: None, on_only: None, on_all: None, on_choose: None }
    }

    pub fn options(mut self, options: Vec<PickOption>) -> Self {
        self.options = options;
        self
    }

    pub fn picked(mut self, picked: Picked) -> Self {
        self.picked = picked;
        self
    }

    /// Several values at once, each with a checkbox and an "Only".
    pub fn multiple(mut self, multiple: bool) -> Self {
        self.multiple = multiple;
        self
    }

    /// An "All" at the top of a [multiple](Self::multiple) list.
    pub fn allow_all(mut self, allow: bool) -> Self {
        self.allow_all = allow;
        self
    }

    /// Why the options could not be had; the button says so too.
    pub fn error(mut self, error: Option<SharedString>) -> Self {
        self.error = error;
        self
    }

    pub fn loading(mut self, loading: bool) -> Self {
        self.loading = loading;
        self
    }

    pub fn on_toggle(mut self, f: impl Fn(&SharedString, &mut Window, &mut App) + 'static) -> Self {
        self.on_toggle = Some(Rc::new(f));
        self
    }

    pub fn on_only(mut self, f: impl Fn(&SharedString, &mut Window, &mut App) + 'static) -> Self {
        self.on_only = Some(Rc::new(f));
        self
    }

    pub fn on_all(mut self, f: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_all = Some(Rc::new(f));
        self
    }

    pub fn on_choose(mut self, f: impl Fn(&SharedString, &mut Window, &mut App) + 'static) -> Self {
        self.on_choose = Some(Rc::new(f));
        self
    }
}

/// The options whose text holds `filter` (any case).
pub(crate) fn filtered<'a>(options: &'a [PickOption], filter: &str) -> Vec<(usize, &'a PickOption)> {
    let f = filter.trim().to_lowercase();
    options.iter().enumerate().filter(|(_, o)| f.is_empty() || o.text().to_lowercase().contains(&f)).collect()
}

impl RenderOnce for Picker {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let filter = window.use_keyed_state(SharedString::from(format!("{}-filter", self.id)), cx, |window, cx| InputState::new(window, cx).placeholder(crate::locale::t("orba.picker.filter")));
        let theme = cx.theme();
        let (muted, danger) = (theme.muted_foreground, theme.danger);
        let shown_value = if self.error.is_some() { crate::locale::t("orba.picker.cannot_list") } else { self.summary.clone() };
        let trigger = Button::new(self.id.clone())
            .ghost()
            .small()
            .child(div().text_xs().text_color(muted).child(self.label.clone()))
            .child(div().max_w(px(220.)).truncate().when(self.error.is_some(), |d| d.text_color(danger)).child(shown_value))
            .icon(Lucide::ChevronDown)
            .tooltip(self.error.clone().unwrap_or_else(|| format!("{}: {}", self.label, self.summary).into()));
        let Self { id, options, picked, multiple, allow_all, error, loading, on_toggle, on_only, on_all, on_choose, .. } = self;
        let options = Rc::new(options);
        Popover::new(SharedString::from(format!("{id}-popover")))
            .trigger(trigger)
            .content(move |_, _, cx| {
                let popover = cx.entity();
                let theme = cx.theme();
                let (muted, danger, hover) = (theme.muted_foreground, theme.danger, theme.accent);
                let query = filter.read(cx).value().to_string();
                let body = div().v_flex().min_w(px(200.)).max_w(px(360.)).text_sm().gap_0p5();
                let body = body.when(options.len() > FILTER_FROM, |d| d.child(Input::new(&filter).small().cleanable(true)));
                if loading {
                    return body.child(div().p_2().text_color(muted).child(crate::locale::t("orba.picker.loading"))).into_any_element();
                }
                if let Some(error) = &error {
                    return body.child(div().p_2().text_color(danger).child(error.clone())).into_any_element();
                }
                let is_all = picked == Picked::All;
                let ticked = |v: &SharedString| is_all || matches!(&picked, Picked::Values(values) if values.contains(v));
                let mut list = div().id(SharedString::from(format!("{id}-list"))).v_flex().max_h(px(320.)).overflow_y_scroll();
                if multiple && allow_all {
                    let on_all = on_all.clone();
                    list = list.child(
                        div()
                            .id(SharedString::from(format!("{id}-all")))
                            .test_support()
                            .h_flex()
                            .gap_2()
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .cursor_pointer()
                            .hover(|d| d.bg(hover))
                            .on_click(move |_, window, cx| {
                                if let Some(f) = &on_all {
                                    f(window, cx);
                                }
                            })
                            .child(Checkbox::new(SharedString::from(format!("{id}-all-check"))).checked(is_all))
                            .child(crate::locale::t("orba.picker.all")),
                    );
                }
                let matches = filtered(&options, &query);
                if matches.is_empty() {
                    list = list.child(div().p_2().text_color(muted).child(crate::locale::t("orba.picker.none")));
                }
                for (index, option) in matches {
                    let value = option.value.clone();
                    let row = div().id(SharedString::from(format!("{id}-option-{index}"))).test_support().group(SharedString::from(format!("{id}-row-{index}"))).h_flex().gap_2().px_2().py_1().rounded_md().cursor_pointer().hover(|d| d.bg(hover));
                    let text = div().flex_1().min_w_0().truncate().child(option.text());
                    let hint = option.hint.clone().map(|h| div().flex_none().text_xs().text_color(muted).child(h));
                    let row = if multiple {
                        let (toggle, only) = (on_toggle.clone(), on_only.clone());
                        let only_value = value.clone();
                        row.on_click(move |_, window, cx| {
                            if let Some(f) = &toggle {
                                f(&value, window, cx);
                            }
                        })
                        .child(Checkbox::new(SharedString::from(format!("{id}-check-{index}"))).checked(ticked(&option.value)))
                        .child(text)
                        .children(hint)
                        .child(
                            div()
                                .id(SharedString::from(format!("{id}-only-{index}")))
                                .test_support()
                                .flex_none()
                                .invisible()
                                .group_hover(SharedString::from(format!("{id}-row-{index}")), |d| d.visible())
                                .text_xs()
                                .text_color(muted)
                                .hover(|d| d.text_color(theme.foreground))
                                .child(crate::locale::t("orba.picker.only"))
                                .on_click(move |_, window, cx| {
                                    cx.stop_propagation();
                                    if let Some(f) = &only {
                                        f(&only_value, window, cx);
                                    }
                                }),
                        )
                    } else {
                        let (choose, popover) = (on_choose.clone(), popover.clone());
                        row.on_click(move |_, window, cx| {
                            popover.update(cx, |p, cx| p.dismiss(window, cx));
                            if let Some(f) = &choose {
                                f(&value, window, cx);
                            }
                        })
                        .child(div().flex_none().w(px(16.)).when(ticked(&option.value), |d| d.child(crate::icons::Icon::new(Lucide::Check).small())))
                        .child(text)
                        .children(hint)
                    };
                    list = list.child(row);
                }
                body.child(list).into_any_element()
            })
    }
}

#[cfg(test)]
mod tests {
    use super::{PickOption, filtered};

    #[test]
    fn a_filter_keeps_the_options_whose_text_holds_it() {
        let options = vec![PickOption::new("prod-eu"), PickOption::new("dev").label("Development"), PickOption::new("prod-us")];
        let kept: Vec<usize> = filtered(&options, " PROD").into_iter().map(|(i, _)| i).collect();
        assert_eq!(kept, [0, 2]);
        assert_eq!(filtered(&options, "velop").len(), 1);
        assert_eq!(filtered(&options, "").len(), 3);
    }
}
