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

actions!(orba_code, [SaveCode, ToggleComment, MoveLinesUp, MoveLinesDown, DuplicateLines, DeleteLines, GoToLine, SelectNextOccurrence]);

/// Binds the code views' keys (Cmd is Ctrl off macOS): Cmd-S saves, Cmd-/
/// toggles a line comment, Alt-Up and Alt-Down move lines, Cmd-Shift-D
/// duplicates and Cmd-Shift-K deletes them, Ctrl-G goes to a line and Cmd-D
/// selects the next occurrence. Find (Cmd-F), replace (Cmd-Shift-F, Ctrl-H
/// elsewhere), undo, extra cursors (Cmd-Alt-Up/Down) and folding are the
/// editor's own. `orba::app::init` calls it.
pub fn init(cx: &mut App) {
    let mac = cfg!(target_os = "macos");
    let cmd = |on_mac: &'static str, elsewhere: &'static str| if mac { on_mac } else { elsewhere };
    cx.bind_keys([
        KeyBinding::new(cmd("cmd-s", "ctrl-s"), SaveCode, Some(CODE_CONTEXT)),
        KeyBinding::new(cmd("cmd-/", "ctrl-/"), ToggleComment, Some(CODE_CONTEXT)),
        KeyBinding::new("alt-up", MoveLinesUp, Some(CODE_CONTEXT)),
        KeyBinding::new("alt-down", MoveLinesDown, Some(CODE_CONTEXT)),
        KeyBinding::new(cmd("cmd-shift-d", "ctrl-shift-d"), DuplicateLines, Some(CODE_CONTEXT)),
        KeyBinding::new(cmd("cmd-shift-k", "ctrl-shift-k"), DeleteLines, Some(CODE_CONTEXT)),
        KeyBinding::new("ctrl-g", GoToLine, Some(CODE_CONTEXT)),
        KeyBinding::new(cmd("cmd-d", "ctrl-d"), SelectNextOccurrence, Some(CODE_CONTEXT)),
    ]);
}

/// How every code view shows text: set with [`set_options`] (an app's
/// settings, say); open code views follow at once.
#[derive(Clone, Debug, PartialEq)]
pub struct CodeOptions {
    /// Numbers the lines in the gutter.
    pub line_numbers: bool,
    /// Spaces a Tab inserts and an indent level takes.
    pub tab_size: usize,
    /// Wraps long lines at the view's edge instead of scrolling sideways.
    pub soft_wrap: bool,
    /// The font, instead of the theme's monospace font.
    pub font_family: Option<SharedString>,
    /// The font size, instead of the theme's monospace size.
    pub font_size: Option<Pixels>,
}

