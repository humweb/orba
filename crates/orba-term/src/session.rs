//! A live terminal session: a program on a local PTY ([`Session::spawn`]), or
//! any other byte stream such as a remote shell ([`Session::attach`]), with a
//! dedicated terminal thread.
//!
//! Threads per session:
//! - **reader**: blocking PTY reads, forwarded over a bounded channel (bounded
//!   so a flooding child is back-pressured instead of growing memory).
//! - **terminal**: owns the `!Send` [`Vt`], applies output/input/resizes, and
//!   publishes a [`Frame`] at most every [`PUBLISH_INTERVAL`].
//! - **waiter**: blocks on child exit.

use std::{
    io::{Read, Write},
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use crossbeam_channel::{Receiver, Sender, bounded, unbounded};
use libghostty_vt::terminal::ScrollViewport;
use parking_lot::{Mutex, MutexGuard};
use portable_pty::{ChildKiller, CommandBuilder, PtySize, native_pty_system};

use crate::{
    frame::{CursorDefaults, Frame},
    input::{KeyInput, Mods, MouseInput},
    osc::{OscEvent, OscScanner},
    vt::{Geometry, TermColors, Vt},
};

/// Minimum interval between frame publishes while output is streaming.
const PUBLISH_INTERVAL: Duration = Duration::from_millis(4);
/// Publish interval while the last frame hasn't been taken by the renderer
/// (hidden tab, covered window): a snapshot nobody draws is wasted work.
/// Other readers (agent screen detection, `wty read`) still see a frame at
/// most this stale, and taking a frame resumes [`PUBLISH_INTERVAL`] at once.
const UNSEEN_INTERVAL: Duration = Duration::from_millis(50);
/// While output streams, wait this long for more before blocking on the
/// output channel again. A blocked receiver costs the reader a wake-up
/// syscall per chunk and this thread a park/unpark, and macOS hands PTY
/// output over 1 KB at a time; polling instead batches a burst's chunks.
/// Far below [`PUBLISH_INTERVAL`], so nothing reaches the screen later.
const LINGER: Duration = Duration::from_micros(500);
/// Check the batch clock once per this many queued messages.
const BUDGET_CHECK: u32 = 16;
/// Max time spent applying queued messages before forcing a publish.
const BATCH_BUDGET: Duration = Duration::from_millis(8);

pub type SessionId = u64;

#[derive(Clone, Debug, Default)]
pub struct CommandSpec {
    pub program: String,
    pub args: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct SessionConfig {
    /// `None` runs the user's login shell.
    pub command: Option<CommandSpec>,
    pub cwd: Option<PathBuf>,
    pub env: Vec<(String, String)>,
    pub geometry: Geometry,
    pub scrollback: usize,
    pub colors: Option<TermColors>,
    pub option_as_alt: bool,
    pub cursor: CursorDefaults,
    /// What the program sees in `TERM_PROGRAM` (local sessions only).
    pub term_program: String,
}

impl SessionConfig {
    pub fn shell(geometry: Geometry) -> Self {
        Self {
            command: None,
            cwd: None,
            env: Vec::new(),
            geometry,
            scrollback: 10_000,
            colors: None,
            option_as_alt: false,
            cursor: CursorDefaults::default(),
            term_program: "orba".into(),
        }
    }
}

#[derive(Clone, Debug)]
pub enum SessionEvent {
    /// A new frame is ready to render.
    Wake,
    TitleChanged(String),
    PwdChanged(String),
    Bell,
    Osc(OscEvent),
    /// Terminal produced output (coalesced; at most once per publish).
    Activity,
    Exited(Option<u32>),
}

pub type Notify = Arc<dyn Fn(SessionId, SessionEvent) + Send + Sync>;

enum Msg {
    Output(Vec<u8>),
    Eof,
    Key(KeyInput),
    Paste(String),
    Text(String),
    Raw(Vec<u8>),
    Resize(Geometry),
    Scroll(ScrollViewport),
    Colors(TermColors),
    Mouse(MouseInput),
    Wheel { lines: i32, x: f32, y: f32, mods: Mods },
    DragScroll { lines: i32, input: MouseInput },
    SelectionText(Sender<Option<String>>),
    SelectAll,
    ClearSelection,
    Clear,
    OptionAsAlt(bool),
    Cursor(CursorDefaults),
    /// Start / update (`Some`) or close (`None`) the scrollback search.
    Search(Option<String>),
    /// Move the selected match (+1 = older/up, -1 = newer/down).
    SearchStep(isize),
    HyperlinkAt(u16, u16, Sender<Option<String>>),
    Exited(Option<u32>),
    /// The renderer took a frame whose successor was being held back.
    Seen,
    Shutdown,
}

pub struct Session {
    id: SessionId,
    tx: Sender<Msg>,
    frame: Arc<Mutex<Frame>>,
    wake_pending: Arc<AtomicBool>,
    /// The terminal thread is holding a publish back until the last frame
    /// is taken (see [`UNSEEN_INTERVAL`]).
    deferred: Arc<AtomicBool>,
    /// Ends the program (a local child) or the connection (a remote one).
    killer: Mutex<Box<dyn FnMut() + Send>>,
    pid: Option<u32>,
    alive: Arc<AtomicBool>,
    /// Our own handle on the PTY master, for foreground-process queries
    /// from any thread (the terminal thread owns the original).
    #[cfg(unix)]
    tty: Option<std::os::fd::OwnedFd>,
}

impl Session {
    pub fn spawn(id: SessionId, cfg: SessionConfig, notify: Notify) -> anyhow_lite::Result<Self> {
        let g = cfg.geometry;
        let pty = native_pty_system();
        let pair = pty.openpty(pty_size(g)).map_err(anyhow_lite::msg)?;

        let mut cmd = match &cfg.command {
            Some(spec) => {
                let mut c = CommandBuilder::new(&spec.program);
                c.args(&spec.args);
                c
            }
            None => CommandBuilder::new_default_prog(),
        };
        if let Some(cwd) = &cfg.cwd {
            cmd.cwd(cwd);
        }
        // A session is its own terminal, not a child of whatever agent
        // started the app: don't pass on that agent's session markers.
        for (k, _) in std::env::vars_os() {
            if k.to_str().is_some_and(|k| k == "CLAUDECODE" || k.starts_with("CLAUDE_CODE_")) {
                cmd.env_remove(k);
            }
        }
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        cmd.env("TERM_PROGRAM", &cfg.term_program);
        cmd.env("TERM_PROGRAM_VERSION", env!("CARGO_PKG_VERSION"));
        for (k, v) in &cfg.env {
            cmd.env(k, v);
        }

        let mut child = pair.slave.spawn_command(cmd).map_err(anyhow_lite::msg)?;
        // Drop our copy of the slave so the reader sees EOF when the child exits.
        drop(pair.slave);
        let pid = child.process_id();
        let mut killer: Box<dyn ChildKiller + Send + Sync> = child.clone_killer();

        #[cfg(unix)]
        let tty = pair.master.as_raw_fd().and_then(|fd| {
            use std::os::fd::{BorrowedFd, OwnedFd};
            // SAFETY: the master fd is open for the duration of this call.
            let b = unsafe { BorrowedFd::borrow_raw(fd) };
            b.try_clone_to_owned().ok().map(OwnedFd::from)
        });
        let reader = pair.master.try_clone_reader().map_err(anyhow_lite::msg)?;
        let writer = pair.master.take_writer().map_err(anyhow_lite::msg)?;
        let master = pair.master;
        let transport = Transport {
            output: reader,
            input: writer,
            resize: Box::new(move |g| {
                let _ = master.resize(pty_size(g));
            }),
            kill: Box::new(move || {
                let _ = killer.kill();
            }),
        };
        let wait: Waiter = Box::new(move || child.wait().ok().map(|s| s.exit_code()));
        let mut session = Self::start(id, cfg, transport, wait, false, notify)?;
        session.pid = pid;
        #[cfg(unix)]
        {
            session.tty = tty;
        }
        Ok(session)
    }

    /// Runs a terminal over a byte stream the app already has: a shell on
    /// another machine, a container's console. `remote.output` is what the
    /// program writes; when it ends, the session has ended, with the exit
    /// code `remote.exit_code` gives (it may wait for one).
    pub fn attach(id: SessionId, cfg: SessionConfig, remote: Remote, notify: Notify) -> anyhow_lite::Result<Self> {
        let Remote { output, input, mut resize, stop, exit_code } = remote;
        let transport = Transport { output, input, resize: Box::new(move |g: Geometry| resize(g.cols.max(1), g.rows.max(1))), kill: stop };
        Self::start(id, cfg, transport, exit_code, true, notify)
    }

    /// Starts the threads. `wait` blocks until the program has exited; for
    /// a remote stream (`after_output`) it is called once the output ends.
    fn start(id: SessionId, cfg: SessionConfig, transport: Transport, wait: Waiter, after_output: bool, notify: Notify) -> anyhow_lite::Result<Self> {
        let Transport { output: reader, input: writer, resize, kill } = transport;
        // Output is bounded for back-pressure; control messages share the
        // channel, so the UI uses try_send for output-independent messages.
        let (tx, rx) = bounded::<Msg>(256);
        let (ctl_tx, ctl_rx) = unbounded::<Msg>();
        let frame = Arc::new(Mutex::new(Frame::default()));
        let wake_pending = Arc::new(AtomicBool::new(false));
        let deferred = Arc::new(AtomicBool::new(false));
        let alive = Arc::new(AtomicBool::new(true));

        if after_output {
            // Nothing to wait on but the stream: its end is the program's.
            let tx = tx.clone();
            spawn_reader_then(id, reader, tx.clone(), move || {
                let _ = tx.send(Msg::Exited(wait()));
            });
        } else {
            spawn_reader_then(id, reader, tx.clone(), || {});
            let tx = tx.clone();
            thread::Builder::new().name(format!("orba-term-wait-{id}")).spawn(move || {
                let _ = tx.send(Msg::Exited(wait()));
            })?;
        }

        {
            let frame = frame.clone();
            let wake_pending = wake_pending.clone();
            let deferred = deferred.clone();
            let alive = alive.clone();
            thread::Builder::new().name(format!("orba-term-{id}")).spawn(move || {
                let mut t = match TermThread::new(id, &cfg, resize, writer, frame, wake_pending, deferred, notify) {
                    Ok(t) => t,
                    Err(e) => {
                        tracing::error!("session {id}: failed to create terminal: {e:?}");
                        return;
                    }
                };
                t.run(rx, ctl_rx);
                alive.store(false, Ordering::Release);
            })?;
        }

        drop(tx);
        Ok(Self {
            id,
            tx: ctl_tx,
            frame,
            wake_pending,
            deferred,
            killer: Mutex::new(kill),
            pid: None,
            alive,
            #[cfg(unix)]
            tty: None,
        })
    }

    pub fn id(&self) -> SessionId {
        self.id
    }

    pub fn pid(&self) -> Option<u32> {
        self.pid
    }

    /// Leader of the terminal's foreground process group: the shell itself
    /// at a prompt, or the program running in it.
    pub fn foreground_pid(&self) -> Option<i32> {
        #[cfg(unix)]
        {
            use std::os::fd::AsRawFd;
            self.tty.as_ref().and_then(|fd| crate::process::foreground_pgrp(fd.as_raw_fd()))
        }
        #[cfg(not(unix))]
        None
    }

    pub fn is_alive(&self) -> bool {
        self.alive.load(Ordering::Acquire)
    }

    pub fn send_key(&self, k: KeyInput) {
        let _ = self.tx.send(Msg::Key(k));
    }

    pub fn paste(&self, text: String) {
        let _ = self.tx.send(Msg::Paste(text));
    }

    /// Send composed text (IME commit) as if typed.
    pub fn send_text(&self, text: String) {
        let _ = self.tx.send(Msg::Text(text));
    }

    /// Write bytes to the child verbatim (e.g. `wty send`).
    pub fn write_raw(&self, bytes: Vec<u8>) {
        let _ = self.tx.send(Msg::Raw(bytes));
    }

    pub fn resize(&self, g: Geometry) {
        let _ = self.tx.send(Msg::Resize(g));
    }

    pub fn scroll(&self, s: ScrollViewport) {
        let _ = self.tx.send(Msg::Scroll(s));
    }

    pub fn mouse(&self, m: MouseInput) {
        let _ = self.tx.send(Msg::Mouse(m));
    }

    /// `lines` > 0 scrolls up. Position is relative to the grid origin.
    pub fn wheel(&self, lines: i32, x: f32, y: f32, mods: Mods) {
        let _ = self.tx.send(Msg::Wheel { lines, x, y, mods });
    }

    /// While a selection is dragged past the top or bottom of the terminal: scrolls `lines`
    /// (> 0 up, into history) and extends the selection to the pointer (`input`, a motion at the
    /// edge row). Ignored unless a selection is being made.
    pub fn drag_scroll(&self, lines: i32, input: MouseInput) {
        let _ = self.tx.send(Msg::DragScroll { lines, input });
    }

    /// Fetch the selected text (blocks briefly on the terminal thread).
    pub fn selection_text(&self) -> Option<String> {
        let (tx, rx) = crossbeam_channel::bounded(1);
        self.tx.send(Msg::SelectionText(tx)).ok()?;
        rx.recv_timeout(Duration::from_millis(250)).ok().flatten()
    }

    pub fn select_all(&self) {
        let _ = self.tx.send(Msg::SelectAll);
    }

    pub fn clear_selection(&self) {
        let _ = self.tx.send(Msg::ClearSelection);
    }

    /// Clear screen and scrollback (like Cmd+K).
    pub fn clear(&self) {
        let _ = self.tx.send(Msg::Clear);
    }

    pub fn set_colors(&self, c: TermColors) {
        let _ = self.tx.send(Msg::Colors(c));
    }

    pub fn set_option_as_alt(&self, v: bool) {
        let _ = self.tx.send(Msg::OptionAsAlt(v));
    }

    /// Search the scrollback (`None` closes the search). Matches arrive as
    /// `Frame::highlights` / `Frame::search`.
    pub fn search(&self, query: Option<String>) {
        let _ = self.tx.send(Msg::Search(query));
    }

    /// Select the next (+1, older) or previous (-1) match.
    pub fn search_step(&self, d: isize) {
        let _ = self.tx.send(Msg::SearchStep(d));
    }

    /// URI of the OSC 8 hyperlink at viewport cell (`x`, `y`).
    pub fn hyperlink_at(&self, x: u16, y: u16) -> Option<String> {
        let (tx, rx) = crossbeam_channel::bounded(1);
        self.tx.send(Msg::HyperlinkAt(x, y, tx)).ok()?;
        rx.recv_timeout(Duration::from_millis(250)).ok().flatten()
    }

    pub fn set_cursor_defaults(&self, d: CursorDefaults) {
        let _ = self.tx.send(Msg::Cursor(d));
    }

    /// Lock the latest frame. Clears the pending-wake flag so the terminal
    /// thread will notify again on the next change. Keep the guard short.
    pub fn frame(&self) -> MutexGuard<'_, Frame> {
        if self.wake_pending.swap(false, Ordering::AcqRel) && self.deferred.swap(false, Ordering::AcqRel) {
            // Newer output is waiting for this frame to be taken.
            let _ = self.tx.send(Msg::Seen);
        }
        self.frame.lock()
    }

    /// Lock the latest frame without touching the wake flag (for readers
    /// other than the renderer, e.g. agent screen detection).
    pub fn peek_frame(&self) -> MutexGuard<'_, Frame> {
        self.frame.lock()
    }

    pub fn kill(&self) {
        (self.killer.lock())();
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.tx.send(Msg::Shutdown);
        self.kill();
    }
}

