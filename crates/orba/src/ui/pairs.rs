use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, StyledExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde::{Deserialize, Serialize};

use super::layout::space;
use crate::icons::Lucide;
use crate::locale::t;

/// One row of a [`Pairs`] editor.
///
/// Build one with [`Pair::new`] and the builders: it is to become
/// `#[non_exhaustive]` once apps no longer build it field by field.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pair {
    pub key: String,
    pub value: String,
    /// Whether the row counts. A row switched off is kept but dimmed.
    #[serde(default = "yes")]
    pub enabled: bool,
    /// Whether the value is hidden on screen.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub secret: bool,
}

fn yes() -> bool {
    true
}

impl Pair {
    pub fn new(key: impl Into<String>, value: impl Into<String>) -> Self {
        Self { key: key.into(), value: value.into(), enabled: true, secret: false }
    }

    /// Whether the row counts; a row switched off is kept but dimmed.
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// Whether the value is hidden on screen.
    pub fn secret(mut self, secret: bool) -> Self {
        self.secret = secret;
        self
    }
}

/// Emitted by [`Pairs`] when the user changes anything.
pub struct PairsChanged;

struct Row {
    enabled: bool,
    secret: bool,
    key: Entity<InputState>,
    value: Entity<InputState>,
    _subscriptions: [Subscription; 2],
}

/// A table of keys and values the user edits: headers, variables, tags,
/// metadata. Each row can be switched off without being removed, there
/// is always one empty row at the end, and typing in it adds another.
///
/// ```
/// use orba::kit::*;
/// use orba::ui::{Pair, Pairs, PairsChanged};
///
/// struct Variables {
///     pairs: Entity<Pairs>,
///     saved: Vec<Pair>,
/// }
///
/// impl Variables {
///     fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
///         let pairs = cx.new(|cx| Pairs::new(&[Pair::new("region", "eu")], window, cx).secrets());
///         cx.subscribe(&pairs, |this: &mut Self, pairs, _: &PairsChanged, cx| {
///             this.saved = pairs.read(cx).values(cx);
///         })
///         .detach();
///         Self { pairs, saved: Vec::new() }
///     }
/// }
///
/// impl Render for Variables {
///     fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
///         self.pairs.clone()
///     }
/// }
/// ```
pub struct Pairs {
    rows: Vec<Row>,
    key_placeholder: SharedString,
    value_placeholder: SharedString,
    secrets: bool,
    mono: bool,
}

impl EventEmitter<PairsChanged> for Pairs {}

impl Pairs {
    pub fn new(values: &[Pair], window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut pairs = Self { rows: Vec::new(), key_placeholder: t("orba.pairs.key"), value_placeholder: t("orba.pairs.value"), secrets: false, mono: false };
        pairs.fill(values, window, cx);
        pairs
    }

    /// The words shown in an empty key and an empty value, in place of
    /// "Key" and "Value": "Header" and "Value", say.
    pub fn placeholders(mut self, key: impl Into<SharedString>, value: impl Into<SharedString>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        self.key_placeholder = key.into();
        self.value_placeholder = value.into();
        let values = self.values(cx);
        self.rows.clear();
        self.fill(&values, window, cx);
        self
    }

    /// Lets a row be marked secret, which hides its value on screen.
    pub fn secrets(mut self) -> Self {
        self.secrets = true;
        self
    }

    /// Sets keys and values in the monospace font, for code-like data.
    pub fn mono(mut self) -> Self {
        self.mono = true;
        self
    }

    /// The rows the user has filled in, without the empty one at the end.
    pub fn values(&self, cx: &App) -> Vec<Pair> {
        self.rows
            .iter()
            .map(|row| Pair { key: row.key.read(cx).value().to_string(), value: row.value.read(cx).value().to_string(), enabled: row.enabled, secret: row.secret })
            .filter(|pair| !(pair.key.is_empty() && pair.value.is_empty()))
            .collect()
    }

    /// Replaces every row, without saying anything changed. Rows whose
    /// text is as it was keep their text boxes, so the caret is not lost
    /// when the view rewrites the table while the user types in it.
    pub fn set_values(&mut self, values: &[Pair], window: &mut Window, cx: &mut Context<Self>) {
        // Compared with the rows that hold something, as `values` gives
        // them: a row the user has just emptied is theirs to keep typing in.
        let filled: Vec<&Row> = self.rows.iter().filter(|row| !Self::is_blank(row, cx)).collect();
        let same = filled.len() == values.len()
            && filled.iter().zip(values).all(|(row, pair)| row.key.read(cx).value() == pair.key.as_str() && row.value.read(cx).value() == pair.value.as_str() && row.secret == pair.secret);
        if same {
            let mut values = values.iter();
            for row in self.rows.iter_mut() {
                if !(row.key.read(cx).value().is_empty() && row.value.read(cx).value().is_empty())
                    && let Some(pair) = values.next()
                {
                    row.enabled = pair.enabled;
                }
            }
        } else {
            self.rows.clear();
            self.fill(values, window, cx);
        }
        cx.notify();
    }

