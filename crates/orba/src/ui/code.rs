//! [`CodeView`]: text to read or edit in a code editor, with the things an
//! app editing a document needs around it (whether it has changed since it
//! was saved, Cmd-S to save, problems marked at their lines). [`DiffView`]:
//! two versions of a text side by side or in one column.
//!
//! Highlighting needs Orba's `code` feature and the language's GPUI Kit
//! feature (`tree-sitter-yaml` and so on); without them the text is plain.

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::diff::{Diff, DiffFile, DiffMode, DiffState};
use gpui_kit::component::highlighter::{Diagnostic, DiagnosticSeverity};
use gpui_kit::component::input::{Editor, EditorState, InputEvent, Position, TabSize};
use gpui_kit::*;

/// The key context a code view sets; Cmd-S (Ctrl-S elsewhere) is bound in it.
pub const CODE_CONTEXT: &str = "OrbaCode";

actions!(orba_code, [SaveCode]);

/// Binds Cmd-S in code views. `orba::app::init` calls it.
pub fn init(cx: &mut App) {
    cx.bind_keys([KeyBinding::new(if cfg!(target_os = "macos") { "cmd-s" } else { "ctrl-s" }, SaveCode, Some(CODE_CONTEXT))]);
}

/// How every code view shows text: set with [`set_options`] (an app's
/// settings, say); open code views follow at once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CodeOptions {
    /// Numbers the lines in the gutter.
    pub line_numbers: bool,
    /// Spaces a Tab inserts and an indent level takes.
    pub tab_size: usize,
}

impl Default for CodeOptions {
    fn default() -> Self {
        Self { line_numbers: true, tab_size: 2 }
    }
}

impl Global for CodeOptions {}

/// Sets how every code view shows text; open ones follow.
pub fn set_options(options: CodeOptions, cx: &mut App) {
    if cx.try_global::<CodeOptions>() != Some(&options) {
        cx.set_global(options);
    }
}

/// The code views' options (the defaults until [`set_options`] is called).
pub fn options(cx: &App) -> CodeOptions {
    cx.try_global::<CodeOptions>().copied().unwrap_or_default()
}

fn apply(editor: &Entity<EditorState>, options: CodeOptions, window: &mut Window, cx: &mut App) {
    editor.update(cx, |editor, cx| {
        editor.set_line_number(options.line_numbers, window, cx);
        editor.set_tab_size(TabSize { tab_size: options.tab_size.clamp(1, 16), hard_tabs: false }, cx);
    });
}

/// How bad a [`Problem`] is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warning,
    Info,
}

/// Something wrong with the text, at a place in it: a parse error, a
/// value a schema refuses.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Problem {
    /// Zero-based line.
    pub line: u32,
    /// Zero-based column, in characters.
    pub column: u32,
    pub message: SharedString,
    pub severity: Severity,
}

impl Problem {
    /// An error at a line and column (both from zero).
    pub fn error(line: u32, column: u32, message: impl Into<SharedString>) -> Self {
        Self { line, column, message: message.into(), severity: Severity::Error }
    }

    pub fn severity(mut self, severity: Severity) -> Self {
        self.severity = severity;
        self
    }
}

/// What a code view tells the view it is in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CodeEvent {
    /// The text was edited.
    Changed,
    /// The user asked to save (Cmd-S). Read [`CodeView::text`], save it, and
    /// call [`CodeView::mark_saved`] once it is saved.
    Save,
}

pub struct CodeView {
    editor: Entity<EditorState>,
    /// The text as last saved (or as given), to tell whether it has changed.
    saved: SharedString,
    read_only: bool,
    _subscriptions: [Subscription; 2],
}

impl EventEmitter<CodeEvent> for CodeView {}

impl Focusable for CodeView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.editor.read(cx).focus_handle(cx)
    }
}

