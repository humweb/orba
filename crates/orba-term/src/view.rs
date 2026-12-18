//! [`TerminalView`]: a session drawn with GPUI, taking the keyboard, the
//! mouse and the clipboard. It sizes the terminal to the space it is given
//! and takes its colours and font from the theme.

use std::cell::Cell as StdCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::*;

use crate::frame::{CellFlags, CursorShape, Frame, Rgb};
use crate::input::{Key, KeyAction, KeyInput, Mods, MouseAction, MouseButton as TermButton, MouseInput};
use crate::session::{Notify, Remote, Session, SessionConfig, SessionEvent};
use crate::vt::{Geometry, TermColors};

/// The key context a terminal sets: bind keys in it to act on the terminal
/// that has the focus.
pub const CONTEXT: &str = "OrbaTerminal";

actions!(orba_terminal, [Copy, Paste, SelectAll, Clear, SendTab, SendBackTab]);

/// Binds the terminal's own shortcuts. Call once at start.
pub fn init(cx: &mut App) {
    // Tab is the shell's (completion), not the window's (moving the focus on).
    cx.bind_keys([KeyBinding::new("tab", SendTab, Some(CONTEXT)), KeyBinding::new("shift-tab", SendBackTab, Some(CONTEXT))]);
    #[cfg(target_os = "macos")]
    cx.bind_keys([
        KeyBinding::new("cmd-c", Copy, Some(CONTEXT)),
        KeyBinding::new("cmd-v", Paste, Some(CONTEXT)),
        KeyBinding::new("cmd-a", SelectAll, Some(CONTEXT)),
        KeyBinding::new("cmd-k", Clear, Some(CONTEXT)),
    ]);
    // Ctrl-C belongs to the program in the terminal; the clipboard takes Shift too.
    #[cfg(not(target_os = "macos"))]
    cx.bind_keys([
        KeyBinding::new("ctrl-shift-c", Copy, Some(CONTEXT)),
        KeyBinding::new("ctrl-shift-v", Paste, Some(CONTEXT)),
        KeyBinding::new("ctrl-shift-a", SelectAll, Some(CONTEXT)),
        KeyBinding::new("ctrl-shift-k", Clear, Some(CONTEXT)),
    ]);
}

/// How every terminal looks and behaves, beyond the theme: set with
/// [`set_options`] (an app's settings, say); terminals follow at once.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Options {
    /// The font, instead of the theme's monospace font.
    pub font_family: Option<SharedString>,
    /// The font size, instead of the theme's monospace size.
    pub font_size: Option<Pixels>,
    /// Copies the selection to the clipboard as soon as it is made.
    pub copy_on_select: bool,
}

impl Global for Options {}

/// Sets how every terminal looks and behaves, and redraws the open ones.
pub fn set_options(options: Options, cx: &mut App) {
    if cx.try_global::<Options>() != Some(&options) {
        cx.set_global(options);
        cx.refresh_windows();
    }
}

/// The terminals' options (the defaults until [`set_options`] is called).
pub fn options(cx: &App) -> Options {
    cx.try_global::<Options>().cloned().unwrap_or_default()
}

/// What a terminal says when its session has ended, in the app's language: see [`set_labels`]
/// (Orba sets it at start, from its translations). English until then.
#[derive(Clone, Debug, PartialEq)]
pub struct Labels {
    /// `Session ended`.
    pub ended: SharedString,
    /// `exit code {code}`: `{code}` is replaced by the number.
    pub exit_code: SharedString,
    /// The button that starts it again.
    pub restart: SharedString,
    /// `Press Enter to restart`.
    pub restart_hint: SharedString,
}

impl Default for Labels {
    fn default() -> Self {
        Self { ended: "Session ended".into(), exit_code: "exit code {code}".into(), restart: "Restart".into(), restart_hint: "Press Enter to restart".into() }
    }
}

struct LabelSource(fn() -> Labels);

impl Global for LabelSource {}

/// Where the terminals' words come from: called each time they are drawn, so a change of language
/// shows at once.
pub fn set_labels(labels: fn() -> Labels, cx: &mut App) {
    cx.set_global(LabelSource(labels));
}

fn labels(cx: &App) -> Labels {
    cx.try_global::<LabelSource>().map_or_else(Labels::default, |source| (source.0)())
}

/// What a terminal tells the view it is in.
#[derive(Clone, Debug, PartialEq)]
pub enum TerminalEvent {
    /// The program set the window title.
    TitleChanged(String),
    Bell,
    /// The program ended (its exit code, if known), or the stream closed.
    Exited(Option<u32>),
    /// The session has ended and the user asked to start it again (the Restart button, or Enter),
    /// in a terminal [`TerminalView::set_restartable`]. The app starts it again its own way.
    RestartRequested,
}

/// Sizes worked out from the font, kept between frames.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Metrics {
    cell: Size<Pixels>,
    font_size: Pixels,
    scale: f32,
}