fn pty_size(g: Geometry) -> PtySize {
    PtySize {
        rows: g.rows.max(1),
        cols: g.cols.max(1),
        pixel_width: (g.cols as u32 * g.cell_width).min(u16::MAX as u32) as u16,
        pixel_height: (g.rows as u32 * g.cell_height).min(u16::MAX as u32) as u16,
    }
}

/// Waits for the program's exit code.
type Waiter = Box<dyn FnOnce() -> Option<u32> + Send>;

/// The two ends of what a session talks to, however it is connected.
struct Transport {
    output: Box<dyn Read + Send>,
    input: Box<dyn Write + Send>,
    resize: Box<dyn FnMut(Geometry) + Send>,
    kill: Box<dyn FnMut() + Send>,
}

/// A byte stream a session can run over instead of a local PTY.
pub struct Remote {
    /// What the program writes. Its end is the session's end.
    pub output: Box<dyn Read + Send>,
    /// Where keys and pastes go.
    pub input: Box<dyn Write + Send>,
    /// Called with columns and rows when the terminal changes size.
    pub resize: Box<dyn FnMut(u16, u16) + Send>,
    /// Ends the connection.
    pub stop: Box<dyn FnMut() + Send>,
    /// The exit code, once the output has ended. May block until known.
    pub exit_code: Box<dyn FnOnce() -> Option<u32> + Send>,
}