impl CodeView {
    /// An editor for text in `language` (`"yaml"`, `"json"`, `"rust"` …),
    /// starting with `text`, which counts as saved.
    pub fn new(language: impl Into<SharedString>, text: impl Into<SharedString>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let text: SharedString = text.into();
        let language = language.into();
        let options = options(cx);
        let editor = cx.new(|cx| {
            let mut editor = EditorState::new(window, cx)
                .language(language)
                .line_number(options.line_numbers)
                .tab_size(TabSize { tab_size: options.tab_size.clamp(1, 16), hard_tabs: false })
                .soft_wrap(false);
            editor.set_value(text.clone(), window, cx);
            editor
        });
        let changes = cx.subscribe(&editor, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.emit(CodeEvent::Changed);
                cx.notify();
            }
        });
        let follow = cx.observe_global_in::<CodeOptions>(window, |this: &mut Self, window, cx| apply(&this.editor, self::options(cx), window, cx));
        Self { editor, saved: text, read_only: false, _subscriptions: [changes, follow] }
    }

    /// Shows the text without letting it be changed.
    pub fn read_only(mut self, read_only: bool) -> Self {
        self.read_only = read_only;
        self
    }

    pub fn set_read_only(&mut self, read_only: bool, cx: &mut Context<Self>) {
        self.read_only = read_only;
        self.editor.update(cx, |editor, cx| editor.set_readonly(read_only, cx));
        cx.notify();
    }

    /// The text as it is now.
    pub fn text(&self, cx: &App) -> SharedString {
        self.editor.read(cx).value()
    }

    /// Replaces the text, which then counts as saved: a document loaded
    /// again. Edits and their undo history are dropped.
    pub fn set_text(&mut self, text: impl Into<SharedString>, window: &mut Window, cx: &mut Context<Self>) {
        let text: SharedString = text.into();
        self.saved = text.clone();
        self.editor.update(cx, |editor, cx| editor.set_value(text, window, cx));
        cx.notify();
    }

    /// Whether the text differs from what was last saved or given.
    pub fn is_modified(&self, cx: &App) -> bool {
        self.text(cx) != self.saved
    }

    /// The text that was last saved or given.
    pub fn saved_text(&self) -> &SharedString {
        &self.saved
    }

    /// Records that what is now in the editor has been saved.
    pub fn mark_saved(&mut self, cx: &mut Context<Self>) {
        self.saved = self.text(cx);
        cx.notify();
    }

    /// Marks problems at their places in the text, replacing those marked
    /// before. An empty list clears them.
    pub fn set_problems(&mut self, problems: &[Problem], cx: &mut Context<Self>) {
        self.editor.update(cx, |editor, cx| {
            let text = editor.text().clone();
            if let Some(set) = editor.diagnostics_mut() {
                set.reset(&text);
                for problem in problems {
                    let start = Position { line: problem.line, character: problem.column };
                    // To the end of the line: the editor clamps it.
                    let end = Position { line: problem.line, character: u32::MAX };
                    let severity = match problem.severity {
                        Severity::Error => DiagnosticSeverity::Error,
                        Severity::Warning => DiagnosticSeverity::Warning,
                        Severity::Info => DiagnosticSeverity::Info,
                    };
                    set.push(Diagnostic::new(start..end, problem.message.clone()).with_severity(severity));
                }
            }
            cx.notify();
        });
    }

    /// The problems marked now, as (line, message).
    pub fn problems(&self, cx: &App) -> Vec<(u32, SharedString)> {
        let editor = self.editor.read(cx);
        let Some(set) = editor.diagnostics() else { return Vec::new() };
        set.iter().map(|entry| (entry.diagnostic.range.start.line, entry.diagnostic.message.clone())).collect()
    }

    /// The editor underneath, for what this view does not offer.
    pub fn editor(&self) -> &Entity<EditorState> {
        &self.editor
    }

    fn save(&mut self, _: &SaveCode, _: &mut Window, cx: &mut Context<Self>) {
        if !self.read_only {
            cx.emit(CodeEvent::Save);
        }
    }
}

impl Render for CodeView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("orba-code")
            .key_context(CODE_CONTEXT)
            .on_action(cx.listener(Self::save))
            .size_full()
            .font_family(cx.theme().mono_font_family.clone())
            .child(Editor::new(&self.editor).readonly(self.read_only).bordered(false).h_full())
    }
}

/// Two versions of a text compared: what was there before and what is
/// there now, side by side or in one column.
pub struct DiffView {
    state: Entity<DiffState>,
    changes: usize,
}

impl DiffView {
    /// Compares `before` with `after`, naming the text `name` in the
    /// heading (a file name, `deployment/web`).
    pub fn new(name: &str, before: &str, after: &str, side_by_side: bool, cx: &mut Context<Self>) -> Self {
        let patch = unified_diff(name, before, after);
        let files = DiffFile::parse(&patch).unwrap_or_default();
        let changes = changed_lines(before, after);
        let mode = if side_by_side { DiffMode::Split } else { DiffMode::Unified };
        let state = cx.new(|cx| DiffState::new(files, cx).with_mode(mode));
        Self { state, changes }
    }

    /// How many lines were added or removed.
    pub fn changes(&self) -> usize {
        self.changes
    }
}

impl Render for DiffView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().id("orba-diff").size_full().child(Diff::new(&self.state).line_number(true))
    }
}

/// The two texts as a unified diff (what `diff -u` writes), with all the
/// context around each change.
pub fn unified_diff(name: &str, before: &str, after: &str) -> String {
    similar::TextDiff::from_lines(before, after).unified_diff().context_radius(3).header(&format!("a/{name}"), &format!("b/{name}")).to_string()
}

/// How many lines one text adds to or removes from the other.
pub fn changed_lines(before: &str, after: &str) -> usize {
    similar::TextDiff::from_lines(before, after).iter_all_changes().filter(|change| change.tag() != similar::ChangeTag::Equal).count()
}