/// What drawing found out that the mouse handlers need.
#[derive(Default)]
struct Layout {
    origin: StdCell<Point<Pixels>>,
    size: StdCell<Size<Pixels>>,
    metrics: StdCell<Option<Metrics>>,
    /// The size last given to the session, as columns and rows.
    grid: StdCell<(u16, u16)>,
}

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

pub struct TerminalView {
    session: Option<Arc<Session>>,
    focus: FocusHandle,
    layout: Rc<Layout>,
    colors: Option<TermColors>,
    title: Option<String>,
    exited: Option<Option<u32>>,
    /// Scrolling by trackpad arrives in pixels; whole lines are taken from it.
    scroll_rest: Pixels,
    pressed: bool,
    /// Where the pointer is while the left button is held (it may be outside the terminal).
    drag_at: Option<(Point<Pixels>, Modifiers)>,
    /// Scrolling on its own while a selection is dragged above or below the terminal.
    autoscrolling: bool,
    /// Text the input method is still composing (a CJK word, a dead key's
    /// accent), drawn at the cursor until it is committed.
    marked: Option<String>,
    /// Takes the focus the next time it is drawn ([`TerminalView::focus_when_shown`]).
    focus_pending: bool,
    /// Offers to start again once the session has ended.
    restartable: bool,
    _events: Option<Task<()>>,
}

impl EventEmitter<TerminalEvent> for TerminalView {}

impl Focusable for TerminalView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

type StartResult = Result<(), crate::session::anyhow_lite::Error>;

