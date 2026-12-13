//! Minimal streaming scanner for the OSC sequences the app cares about but
//! libghostty-vt does not surface as effects: desktop notifications
//! (OSC 9 / OSC 777) and semantic prompt marks (OSC 133;A/C/D).
//!
//! The scanner only observes bytes; the full stream is still fed to the VT
//! parser. State persists across chunk boundaries.

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OscEvent {
    Notify { title: Option<String>, body: String },
    PromptStart,
    /// OSC 133;C: the shell is about to run a command. `command` comes from
    /// the `cmdline_url=` option (percent-encoded), when the shell sends it.
    CommandStart { command: Option<String> },
    CommandFinished { exit_code: Option<i32> },
}

const MAX_OSC: usize = 4096;

#[derive(Debug, Default)]
enum State {
    #[default]
    Ground,
    Esc,
    Osc,
    OscEsc,
}

#[derive(Debug, Default)]
pub struct OscScanner {
    state: State,
    buf: Vec<u8>,
}

impl OscScanner {
    pub fn scan(&mut self, bytes: &[u8], out: &mut Vec<OscEvent>) {
        for &b in bytes {
            match self.state {
                State::Ground => {
                    if b == 0x1b {
                        self.state = State::Esc;
                    } else if b == 0x9d {
                        // C1 OSC is ambiguous with UTF-8 continuation bytes; ignore.
                    }
                }
                State::Esc => {
                    if b == b']' {
                        self.state = State::Osc;
                        self.buf.clear();
                    } else {
                        self.state = State::Ground;
                    }
                }
                State::Osc => match b {
                    0x07 => self.finish(out),
                    0x1b => self.state = State::OscEsc,
                    _ => {
                        if self.buf.len() < MAX_OSC {
                            self.buf.push(b);
                        } else {
                            self.state = State::Ground;
                        }
                    }
                },
                State::OscEsc => {
                    if b == b'\\' {
                        self.finish(out);
                    } else {
                        self.state = State::Ground;
                    }
                }
            }
        }
    }

    fn finish(&mut self, out: &mut Vec<OscEvent>) {
        self.state = State::Ground;
        let s = String::from_utf8_lossy(&self.buf);
        let (num, rest) = s.split_once(';').unwrap_or((&s, ""));
        match num {
            // OSC 9;4 is ConEmu progress, not a notification.
            "9" if !rest.starts_with("4;") && !rest.is_empty() => {
                out.push(OscEvent::Notify { title: None, body: rest.to_owned() })
            }
            "777" => {
                let mut parts = rest.splitn(3, ';');
                if parts.next() == Some("notify") {
                    let title = parts.next().map(str::to_owned);
                    let body = parts.next().unwrap_or_default().to_owned();
                    out.push(OscEvent::Notify { title, body });
                }
            }
            "133" => {
                let mut parts = rest.split(';');
                match parts.next() {
                    Some("A") => out.push(OscEvent::PromptStart),
                    Some("C") => out.push(OscEvent::CommandStart {
                        command: parts.find_map(|p| p.strip_prefix("cmdline_url=")).map(percent_decode),
                    }),
                    Some("D") => out.push(OscEvent::CommandFinished {
                        exit_code: parts.next().and_then(|c| c.parse().ok()),
                    }),
                    _ => {}
                }
            }
            _ => {}
        }
    }
}

/// `%XX` → byte; anything malformed is kept as is.
fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |c: u8| (c as char).to_digit(16);
        match (b[i], b.get(i + 1).copied().and_then(hex), b.get(i + 2).copied().and_then(hex)) {
            (b'%', Some(h), Some(l)) => {
                out.push((h * 16 + l) as u8);
                i += 3;
            }
            (c, ..) => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scan_all(chunks: &[&[u8]]) -> Vec<OscEvent> {
        let mut s = OscScanner::default();
        let mut out = Vec::new();
        for c in chunks {
            s.scan(c, &mut out);
        }
        out
    }

    #[test]
    fn osc9_bel_and_st() {
        assert_eq!(
            scan_all(&[b"x\x1b]9;hello\x07y"]),
            vec![OscEvent::Notify { title: None, body: "hello".into() }]
        );
        assert_eq!(
            scan_all(&[b"\x1b]9;a\x1b\\"]),
            vec![OscEvent::Notify { title: None, body: "a".into() }]
        );
    }

    #[test]
    fn split_across_chunks() {
        assert_eq!(
            scan_all(&[b"\x1b]77", b"7;notify;T", b"itle;Body\x07"]),
            vec![OscEvent::Notify { title: Some("Title".into()), body: "Body".into() }]
        );
    }

    #[test]
    fn prompt_marks() {
        assert_eq!(
            scan_all(&[b"\x1b]133;A\x07\x1b]133;D;2\x07"]),
            vec![OscEvent::PromptStart, OscEvent::CommandFinished { exit_code: Some(2) }]
        );
    }

    #[test]
    fn command_start() {
        assert_eq!(scan_all(&[b"\x1b]133;C\x07"]), vec![OscEvent::CommandStart { command: None }]);
        assert_eq!(
            scan_all(&[b"\x1b]133;C;cmdline_url=cargo%20test%20-p%20%C3%A9%3B\x07"]),
            vec![OscEvent::CommandStart { command: Some("cargo test -p \u{e9};".into()) }]
        );
        assert_eq!(percent_decode("100%"), "100%");
    }

    #[test]
    fn ignores_progress() {
        assert!(scan_all(&[b"\x1b]9;4;1;50\x07"]).is_empty());
    }
}
