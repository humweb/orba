//! The language an app speaks.
//!
//! Every piece of text Orba shows comes from a catalogue of strings, one
//! file per language. An app adds its own strings the same way, and looks
//! them up with [`t`]:
//!
//! ```
//! use orba::locale::{self, t};
//!
//! locale::add("en", r#"
//! [notes]
//! title = "Notes"
//! greeting = "Hello, {name}"
//! count.one = "{count} note"
//! count.other = "{count} notes"
//! "#).unwrap();
//!
//! assert_eq!(t("notes.title"), "Notes");
//! assert_eq!(orba::t!("notes.greeting", name = "Ada"), "Hello, Ada");
//! assert_eq!(locale::plural("notes.count", 1), "1 note");
//! assert_eq!(locale::plural("notes.count", 2), "2 notes");
//! ```
//!
//! An app is offered in English and in each language it was given strings
//! for with [`Orba::translations`](crate::Orba::translations). Orba's own
//! text is already translated into the languages in [`BUILT_IN`]; for any
//! other language the app's file can supply Orba's keys too (they start
//! with `orba.`). With more than one language, the app starts in the
//! system's language if it has it, the settings page offers the choice, and
//! the choice is kept.
//!
//! A string that is missing in the current language is taken from English;
//! one missing there too is shown as its key, so it is noticed.

use std::collections::{BTreeMap, HashMap};
use std::fmt::Display;
use std::sync::{LazyLock, RwLock};

use gpui_kit::{App, SharedString};

use crate::models::AppSettings;

/// Where the user's choice of language is stored. Absent means "follow the
/// system".
pub const LANGUAGE_SETTING: &str = "orba.language";

/// The language everything falls back to.
pub const FALLBACK: &str = "en";

/// The languages Orba's own text is translated into.
pub const BUILT_IN: &[&str] = &["en", "de", "es", "fr", "ja", "pt-BR", "zh-CN"];

const BUILT_IN_FILES: &[(&str, &str)] = &[
    ("en", include_str!("../locales/en.toml")),
    ("de", include_str!("../locales/de.toml")),
    ("es", include_str!("../locales/es.toml")),
    ("fr", include_str!("../locales/fr.toml")),
    ("ja", include_str!("../locales/ja.toml")),
    ("pt-BR", include_str!("../locales/pt-BR.toml")),
    ("zh-CN", include_str!("../locales/zh-CN.toml")),
];

/// A language an app can be shown in.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Language {
    /// Its code, such as `en` or `pt-BR`.
    pub code: String,
    /// Its name in that language, such as `Português (Brasil)`.
    pub name: String,
}

struct Catalogue {
    /// Language code, then key, then text.
    strings: HashMap<String, HashMap<String, String>>,
    /// The languages the app is offered in, besides the fallback.
    offered: Vec<String>,
    current: String,
}

static CATALOGUE: LazyLock<RwLock<Catalogue>> = LazyLock::new(|| {
    let mut strings = HashMap::new();
    for (language, source) in BUILT_IN_FILES {
        strings.insert((*language).to_string(), parse(source).expect("Orba's own language files are valid"));
    }
    RwLock::new(Catalogue { strings, offered: Vec::new(), current: FALLBACK.into() })
});

/// Reads a language file: TOML whose tables nest into dotted keys and whose
/// values are all text.
fn parse(source: &str) -> anyhow::Result<HashMap<String, String>> {
    fn walk(prefix: &str, table: &toml::Table, out: &mut HashMap<String, String>) -> anyhow::Result<()> {
        for (name, value) in table {
            let key = if prefix.is_empty() { name.clone() } else { format!("{prefix}.{name}") };
            match value {
                toml::Value::String(text) => {
                    out.insert(key, text.clone());
                }
                toml::Value::Table(inner) => walk(&key, inner, out)?,
                other => anyhow::bail!("`{key}` must be text, not {}", other.type_str()),
            }
        }
        Ok(())
    }
    let table: toml::Table = source.parse()?;
    let mut out = HashMap::new();
    walk("", &table, &mut out)?;
    Ok(out)
}

/// Adds strings for a language, replacing any with the same key. Unless the
/// language is English, the app is then offered in it.
///
/// This is what [`Orba::translations`](crate::Orba::translations) calls;
/// call it directly in tests, or to add strings after the app has started.
pub fn add(language: &str, source: &str) -> anyhow::Result<()> {
    let parsed = anyhow::Context::context(parse(source), format!("reading the strings for `{language}`"))?;
    let mut catalogue = CATALOGUE.write().unwrap();
    catalogue.strings.entry(language.to_string()).or_default().extend(parsed);
    if language != FALLBACK && !catalogue.offered.iter().any(|offered| offered == language) {
        catalogue.offered.push(language.to_string());
    }
    Ok(())
}