impl TerminalView {
    /// A terminal with nothing running in it yet: call [`Self::spawn`] or
    /// [`Self::attach`].
    pub fn new(_window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            session: None,
            focus: cx.focus_handle(),
            layout: Rc::new(Layout::default()),
            colors: None,
            title: None,
            exited: None,
            scroll_rest: px(0.),
            pressed: false,
            drag_at: None,
            autoscrolling: false,
            marked: None,
            focus_pending: false,
            restartable: false,
            _events: None,
        }
    }

    /// Takes the focus when next drawn: for a terminal just opened, which isn't in the window yet
    /// when it is made, so focusing it then would be lost.
    pub fn focus_when_shown(&mut self, cx: &mut Context<Self>) {
        self.focus_pending = true;
        cx.notify();
    }

    /// Once the session has ended, a bar at the foot says so and offers to start it again, as
    /// Enter does: the terminal then emits [`TerminalEvent::RestartRequested`].
    pub fn set_restartable(&mut self, restartable: bool, cx: &mut Context<Self>) {
        self.restartable = restartable;
        cx.notify();
    }

    fn request_restart(&mut self, cx: &mut Context<Self>) {
        if self.restartable && self.exited.is_some() {
            cx.emit(TerminalEvent::RestartRequested);
        }
    }

    /// Runs a program (the user's shell when `config.command` is `None`) on
    /// a local PTY. The size in `config` is a first guess; the terminal is
    /// sized to the view when it is drawn.
    pub fn spawn(&mut self, config: SessionConfig, cx: &mut Context<Self>) -> StartResult {
        let config = self.with_theme(config, cx);
        self.start(cx, move |id, notify| Session::spawn(id, config, notify))
    }

    /// Runs the terminal over a stream the app already has (a shell in a
    /// container, on another machine).
    pub fn attach(&mut self, remote: Remote, config: SessionConfig, cx: &mut Context<Self>) -> StartResult {
        let config = self.with_theme(config, cx);
        self.start(cx, move |id, notify| Session::attach(id, config, remote, notify))
    }

    fn with_theme(&mut self, mut config: SessionConfig, cx: &App) -> SessionConfig {
        let colors = theme_colors(cx);
        config.colors = Some(colors.clone());
        self.colors = Some(colors);
        config
    }

    fn start(&mut self, cx: &mut Context<Self>, start: impl FnOnce(u64, Notify) -> Result<Session, crate::session::anyhow_lite::Error>) -> StartResult {
        let (tx, mut rx) = futures::channel::mpsc::unbounded::<SessionEvent>();
        let notify: Notify = Arc::new(move |_, event| {
            let _ = tx.unbounded_send(event);
        });
        let session = start(NEXT_ID.fetch_add(1, Ordering::Relaxed), notify)?;
        self.session = Some(Arc::new(session));
        self.exited = None;
        self.layout.grid.set((0, 0));
        // The session's thread says when there is something new; the view
        // redraws on the UI thread.
        self._events = Some(cx.spawn(async move |this, cx| {
            use futures::StreamExt as _;
            while let Some(event) = rx.next().await {
                if this.update(cx, |this, cx| this.on_session_event(event, cx)).is_err() {
                    break;
                }
            }
        }));
        cx.notify();
        Ok(())
    }

    fn on_session_event(&mut self, event: SessionEvent, cx: &mut Context<Self>) {
        match event {
            SessionEvent::Wake | SessionEvent::Activity => cx.notify(),
            SessionEvent::TitleChanged(title) => {
                self.title = Some(title.clone());
                cx.emit(TerminalEvent::TitleChanged(title));
            }
            SessionEvent::Bell => cx.emit(TerminalEvent::Bell),
            SessionEvent::Exited(code) => {
                self.exited = Some(code);
                cx.emit(TerminalEvent::Exited(code));
                cx.notify();
            }
            SessionEvent::PwdChanged(_) | SessionEvent::Osc(_) => {}
        }
    }

    pub fn session(&self) -> Option<&Arc<Session>> {
        self.session.as_ref()
    }

    /// The title the program set, if it set one.
    pub fn title(&self) -> Option<&str> {
        self.title.as_deref()
    }

    /// The exit code once the program has ended (`Some(None)` when it
    /// ended without one).
    pub fn exited(&self) -> Option<Option<u32>> {
        self.exited
    }

    /// The text on screen, one line per row, trailing blanks trimmed.
    pub fn screen_text(&self) -> String {
        self.session.as_ref().map(|s| s.peek_frame().text()).unwrap_or_default()
    }

    /// The size the terminal has been given, in columns and rows.
    pub fn grid_size(&self) -> (u16, u16) {
        self.layout.grid.get()
    }

    /// Types text into the program as a paste (bracketed if it asked).
    pub fn paste_text(&self, text: &str) {
        if let Some(session) = &self.session {
            session.paste(text.to_owned());
        }
    }

    /// Writes bytes to the program as they are.
    pub fn write(&self, bytes: &[u8]) {
        if let Some(session) = &self.session {
            session.write_raw(bytes.to_vec());
        }
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = self.session.as_ref().and_then(|s| s.selection_text()).filter(|t| !t.is_empty()) {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn paste(&mut self, _: &Paste, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.paste_text(&text);
        }
    }

    fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(session) = &self.session {
            session.select_all();
            cx.notify();
        }
    }

    fn clear(&mut self, _: &Clear, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(session) = &self.session {
            session.clear();
            cx.notify();
        }
    }

    fn send_tab(&mut self, _: &SendTab, _: &mut Window, cx: &mut Context<Self>) {
        self.send_keystroke("tab", cx);
    }

    fn send_back_tab(&mut self, _: &SendBackTab, _: &mut Window, cx: &mut Context<Self>) {
        self.send_keystroke("shift-tab", cx);
    }

    fn send_keystroke(&mut self, keys: &'static str, cx: &mut Context<Self>) {
        if let (Some(session), Ok(keystroke)) = (&self.session, Keystroke::parse(keys))
            && let Some(input) = key_input(&keystroke, false)
        {
            session.send_key(input);
            cx.notify();
        }
    }

    fn key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        // Ended: Enter starts it again, where that is offered.
        if self.exited.is_some() && self.restartable && event.keystroke.key == "enter" && !event.keystroke.modifiers.modified() {
            self.request_restart(cx);
            cx.stop_propagation();
            return;
        }
        let Some(session) = &self.session else { return };
        let keystroke = &event.keystroke;
        if let Some(bytes) = editing_key(keystroke) {
            session.write_raw(bytes.to_vec());
            cx.stop_propagation();
            return;
        }
        // Cmd shortcuts are the app's (copy, paste, close tab…), not the program's.
        // Plain text, and anything while the input method is composing, goes
        // through the input handler below, which also gets what an input
        // method or a dead key makes.
        if keystroke.modifiers.platform || self.marked.is_some() || is_text(keystroke) {
            return;
        }
        let Some(input) = key_input(keystroke, event.is_held) else { return };
        session.send_key(input);
        cx.stop_propagation();
    }

    /// A mouse position as the session wants it: physical pixels from the
    /// top left of the grid.
    fn grid_point(&self, position: Point<Pixels>) -> (f32, f32) {
        let origin = self.layout.origin.get();
        let scale = self.layout.metrics.get().map_or(1., |m| m.scale);
        let size = self.layout.size.get();
        // Past an edge (a drag leaving the terminal) counts as the edge.
        let x = f32::from(position.x - origin.x).clamp(0., (f32::from(size.width) - 1.).max(0.)) * scale;
        let y = f32::from(position.y - origin.y).clamp(0., (f32::from(size.height) - 1.).max(0.)) * scale;
        (x, y)
    }

    /// How many lines to scroll on each tick of a drag at `y`: > 0 above the terminal (into
    /// history), < 0 below it, faster the further away; 0 inside.
    fn edge_lines(&self, y: Pixels) -> i32 {
        let (top, height) = (self.layout.origin.get().y, self.layout.size.get().height);
        let cell = self.layout.metrics.get().map_or(px(16.), |m| m.cell.height);
        let beyond = |distance: Pixels| 1 + (f32::from(distance) / f32::from(cell)).floor().min(9.) as i32;
        if y < top {
            beyond(top - y)
        } else if y >= top + height {
            -beyond(y - (top + height))
        } else {
            0
        }
    }

    /// The pointer moved with the left button held, anywhere in the window.
    fn drag_to(&mut self, position: Point<Pixels>, modifiers: Modifiers, cx: &mut Context<Self>) {
        self.drag_at = Some((position, modifiers));
        self.mouse(MouseAction::Motion, Some(MouseButton::Left), position, modifiers);
        if self.edge_lines(position.y) != 0 && !self.autoscrolling {
            self.autoscrolling = true;
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(std::time::Duration::from_millis(50)).await;
                    if !this.update(cx, |this, cx| this.autoscroll_tick(cx)).unwrap_or(false) {
                        break;
                    }
                }
            })
            .detach();
        }
        cx.notify();
    }

    /// One step of scrolling while a selection is dragged past an edge; false once it should stop.
    fn autoscroll_tick(&mut self, cx: &mut Context<Self>) -> bool {
        let lines = match self.drag_at {
            Some((position, _)) if self.pressed && self.session.is_some() => self.edge_lines(position.y),
            _ => 0,
        };
        let (Some(session), Some((position, modifiers)), true) = (&self.session, self.drag_at, lines != 0) else {
            self.autoscrolling = false;
            return false;
        };
        let (x, y) = self.grid_point(position);
        session.drag_scroll(lines, MouseInput { action: MouseAction::Motion, button: Some(TermButton::Left), x, y, mods: mods(&modifiers), any_pressed: true });
        cx.notify();
        true
    }

    /// The left button let go, over the terminal or anywhere else.
    fn end_drag(&mut self, event: &MouseUpEvent, cx: &mut Context<Self>) {
        self.pressed = false;
        self.drag_at = None;
        self.autoscrolling = false;
        self.mouse(MouseAction::Release, Some(event.button), event.position, event.modifiers);
        if cx.try_global::<Options>().is_some_and(|o| o.copy_on_select)
            && let Some(text) = self.session.as_ref().and_then(|s| s.selection_text()).filter(|t| !t.is_empty())
        {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
        cx.notify();
    }

    fn mouse(&mut self, action: MouseAction, button: Option<MouseButton>, position: Point<Pixels>, modifiers: Modifiers) {
        let Some(session) = &self.session else { return };
        let (x, y) = self.grid_point(position);
        session.mouse(MouseInput { action, button: button.and_then(term_button), x, y, mods: mods(&modifiers), any_pressed: self.pressed });
    }

    fn scroll(&mut self, event: &ScrollEvent, cx: &mut Context<Self>) {
        let Some(session) = &self.session else { return };
        let Some(metrics) = self.layout.metrics.get() else { return };
        self.scroll_rest += event.delta.pixel_delta(metrics.cell.height).y;
        let lines = (f32::from(self.scroll_rest) / f32::from(metrics.cell.height)).trunc() as i32;
        if lines != 0 {
            self.scroll_rest -= metrics.cell.height * lines as f32;
            let (x, y) = self.grid_point(event.position);
            session.wheel(lines, x, y, mods(&event.modifiers));
            cx.notify();
        }
    }
}