    fn is_blank(row: &Row, cx: &App) -> bool {
        row.key.read(cx).value().is_empty() && row.value.read(cx).value().is_empty()
    }

    fn fill(&mut self, values: &[Pair], window: &mut Window, cx: &mut Context<Self>) {
        for pair in values {
            self.push_row(pair.clone(), window, cx);
        }
        self.push_row(Pair::new("", ""), window, cx);
    }

    fn push_row(&mut self, pair: Pair, window: &mut Window, cx: &mut Context<Self>) {
        let (key_placeholder, value_placeholder) = (self.key_placeholder.clone(), self.value_placeholder.clone());
        let key = cx.new(|cx| InputState::new(window, cx).placeholder(key_placeholder).default_value(pair.key.clone()));
        let value = cx.new(|cx| InputState::new(window, cx).placeholder(value_placeholder).masked(pair.secret).default_value(pair.value.clone()));
        let on_change = |this: &mut Self, input: &Entity<InputState>, event: &InputEvent, window: &mut Window, cx: &mut Context<Self>| {
            if !matches!(event, InputEvent::Change) {
                return;
            }
            // Typing in the last row makes a new empty one below it.
            let id = input.entity_id();
            let is_last = this.rows.last().is_some_and(|row| row.key.entity_id() == id || row.value.entity_id() == id);
            if is_last && !input.read(cx).value().is_empty() {
                this.push_row(Pair::new("", ""), window, cx);
            }
            // A row emptied just above the empty last one: one empty row
            // at the end is enough.
            while this.rows.len() >= 2 && this.rows[this.rows.len() - 2..].iter().all(|row| Self::is_blank(row, cx)) {
                this.rows.pop();
            }
            cx.emit(PairsChanged);
            cx.notify();
        };
        let subscriptions = [cx.subscribe_in(&key, window, on_change), cx.subscribe_in(&value, window, on_change)];
        self.rows.push(Row { enabled: pair.enabled, secret: pair.secret, key, value, _subscriptions: subscriptions });
    }

    fn remove(&mut self, index: usize, cx: &mut Context<Self>) {
        if index + 1 < self.rows.len() {
            self.rows.remove(index);
            cx.emit(PairsChanged);
            cx.notify();
        }
    }

    fn toggle(&mut self, index: usize, enabled: bool, cx: &mut Context<Self>) {
        if let Some(row) = self.rows.get_mut(index) {
            row.enabled = enabled;
            cx.emit(PairsChanged);
            cx.notify();
        }
    }

    fn toggle_secret(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(row) = self.rows.get_mut(index) {
            row.secret = !row.secret;
            let secret = row.secret;
            row.value.update(cx, |input, cx| input.set_masked(secret, window, cx));
            cx.emit(PairsChanged);
            cx.notify();
        }
    }
}

impl Render for Pairs {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mono = self.mono.then(|| cx.theme().mono_font_family.clone());
        let last = self.rows.len().saturating_sub(1);
        let secrets = self.secrets;
        // Each part of a row has an id made of its name and the row's
        // place: `("orba-pairs-key", 0)`, `-value`, `-on`, `-secret`, `-remove`.
        div().v_flex().w_full().gap(space::XS).children(self.rows.iter().enumerate().map(|(index, row)| {
            let is_last = index == last;
            let boxed = |input: &Entity<InputState>, id: &'static str| div().when_some(mono.clone(), |this, mono| this.font_family(mono)).child(Input::new(input).small().id((id, index)));
            div()
                .h_flex()
                .flex_none()
                .gap(space::SM)
                .items_center()
                .child(div().w(rems(1.25)).flex_none().when(!is_last, |this| {
                    this.child(Checkbox::new(("orba-pairs-on", index)).checked(row.enabled).on_click(cx.listener(move |this, checked: &bool, _, cx| this.toggle(index, *checked, cx))))
                }))
                .child(boxed(&row.key, "orba-pairs-key").w(relative(0.36)).flex_none())
                .child(boxed(&row.value, "orba-pairs-value").flex_1().min_w_0())
                .when(secrets, |this| {
                    this.child(div().w(rems(1.5)).flex_none().when(!is_last, |this| this.child(
                        Button::new(("orba-pairs-secret", index))
                            .ghost()
                            .xsmall()
                            .icon(if row.secret { Lucide::Lock } else { Lucide::LockOpen })
                            .tooltip(t(if row.secret { "orba.pairs.secret" } else { "orba.pairs.mark_secret" }))
                            .on_click(cx.listener(move |this, _, window, cx| this.toggle_secret(index, window, cx))),
                    )))
                })
                .child(div().w(rems(1.5)).flex_none().when(!is_last, |this| {
                    this.child(Button::new(("orba-pairs-remove", index)).ghost().xsmall().icon(Lucide::X).tooltip(t("orba.pairs.remove")).on_click(cx.listener(move |this, _, _, cx| this.remove(index, cx))))
                }))
                .when(!row.enabled && !is_last, |this| this.opacity(0.5))
        }))
    }
}
