//! Asking the user for a file, and saving one, the same way everywhere:
//! the system's own dialog, the reading and writing off the UI thread, and
//! a notification saying how it went.

use std::path::{Path, PathBuf};

use gpui_kit::{App, PathPromptOptions, Window};

/// The folder file dialogs start in: the user's home.
pub fn home() -> PathBuf {
    std::env::home_dir().unwrap_or_else(std::env::temp_dir)
}

/// A name safe to use for a file, made from a title the user typed:
/// `file_name("Q3 report: final", "csv")` is `Q3-report--final.csv`.
pub fn file_name(title: &str, extension: &str) -> String {
    let stem: String = title.chars().map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '-' }).collect();
    let stem = stem.trim_matches('-');
    format!("{}.{extension}", if stem.is_empty() { "untitled" } else { stem })
}

fn shown(path: &Path) -> String {
    path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_else(|| path.display().to_string())
}

/// Asks where to save, suggesting a name, then writes what `make` returns
/// there and says how it went. `make` runs off the UI thread, and only
/// once a place is chosen, so nothing is built for a dialog the user
/// cancels.
///
/// ```no_run
/// # use orba::kit::*;
/// # fn export(rows: Vec<String>, window: &mut Window, cx: &mut App) {
/// orba::files::save_as("report.csv", move || rows.join("\n"), window, cx);
/// # }
/// ```
pub fn save_as<C: AsRef<[u8]>>(suggested: &str, make: impl FnOnce() -> C + Send + 'static, window: &mut Window, cx: &mut App) {
    let picked = cx.prompt_for_new_path(&home(), Some(suggested));
    window
        .spawn(cx, async move |cx| {
            let Ok(Ok(Some(path))) = picked.await else { return };
            let name = shown(&path);
            let written = cx.background_executor().spawn(async move { std::fs::write(&path, make()) }).await;
            let _ = cx.update(|window, cx| match written {
                Ok(()) => crate::notify::success(crate::t!("orba.files.saved", name = name), window, cx),
                Err(error) => crate::notify::error(crate::t!("orba.files.save_failed", name = name, error = error), window, cx),
            });
        })
        .detach();
}

/// Asks where to save, then hands the chosen path to `write`, which runs
/// off the UI thread, may fail, and returns what to tell the user (such
/// as "Exported 1,204 rows"). Use this rather than [`save_as`] when what
/// is written depends on the name chosen, such as its extension.
///
/// ```no_run
/// # use orba::kit::*;
/// # fn export(rows: Vec<String>, window: &mut Window, cx: &mut App) {
/// orba::files::save_with("export.csv", window, cx, move |path| {
///     let text = if path.extension().is_some_and(|kind| kind == "json") { format!("{rows:?}") } else { rows.join("\n") };
///     std::fs::write(path, text)?;
///     Ok(format!("Exported {} rows", rows.len()))
/// });
/// # }
/// ```
pub fn save_with(suggested: &str, window: &mut Window, cx: &mut App, write: impl FnOnce(&Path) -> anyhow::Result<String> + Send + 'static) {
    let picked = cx.prompt_for_new_path(&home(), Some(suggested));
    window
        .spawn(cx, async move |cx| {
            let Ok(Ok(Some(path))) = picked.await else { return };
            let name = shown(&path);
            let written = cx.background_executor().spawn(async move { write(&path) }).await;
            let _ = cx.update(|window, cx| match written {
                Ok(message) => crate::notify::success(message, window, cx),
                Err(error) => crate::notify::error(crate::t!("orba.files.save_failed", name = name, error = format!("{error:#}")), window, cx),
            });
        })
        .detach();
}

/// Asks where a new file should go, suggesting a name, and hands the path
/// to `then`. Nothing is written: for a file the app makes itself later,
/// such as a new database.
pub fn pick_new_file(suggested: &str, window: &mut Window, cx: &mut App, then: impl FnOnce(PathBuf, &mut Window, &mut App) + 'static) {
    let picked = cx.prompt_for_new_path(&home(), Some(suggested));
    window
        .spawn(cx, async move |cx| {
            let Ok(Ok(Some(path))) = picked.await else { return };
            let _ = cx.update(|window, cx| then(path, window, cx));
        })
        .detach();
}

/// [`pick_file`], with the word on the dialog's button: "Import" rather
/// than the system's "Open".
pub fn pick_file_to(button: &str, window: &mut Window, cx: &mut App, then: impl FnOnce(PathBuf, &mut Window, &mut App) + 'static) {
    pick(PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some(button.to_string().into()) }, window, cx, |mut paths, window, cx| {
        if let Some(path) = paths.pop() {
            then(path, window, cx);
        }
    });
}

