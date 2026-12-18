//! A log viewer: a long, fast-moving list of lines that follows its end.
//!
//! Lines are drawn only when on screen, so the view stays quick however
//! much it holds, and it holds a fixed number: once full, the oldest lines
//! are dropped as new ones arrive, so a stream left running for days does
//! not eat the machine's memory.
//!
//! ```no_run
//! use orba::kit::{AppContext as _, Context, Window};
//! use orba::logs::LogView;
//!
//! # struct Page;
//! # fn build(window: &mut Window, cx: &mut Context<Page>) {
//! let logs = cx.new(|cx| LogView::new(window, cx));
//! logs.update(cx, |logs, cx| logs.push("2026-11-27T10:00:01Z INFO server listening on :8080", cx));
//! # }
//! ```

use std::collections::VecDeque;
use std::ops::Range;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, Selectable as _, Sizable as _, StyledExt as _};
use gpui_kit::*;
use gpui_kit::prelude::FluentBuilder as _;

/// How many lines a view keeps unless told otherwise.
const DEFAULT_CAPACITY: usize = 50_000;

/// A scrolling view of log lines with a search box and a follow switch.
pub struct LogView {
    lines: VecDeque<SharedString>,
    /// The lines the search leaves showing, oldest first.
    shown: VecDeque<SharedString>,
    capacity: usize,
    /// What to search for, in lower case.
    filter: String,
    /// Whether the view keeps its end in sight as lines arrive.
    follow: bool,
    /// How many lines have been dropped to stay within the capacity.
    dropped: usize,
    /// Whether long lines wrap (then lines differ in height, and `wrapped` lays them out).
    wrap: bool,
    search: Entity<InputState>,
    scroll: UniformListScrollHandle,
    /// The shown lines' layout when they wrap, kept in step with `shown`.
    wrapped: ListState,
    /// The file name offered when the lines are saved; no Save button without one.
    save_name: Option<SharedString>,
    /// Taken by a press on the lines (GPUI focuses the element tracking it), so Cmd-C copies the lines
    /// selected rather than going to whatever had the focus, in a window with or without a shell.
    focus: FocusHandle,
    _subscription: Subscription,
}

