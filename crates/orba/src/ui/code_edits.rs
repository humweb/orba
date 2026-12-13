//! The line commands of a [`super::CodeView`] as plain text edits: toggle a
//! comment, move, duplicate or delete lines, and find the next occurrence of
//! a word. Each works on the text and the selection (byte offsets) and says
//! what to replace and where the selection goes, so it is tested without a
//! window.

use std::ops::Range;

/// A change to make: replace `range` with `text`, then select `selection`
/// (in the text as it is after the change).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edit {
    pub range: Range<usize>,
    pub text: String,
    pub selection: Range<usize>,
}

/// The token a line comment starts with in `language`, if it has one.
pub fn comment_token(language: &str) -> Option<&'static str> {
    Some(match language.to_ascii_lowercase().as_str() {
        "yaml" | "yml" | "toml" | "python" | "bash" | "sh" | "shell" | "zsh" | "dockerfile" | "ruby" | "make" | "makefile" | "ini" | "properties" | "r" | "perl" | "nix" | "elixir" | "hcl" | "terraform" => "#",
        "rust" | "javascript" | "js" | "typescript" | "ts" | "tsx" | "jsx" | "go" | "c" | "cpp" | "c++" | "java" | "kotlin" | "swift" | "scala" | "jsonc" | "proto" | "zig" | "dart" | "csharp" | "php" => "//",
        "sql" | "lua" | "haskell" => "--",
        _ => return None,
    })
}

/// The whole lines the selection touches: from the start of its first line
/// to the end of its last (without the line break). A selection that ends at
/// the very start of a line leaves that line out.
pub fn line_span(text: &str, range: &Range<usize>) -> Range<usize> {
    let (start, mut end) = (range.start.min(text.len()), range.end.min(text.len()));
    if end > start && text[..end].ends_with('\n') {
        end -= 1;
    }
    let line_start = text[..start].rfind('\n').map_or(0, |i| i + 1);
    let line_end = text[end..].find('\n').map_or(text.len(), |i| end + i);
    line_start..line_end.max(line_start)
}

/// The byte offset where (zero-based) `line` starts, or the end of the text.
pub fn line_offset(text: &str, line: usize) -> usize {
    if line == 0 {
        return 0;
    }
    text.match_indices('\n').nth(line - 1).map_or(text.len(), |(i, _)| i + 1)
}

/// How many lines the text has.
pub fn line_count(text: &str) -> usize {
    text.matches('\n').count() + 1
}

/// Comments the selected lines out, or back in when every one of them that
/// is not blank is commented already. The token goes after the shallowest
/// indent, so a block keeps its shape.
pub fn toggle_comment(text: &str, range: &Range<usize>, token: &str) -> Edit {
    let span = line_span(text, range);
    let lines: Vec<&str> = text[span.clone()].split('\n').collect();
    let filled = || lines.iter().filter(|l| !l.trim().is_empty());
    let indent = filled().map(|l| l.len() - l.trim_start().len()).min().unwrap_or(0);
    let commented = filled().count() > 0 && filled().all(|l| l.trim_start().starts_with(token));
    // For each line: where in it the change happens, and how many bytes it adds (or takes).
    let mut changes: Vec<(usize, isize)> = Vec::new();
    let new_lines: Vec<String> = lines
        .iter()
        .map(|line| {
            if line.trim().is_empty() {
                changes.push((0, 0));
                return (*line).to_owned();
            }
            if commented {
                let at = line.len() - line.trim_start().len();
                let rest = &line[at + token.len()..];
                let removed = token.len() + usize::from(rest.starts_with(' '));
                changes.push((at, -(removed as isize)));
                format!("{}{}", &line[..at], &line[at + removed..])
            } else {
                changes.push((indent, token.len() as isize + 1));
                format!("{}{token} {}", &line[..indent], &line[indent..])
            }
        })
        .collect();
    let new_text = new_lines.join("\n");
    // Each offset follows the text it was in.
    let map = |offset: usize| -> usize {
        let mut line_start = span.start;
        let mut shift: isize = 0;
        for (line, (at, delta)) in lines.iter().zip(&changes) {
            let line_end = line_start + line.len();
            if offset <= line_end {
                let column = offset - line_start;
                let moved = if column >= *at { (column as isize + delta).max(*at as isize) } else { column as isize };
                return (line_start as isize + shift + moved) as usize;
            }
            shift += delta;
            line_start = line_end + 1;
        }
        (offset as isize + shift) as usize
    };
    let selection = if range.start <= span.start && range.end >= span.end && range.start != range.end {
        span.start..span.start + new_text.len()
    } else {
        map(range.start)..map(range.end)
    };
    Edit { range: span, text: new_text, selection }
}

/// Moves the selected lines up (or down) past the line above (or below).
/// Nothing to do at the top (or bottom).
pub fn move_lines(text: &str, range: &Range<usize>, up: bool) -> Option<Edit> {
    let span = line_span(text, range);
    let lines = &text[span.clone()];
    if up {
        if span.start == 0 {
            return None;
        }
        let above = line_span(text, &(span.start - 1..span.start - 1));
        let moved = above.len() + 1;
        Some(Edit { range: above.start..span.end, text: format!("{lines}\n{}", &text[above.clone()]), selection: range.start - moved..range.end - moved })
    } else {
        if span.end >= text.len() {
            return None;
        }
        let below = line_span(text, &(span.end + 1..span.end + 1));
        let moved = below.len() + 1;
        Some(Edit { range: span.start..below.end, text: format!("{}\n{lines}", &text[below.clone()]), selection: range.start + moved..range.end + moved })
    }
}

