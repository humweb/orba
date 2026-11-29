//! Work done off the UI thread on a view's behalf, without the mistakes
//! that are easy to make by hand: showing the answer to a question that
//! has since been replaced, a "busy" flag that is never cleared, a Cancel
//! button that hides the work but leaves it running.
//!
//! A [`Loader`] holds one thing a view loads. Asking it to load again
//! drops the earlier request, so only the latest answer is ever shown;
//! [`Loader::cancel`] really stops the work.
//!
//! ```
//! use orba::kit::*;
//! use orba::task::Loader;
//! use orba::ui::{Loading, Notice};
//!
//! struct Projects {
//!     list: Entity<Loader<Vec<SharedString>>>,
//! }
//!
//! impl Projects {
//!     fn new(cx: &mut Context<Self>) -> Self {
//!         // The view is redrawn whenever the loader changes.
//!         let list = Loader::new(cx);
//!         let mut this = Self { list };
//!         this.refresh(cx);
//!         this
//!     }
//!
//!     fn refresh(&mut self, cx: &mut Context<Self>) {
//!         self.list.update(cx, |list, cx| {
//!             list.load(cx, async {
//!                 // Read a file, call a server, query a database.
//!                 anyhow::Ok(vec!["Atlas".into(), "Harbor".into()])
//!             })
//!         });
//!     }
//! }
//!
//! impl Render for Projects {
//!     fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
//!         let list = self.list.read(cx);
//!         if let Some(error) = list.error() {
//!             return Notice::error("projects-error", error.clone()).into_any_element();
//!         }
//!         match list.value() {
//!             // What was loaded stays on screen while it is loaded again.
//!             Some(projects) => div().children(projects.clone()).into_any_element(),
//!             None => Loading::new("Loading projects…").into_any_element(),
//!         }
//!     }
//! }
//! ```
//!
//! Work that needs Tokio (HTTP, the database drivers) is wrapped in
//! [`orba::ai::on_runtime`](orba_ai::on_runtime) before it is handed to
//! `load`; dropping it there stops it too.

use std::future::Future;
use std::time::Duration;

use gpui_kit::{App, AppContext as _, Context, Entity, EventEmitter, SharedString, Task};

/// One thing a view loads: its value once there is one, the error if the
/// last attempt failed, and whether an attempt is under way.
pub struct Loader<T> {
    value: Option<T>,
    error: Option<SharedString>,
    /// The attempt under way. Dropping it stops the work.
    task: Option<Task<()>>,
    /// Counts attempts, so an answer can tell whether it is still wanted.
    attempt: u64,
}

/// Emitted when an attempt ends, for a view that must do more than draw
/// the result: `cx.subscribe(&loader, |this, _, event: &Finished, cx| ..)`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Finished {
    /// The value is ready.
    Loaded,
    /// The attempt failed; [`Loader::error`] says why.
    Failed,
}

impl<T: 'static> EventEmitter<Finished> for Loader<T> {}

