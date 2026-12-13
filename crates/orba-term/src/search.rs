//! Scrollback search over the plain-text screen dump ([`crate::Vt::screen_text`]),
//! where line `i` is screen row `i` (scrollback first).
//!
//! A [`Haystack`] is built once per dump and reused while the query changes:
//! matching is a SIMD substring scan (`memchr::memmem`) over the bytes, with
//! a case-folded copy for case-insensitive queries, and columns are only
//! computed for matches (byte offsets directly when the line is ASCII).

use memchr::memmem;

use crate::char_width;

/// A match in screen coordinates (row from the top of the scrollback,
/// cell column and width in cells).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Match {
    pub row: u32,
    pub col: u16,
    pub len: u16,
}

/// A dumped screen prepared for repeated searches.
pub struct Haystack {
    text: String,
    /// `text` lowercased per char where that keeps the UTF-8 length, so
    /// byte offsets are shared with `text`. Built on first use.
    folded: Option<String>,
    /// Byte offset where each row starts.
    line_starts: Vec<u32>,
}

impl Haystack {
    pub fn new(text: String) -> Self {
        let mut line_starts = Vec::with_capacity(text.len() / 64 + 1);
        line_starts.push(0);
        line_starts.extend(memchr::memchr_iter(b'\n', text.as_bytes()).map(|i| i as u32 + 1));
        Self { text, folded: None, line_starts }
    }

    pub fn rows(&self) -> usize {
        self.line_starts.len()
    }

    /// Non-overlapping matches of `query`, top to bottom. Smart case:
    /// case-insensitive unless the query contains an uppercase letter.
    pub fn find(&mut self, query: &str) -> Vec<Match> {
        if query.is_empty() {
            return vec![];
        }
        let fold = !query.chars().any(char::is_uppercase);
        let needle = if fold { fold_same_len(query) } else { query.to_string() };
        if fold && self.folded.is_none() {
            self.folded = Some(fold_same_len(&self.text));
        }
        let hay = if fold { self.folded.as_deref().unwrap_or(&self.text) } else { &self.text };
        let finder = memmem::Finder::new(needle.as_bytes());
        let mut out = Vec::new();
        let mut line = 0usize;
        for at in finder.find_iter(hay.as_bytes()) {
            // Matches come in order; advance to the row containing `at`.
            while line + 1 < self.line_starts.len() && self.line_starts[line + 1] as usize <= at {
                line += 1;
            }
            let start = self.line_starts[line] as usize;
            let (col, len) = cell_span(&self.text[start..at], &self.text[at..at + needle.len()]);
            out.push(Match { row: line as u32, col, len });
        }
        out
    }
}

/// Lowercase each char whose lowercase form has the same UTF-8 length
/// (others stay as-is), keeping byte offsets identical.
fn fold_same_len(s: &str) -> String {
    if s.is_ascii() {
        return s.to_ascii_lowercase();
    }
    s.chars()
        .map(|c| {
            let mut l = c.to_lowercase();
            match (l.next(), l.next()) {
                (Some(x), None) if x.len_utf8() == c.len_utf8() => x,
                _ => c,
            }
        })
        .collect()
}

/// Cell column of a match preceded by `before` on its line, and its width.
fn cell_span(before: &str, matched: &str) -> (u16, u16) {
    let width = |s: &str| -> usize {
        if s.is_ascii() { s.len() } else { s.chars().map(|c| char_width(c) as usize).sum() }
    };
    let col = width(before).min(u16::MAX as usize) as u16;
    let len = width(matched).clamp(1, u16::MAX as usize) as u16;
    (col, len)
}

/// One-off search (tests, small texts).
pub fn find(text: &str, query: &str) -> Vec<Match> {
    Haystack::new(text.to_string()).find(query)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smart_case_and_columns() {
        let text = "Error here\nno match\nan error, another ERROR\n日本 error";
        let m = find(text, "error");
        assert_eq!(m, vec![
            Match { row: 0, col: 0, len: 5 },
            Match { row: 2, col: 3, len: 5 },
            Match { row: 2, col: 18, len: 5 },
            // Wide chars take two cells: "日本 " is 5 cells.
            Match { row: 3, col: 5, len: 5 },
        ]);
        assert_eq!(find(text, "ERROR").len(), 1, "uppercase query is case-sensitive");
        assert!(find(text, "").is_empty());
        assert_eq!(find("aaaa", "aa").len(), 2, "non-overlapping");
    }

    #[test]
    fn non_ascii_folding_keeps_offsets() {
        let text = "ÄRGER über Straße\nstraße ÜBER";
        assert_eq!(find(text, "über"), vec![Match { row: 0, col: 6, len: 4 }, Match { row: 1, col: 7, len: 4 }]);
        assert_eq!(find(text, "ärger"), vec![Match { row: 0, col: 0, len: 5 }]);
        // Reused haystack: later queries hit the cached folded copy.
        let mut h = Haystack::new(text.into());
        assert_eq!(h.find("straße").len(), 2);
        assert_eq!(h.find("Straße").len(), 1);
        assert_eq!(h.rows(), 2);
    }
}