fn spawn_reader_then(id: SessionId, mut reader: Box<dyn Read + Send>, tx: Sender<Msg>, after: impl FnOnce() + Send + 'static) {
    let _ = thread::Builder::new().name(format!("orba-term-read-{id}")).spawn(move || {
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    if tx.send(Msg::Output(buf[..n].to_vec())).is_err() {
                        return;
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
        let _ = tx.send(Msg::Eof);
        after();
    });
}

struct TermThread {
    id: SessionId,
    vt: Vt,
    resize: Box<dyn FnMut(Geometry) + Send>,
    writer: Box<dyn Write + Send>,
    frame: Arc<Mutex<Frame>>,
    wake_pending: Arc<AtomicBool>,
    deferred: Arc<AtomicBool>,
    notify: Notify,
    osc: OscScanner,
    osc_events: Vec<OscEvent>,
    out: Vec<u8>,
    dirty: bool,
    activity: bool,
    /// Output arrived in the last batch (see [`LINGER`]).
    streaming: bool,
    last_publish: Instant,
    exited: bool,
    pending_resize: Option<Geometry>,
    search: Option<SearchState>,
}

/// Scrollback search on the terminal thread.
struct SearchState {
    query: String,
    /// Screen dump, reused while only the query changes.
    hay: crate::search::Haystack,
    matches: Vec<crate::search::Match>,
    current: Option<usize>,
    /// New output since the matches were computed.
    stale: bool,
    computed: Instant,
    /// How long the last dump took (paces refreshes during output).
    dump_cost: Duration,
}

/// Re-run a live search at most this often while output keeps arriving,
/// and never more than ~4% of the time (25× the dump cost).
const SEARCH_REFRESH: Duration = Duration::from_millis(300);

fn timed_dump(vt: &Vt) -> (crate::search::Haystack, Duration) {
    let t = Instant::now();
    let hay = crate::search::Haystack::new(vt.screen_text().unwrap_or_default());
    (hay, t.elapsed())
}

impl TermThread {
    fn new(
        id: SessionId,
        cfg: &SessionConfig,
        resize: Box<dyn FnMut(Geometry) + Send>,
        writer: Box<dyn Write + Send>,
        frame: Arc<Mutex<Frame>>,
        wake_pending: Arc<AtomicBool>,
        deferred: Arc<AtomicBool>,
        notify: Notify,
    ) -> Result<Self, libghostty_vt::Error> {
        let mut vt = Vt::new(cfg.geometry, cfg.scrollback)?;
        if let Some(c) = &cfg.colors {
            vt.set_colors(c)?;
        }
        if cfg.option_as_alt {
            vt.set_option_as_alt(libghostty_vt::key::OptionAsAlt::True);
        }
        vt.set_cursor_defaults(cfg.cursor)?;
        Ok(Self {
            id,
            vt,
            resize,
            writer,
            frame,
            wake_pending,
            deferred,
            notify,
            osc: OscScanner::default(),
            osc_events: Vec::new(),
            out: Vec::with_capacity(256),
            dirty: true,
            activity: false,
            streaming: false,
            last_publish: Instant::now() - PUBLISH_INTERVAL,
            exited: false,
            pending_resize: None,
            search: None,
        })
    }

    /// How long to wait between publishes right now.
    fn publish_interval(&self) -> Duration {
        if self.wake_pending.load(Ordering::Acquire) {
            // Ask `Session::frame` to tell us when the frame is taken, then
            // look again: it may have been taken in between.
            self.deferred.store(true, Ordering::Release);
            if self.wake_pending.load(Ordering::Acquire) {
                return UNSEEN_INTERVAL;
            }
        }
        PUBLISH_INTERVAL
    }

    fn run(&mut self, mut data_rx: Receiver<Msg>, ctl_rx: Receiver<Msg>) {
        loop {
            // Wait for work; if a publish is pending, only until it's due.
            let timeout = if self.dirty {
                (self.last_publish + self.publish_interval()).saturating_duration_since(Instant::now())
            } else {
                Duration::from_secs(3600)
            };
            let first = if self.streaming {
                // More output is likely on its way: let it queue up instead
                // of being woken for every chunk. Control messages still
                // wake us right away. (Don't wait at all when the last batch
                // ran out of time with output still queued.)
                let wait = if data_rx.is_empty() { timeout.min(LINGER) } else { Duration::ZERO };
                match ctl_rx.recv_timeout(wait) {
                    Ok(m) => Some(m),
                    Err(crossbeam_channel::RecvTimeoutError::Timeout) => None,
                    Err(crossbeam_channel::RecvTimeoutError::Disconnected) => return,
                }
            } else {
                crossbeam_channel::select! {
                    recv(ctl_rx) -> m => match m {
                        Ok(m) => Some(m),
                        Err(_) => return, // Session handle dropped.
                    },
                    recv(data_rx) -> m => match m {
                        Ok(m) => Some(m),
                        Err(_) => {
                            // Reader and waiter are gone; stop polling the channel.
                            data_rx = crossbeam_channel::never();
                            None
                        }
                    },
                    default(timeout) => None,
                }
            };

            let batch_start = Instant::now();
            self.streaming = false;
            if let Some(m) = first {
                if !self.handle(m) {
                    return;
                }
            }
            // Drain whatever else is queued, control messages first.
            let mut handled = 0u32;
            loop {
                handled += 1;
                if handled % BUDGET_CHECK == 0 && batch_start.elapsed() >= BATCH_BUDGET {
                    break;
                }
                let m = match ctl_rx.try_recv() {
                    Ok(m) => m,
                    Err(_) => match data_rx.try_recv() {
                        Ok(m) => m,
                        Err(_) => break,
                    },
                };
                if !self.handle(m) {
                    return;
                }
            }
            self.apply_resize();
            self.flush_writes();

            if self.dirty && self.last_publish.elapsed() >= self.publish_interval() {
                self.publish();
            }
        }
    }

    /// Returns `false` when the thread should exit.
    fn handle(&mut self, m: Msg) -> bool {
        match m {
            Msg::Output(bytes) => {
                if let Some(s) = self.search.as_mut() {
                    s.stale = true;
                }
                self.osc.scan(&bytes, &mut self.osc_events);
                let fx = self.vt.write(&bytes);
                self.out.extend_from_slice(&fx.pty_reply);
                if fx.bell {
                    (self.notify)(self.id, SessionEvent::Bell);
                }
                if fx.title_changed {
                    (self.notify)(self.id, SessionEvent::TitleChanged(self.vt.title()));
                }
                if fx.pwd_changed {
                    (self.notify)(self.id, SessionEvent::PwdChanged(self.vt.pwd()));
                }
                for ev in self.osc_events.drain(..) {
                    (self.notify)(self.id, SessionEvent::Osc(ev));
                }
                self.dirty = true;
                self.activity = true;
                self.streaming = true;
            }
            Msg::Key(k) => {
                if k.action != libghostty_vt::key::Action::Release && !is_modifier(k.key) {
                    self.scroll_to_bottom_if_needed();
                    self.vt.clear_selection();
                    self.dirty = true;
                }
                if let Err(e) = self.vt.encode_key(&k, &mut self.out) {
                    tracing::warn!("key encode failed: {e:?}");
                }
            }
            Msg::Paste(text) => {
                self.scroll_to_bottom_if_needed();
                if let Err(e) = self.vt.encode_paste(&text, &mut self.out) {
                    tracing::warn!("paste encode failed: {e:?}");
                }
            }
            Msg::Text(text) => {
                self.scroll_to_bottom_if_needed();
                self.vt.clear_selection();
                self.dirty = true;
                self.out.extend_from_slice(text.as_bytes());
            }
            Msg::Raw(bytes) => self.out.extend_from_slice(&bytes),
            // Applied after the batch so a drag's burst of sizes becomes one
            // reflow and one SIGWINCH.
            Msg::Resize(g) => self.pending_resize = Some(g),
            Msg::Scroll(s) => {
                self.vt.scroll(s);
                self.dirty = true;
            }
            Msg::Mouse(m) => match self.vt.mouse(&m, &mut self.out) {
                Ok(changed) => self.dirty |= changed,
                Err(e) => tracing::debug!("mouse: {e:?}"),
            },
            Msg::Wheel { lines, x, y, mods } => match self.vt.wheel(lines, x, y, mods, &mut self.out) {
                Ok(changed) => self.dirty |= changed,
                Err(e) => tracing::debug!("wheel: {e:?}"),
            },
            Msg::DragScroll { lines, input } => match self.vt.drag_scroll(lines, &input, &mut self.out) {
                Ok(changed) => self.dirty |= changed,
                Err(e) => tracing::debug!("drag scroll: {e:?}"),
            },
            Msg::SelectionText(reply) => {
                let _ = reply.send(self.vt.selection_text());
            }
            Msg::SelectAll => {
                let _ = self.vt.select_all();
                self.dirty = true;
            }
            Msg::ClearSelection => {
                self.vt.clear_selection();
                self.dirty = true;
            }
            Msg::Clear => {
                // Erase scrollback + screen, then ask the shell to redraw its prompt.
                let _ = self.vt.write(b"\x1b[H\x1b[2J\x1b[3J");
                self.out.push(0x0c);
                self.dirty = true;
            }
            Msg::Colors(c) => {
                if let Err(e) = self.vt.set_colors(&c) {
                    tracing::warn!("set colors failed: {e:?}");
                }
                self.dirty = true;
            }
            Msg::OptionAsAlt(v) => self.vt.set_option_as_alt(if v {
                libghostty_vt::key::OptionAsAlt::True
            } else {
                libghostty_vt::key::OptionAsAlt::False
            }),
            Msg::Search(None) => {
                self.search = None;
                self.dirty = true;
            }
            Msg::Search(Some(query)) => {
                // Re-dump only when output arrived since the last dump.
                let (mut hay, dump_cost) = match self.search.take() {
                    Some(s) if !s.stale => (s.hay, s.dump_cost),
                    _ => timed_dump(&self.vt),
                };
                let matches = hay.find(&query);
                // Start from the match nearest the bottom of the viewport
                // (most recent output), searching upward from there.
                let bottom = self.vt.scrollbar().map(|(_, off, len)| off + len).unwrap_or(u64::MAX);
                let current = matches.iter().rposition(|m| (m.row as u64) < bottom).or(matches.len().checked_sub(1));
                self.search = Some(SearchState { query, hay, matches, current, stale: false, computed: Instant::now(), dump_cost });
                self.reveal_current();
                self.dirty = true;
            }
            Msg::SearchStep(d) => {
                if let Some(s) = self.search.as_mut().filter(|s| !s.matches.is_empty()) {
                    let n = s.matches.len() as isize;
                    // Matches are top-to-bottom; "next" walks up toward older output.
                    let cur = s.current.map_or(n - 1, |c| c as isize);
                    s.current = Some((cur - d).rem_euclid(n) as usize);
                    self.reveal_current();
                    self.dirty = true;
                }
            }
            Msg::HyperlinkAt(x, y, reply) => {
                let _ = reply.send(self.vt.hyperlink_at(x, y));
            }
            Msg::Cursor(d) => {
                if let Err(e) = self.vt.set_cursor_defaults(d) {
                    tracing::warn!("set cursor failed: {e:?}");
                }
                self.dirty = true;
            }
            // Nothing to do: the loop re-evaluates the publish deadline.
            Msg::Eof | Msg::Seen => {}
            Msg::Exited(code) => {
                if !self.exited {
                    self.exited = true;
                    self.publish();
                    (self.notify)(self.id, SessionEvent::Exited(code));
                }
            }
            Msg::Shutdown => return false,
        }
        true
    }

    fn apply_resize(&mut self) {
        let Some(g) = self.pending_resize.take() else { return };
        let cur = self.vt.geometry();
        if (cur.cols, cur.rows, cur.cell_width, cur.cell_height) == (g.cols, g.rows, g.cell_width, g.cell_height) {
            return;
        }
        if let Err(e) = self.vt.resize(g) {
            tracing::warn!("resize failed: {e:?}");
        }
        (self.resize)(g);
        self.dirty = true;
    }

    fn scroll_to_bottom_if_needed(&mut self) {
        let at_bottom = self.vt.scrollbar().is_none_or(|(total, offset, len)| offset + len >= total);
        if !at_bottom {
            self.vt.scroll(ScrollViewport::Bottom);
            self.dirty = true;
        }
    }

    fn flush_writes(&mut self) {
        if self.out.is_empty() || self.exited {
            self.out.clear();
            return;
        }
        if let Err(e) = self.writer.write_all(&self.out).and_then(|_| self.writer.flush()) {
            tracing::debug!("pty write failed: {e}");
        }
        self.out.clear();
    }

    /// Scroll so the selected match is visible (centered when it isn't).
    fn reveal_current(&mut self) {
        let Some(m) = self.search.as_ref().and_then(|s| s.current.map(|i| s.matches[i])) else { return };
        let Some((_, top, len)) = self.vt.scrollbar() else { return };
        let row = m.row as u64;
        if row < top || row >= top + len {
            self.vt.scroll(ScrollViewport::Row(row.saturating_sub(len / 2) as usize));
        }
    }

    /// Re-run a stale search (new output), keeping the selection on the
    /// same match when it still exists.
    fn refresh_search(&mut self) {
        let Some(s) = self.search.as_mut().filter(|s| s.stale && s.computed.elapsed() >= SEARCH_REFRESH.max(s.dump_cost * 25)) else {
            return;
        };
        let keep = s.current.map(|i| s.matches[i]);
        (s.hay, s.dump_cost) = timed_dump(&self.vt);
        s.matches = s.hay.find(&s.query);
        s.current = keep.and_then(|k| s.matches.iter().position(|m| *m == k)).or(s.matches.len().checked_sub(1));
        s.stale = false;
        s.computed = Instant::now();
        self.dirty = true;
    }

    /// Search highlights + status for the visible rows.
    fn search_overlay(&self, f: &mut Frame) -> bool {
        let before = (f.highlights.len(), f.search);
        f.highlights.clear();
        f.search = None;
        if let Some(s) = &self.search {
            f.search = Some(crate::frame::SearchStatus { total: s.matches.len(), current: s.current });
            if let Some((_, top, len)) = self.vt.scrollbar() {
                let start = s.matches.partition_point(|m| (m.row as u64) < top);
                for (i, m) in s.matches.iter().enumerate().skip(start) {
                    if m.row as u64 >= top + len {
                        break;
                    }
                    f.highlights.push(crate::frame::Highlight { row: (m.row as u64 - top) as u16, col: m.col, len: m.len, current: s.current == Some(i) });
                }
            }
        }
        before != (f.highlights.len(), f.search) || self.search.is_some()
    }

    fn publish(&mut self) {
        self.refresh_search();
        let changed = {
            let mut f = self.frame.lock();
            let snap = match self.vt.snapshot_into(&mut f) {
                Ok(c) => c,
                Err(e) => {
                    tracing::warn!("snapshot failed: {e:?}");
                    false
                }
            };
            let overlay = self.search_overlay(&mut f);
            if overlay {
                f.generation += 1;
            }
            snap || overlay
        };
        self.dirty = false;
        self.last_publish = Instant::now();
        if self.activity {
            self.activity = false;
            (self.notify)(self.id, SessionEvent::Activity);
        }
        if changed && !self.wake_pending.swap(true, Ordering::AcqRel) {
            (self.notify)(self.id, SessionEvent::Wake);
        }
    }
}

/// Tiny error helper so the crate doesn't need anyhow.
pub mod anyhow_lite {
    pub type Result<T> = std::result::Result<T, Error>;

    #[derive(Debug)]
    pub struct Error(pub String);

    impl std::fmt::Display for Error {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str(&self.0)
        }
    }

    impl std::error::Error for Error {}

    impl From<std::io::Error> for Error {
        fn from(e: std::io::Error) -> Self {
            Self(e.to_string())
        }
    }

    pub fn msg<E: std::fmt::Display>(e: E) -> Error {
        Error(e.to_string())
    }
}