impl Focusable for LogView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl LogView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(crate::locale::t("orba.logs.filter")));
        let subscription = cx.subscribe(&search, |this, search, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                let text = search.read(cx).value().to_string();
                this.set_filter(&text, cx);
            }
        });
        Self {
            lines: VecDeque::new(),
            shown: VecDeque::new(),
            capacity: DEFAULT_CAPACITY,
            filter: String::new(),
            follow: true,
            dropped: 0,
            wrap: false,
            search,
            scroll: UniformListScrollHandle::new(),
            wrapped: ListState::new(0, ListAlignment::Top, px(200.)),
            focus: cx.focus_handle(),
            save_name: None,
            _subscription: subscription,
        }
    }

    /// The most lines kept, 50,000 unless set. Older lines are dropped.
    pub fn capacity(mut self, lines: usize) -> Self {
        self.capacity = lines.max(1);
        self
    }

    fn matches(&self, line: &str) -> bool {
        self.filter.is_empty() || line.to_lowercase().contains(&self.filter)
    }

    fn add(&mut self, line: SharedString) {
        if self.lines.len() == self.capacity {
            if let Some(oldest) = self.lines.pop_front() {
                self.dropped += 1;
                if self.matches(&oldest) {
                    self.shown.pop_front();
                    self.wrapped.splice(0..1, 0);
                }
            }
        }
        if self.matches(&line) {
            self.shown.push_back(line.clone());
            let end = self.shown.len() - 1;
            self.wrapped.splice(end..end, 1);
        }
        self.lines.push_back(line);
    }

    fn after_change(&mut self, cx: &mut Context<Self>) {
        if self.follow {
            self.scroll.scroll_to_bottom();
            self.wrapped.scroll_to_end();
        }
        cx.notify();
    }

    /// Adds a line at the end. Text with line breaks becomes several lines.
    pub fn push(&mut self, text: impl AsRef<str>, cx: &mut Context<Self>) {
        for line in text.as_ref().lines() {
            self.add(line.to_owned().into());
        }
        self.after_change(cx);
    }

    /// Adds many lines at once, which is quicker than pushing each.
    pub fn extend<T: AsRef<str>>(&mut self, lines: impl IntoIterator<Item = T>, cx: &mut Context<Self>) {
        for text in lines {
            for line in text.as_ref().lines() {
                self.add(line.to_owned().into());
            }
        }
        self.after_change(cx);
    }

    /// Removes every line.
    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.lines.clear();
        self.shown.clear();
        self.wrapped.reset(0);
        self.dropped = 0;
        cx.notify();
    }

    /// Shows only the lines containing `text`, in any case.
    pub fn set_filter(&mut self, text: &str, cx: &mut Context<Self>) {
        self.filter = text.trim().to_lowercase();
        self.shown = self.lines.iter().filter(|line| self.matches(line)).cloned().collect();
        self.wrapped.reset(self.shown.len());
        self.after_change(cx);
    }

    /// Whether the view keeps up with new lines. On to begin with.
    pub fn set_follow(&mut self, follow: bool, cx: &mut Context<Self>) {
        self.follow = follow;
        self.after_change(cx);
    }

    pub fn is_following(&self) -> bool {
        self.follow
    }

    /// How many lines are held.
    pub fn len(&self) -> usize {
        self.lines.len()
    }

    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    /// How many older lines were dropped to make room.
    pub fn dropped(&self) -> usize {
        self.dropped
    }

    /// The lines the search leaves showing, oldest first.
    pub fn shown(&self) -> Vec<SharedString> {
        self.shown.iter().cloned().collect()
    }

    /// Every line held (whatever the search), one per line: to save or copy.
    pub fn text(&self) -> String {
        let mut text = String::new();
        for line in &self.lines {
            text.push_str(line);
            text.push('\n');
        }
        text
    }

    /// Whether long lines wrap instead of running off the right. Off to begin with.
    pub fn set_wrap(&mut self, wrap: bool, cx: &mut Context<Self>) {
        self.wrap = wrap;
        self.wrapped.reset(self.shown.len());
        self.after_change(cx);
    }

    pub fn is_wrapping(&self) -> bool {
        self.wrap
    }

    /// Offers to save every line held to a file, suggesting `name` (`web-1-nginx.log`): a Save
    /// button in the bar asks where, writes the file and says how it went.
    pub fn set_save_name(&mut self, name: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.save_name = Some(name.into());
        cx.notify();
    }

    /// Asks where to save every line held, then writes them there.
    pub fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.text();
        let name = self.save_name.clone().unwrap_or_else(|| "log.txt".into());
        let home = std::env::home_dir().unwrap_or_default();
        let chosen = cx.prompt_for_new_path(&home, Some(&name));
        cx.spawn_in(window, async move |_, cx| {
            let Ok(Ok(Some(path))) = chosen.await else { return };
            let written = cx.background_spawn({
                let path = path.clone();
                async move { std::fs::write(path, text) }
            });
            let result = written.await;
            let _ = cx.update(|window, cx| match result {
                Ok(()) => crate::notify::success(crate::t!("orba.logs.saved", path = path.display().to_string()), window, cx),
                Err(error) => crate::notify::error(crate::t!("orba.logs.not_saved", error = error.to_string()), window, cx),
            });
        })
        .detach();
    }

    /// The lines the search leaves showing, one per line: what the Copy button copies.
    pub fn shown_text(&self) -> String {
        self.shown.iter().map(|line| line.as_ref()).collect::<Vec<_>>().join("\n")
    }

    /// A line, coloured so trouble stands out without the app having to parse anything. It can be
    /// selected with the mouse, with the lines around it, and copied (Cmd-C).
    fn line(index: usize, line: SharedString, cx: &App) -> Div {
        let theme = cx.theme();
        let upper = line.to_uppercase();
        let color = if upper.contains("ERROR") || upper.contains("FATAL") || upper.contains("PANIC") {
            theme.danger
        } else if upper.contains("WARN") {
            theme.warning
        } else {
            theme.foreground
        };
        div().px_3().text_color(color).child(gpui_kit::base::SelectableText::new(("orba-log-line", index), line).document_order(index as u64))
    }

    fn render_lines(&mut self, range: Range<usize>, _: &mut Window, cx: &mut Context<Self>) -> Vec<Div> {
        range.filter_map(|index| self.shown.get(index).cloned().map(|line| Self::line(index, line, cx).whitespace_nowrap())).collect()
    }
}