impl Catalogue {
    fn find(&self, language: &str, key: &str) -> Option<&str> {
        self.strings.get(language)?.get(key).map(String::as_str)
    }

    /// The text for a key: in the current language, else in the same
    /// language without its region (`pt` for `pt-BR`), else in English.
    fn lookup(&self, key: &str) -> Option<&str> {
        let current = self.current.as_str();
        self.find(current, key).or_else(|| self.find(base(current), key)).or_else(|| self.find(FALLBACK, key))
    }

    fn offers(&self, language: &str) -> bool {
        language == FALLBACK || self.offered.iter().any(|offered| offered == language)
    }

    /// The offered language closest to the one asked for: the same, else
    /// one of the same language in another region, else English.
    fn closest(&self, wanted: &str) -> String {
        // Systems write `pt_BR.UTF-8` as often as `pt-BR`.
        let wanted = wanted.split('.').next().unwrap_or(wanted).replace('_', "-");
        if self.offers(&wanted) {
            return wanted;
        }
        let same_language = |offered: &&String| base(offered).eq_ignore_ascii_case(base(&wanted));
        if base(&wanted).eq_ignore_ascii_case(FALLBACK) {
            return FALLBACK.into();
        }
        self.offered.iter().find(same_language).cloned().unwrap_or_else(|| FALLBACK.into())
    }
}

fn base(language: &str) -> &str {
    language.split('-').next().unwrap_or(language)
}

/// The text for a key in the current language.
pub fn t(key: &str) -> SharedString {
    let catalogue = CATALOGUE.read().unwrap();
    catalogue.lookup(key).unwrap_or(key).to_string().into()
}

/// A title that may be a key: its text in the current language if the
/// catalogue has it, else the title as given.
///
/// Orba passes every title an app gives it through this (page and group
/// names in the shell, command names in the palette), so an app can give
/// a key where it would give a title, and the title then follows the
/// language while the app runs.
pub fn text(title: &str) -> SharedString {
    let catalogue = CATALOGUE.read().unwrap();
    catalogue.lookup(title).unwrap_or(title).to_string().into()
}

/// The text for a key, with each `{name}` in it replaced. [`t!`](crate::t)
/// is the short way to write this.
pub fn t_with(key: &str, values: &[(&str, &dyn Display)]) -> SharedString {
    let catalogue = CATALOGUE.read().unwrap();
    fill(catalogue.lookup(key).unwrap_or(key), values).into()
}

fn fill(text: &str, values: &[(&str, &dyn Display)]) -> String {
    let mut text = text.to_string();
    for (name, value) in values {
        text = text.replace(&format!("{{{name}}}"), &value.to_string());
    }
    text
}

/// The text for a number of things: `key.one`, `key.other` and so on,
/// whichever the current language uses for that number, with `{count}`
/// replaced by the number written the language's way.
pub fn plural(key: &str, count: u64) -> SharedString {
    plural_with(key, count, &[])
}

/// [`plural`], with other `{name}`s replaced as well.
pub fn plural_with(key: &str, count: u64, values: &[(&str, &dyn Display)]) -> SharedString {
    let catalogue = CATALOGUE.read().unwrap();
    let form = plural_form(&catalogue.current, count);
    let text = catalogue.lookup(&format!("{key}.{form}")).or_else(|| catalogue.lookup(&format!("{key}.other"))).unwrap_or(key);
    let written = group_digits(&catalogue.current, count);
    let mut all: Vec<(&str, &dyn Display)> = vec![("count", &written)];
    all.extend_from_slice(values);
    fill(text, &all).into()
}

/// Which plural form a language uses for a number, by the Unicode rules
/// for whole numbers: `one`, `few`, `many` or `other`.
fn plural_form(language: &str, n: u64) -> &'static str {
    match base(language) {
        // No plural forms.
        "ja" | "zh" | "ko" | "vi" | "th" | "id" | "ms" => "other",
        // Zero and one are singular.
        "fr" | "hi" | "bn" => if n <= 1 { "one" } else { "other" },
        "ru" | "uk" | "be" => match (n % 10, n % 100) {
            (1, tens) if tens != 11 => "one",
            (2..=4, tens) if !(12..=14).contains(&tens) => "few",
            _ => "many",
        },
        "pl" => match (n, n % 10, n % 100) {
            (1, _, _) => "one",
            (_, 2..=4, tens) if !(12..=14).contains(&tens) => "few",
            _ => "many",
        },
        "cs" | "sk" => match n {
            1 => "one",
            2..=4 => "few",
            _ => "other",
        },
        _ => if n == 1 { "one" } else { "other" },
    }
}