/// Asks the user to choose one file, and hands its path to `then`. Nothing
/// happens if they cancel.
///
/// ```no_run
/// # use orba::kit::*;
/// # fn import(window: &mut Window, cx: &mut App) {
/// orba::files::pick_file(window, cx, |path, _window, _cx| println!("{}", path.display()));
/// # }
/// ```
pub fn pick_file(window: &mut Window, cx: &mut App, then: impl FnOnce(PathBuf, &mut Window, &mut App) + 'static) {
    pick(PathPromptOptions { files: true, directories: false, multiple: false, prompt: None }, window, cx, |mut paths, window, cx| {
        if let Some(path) = paths.pop() {
            then(path, window, cx);
        }
    });
}

/// Asks the user to choose any number of files.
pub fn pick_files(window: &mut Window, cx: &mut App, then: impl FnOnce(Vec<PathBuf>, &mut Window, &mut App) + 'static) {
    pick(PathPromptOptions { files: true, directories: false, multiple: true, prompt: None }, window, cx, then);
}

/// [`pick_files`], with the word on the dialog's button.
pub fn pick_files_to(button: &str, window: &mut Window, cx: &mut App, then: impl FnOnce(Vec<PathBuf>, &mut Window, &mut App) + 'static) {
    pick(PathPromptOptions { files: true, directories: false, multiple: true, prompt: Some(button.to_string().into()) }, window, cx, then);
}

/// [`pick_folder`], with the word on the dialog's button: "Clone here".
pub fn pick_folder_to(button: &str, window: &mut Window, cx: &mut App, then: impl FnOnce(PathBuf, &mut Window, &mut App) + 'static) {
    pick(PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some(button.to_string().into()) }, window, cx, |mut paths, window, cx| {
        if let Some(path) = paths.pop() {
            then(path, window, cx);
        }
    });
}

/// Asks the user to choose a folder.
pub fn pick_folder(window: &mut Window, cx: &mut App, then: impl FnOnce(PathBuf, &mut Window, &mut App) + 'static) {
    pick(PathPromptOptions { files: false, directories: true, multiple: false, prompt: None }, window, cx, |mut paths, window, cx| {
        if let Some(path) = paths.pop() {
            then(path, window, cx);
        }
    });
}

fn pick(options: PathPromptOptions, window: &mut Window, cx: &mut App, then: impl FnOnce(Vec<PathBuf>, &mut Window, &mut App) + 'static) {
    let picked = cx.prompt_for_paths(options);
    window
        .spawn(cx, async move |cx| {
            let Ok(Ok(Some(paths))) = picked.await else { return };
            let _ = cx.update(|window, cx| then(paths, window, cx));
        })
        .detach();
}

/// Reads a file off the UI thread and hands its text to `then`, or tells
/// the user why it could not be read.
pub fn read_text(path: PathBuf, window: &mut Window, cx: &mut App, then: impl FnOnce(String, &mut Window, &mut App) + 'static) {
    window
        .spawn(cx, async move |cx| {
            let name = shown(&path);
            let read = cx.background_executor().spawn(async move { std::fs::read_to_string(&path) }).await;
            let _ = cx.update(|window, cx| match read {
                Ok(text) => then(text, window, cx),
                Err(error) => crate::notify::error(crate::t!("orba.files.read_failed", name = name, error = error), window, cx),
            });
        })
        .detach();
}