impl Render for TerminalView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if std::mem::take(&mut self.focus_pending) {
            window.focus(&self.focus, cx);
        }
        // Follow the theme: a change of theme recolours what is on screen.
        let colors = theme_colors(cx);
        if self.colors.as_ref() != Some(&colors) {
            if let Some(session) = &self.session {
                session.set_colors(colors.clone());
            }
            self.colors = Some(colors);
        }
        let theme = cx.theme();
        let options = cx.try_global::<Options>();
        let style = Style {
            background: theme.background,
            font: Font { family: options.and_then(|o| o.font_family.clone()).filter(|f| !f.is_empty()).unwrap_or_else(|| theme.mono_font_family.clone()), ..Font::default() },
            font_size: options.and_then(|o| o.font_size).unwrap_or(theme.mono_font_size),
            selection: theme.selection,
            caret: theme.caret,
            search: theme.yellow.opacity(0.35),
            search_current: theme.yellow.opacity(0.7),
            focused: self.focus.is_focused(window),
        };
        let session = self.session.clone();
        let layout = self.layout.clone();
        let marked = self.marked.clone();
        let input = (self.focus.clone(), cx.entity());
        let ended = self.exited.filter(|_| self.restartable).map(|code| {
            use gpui_kit::component::button::{Button, ButtonVariants as _};
            use gpui_kit::component::Sizable as _;
            let labels = labels(cx);
            let theme = cx.theme();
            let mut said = labels.ended.to_string();
            if let Some(code) = code {
                said = format!("{said} ({})", labels.exit_code.replace("{code}", &code.to_string()));
            }
            div()
                .absolute()
                .bottom_0()
                .left_0()
                .right_0()
                .flex()
                .items_center()
                .gap_3()
                .px_3()
                .py_1p5()
                .border_t_1()
                .border_color(theme.border)
                .bg(theme.secondary)
                .text_sm()
                .child(div().id("orba-terminal-ended").test_support().aria_label(said.clone()).child(said))
                .child(div().flex_1().text_xs().text_color(theme.muted_foreground).child(labels.restart_hint.clone()))
                .child(Button::new("orba-terminal-restart").small().primary().label(labels.restart.clone()).on_click(cx.listener(|this, _, _, cx| this.request_restart(cx))))
        });

        div()
            .id("orba-terminal")
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .size_full()
            .relative()
            .overflow_hidden()
            .bg(theme.background)
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::clear))
            .on_action(cx.listener(Self::send_tab))
            .on_action(cx.listener(Self::send_back_tab))
            .on_key_down(cx.listener(Self::key_down))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    this.focus.focus(window, cx);
                    this.pressed = true;
                    this.mouse(MouseAction::Press, Some(event.button), event.position, event.modifiers);
                    cx.notify();
                }),
            )
            // While the button is held, moves and the release are heard window-wide (below, when
            // painting), so a selection can be dragged past the edges.
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                let tracking = this.session.as_ref().is_some_and(|s| s.peek_frame().mouse_tracking);
                if !this.pressed && tracking {
                    this.mouse(MouseAction::Motion, event.pressed_button, event.position, event.modifiers);
                    cx.notify();
                }
            }))
            .on_scroll(cx.listener(|this, event: &ScrollEvent, _, cx| this.scroll(event, cx)))
            .child(
                canvas(
                    move |bounds, window, _| {
                        let metrics = measure(&style, window);
                        layout.metrics.set(Some(metrics));
                        layout.origin.set(bounds.origin);
                        layout.size.set(bounds.size);
                        let cols = (f32::from(bounds.size.width) / f32::from(metrics.cell.width)).floor().max(1.) as u16;
                        let rows = (f32::from(bounds.size.height) / f32::from(metrics.cell.height)).floor().max(1.) as u16;
                        if let Some(session) = &session
                            && layout.grid.get() != (cols, rows)
                        {
                            layout.grid.set((cols, rows));
                            session.resize(Geometry {
                                cols,
                                rows,
                                cell_width: (f32::from(metrics.cell.width) * metrics.scale).round() as u32,
                                cell_height: (f32::from(metrics.cell.height) * metrics.scale).round() as u32,
                            });
                        }
                        (session, metrics, style)
                    },
                    move |bounds, (session, metrics, style), window, cx| {
                        let (focus, view) = input;
                        if view.read(cx).pressed {
                            window.on_mouse_event({
                                let view = view.clone();
                                move |e: &MouseMoveEvent, phase, _, cx| {
                                    if phase.bubble() {
                                        view.update(cx, |this, cx| {
                                            if this.pressed {
                                                this.drag_to(e.position, e.modifiers, cx);
                                            }
                                        });
                                    }
                                }
                            });
                            window.on_mouse_event({
                                let view = view.clone();
                                move |e: &MouseUpEvent, phase, _, cx| {
                                    if phase.bubble() && e.button == MouseButton::Left {
                                        view.update(cx, |this, cx| {
                                            if this.pressed {
                                                this.end_drag(e, cx);
                                            }
                                        });
                                    }
                                }
                            });
                        }
                        window.handle_input(&focus, ElementInputHandler::new(bounds, view), cx);
                        let Some(session) = session else { return };
                        let mut frame = session.frame();
                        paint_frame(&frame, bounds.origin, metrics, &style, window, cx);
                        if let (Some(text), Some(cursor)) = (marked, frame.cursor) {
                            paint_marked(&text, cursor, bounds.origin, metrics, &style, frame.foreground, window, cx);
                        }
                        frame.clear_dirty();
                    },
                )
                .size_full(),
            )
            // Over the screen, at its foot, once the session has ended.
            .children(ended)
    }
}