/// A whole number written the current language's way: `12,345` in English,
/// `12.345` in German.
pub fn number(n: i64) -> String {
    let language = current();
    let digits = group_digits(&language, n.unsigned_abs());
    if n < 0 { format!("-{digits}") } else { digits }
}

/// A number with a fixed count of decimal places, written the current
/// language's way: `2.5` in English, `2,5` in German.
pub fn decimal(value: f64, places: usize) -> String {
    let text = format!("{value:.places$}");
    let comma = matches!(base(&current()), "de" | "es" | "fr" | "it" | "nl" | "pt" | "ru" | "uk" | "pl" | "cs" | "sk" | "sv" | "nb" | "fi" | "tr" | "id");
    if comma { text.replace('.', ",") } else { text }
}

fn group_digits(language: &str, n: u64) -> String {
    let separator = match base(language) {
        "de" | "es" | "it" | "nl" | "tr" | "id" => ".",
        // A narrow no-break space.
        "fr" | "ru" | "uk" | "pl" | "cs" | "sk" | "sv" | "nb" | "fi" => "\u{202f}",
        "pt" => ".",
        _ => ",",
    };
    let digits = n.to_string();
    // Spanish leaves four-digit numbers ungrouped.
    if base(language) == "es" && digits.len() <= 4 {
        return digits;
    }
    let mut out = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index) % 3 == 0 {
            out.push_str(separator);
        }
        out.push(digit);
    }
    out
}

/// The code of the language now in use.
pub fn current() -> String {
    CATALOGUE.read().unwrap().current.clone()
}

/// The languages the app is offered in: English, and each the app was
/// given strings for. English first, then by name.
pub fn available() -> Vec<Language> {
    let catalogue = CATALOGUE.read().unwrap();
    let named = |code: &str| Language { code: code.to_string(), name: catalogue.find(code, "language.name").unwrap_or(code).to_string() };
    let mut others: BTreeMap<String, Language> = BTreeMap::new();
    for code in &catalogue.offered {
        let language = named(code);
        others.insert(language.name.to_lowercase(), language);
    }
    std::iter::once(named(FALLBACK)).chain(others.into_values()).collect()
}

/// What the user chose on the settings page, or `None` if the app follows
/// the system's language.
pub fn chosen(cx: &App) -> Option<String> {
    cx.try_global::<AppSettings>()?.0.get::<String>(LANGUAGE_SETTING).ok().flatten()
}

/// Changes the app's language and remembers the choice. `None` goes back to
/// following the system. Every window is redrawn and the menus are rebuilt.
pub fn set(language: Option<&str>, cx: &mut App) -> anyhow::Result<()> {
    if let Some(settings) = cx.try_global::<AppSettings>() {
        match language {
            Some(language) => settings.0.set(LANGUAGE_SETTING, &language.to_string())?,
            None => {
                settings.0.remove(LANGUAGE_SETTING)?;
            }
        }
    }
    apply(language.map(str::to_string).or_else(|| unchosen(cx)), cx);
    Ok(())
}

/// The system's language, as the operating system reports it.
pub fn system() -> Option<String> {
    sys_locale::get_locale()
}

/// The language the app starts in when the user has not chosen one and
/// the app said which with [`Orba::language`](crate::Orba::language).
struct StartIn(Option<String>);

impl gpui_kit::Global for StartIn {}

/// Sets the language as the app starts, before settings are known.
pub(crate) fn start(default: Option<String>, cx: &mut App) {
    cx.set_global(StartIn(default));
    apply(unchosen(cx), cx);
}

/// The language when the user has not chosen: the app's own default, else
/// the system's.
fn unchosen(cx: &App) -> Option<String> {
    cx.try_global::<StartIn>().and_then(|start| start.0.clone()).or_else(system)
}

/// Uses the saved choice, if there is one. Called once settings are known.
pub(crate) fn apply_saved(cx: &mut App) {
    if let Some(chosen) = chosen(cx) {
        apply(Some(chosen), cx);
    }
}