/// Writes a file so that a reader never sees it half written: the bytes
/// go to a new file beside it, are flushed to the disk, and the new file
/// then takes the old one's place. For anything the app saves that
/// another program (or the next launch) may be reading, and for saving
/// over the user's own file: its permissions are kept, and when the path
/// is a link, the file it points to is the one replaced.
pub fn write_atomically(path: &Path, contents: impl AsRef<[u8]>) -> std::io::Result<()> {
    use std::io::Write as _;
    use std::sync::atomic::{AtomicU64, Ordering};
    /// Makes each temporary name different, for two saves at once.
    static NEXT: AtomicU64 = AtomicU64::new(0);

    let target = if path.is_symlink() { std::fs::canonicalize(path)? } else { path.to_path_buf() };
    let name = target.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
    // Beside the file, so the swap is within one disk.
    let temporary = target.with_file_name(format!(".{name}.{}.{}.tmp", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    let written = (|| {
        let mut file = std::fs::File::create(&temporary)?;
        file.write_all(contents.as_ref())?;
        if let Ok(existing) = std::fs::metadata(&target) {
            file.set_permissions(existing.permissions())?;
        }
        // On the disk before it takes the old file's place, so a crash
        // leaves the old file or the new one, never an empty one.
        file.sync_all()?;
        std::fs::rename(&temporary, &target)
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    written
}

/// Whether a path is one of [`write_atomically`]'s temporary files.
#[cfg(feature = "watch")]
fn is_temporary(path: &Path) -> bool {
    path.file_name().and_then(|name| name.to_str()).is_some_and(|name| name.starts_with('.') && name.ends_with(".tmp"))
}

/// A watch on a file or folder. Dropping it stops the watching.
#[cfg(feature = "watch")]
pub struct Watch {
    _watcher: notify::RecommendedWatcher,
    _task: gpui_kit::Task<()>,
}

/// Tells the app when a file, or anything in a folder, changes on disk:
/// to reload a document edited elsewhere, or follow a folder the user
/// keeps in Git. `on_change` is called on the UI thread with the paths
/// that changed, once things have been quiet for a moment, so a save
/// that touches a file several times is one call.
///
/// Keep what this returns for as long as the watching should go on.
///
/// ```no_run
/// # use orba::kit::*;
/// # struct Notes { _watch: Option<orba::files::Watch> }
/// # impl Notes { fn follow(&mut self, folder: std::path::PathBuf, cx: &mut Context<Self>) {
/// let this = cx.entity().downgrade();
/// self._watch = orba::files::watch(&folder, cx, move |changed, cx| {
///     let _ = this.update(cx, |_notes, cx| {
///         println!("{} changed", changed.len());
///         cx.notify();
///     });
/// })
/// .ok();
/// # } }
/// ```
#[cfg(feature = "watch")]
pub fn watch(path: &Path, cx: &mut App, on_change: impl Fn(Vec<PathBuf>, &mut App) + 'static) -> anyhow::Result<Watch> {
    use futures::StreamExt as _;
    use notify::Watcher as _;
    /// How long things must be quiet before the app is told.
    const QUIET: std::time::Duration = std::time::Duration::from_millis(300);
    /// The longest the app waits to be told, for a file that never stops
    /// changing, such as a log being written.
    const AT_MOST: std::time::Duration = std::time::Duration::from_secs(2);

    let (send, mut changes) = futures::channel::mpsc::unbounded::<PathBuf>();
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        // Reads of a file are not changes to it.
        if let Ok(event) = event.as_ref().map_err(|_| ()).and_then(|event| if event.kind.is_access() { Err(()) } else { Ok(event) }) {
            // A save by `write_atomically` is the file it replaced changing.
            for path in event.paths.iter().filter(|path| !is_temporary(path)) {
                let _ = send.unbounded_send(path.clone());
            }
        }
    })?;
    watcher.watch(path, notify::RecursiveMode::Recursive)?;
    let task = cx.spawn(async move |cx| {
        while let Some(first) = changes.next().await {
            let mut paths = vec![first];
            let started = std::time::Instant::now();
            // Gather what else changes until nothing has for a moment.
            while started.elapsed() < AT_MOST {
                let quiet = cx.background_executor().timer(QUIET);
                match futures::future::select(changes.next(), std::pin::pin!(quiet)).await {
                    futures::future::Either::Left((Some(path), _)) => {
                        if !paths.contains(&path) {
                            paths.push(path);
                        }
                    }
                    futures::future::Either::Left((None, _)) => return,
                    futures::future::Either::Right(_) => break,
                }
            }
            cx.update(|cx| on_change(paths, cx));
        }
    });
    Ok(Watch { _watcher: watcher, _task: task })
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    #[test]
    fn saving_over_a_file_keeps_its_permissions_and_its_link_and_leaves_nothing_behind() {
        use std::os::unix::fs::PermissionsExt as _;
        let folder = std::env::temp_dir().join(format!("orba-atomic-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let real = folder.join("secret.txt");
        std::fs::write(&real, "old").unwrap();
        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o600)).unwrap();
        let link = folder.join("link.txt");
        std::os::unix::fs::symlink(&real, &link).unwrap();

        super::write_atomically(&link, "new").unwrap();
        assert!(link.is_symlink(), "the link was replaced by a file");
        assert_eq!(std::fs::read_to_string(&real).unwrap(), "new");
        assert_eq!(std::fs::metadata(&real).unwrap().permissions().mode() & 0o777, 0o600);
        let names: Vec<String> = std::fs::read_dir(&folder).unwrap().map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(names.len(), 2, "{names:?}");
        // A save that cannot happen leaves no temporary file either.
        assert!(super::write_atomically(&folder.join("missing").join("x.txt"), "x").is_err());
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_title_becomes_a_safe_file_name() {
        assert_eq!(super::file_name("Q3 report: final", "csv"), "Q3-report--final.csv");
        assert_eq!(super::file_name("///", "txt"), "untitled.txt");
    }

    #[test]
    fn a_file_is_replaced_whole() {
        let folder = std::env::temp_dir().join(format!("orba-files-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("notes.txt");
        super::write_atomically(&path, "first").unwrap();
        super::write_atomically(&path, "second").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "second");
        // Nothing is left beside it.
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 1);
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