impl EntityInputHandler for TerminalView {
    fn text_for_range(&mut self, range: std::ops::Range<usize>, _: &mut Option<std::ops::Range<usize>>, _: &mut Window, _: &mut Context<Self>) -> Option<String> {
        let marked = self.marked.as_ref()?;
        let utf16: Vec<u16> = marked.encode_utf16().collect();
        Some(String::from_utf16_lossy(utf16.get(range.start.min(utf16.len())..range.end.min(utf16.len()))?))
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        let end = self.marked.as_ref().map_or(0, |m| m.encode_utf16().count());
        Some(UTF16Selection { range: end..end, reversed: false })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<std::ops::Range<usize>> {
        self.marked.as_ref().map(|m| 0..m.encode_utf16().count())
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        cx.notify();
    }

    fn replace_text_in_range(&mut self, _: Option<std::ops::Range<usize>>, text: &str, _: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        if let Some(session) = &self.session
            && !text.is_empty()
        {
            session.send_text(text.to_owned());
        }
        cx.notify();
    }

    fn replace_and_mark_text_in_range(&mut self, _: Option<std::ops::Range<usize>>, text: &str, _: Option<std::ops::Range<usize>>, _: &mut Window, cx: &mut Context<Self>) {
        self.marked = (!text.is_empty()).then(|| text.to_owned());
        cx.notify();
    }

    /// Where the input method puts its window: at the cursor.
    fn bounds_for_range(&mut self, _: std::ops::Range<usize>, element_bounds: Bounds<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<Bounds<Pixels>> {
        let metrics = self.layout.metrics.get()?;
        let cursor = self.session.as_ref()?.peek_frame().cursor?;
        let origin = point(element_bounds.origin.x + metrics.cell.width * cursor.x as f32, element_bounds.origin.y + metrics.cell.height * cursor.y as f32);
        Some(Bounds::new(origin, metrics.cell))
    }

    fn character_index_for_point(&mut self, _: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        None
    }
}

/// Whether a keystroke only types text, which arrives through the input
/// handler: a character with no Ctrl, and not a key the encoder spells
/// out (Enter, Tab, Backspace, Escape, the arrows and the rest).
fn is_text(keystroke: &Keystroke) -> bool {
    let named = keystroke.key.chars().count() > 1 && keystroke.key != "space";
    !keystroke.modifiers.control && !named && keystroke.key_char.as_ref().is_some_and(|t| !t.is_empty() && !t.chars().any(char::is_control))
}

/// Draws text still being composed over the cursor, underlined.
#[allow(clippy::too_many_arguments)]
fn paint_marked(text: &str, cursor: crate::frame::Cursor, origin: Point<Pixels>, metrics: Metrics, style: &Style, foreground: Rgb, window: &mut Window, cx: &mut App) {
    let at = point(origin.x + metrics.cell.width * cursor.x as f32, origin.y + metrics.cell.height * cursor.y as f32);
    let color = hsla(foreground);
    let text = SharedString::from(text.to_owned());
    let runs = [TextRun { len: text.len(), font: style.font.clone(), color, background_color: None, underline: Some(UnderlineStyle { thickness: px(1.), color: Some(color), wavy: false }), strikethrough: None }];
    let line = window.text_system().shape_line(text, metrics.font_size, &runs, None);
    window.paint_quad(fill(Bounds::new(at, size(line.width, metrics.cell.height)), style.background));
    let _ = line.paint(at, metrics.cell.height, TextAlign::Left, None, window, cx);
}

/// What drawing takes from the theme.
#[derive(Clone)]
struct Style {
    background: Hsla,
    font: Font,
    font_size: Pixels,
    selection: Hsla,
    caret: Hsla,
    search: Hsla,
    search_current: Hsla,
    focused: bool,
}

fn measure(style: &Style, window: &mut Window) -> Metrics {
    let text = window.text_system();
    let font_id = text.resolve_font(&style.font);
    let width = text.advance(font_id, style.font_size, 'M').map(|size| size.width).unwrap_or(style.font_size * 0.6);
    // Whole device pixels, so rows and columns line up without seams.
    let scale = window.scale_factor();
    let snap = |value: Pixels| px((f32::from(value) * scale).round() / scale);
    Metrics { cell: size(snap(width), snap(style.font_size * 1.3)), font_size: style.font_size, scale }
}

fn hsla(color: Rgb) -> Hsla {
    rgb(((color.r as u32) << 16) | ((color.g as u32) << 8) | color.b as u32).into()
}

fn to_rgb(color: Hsla) -> Rgb {
    let rgba = color.to_rgb();
    let byte = |v: f32| (v.clamp(0., 1.) * 255.).round() as u8;
    Rgb::new(byte(rgba.r), byte(rgba.g), byte(rgba.b))
}

/// The terminal's colours from the theme: its background and text, and
/// the six named colours (and their light forms) for the ANSI palette.
fn theme_colors(cx: &App) -> TermColors {
    let theme = cx.theme();
    let mut palette = vec![None; 16];
    let named = [
        (theme.red, theme.red_light),
        (theme.green, theme.green_light),
        (theme.yellow, theme.yellow_light),
        (theme.blue, theme.blue_light),
        (theme.magenta, theme.magenta_light),
        (theme.cyan, theme.cyan_light),
    ];
    for (n, (normal, light)) in named.into_iter().enumerate() {
        palette[n + 1] = Some(to_rgb(normal));
        palette[n + 9] = Some(to_rgb(light));
    }
    TermColors { foreground: to_rgb(theme.foreground), background: to_rgb(theme.background), cursor: Some(to_rgb(theme.caret)), palette }
}

/// One stretch of cells drawn with one style.
struct Run {
    col: u16,
    cells: u16,
    text: String,
    fg: Rgb,
    flags: CellFlags,
}

/// The flags that change how text is drawn, for joining cells into runs.
const STYLE_BITS: u16 = CellFlags::BOLD | CellFlags::ITALIC | CellFlags::FAINT | CellFlags::STRIKE | CellFlags::UNDERLINE_ANY | CellFlags::LINK;

fn paint_frame(frame: &Frame, origin: Point<Pixels>, metrics: Metrics, style: &Style, window: &mut Window, cx: &mut App) {
    let cell = metrics.cell;
    let at = |col: u16, row: u16| point(origin.x + cell.width * col as f32, origin.y + cell.height * row as f32);
    let span = |col: u16, row: u16, cols: u16| Bounds::new(at(col, row), size(cell.width * cols as f32, cell.height));
    let background = |c: &crate::frame::Cell| if c.flags.has(CellFlags::SELECTED) { Some(style.selection) } else { c.bg.map(hsla) };

    for row in 0..frame.rows {
        let cells = frame.row(row);
        // Backgrounds, joined across the cells that share one.
        let mut col = 0usize;
        while col < cells.len() {
            let Some(color) = background(&cells[col]) else {
                col += 1;
                continue;
            };
            let start = col;
            while col < cells.len() && background(&cells[col]) == Some(color) {
                col += 1;
            }
            window.paint_quad(fill(span(start as u16, row, (col - start) as u16), color));
        }
        for highlight in frame.highlights.iter().filter(|h| h.row == row) {
            let color = if highlight.current { style.search_current } else { style.search };
            window.paint_quad(fill(span(highlight.col, row, highlight.len.max(1)), color));
        }

        // Text, in runs of one style. A wide character or a cluster of
        // several code points is a run of its own, so the cells after it
        // stay in their columns.
        let mut runs: Vec<Run> = Vec::new();
        for (x, c) in cells.iter().enumerate() {
            if c.flags.has(CellFlags::SPACER) || c.flags.has(CellFlags::INVISIBLE) {
                continue;
            }
            let decorated = c.flags.has(CellFlags::UNDERLINE_ANY) || c.flags.has(CellFlags::STRIKE);
            if c.is_blank() && !decorated {
                continue;
            }
            let alone = c.flags.has(CellFlags::WIDE) || c.extra.is_some();
            let ch = if c.ch == '\0' { ' ' } else { c.ch };
            if let Some(run) = runs.last_mut()
                && !alone
                && run.fg == c.fg
                && run.flags.0 & STYLE_BITS == c.flags.0 & STYLE_BITS
                && !run.flags.has(CellFlags::WIDE)
                && run.col as usize + run.cells as usize == x
            {
                run.text.push(ch);
                run.cells += 1;
                continue;
            }
            let mut text = String::from(ch);
            if let Some(extra) = &c.extra {
                text.extend(extra.iter());
            }
            runs.push(Run { col: x as u16, cells: if c.flags.has(CellFlags::WIDE) { 2 } else { 1 }, text, fg: c.fg, flags: c.flags });
        }
        for run in runs {
            paint_run(&run, at(run.col, row), metrics, style, window, cx);
        }
    }

    if let Some(cursor) = frame.cursor {
        let bounds = span(cursor.x, cursor.y, if cursor.wide { 2 } else { 1 });
        let color = cursor.color.map(hsla).unwrap_or(style.caret);
        let thin = px(2.);
        match (cursor.shape, style.focused) {
            (CursorShape::Block, true) => window.paint_quad(fill(bounds, color.opacity(0.6))),
            (CursorShape::Block | CursorShape::BlockHollow, _) => window.paint_quad(outline(bounds, color, BorderStyle::Solid)),
            (CursorShape::Bar, _) => window.paint_quad(fill(Bounds::new(bounds.origin, size(thin, cell.height)), color)),
            (CursorShape::Underline, _) => {
                let origin = point(bounds.origin.x, bounds.origin.y + cell.height - thin);
                window.paint_quad(fill(Bounds::new(origin, size(bounds.size.width, thin)), color))
            }
        }
    }
}

fn paint_run(run: &Run, origin: Point<Pixels>, metrics: Metrics, style: &Style, window: &mut Window, cx: &mut App) {
    let flags = run.flags;
    let mut font = style.font.clone();
    if flags.has(CellFlags::BOLD) {
        font.weight = FontWeight::BOLD;
    }
    if flags.has(CellFlags::ITALIC) {
        font.style = FontStyle::Italic;
    }
    let mut color = hsla(run.fg);
    if flags.has(CellFlags::FAINT) {
        color = color.opacity(0.6);
    }
    let underline = (flags.has(CellFlags::UNDERLINE_ANY) || flags.has(CellFlags::LINK)).then_some(UnderlineStyle {
        thickness: px(1.),
        color: Some(color),
        wavy: flags.has(CellFlags::UNDERLINE_CURLY),
    });
    let strikethrough = flags.has(CellFlags::STRIKE).then_some(StrikethroughStyle { thickness: px(1.), color: Some(color) });
    let text = SharedString::from(run.text.clone());
    let runs = [TextRun { len: text.len(), font, color, background_color: None, underline, strikethrough }];
    // Each character on its cell: the font's own advance differs from the cell width (rounded
    // to whole device pixels), and along a long line the text would drift off the cursor.
    let line = window.text_system().shape_line(text, metrics.font_size, &runs, Some(metrics.cell.width));
    let _ = line.paint(origin, metrics.cell.height, TextAlign::Left, None, window, cx);
}

fn mods(modifiers: &Modifiers) -> Mods {
    let mut out = Mods::empty();
    if modifiers.shift {
        out |= Mods::SHIFT;
    }
    if modifiers.alt {
        out |= Mods::ALT;
    }
    if modifiers.control {
        out |= Mods::CTRL;
    }
    if modifiers.platform {
        out |= Mods::SUPER;
    }
    out
}

fn term_button(button: MouseButton) -> Option<TermButton> {
    match button {
        MouseButton::Left => Some(TermButton::Left),
        MouseButton::Right => Some(TermButton::Right),
        MouseButton::Middle => Some(TermButton::Middle),
        _ => None,
    }
}

/// Editing keys macOS users expect from a terminal, as bytes for the shell
/// (Ghostty's and Terminal.app's defaults): ⌘←/⌘→ line start and end,
/// ⌘⌫ delete to line start, ⌥←/⌥→ a word back and forward.
pub fn editing_key(keystroke: &Keystroke) -> Option<&'static [u8]> {
    let m = &keystroke.modifiers;
    if !cfg!(target_os = "macos") || m.shift || m.control {
        return None;
    }
    match (m.platform, m.alt, keystroke.key.as_str()) {
        (true, false, "left") => Some(b"\x01"),
        (true, false, "right") => Some(b"\x05"),
        (true, false, "backspace") => Some(b"\x15"),
        (false, true, "left") => Some(b"\x1bb"),
        (false, true, "right") => Some(b"\x1bf"),
        _ => None,
    }
}

/// A GPUI key name as the key it is on a US keyboard.
pub fn key_code(name: &str) -> Key {
    use Key::*;
    const LETTERS: [Key; 26] = [A, B, C, D, E, F, G, H, I, J, K, L, M, N, O, P, Q, R, S, T, U, V, W, X, Y, Z];
    const DIGITS: [Key; 10] = [Digit0, Digit1, Digit2, Digit3, Digit4, Digit5, Digit6, Digit7, Digit8, Digit9];
    const FUNCTIONS: [Key; 12] = [F1, F2, F3, F4, F5, F6, F7, F8, F9, F10, F11, F12];
    let mut chars = name.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        if c.is_ascii_alphabetic() {
            return LETTERS[(c.to_ascii_lowercase() as u8 - b'a') as usize];
        }
        if let Some(digit) = c.to_digit(10) {
            return DIGITS[digit as usize];
        }
        // The punctuation keys, by either character on them.
        return match c {
            ')' => Digit0,
            '!' => Digit1,
            '@' => Digit2,
            '#' => Digit3,
            '$' => Digit4,
            '%' => Digit5,
            '^' => Digit6,
            '&' => Digit7,
            '*' => Digit8,
            '(' => Digit9,
            '-' | '_' => Minus,
            '=' | '+' => Equal,
            '[' | '{' => BracketLeft,
            ']' | '}' => BracketRight,
            '\\' | '|' => Backslash,
            ';' | ':' => Semicolon,
            '\'' | '"' => Quote,
            ',' | '<' => Comma,
            '.' | '>' => Period,
            '/' | '?' => Slash,
            '`' | '~' => Backquote,
            _ => Unidentified,
        };
    }
    if let Some(n) = name.strip_prefix('f').and_then(|n| n.parse::<usize>().ok()).filter(|n| (1..=12).contains(n)) {
        return FUNCTIONS[n - 1];
    }
    match name {
        "space" => Space,
        "enter" => Enter,
        "tab" => Tab,
        "backspace" => Backspace,
        "escape" => Escape,
        "delete" => Delete,
        "insert" => Insert,
        "home" => Home,
        "end" => End,
        "pageup" => PageUp,
        "pagedown" => PageDown,
        "up" => ArrowUp,
        "down" => ArrowDown,
        "left" => ArrowLeft,
        "right" => ArrowRight,
        _ => Unidentified,
    }
}