impl<T: Send + 'static> Loader<T> {
    /// A loader with nothing in it, which redraws the view that made it
    /// whenever it changes.
    pub fn new<V: 'static>(cx: &mut Context<V>) -> Entity<Self> {
        let loader = cx.new(|_| Self { value: None, error: None, task: None, attempt: 0 });
        cx.observe(&loader, |_, _, cx| cx.notify()).detach();
        loader
    }

    /// Starts loading. An attempt already under way is stopped, and its
    /// answer, should it have been about to arrive, is never used. The
    /// value from before stays until the new one arrives.
    ///
    /// `work` runs off the UI thread.
    pub fn load(&mut self, cx: &mut Context<Self>, work: impl Future<Output = anyhow::Result<T>> + Send + 'static) {
        self.attempt += 1;
        let attempt = self.attempt;
        self.error = None;
        let work = cx.background_spawn(work);
        self.task = Some(cx.spawn(async move |this, cx| {
            let outcome = work.await;
            let _ = this.update(cx, |this, cx| {
                // Replaced or cancelled while the answer was on its way.
                if this.attempt != attempt {
                    return;
                }
                this.task = None;
                match outcome {
                    Ok(value) => {
                        this.value = Some(value);
                        cx.emit(Finished::Loaded);
                    }
                    Err(error) => {
                        this.error = Some(format!("{error:#}").into());
                        cx.emit(Finished::Failed);
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Stops the attempt under way, if there is one. The work itself is
    /// dropped, not just ignored. The value from before is kept.
    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        if self.task.take().is_some() {
            self.attempt += 1;
            cx.notify();
        }
    }

    /// Sets the value without loading it, as after the user edits it.
    pub fn set(&mut self, value: T, cx: &mut Context<Self>) {
        self.cancel(cx);
        self.value = Some(value);
        self.error = None;
        cx.notify();
    }

    /// Puts the loader in its failed state with this message, for a
    /// failure found before there was any work to start, such as a file
    /// that could not be chosen.
    pub fn fail(&mut self, message: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.cancel(cx);
        self.error = Some(message.into());
        cx.emit(Finished::Failed);
        cx.notify();
    }

    /// Takes the value out, leaving the loader empty: for a view that
    /// keeps what was loaded itself, so it is not held twice.
    pub fn take(&mut self) -> Option<T> {
        self.value.take()
    }

    /// Empties the loader and stops any attempt.
    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.cancel(cx);
        self.value = None;
        self.error = None;
        cx.notify();
    }
}

impl<T> Loader<T> {
    /// What was loaded last, if anything has been. It is still there
    /// while a newer attempt is under way and after one fails.
    pub fn value(&self) -> Option<&T> {
        self.value.as_ref()
    }

    /// Why the last attempt failed. `None` once another is started.
    pub fn error(&self) -> Option<&SharedString> {
        self.error.as_ref()
    }

    /// Whether an attempt is under way: for a spinner, or to disable the
    /// button that started it.
    pub fn is_loading(&self) -> bool {
        self.task.is_some()
    }
}

/// One action a view carries out off the UI thread: saving, importing,
/// sending. Unlike a [`Loader`], an action under way is never replaced:
/// [`Job::start`] refuses while one is running, because a save must not
/// be dropped half done for the sake of a second click.
///
/// ```
/// use orba::kit::*;
/// use orba::task::{Finished, Job};
/// use orba::ui::button::{Button, ButtonVariants as _};
///
/// struct Editor {
///     save: Entity<Job<usize>>,
/// }
///
/// impl Editor {
///     fn new(cx: &mut Context<Self>) -> Self {
///         let save = Job::new(cx);
///         // Say how it went once it ends.
///         cx.subscribe(&save, |this: &mut Self, save, event: &Finished, cx| {
///             if *event == Finished::Loaded {
///                 let _rows = save.update(cx, |save, _| save.take());
///             }
///         })
///         .detach();
///         Self { save }
///     }
/// }
///
/// impl Render for Editor {
///     fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
///         let busy = self.save.read(cx).is_running();
///         // The button shows it is busy and cannot be pressed twice.
///         Button::new("save").primary().label("Save").loading(busy).on_click(cx.listener(|this, _, _, cx| {
///             this.save.update(cx, |save, cx| save.start(cx, async { anyhow::Ok(3) }));
///         }))
///     }
/// }
/// ```
pub struct Job<T> {
    result: Option<T>,
    error: Option<SharedString>,
    running: bool,
    doing: Option<SharedString>,
}

impl<T: 'static> EventEmitter<Finished> for Job<T> {}

impl<T: Send + 'static> Job<T> {
    /// A job that has not run, which redraws the view that made it
    /// whenever it changes.
    pub fn new<V: 'static>(cx: &mut Context<V>) -> Entity<Self> {
        let job = cx.new(|_| Self { result: None, error: None, running: false, doing: None });
        cx.observe(&job, |_, _, cx| cx.notify()).detach();
        job
    }

    /// Starts the action, unless one is still running. Returns whether it
    /// started. `work` runs off the UI thread and runs to its end even if
    /// the view that started it is closed meanwhile: nothing but the app
    /// quitting stops it.
    pub fn start(&mut self, cx: &mut Context<Self>, work: impl Future<Output = anyhow::Result<T>> + Send + 'static) -> bool {
        self.begin(None, cx, work)
    }

    /// [`Self::start`], saying what is being done ("Pulling…"), for a job
    /// that does several kinds of thing: [`Self::doing`] gives it back
    /// while the job runs.
    pub fn start_as(&mut self, doing: impl Into<SharedString>, cx: &mut Context<Self>, work: impl Future<Output = anyhow::Result<T>> + Send + 'static) -> bool {
        self.begin(Some(doing.into()), cx, work)
    }

    fn begin(&mut self, doing: Option<SharedString>, cx: &mut Context<Self>, work: impl Future<Output = anyhow::Result<T>> + Send + 'static) -> bool {
        if self.running {
            return false;
        }
        self.doing = doing;
        self.error = None;
        self.result = None;
        self.running = true;
        let work = cx.background_spawn(work);
        // Detached, so the work is not dropped along with the job when
        // its view closes; only the report back is lost then.
        cx.spawn(async move |this, cx| {
            let outcome = work.await;
            let _ = this.update(cx, |this, cx| {
                this.running = false;
                this.doing = None;
                match outcome {
                    Ok(result) => {
                        this.result = Some(result);
                        cx.emit(Finished::Loaded);
                    }
                    Err(error) => {
                        this.error = Some(format!("{error:#}").into());
                        cx.emit(Finished::Failed);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
        true
    }

    /// What the last run returned, taken out. `None` if it has not
    /// finished, failed, or was already taken.
    pub fn take(&mut self) -> Option<T> {
        self.result.take()
    }
}

impl<T> Job<T> {
    /// Whether the action is under way.
    pub fn is_running(&self) -> bool {
        self.running
    }

    /// Why the last run failed. `None` once another is started.
    pub fn error(&self) -> Option<&SharedString> {
        self.error.as_ref()
    }

    /// What the job under way said it is doing, if it said.
    pub fn doing(&self) -> Option<&SharedString> {
        self.doing.as_ref()
    }
}

/// Runs something a moment after the last of a run of events, such as
/// searching once the user stops typing rather than on every key.
///
/// ```
/// use std::time::Duration;
/// use orba::kit::*;
/// use orba::task::Debounce;
///
/// struct Search {
///     typed: Debounce,
///     searches: usize,
/// }
///
/// impl Search {
///     fn on_typed(&mut self, cx: &mut Context<Self>) {
///         self.typed.after(Duration::from_millis(250), cx, |this: &mut Self, cx| {
///             this.searches += 1;
///             cx.notify();
///         });
///     }
/// }
/// ```
#[derive(Default)]
pub struct Debounce {
    waiting: Option<Task<()>>,
}

impl Debounce {
    pub fn new() -> Self {
        Self::default()
    }

    /// Runs `then` on the view after `wait`, unless this is called again
    /// first, in which case the wait starts over.
    pub fn after<V: 'static>(&mut self, wait: Duration, cx: &mut Context<V>, then: impl FnOnce(&mut V, &mut Context<V>) + 'static) {
        self.waiting = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let _ = this.update(cx, then);
        }));
    }

    /// Drops what is waiting to run.
    pub fn cancel(&mut self) {
        self.waiting = None;
    }
}

/// Runs `work` off the UI thread and hands its result to `then` on the
/// app. For one-off work that no view waits on; a view that shows the
/// result uses a [`Loader`].
pub fn background<T: Send + 'static>(cx: &mut App, work: impl Future<Output = T> + Send + 'static, then: impl FnOnce(T, &mut App) + 'static) {
    let work = cx.background_spawn(work);
    cx.spawn(async move |cx| {
        let result = work.await;
        let _ = cx.update(|cx| then(result, cx));
    })
    .detach();
}