impl Render for LogView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        use crate::locale::{number, plural, plural_with};
        let theme = cx.theme();
        let summary = match (self.shown.len() == self.lines.len(), self.dropped) {
            (true, 0) => plural("orba.logs.lines", self.lines.len() as u64),
            (true, dropped) => plural_with("orba.logs.lines_dropped", self.lines.len() as u64, &[("dropped", &number(dropped as i64))]),
            (false, _) => plural_with("orba.logs.lines_shown", self.lines.len() as u64, &[("shown", &number(self.shown.len() as i64))]),
        };
        let mono = theme.mono_font_family.clone();
        let follow = Button::new("orba-logs-follow").small().label(crate::locale::t(if self.follow { "orba.logs.following" } else { "orba.logs.follow" }));
        let follow = if self.follow { follow.primary() } else { follow };
        div()
            .v_flex()
            .size_full()
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_1p5()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(div().flex_1().child(Input::new(&self.search).id("orba-logs-filter").small()))
                    .child(
                        div()
                            .id("orba-logs-count")
                            .test_support()
                            .aria_label(summary.clone())
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(summary),
                    )
                    .child(follow.on_click(cx.listener(|this, _, _, cx| {
                        let follow = !this.follow;
                        this.set_follow(follow, cx);
                    })))
                    .child(Button::new("orba-logs-wrap").small().ghost().label(crate::locale::t("orba.logs.wrap")).selected(self.wrap).on_click(cx.listener(|this, _, _, cx| {
                        let wrap = !this.wrap;
                        this.set_wrap(wrap, cx);
                    })))
                    .child(Button::new("orba-logs-copy").small().ghost().label(crate::locale::t("orba.logs.copy")).tooltip(crate::locale::t("orba.logs.copy_tip")).on_click(cx.listener(|this, _, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(this.shown_text()));
                    })))
                    .when(self.save_name.is_some(), |bar| {
                        bar.child(Button::new("orba-logs-save").small().ghost().icon(crate::icons::Lucide::Download).tooltip(crate::locale::t("orba.logs.save")).on_click(cx.listener(|this, _, window, cx| this.save(window, cx))))
                    })
                    .child(Button::new("orba-logs-clear").small().ghost().label(crate::locale::t("orba.logs.clear")).on_click(cx.listener(|this, _, _, cx| this.clear(cx)))),
            )
            .child(div().id("orba-logs-lines-area").track_focus(&self.focus).flex_1().min_h_0().v_flex().child(if self.wrap {
                let view = cx.entity().downgrade();
                // A list's rows don't take the list's text style: each line is given it.
                let font = mono.clone();
                list(self.wrapped.clone(), move |index, _, cx| {
                    let line = view.upgrade().and_then(|view| view.read(cx).shown.get(index).cloned()).unwrap_or_default();
                    Self::line(index, line, cx).font_family(font.clone()).text_xs().into_any_element()
                })
                .flex_1()
                .min_h_0()
                .py_1()
                .font_family(mono)
                .text_xs()
                .into_any_element()
            } else {
                uniform_list("orba-logs-lines", self.shown.len(), cx.processor(Self::render_lines))
                    .track_scroll(&self.scroll)
                    .flex_1()
                    .min_h_0()
                    .py_1()
                    .font_family(mono)
                    .text_xs()
                    .into_any_element()
            }))
    }
}