/// Copies the selected lines below themselves; the selection goes with the copy.
pub fn duplicate_lines(text: &str, range: &Range<usize>) -> Edit {
    let span = line_span(text, range);
    let lines = &text[span.clone()];
    let moved = lines.len() + 1;
    Edit { range: span.end..span.end, text: format!("\n{lines}"), selection: range.start + moved..range.end + moved }
}

/// Removes the selected lines with their line break; the cursor goes to the
/// start of the line that takes their place.
pub fn delete_lines(text: &str, range: &Range<usize>) -> Edit {
    let span = line_span(text, range);
    let (start, end) = if span.end < text.len() {
        (span.start, span.end + 1)
    } else if span.start > 0 {
        (span.start - 1, span.end)
    } else {
        (span.start, span.end)
    };
    let cursor = if span.end < text.len() { start } else { line_span(text, &(start..start)).start };
    Edit { range: start..end, text: String::new(), selection: cursor..cursor }
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '-'
}

/// What Cmd-D selects: with nothing selected, the word at the cursor; with
/// something selected, its next occurrence after the selection (from the
/// top again past the end). None when there is no word, or no other
/// occurrence.
pub fn next_occurrence(text: &str, range: &Range<usize>) -> Option<Range<usize>> {
    if range.is_empty() {
        let at = range.start.min(text.len());
        let start = text[..at].char_indices().rev().take_while(|(_, c)| is_word(*c)).last().map_or(at, |(i, _)| i);
        let end = text[at..].char_indices().find(|(_, c)| !is_word(*c)).map_or(text.len(), |(i, _)| at + i);
        return (end > start).then_some(start..end);
    }
    let needle = &text[range.clone()];
    let after = text[range.end..].find(needle).map(|i| range.end + i);
    let found = after.or_else(|| text[..range.start].find(needle))?;
    (found != range.start).then_some(found..found + needle.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    const YAML: &str = "kind: Pod\nmetadata:\n  name: web\n  labels:\n    app: web\n";

    fn apply(text: &str, edit: &Edit) -> String {
        format!("{}{}{}", &text[..edit.range.start], edit.text, &text[edit.range.end..])
    }

    #[test]
    fn a_selection_covers_whole_lines() {
        assert_eq!(line_span(YAML, &(12..12)), 10..19);
        // Ending at the start of a line leaves it out.
        assert_eq!(line_span(YAML, &(0..10)), 0..9);
        assert_eq!(line_offset(YAML, 2), 20);
        assert_eq!(line_count("a\nb"), 2);
    }

    #[test]
    fn comments_go_after_the_shallowest_indent_and_come_back_out() {
        let lines = 20..42; // "  name: web\n  labels:\n", ending where "app" starts
        let edit = toggle_comment(YAML, &lines, "#");
        let commented = apply(YAML, &edit);
        assert_eq!(commented, "kind: Pod\nmetadata:\n  # name: web\n  # labels:\n    app: web\n");
        let back = toggle_comment(&commented, &edit.selection, "#");
        assert_eq!(apply(&commented, &back), YAML);
        // A cursor keeps its place in its line.
        let cursor = 26; // on the ":" of "name:"
        let edit = toggle_comment(YAML, &(cursor..cursor), "#");
        assert_eq!(&apply(YAML, &edit)[edit.selection.start..edit.selection.start + 3], ": w");
        assert_eq!(comment_token("YAML"), Some("#"));
        assert_eq!(comment_token("json"), None);
    }

    #[test]
    fn lines_move_up_and_down_with_their_selection() {
        let cursor = 22; // on the "n" of "name: web"
        let up = move_lines(YAML, &(cursor..cursor), true).unwrap();
        let moved = apply(YAML, &up);
        assert_eq!(moved, "kind: Pod\n  name: web\nmetadata:\n  labels:\n    app: web\n");
        assert_eq!(&moved[up.selection.start..up.selection.start + 4], "name");
        let down = move_lines(&moved, &up.selection, false).unwrap();
        assert_eq!(apply(&moved, &down), YAML);
        assert!(move_lines(YAML, &(0..0), true).is_none());
        assert!(move_lines("a\nb", &(2..2), false).is_none());
    }

    #[test]
    fn lines_are_duplicated_below_and_deleted_whole() {
        let cursor = 2;
        let copy = duplicate_lines(YAML, &(cursor..cursor));
        assert_eq!(apply(YAML, &copy), format!("kind: Pod\n{YAML}"));
        assert_eq!(copy.selection, 12..12);
        let gone = delete_lines(YAML, &(12..12));
        assert_eq!(apply(YAML, &gone), "kind: Pod\n  name: web\n  labels:\n    app: web\n");
        assert_eq!(gone.selection, 10..10);
        // The last line takes the line break before it.
        assert_eq!(apply("a\nb", &delete_lines("a\nb", &(3..3))), "a");
    }

    #[test]
    fn the_word_at_the_cursor_then_its_next_occurrence() {
        let word = next_occurrence(YAML, &(28..28)).unwrap(); // in "web"
        assert_eq!(&YAML[word.clone()], "web");
        let next = next_occurrence(YAML, &word).unwrap();
        assert_eq!((&YAML[next.clone()], next.start > word.start), ("web", true));
        // Past the end, from the top again; the only occurrence has no next.
        assert_eq!(next_occurrence(YAML, &next), Some(word));
        assert_eq!(next_occurrence(YAML, &(0..4)), None);
    }
}
