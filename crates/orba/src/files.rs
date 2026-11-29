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

#[cfg(test)]
mod tests {
    #[test]
    fn a_title_becomes_a_safe_file_name() {
        assert_eq!(super::file_name("Q3 report: final", "csv"), "Q3-report--final.csv");
        assert_eq!(super::file_name("///", "txt"), "untitled.txt");
    }
}