impl Default for CodeOptions {
    fn default() -> Self {
        Self { line_numbers: true, tab_size: 2, soft_wrap: false, font_family: None, font_size: None }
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
    cx.try_global::<CodeOptions>().cloned().unwrap_or_default()
}

fn apply(editor: &Entity<EditorState>, options: CodeOptions, window: &mut Window, cx: &mut App) {
    editor.update(cx, |editor, cx| {
        editor.set_line_number(options.line_numbers, window, cx);
        editor.set_tab_size(TabSize { tab_size: options.tab_size.clamp(1, 16), hard_tabs: false }, cx);
        editor.set_soft_wrap(options.soft_wrap, window, cx);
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
    /// What the text is written in, for its comment token.
    language: SharedString,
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
        let language: SharedString = language.into();
        let language_name = language.clone();
        let options = options(cx);
        let editor = cx.new(|cx| {
            let mut editor = EditorState::new(window, cx)
                .language(language)
                .line_number(options.line_numbers)
                .tab_size(TabSize { tab_size: options.tab_size.clamp(1, 16), hard_tabs: false })
                .indent_guides(true)
                .searchable(true)
                .soft_wrap(options.soft_wrap);
            editor.set_value(text.clone(), window, cx);
            editor
        });
        let changes = cx.subscribe(&editor, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.emit(CodeEvent::Changed);
                cx.notify();
            }
        });
        let follow = cx.observe_global_in::<CodeOptions>(window, |this: &mut Self, window, cx| {
            apply(&this.editor, self::options(cx), window, cx);
            // The font is drawn from the options: draw again.
            cx.notify();
        });
        Self { editor, language: language_name, saved: text, read_only: false, _subscriptions: [changes, follow] }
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

    /// Makes a line command's change as one step to undo.
    fn apply_edit(&mut self, edit: Option<super::code_edits::Edit>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = edit.filter(|_| !self.read_only) else { return };
        self.editor.update(cx, |editor, cx| {
            editor.set_selected_range(edit.range, cx);
            editor.replace(edit.text, window, cx);
            editor.set_selected_range(edit.selection, cx);
        });
    }

    /// The text and the selection, for a line command.
    fn text_and_selection(&self, cx: &App) -> (String, std::ops::Range<usize>) {
        let editor = self.editor.read(cx);
        (editor.text().to_string(), editor.selected_range())
    }

    fn toggle_comment(&mut self, _: &ToggleComment, window: &mut Window, cx: &mut Context<Self>) {
        let Some(token) = super::code_edits::comment_token(&self.language) else { return };
        let (text, selection) = self.text_and_selection(cx);
        self.apply_edit(Some(super::code_edits::toggle_comment(&text, &selection, token)), window, cx);
    }

    fn move_lines_up(&mut self, _: &MoveLinesUp, window: &mut Window, cx: &mut Context<Self>) {
        let (text, selection) = self.text_and_selection(cx);
        self.apply_edit(super::code_edits::move_lines(&text, &selection, true), window, cx);
    }

    fn move_lines_down(&mut self, _: &MoveLinesDown, window: &mut Window, cx: &mut Context<Self>) {
        let (text, selection) = self.text_and_selection(cx);
        self.apply_edit(super::code_edits::move_lines(&text, &selection, false), window, cx);
    }

    fn duplicate_lines(&mut self, _: &DuplicateLines, window: &mut Window, cx: &mut Context<Self>) {
        let (text, selection) = self.text_and_selection(cx);
        self.apply_edit(Some(super::code_edits::duplicate_lines(&text, &selection)), window, cx);
    }

    fn delete_lines(&mut self, _: &DeleteLines, window: &mut Window, cx: &mut Context<Self>) {
        let (text, selection) = self.text_and_selection(cx);
        self.apply_edit(Some(super::code_edits::delete_lines(&text, &selection)), window, cx);
    }

    /// Cmd-D: the word at the cursor, then each next occurrence as another cursor.
    fn select_next_occurrence(&mut self, _: &SelectNextOccurrence, _: &mut Window, cx: &mut Context<Self>) {
        let (text, selection) = self.text_and_selection(cx);
        let Some(found) = super::code_edits::next_occurrence(&text, &selection) else { return };
        self.editor.update(cx, |editor, cx| {
            if selection.is_empty() {
                editor.set_selected_range(found, cx);
            } else {
                editor.add_selection(found, cx);
            }
        });
    }

    /// Moves the cursor to the start of (one-based) `line`, which is kept within the text.
    pub fn go_to_line(&mut self, line: usize, window: &mut Window, cx: &mut Context<Self>) {
        let count = super::code_edits::line_count(&self.editor.read(cx).text().to_string());
        let line = line.clamp(1, count) - 1;
        self.editor.update(cx, |editor, cx| editor.set_cursor_position(Position { line: line as u32, character: 0 }, window, cx));
    }

    /// Ctrl-G: asks for a line, then goes there.
    fn ask_line(&mut self, _: &GoToLine, window: &mut Window, cx: &mut Context<Self>) {
        let count = super::code_edits::line_count(&self.editor.read(cx).text().to_string());
        let current = self.editor.read(cx).cursor_position().line as usize + 1;
        let view = cx.entity().downgrade();
        crate::dialog::Prompt::new(crate::locale::t("orba.code.go_to_line"))
            .body(crate::t!("orba.code.go_to_line_help", count = count.to_string()))
            .value(current.to_string())
            .confirm_label(crate::locale::t("orba.code.go"))
            .check(move |text| text.trim().parse::<usize>().ok().filter(|n| (1..=count).contains(n)).is_none().then(|| crate::t!("orba.code.line_out_of_range", count = count.to_string())))
            .show(window, cx, move |text, window, cx| {
                let line = text.trim().parse().unwrap_or(1);
                let _ = view.update(cx, |view, cx| view.go_to_line(line, window, cx));
            });
    }
}

impl Render for CodeView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("orba-code")
            .key_context(CODE_CONTEXT)
            .on_action(cx.listener(Self::save))
            .on_action(cx.listener(Self::toggle_comment))
            .on_action(cx.listener(Self::move_lines_up))
            .on_action(cx.listener(Self::move_lines_down))
            .on_action(cx.listener(Self::duplicate_lines))
            .on_action(cx.listener(Self::delete_lines))
            .on_action(cx.listener(Self::select_next_occurrence))
            .on_action(cx.listener(Self::ask_line))
            .size_full()
            .font_family(cx.theme().mono_font_family.clone())
            .child({
                let options = options(cx);
                let editor = Editor::new(&self.editor).readonly(self.read_only).bordered(false).h_full();
                let editor = match options.font_family.filter(|f| !f.is_empty()) {
                    Some(family) => editor.font_family(family),
                    None => editor,
                };
                match options.font_size {
                    Some(size) => editor.text_size(size),
                    None => editor,
                }
            })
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