fn is_modifier(k: crate::input::Key) -> bool {
    use crate::input::Key::*;
    matches!(k, ShiftLeft | ShiftRight | ControlLeft | ControlRight | AltLeft | AltRight | MetaLeft | MetaRight | CapsLock)
}

/// Output handed to a session from code, for a [`Remote`] whose bytes
/// arrive as messages (a websocket, a channel) rather than from a reader.
/// Dropping the sender ends the output.
#[derive(Clone)]
pub struct OutputSender(Sender<Vec<u8>>);

impl OutputSender {
    /// Returns false once the session has gone.
    pub fn send(&self, bytes: Vec<u8>) -> bool {
        self.0.send(bytes).is_ok()
    }
}

/// The reading end of [`output_channel`].
pub struct OutputReader {
    rx: Receiver<Vec<u8>>,
    pending: Vec<u8>,
    at: usize,
}

impl Read for OutputReader {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        while self.at >= self.pending.len() {
            match self.rx.recv() {
                Ok(bytes) => {
                    self.pending = bytes;
                    self.at = 0;
                }
                Err(_) => return Ok(0),
            }
        }
        let n = buf.len().min(self.pending.len() - self.at);
        buf[..n].copy_from_slice(&self.pending[self.at..self.at + n]);
        self.at += n;
        Ok(n)
    }
}

/// A sender for code to push output through, and the reader a [`Remote`]
/// takes as its `output`.
pub fn output_channel() -> (OutputSender, OutputReader) {
    let (tx, rx) = unbounded();
    (OutputSender(tx), OutputReader { rx, pending: Vec::new(), at: 0 })
}

/// Input written by a session, handed to a function (for a [`Remote`]
/// whose input is sent as messages).
pub struct InputFn<F: FnMut(&[u8]) -> bool + Send>(pub F);

impl<F: FnMut(&[u8]) -> bool + Send> Write for InputFn<F> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if (self.0)(buf) { Ok(buf.len()) } else { Err(std::io::Error::new(std::io::ErrorKind::BrokenPipe, "the connection has closed")) }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