/// Switches to the offered language closest to `wanted`.
fn apply(wanted: Option<String>, cx: &mut App) {
    let language = {
        let mut catalogue = CATALOGUE.write().unwrap();
        let language = wanted.map(|wanted| catalogue.closest(&wanted)).unwrap_or_else(|| FALLBACK.into());
        catalogue.current = language.clone();
        language
    };
    // The kit's own text (calendars, dialogs, search boxes) follows.
    gpui_kit::component::set_locale(&language);
    crate::app::language_changed(cx);
    cx.refresh_windows();
}

/// Switches language without an app: for tests of text. Tests share one
/// catalogue, so a test that calls this must not run beside others that
/// read text.
pub fn use_language(language: &str) {
    let mut catalogue = CATALOGUE.write().unwrap();
    catalogue.current = catalogue.closest(language);
}

/// The text for a key in the current language, with values put in:
/// `t!("notes.greeting", name = user)` fills `{name}`.
#[macro_export]
macro_rules! t {
    ($key:expr) => {
        $crate::locale::t($key)
    };
    ($key:expr, $($name:ident = $value:expr),+ $(,)?) => {
        $crate::locale::t_with($key, &[$((stringify!($name), &$value as &dyn ::std::fmt::Display)),+])
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    fn placeholders(text: &str) -> Vec<String> {
        let mut found: Vec<String> = text.split('{').skip(1).filter_map(|rest| rest.split_once('}')).map(|(name, _)| name.to_string()).collect();
        found.sort();
        found.dedup();
        found
    }

    /// A translation that lacks a string, has one English does not, or
    /// drops a `{value}`, would show English, nothing, or a wrong sentence.
    #[test]
    fn every_language_has_the_same_strings_as_english() {
        let english = parse(BUILT_IN_FILES[0].1).unwrap();
        // Plural forms differ by language; what must match is the key
        // they hang from.
        let stem = |key: &str| match key.rsplit_once('.') {
            Some((stem, "one" | "few" | "many" | "other")) => stem.to_string(),
            _ => key.to_string(),
        };
        let mut problems = Vec::new();
        for (language, source) in &BUILT_IN_FILES[1..] {
            let strings = parse(source).unwrap();
            for (key, text) in &english {
                let Some(theirs) = strings.get(key) else {
                    if stem(key) == *key || !strings.keys().any(|other| stem(other) == stem(key)) {
                        problems.push(format!("{language} lacks {key}"));
                    }
                    continue;
                };
                if placeholders(text) != placeholders(theirs) {
                    problems.push(format!("{language} {key}: has {:?}, English has {:?}", placeholders(theirs), placeholders(text)));
                }
            }
            for key in strings.keys() {
                if !english.keys().any(|theirs| stem(theirs) == stem(key)) {
                    problems.push(format!("{language} has {key}, which English lacks"));
                }
            }
            assert!(strings.contains_key(&format!("orba.count.items.{}", plural_form(language, 5))), "{language} needs its own plural forms");
        }
        assert!(problems.is_empty(), "{}", problems.join("\n"));
        assert_eq!(BUILT_IN.len(), BUILT_IN_FILES.len());
    }

    #[test]
    fn plural_forms_follow_each_language() {
        assert_eq!([0, 1, 2].map(|n| plural_form("en", n)), ["other", "one", "other"]);
        assert_eq!([0, 1, 2].map(|n| plural_form("fr", n)), ["one", "one", "other"]);
        assert_eq!([1, 2, 5, 11, 21, 22, 25].map(|n| plural_form("ru", n)), ["one", "few", "many", "many", "one", "few", "many"]);
        assert_eq!([1, 3, 5, 12, 22].map(|n| plural_form("pl", n)), ["one", "few", "many", "many", "few"]);
        assert_eq!(plural_form("ja", 1), "other");
        assert_eq!(plural_form("pt-BR", 1), "one");
    }

    #[test]
    fn numbers_are_grouped_the_languages_way() {
        assert_eq!(group_digits("en", 1234567), "1,234,567");
        assert_eq!(group_digits("de", 1234567), "1.234.567");
        assert_eq!(group_digits("fr", 12345), "12\u{202f}345");
        assert_eq!(group_digits("es", 1234), "1234");
        assert_eq!(group_digits("es", 12345), "12.345");
        assert_eq!(group_digits("en", 999), "999");
    }

    #[test]
    fn a_file_with_something_other_than_text_is_refused() {
        assert!(parse("a = 1").unwrap_err().to_string().contains("`a` must be text"));
        assert_eq!(parse("[a.b]\nc = \"x\"").unwrap()["a.b.c"], "x");
    }
}
