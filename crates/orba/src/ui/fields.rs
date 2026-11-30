use std::collections::HashMap;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::*;

/// One text box of a [`Fields`] set: its name and how it starts out.
pub struct Entry {
    name: &'static str,
    placeholder: Option<SharedString>,
    value: String,
    secret: bool,
}

impl Entry {
    /// A text box, known by `name` in the set.
    pub fn text(name: &'static str) -> Self {
        Self { name, placeholder: None, value: String::new(), secret: false }
    }

    /// A text box whose content is hidden: a password, a key.
    pub fn secret(name: &'static str) -> Self {
        Self { secret: true, ..Self::text(name) }
    }

    /// An example of what goes in the box, shown while it is empty.
    pub fn placeholder(mut self, placeholder: impl Into<SharedString>) -> Self {
        self.placeholder = Some(placeholder.into());
        self
    }

    /// What the box holds at first.
    pub fn value(mut self, value: impl Into<String>) -> Self {
        self.value = value.into();
        self
    }
}

/// What a [`Fields`] set tells the view that owns it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FieldsEvent {
    /// The user changed the box of this name.
    Changed(&'static str),
    /// The user pressed Enter in the box of this name.
    Submitted(&'static str),
}

/// The text boxes of a form, kept together: made in one go, read and
/// filled by name, and one place to hear that any of them changed or
/// that Enter was pressed. Without it, a form of nine boxes is nine
/// fields on the view, nine subscriptions, and code to copy each value
/// in and out.
///
/// ```
/// use orba::kit::*;
/// use orba::ui::form::{field, v_form};
/// use orba::ui::input::Input;
/// use orba::ui::{Entry, Fields, FieldsEvent};
///
/// struct Connection {
///     fields: Entity<Fields>,
///     saved: Option<(String, String)>,
/// }
///
/// impl Connection {
///     fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
///         let fields = Fields::new(window, cx, [Entry::text("host").placeholder("db.example.com"), Entry::text("port").value("5432"), Entry::secret("password")]);
///         // Enter in any box saves.
///         cx.subscribe(&fields, |this: &mut Self, fields, event: &FieldsEvent, cx| {
///             if matches!(event, FieldsEvent::Submitted(_)) {
///                 let fields = fields.read(cx);
///                 this.saved = Some((fields.get("host", cx), fields.get("port", cx)));
///             }
///         })
///         .detach();
///         Self { fields, saved: None }
///     }
/// }
///
/// impl Render for Connection {
///     fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
///         let fields = self.fields.read(cx);
///         v_form()
///             .child(field().label("Host").child(Input::new(fields.input("host"))))
///             .child(field().label("Port").child(Input::new(fields.input("port"))))
///             .child(field().label("Password").child(Input::new(fields.input("password"))))
///     }
/// }
/// ```
pub struct Fields {
    inputs: Vec<(&'static str, Entity<InputState>)>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<FieldsEvent> for Fields {}

impl Fields {
    /// Makes the boxes. The view that makes the set is redrawn when any
    /// box changes, so errors under a field clear as it is put right.
    pub fn new<V: 'static>(window: &mut Window, cx: &mut Context<V>, entries: impl IntoIterator<Item = Entry>) -> Entity<Self> {
        let entries: Vec<Entry> = entries.into_iter().collect();
        let fields = cx.new(|cx| {
            let mut inputs = Vec::new();
            let mut subscriptions = Vec::new();
            for entry in entries {
                let Entry { name, placeholder, value, secret } = entry;
                let input = cx.new(|cx| {
                    let state = InputState::new(window, cx).masked(secret).default_value(value);
                    match placeholder {
                        Some(placeholder) => state.placeholder(placeholder),
                        None => state,
                    }
                });
                subscriptions.push(cx.subscribe(&input, move |_: &mut Fields, _, event: &InputEvent, cx| match event {
                    InputEvent::Change => {
                        cx.emit(FieldsEvent::Changed(name));
                        cx.notify();
                    }
                    InputEvent::PressEnter { .. } => cx.emit(FieldsEvent::Submitted(name)),
                    _ => {}
                }));
                inputs.push((name, input));
            }
            Self { inputs, _subscriptions: subscriptions }
        });
        cx.observe(&fields, |_, _, cx| cx.notify()).detach();
        fields
    }

    /// The box of this name, to draw with `Input::new(..)`.
    ///
    /// Panics if the set has no box of that name: the names are written
    /// in the code that made the set, so a wrong one is a typing mistake.
    pub fn input(&self, name: &str) -> &Entity<InputState> {
        self.inputs.iter().find(|(known, _)| *known == name).map(|(_, input)| input).unwrap_or_else(|| panic!("there is no field called `{name}`"))
    }

    /// What the box of this name holds, without spaces at its ends.
    pub fn get(&self, name: &str, cx: &App) -> String {
        self.raw(name, cx).trim().to_string()
    }

    /// What the box of this name holds, exactly as typed. For a secret
    /// box this is the real text, not the dots on screen.
    pub fn raw(&self, name: &str, cx: &App) -> String {
        self.input(name).read(cx).unmask_value().to_string()
    }

    /// Whether the box of this name is empty or holds only spaces.
    pub fn is_blank(&self, name: &str, cx: &App) -> bool {
        self.get(name, cx).is_empty()
    }

    /// Every box's text by name, trimmed.
    pub fn values(&self, cx: &App) -> HashMap<&'static str, String> {
        self.inputs.iter().map(|(name, _)| (*name, self.get(name, cx))).collect()
    }

    /// Puts text in the box of this name.
    pub fn set(&mut self, name: &str, value: impl Into<SharedString>, window: &mut Window, cx: &mut Context<Self>) {
        let value = value.into();
        self.input(name).clone().update(cx, |input, cx| input.set_value(value, window, cx));
    }

    /// Fills several boxes:
    /// `fields.update(cx, |fields, cx| fields.fill([("host", "localhost"), ("port", "5432")], window, cx))`.
    pub fn fill<S: Into<SharedString>>(&mut self, values: impl IntoIterator<Item = (&'static str, S)>, window: &mut Window, cx: &mut Context<Self>) {
        for (name, value) in values {
            self.set(name, value, window, cx);
        }
    }

    /// Empties every box.
    pub fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for (_, input) in self.inputs.clone() {
            input.update(cx, |input, cx| input.set_value("", window, cx));
        }
    }
}