/// A keystroke as the terminal's key encoder takes it. `None` for keys the
/// terminal has nothing to send for.
pub fn key_input(keystroke: &Keystroke, held: bool) -> Option<KeyInput> {
    let key = key_code(&keystroke.key);
    let mods = mods(&keystroke.modifiers);
    // Control characters are worked out by the encoder from the key and modifiers.
    let text = keystroke.key_char.clone().filter(|t| !t.is_empty() && !t.chars().any(char::is_control));
    if key == Key::Unidentified && text.is_none() {
        return None;
    }
    let mut consumed = Mods::empty();
    if text.is_some() {
        if mods.contains(Mods::SHIFT) {
            consumed |= Mods::SHIFT;
        }
        // On macOS Option makes characters (⌥s is ß) unless taken as Alt.
        if cfg!(target_os = "macos") && mods.contains(Mods::ALT) {
            consumed |= Mods::ALT;
        }
    }
    let mut chars = keystroke.key.chars();
    let unshifted = match (chars.next(), chars.next()) {
        (Some(c), None) => c.to_ascii_lowercase(),
        _ => '\0',
    };
    Some(KeyInput { key, action: if held { KeyAction::Repeat } else { KeyAction::Press }, mods, consumed_mods: consumed, unshifted, text, composing: false })
}
