//! `Send`-able input events forwarded from the UI thread to a session.

pub use libghostty_vt::key::{Action as KeyAction, Key, Mods};
pub use libghostty_vt::mouse::{Action as MouseAction, Button as MouseButton};

#[derive(Clone, Debug)]
pub struct KeyInput {
    pub key: Key,
    pub action: KeyAction,
    pub mods: Mods,
    /// Modifiers already applied by the platform to produce `text`.
    pub consumed_mods: Mods,
    /// Character the key produces with no modifiers (US layout); `'\0'` if none.
    pub unshifted: char,
    pub text: Option<String>,
    pub composing: bool,
}

impl KeyInput {
    pub fn press(key: Key, mods: Mods, text: Option<String>) -> Self {
        Self {
            key,
            action: KeyAction::Press,
            mods,
            consumed_mods: Mods::empty(),
            unshifted: '\0',
            text,
            composing: false,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct MouseInput {
    pub action: MouseAction,
    pub button: Option<MouseButton>,
    /// Position in physical pixels relative to the pane's content origin.
    pub x: f32,
    pub y: f32,
    pub mods: Mods,
    pub any_pressed: bool,
}
