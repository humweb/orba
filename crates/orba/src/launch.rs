//! How the app is launched, and launched again: one copy runs at a time
//! ([`Orba::single_instance`](crate::Orba::single_instance)) and a second
//! launch hands its arguments to it, and links the app opens (`myapp://…`,
//! declared with `url_schemes` for `orba package`) arrive while it runs.
//! Both reach the app as a [`Launch`] through
//! [`Orba::on_launch`](crate::Orba::on_launch), as does the first launch's
//! own command line.
//!
//! ```no_run
//! use orba::Orba;
//! use orba::kit::*;
//!
//! struct Home;
//! impl Render for Home {
//!     fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement { div() }
//! }
//!
//! Orba::new("Trips")
//!     .single_instance("com.example.trips")
//!     .on_launch(|launch, _cx| {
//!         for url in &launch.urls {
//!             println!("open {url}");
//!         }
//!     })
//!     .run(|_, _| Home);
//! ```

use std::io::{BufRead as _, BufReader, Write as _};
use std::path::PathBuf;

/// A launch of the app: its command line (without the program) and the
/// links it was asked to open.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Launch {
    pub args: Vec<String>,
    pub urls: Vec<String>,
    /// The launch that started this copy of the app (not one handed over
    /// by a second launch or a link opened later).
    pub first: bool,
}

impl Launch {
    /// A launch from a command line: the arguments that look like links
    /// (`scheme://…`) are its links too.
    pub fn from_args(args: Vec<String>, first: bool) -> Self {
        let urls = args.iter().filter(|a| is_url(a)).cloned().collect();
        Self { args, urls, first }
    }
}

/// Whether text is a link the app may be asked to open: a scheme of letters,
/// digits, `+`, `-` or `.`, then `://`.
pub fn is_url(text: &str) -> bool {
    text.split_once("://").is_some_and(|(scheme, _)| !scheme.is_empty() && scheme.chars().next().is_some_and(|c| c.is_ascii_alphabetic()) && scheme.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.')))
}

/// Where the running copy listens: one place per app and user.
pub fn socket_path(id: &str) -> PathBuf {
    let user = std::env::var("USER").or_else(|_| std::env::var("USERNAME")).unwrap_or_default();
    let safe: String = id.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '-') { c } else { '_' }).collect();
    std::env::temp_dir().join(format!("{safe}-{user}.sock"))
}

/// What claiming the app found.
pub enum Claim {
    /// This is the only copy; later launches arrive through the listener.
    First(Listener),
    /// Another copy runs and was given this launch's arguments.
    Forwarded,
}

/// Hears later launches.
pub struct Listener {
    #[cfg(unix)]
    socket: std::os::unix::net::UnixListener,
    path: PathBuf,
}

impl Listener {
    /// Calls `each` with every later launch's arguments, from a thread of
    /// its own, until the process ends.
    pub fn serve(self, each: impl Fn(Vec<String>) + Send + 'static) {
        #[cfg(unix)]
        std::thread::Builder::new()
            .name("orba-launch".into())
            .spawn(move || {
                let _keep = self.path;
                for stream in self.socket.incoming().flatten() {
                    let mut reader = BufReader::new(&stream);
                    let mut line = String::new();
                    if reader.read_line(&mut line).is_ok()
                        && let Ok(args) = serde_json::from_str::<Vec<String>>(line.trim())
                    {
                        each(args);
                        let _ = (&stream).write_all(b"ok\n");
                    }
                }
            })
            .ok();
        #[cfg(not(unix))]
        let _ = (self.path, each);
    }
}

/// Becomes the running copy of app `id`, or hands `args` to the one that
/// already is.
pub fn claim(id: &str, args: &[String]) -> Claim {
    let path = socket_path(id);
    #[cfg(unix)]
    {
        use std::os::unix::net::{UnixListener, UnixStream};
        if let Ok(mut stream) = UnixStream::connect(&path) {
            let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(5)));
            let line = format!("{}\n", serde_json::to_string(args).unwrap_or_else(|_| "[]".into()));
            if stream.write_all(line.as_bytes()).is_ok() {
                let mut answer = String::new();
                if BufReader::new(&stream).read_line(&mut answer).is_ok() && answer.trim() == "ok" {
                    return Claim::Forwarded;
                }
            }
        }
        // Nobody answers: whatever is there was left by a copy that ended.
        let _ = std::fs::remove_file(&path);
        match UnixListener::bind(&path) {
            Ok(socket) => Claim::First(Listener { socket, path }),
            Err(error) => {
                eprintln!("orba: other launches can't reach this one ({error}); it runs on its own");
                // Bound to nothing reachable: a listener that hears nobody.
                let fallback = std::env::temp_dir().join(format!("orba-{}.sock", std::process::id()));
                let _ = std::fs::remove_file(&fallback);
                match UnixListener::bind(&fallback) {
                    Ok(socket) => Claim::First(Listener { socket, path: fallback }),
                    Err(_) => panic!("orba: no socket could be made for the app"),
                }
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = args;
        Claim::First(Listener { path })
    }
}

#[cfg(test)]
mod tests {
    use super::{Claim, Launch, claim, is_url};
    use std::sync::mpsc;

    #[test]
    fn links_are_told_from_other_arguments() {
        assert!(is_url("glass://app/catalog"));
        assert!(is_url("x-my.app+1://a"));
        assert!(!is_url("--safe-mode"));
        assert!(!is_url("://nothing"));
        assert!(!is_url("1abc://a"));
        let launch = Launch::from_args(vec!["open".into(), "glass://app/cluster/x".into()], true);
        assert_eq!(launch.urls, ["glass://app/cluster/x"]);
    }

    #[cfg(unix)]
    #[test]
    fn a_second_launch_hands_its_arguments_to_the_first() {
        let id = format!("dev.orba.test-{}", std::process::id());
        let Claim::First(listener) = claim(&id, &[]) else { panic!("the first claim should win") };
        let (tx, rx) = mpsc::channel();
        listener.serve(move |args| tx.send(args).unwrap());
        assert!(matches!(claim(&id, &["open".into(), "kind-dev".into()]), Claim::Forwarded));
        assert_eq!(rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap(), ["open", "kind-dev"]);
        let _ = std::fs::remove_file(super::socket_path(&id));
    }

    #[cfg(unix)]
    #[test]
    fn a_place_left_by_a_copy_that_ended_is_taken_over() {
        let id = format!("dev.orba.stale-{}", std::process::id());
        let path = super::socket_path(&id);
        std::fs::write(&path, b"").unwrap();
        assert!(matches!(claim(&id, &[]), Claim::First(_)));
        let _ = std::fs::remove_file(path);
    }
}
