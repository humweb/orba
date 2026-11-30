# Languages

Every piece of text Orba shows comes from a catalogue of strings, one file per language. An app puts its own text in the same catalogue. Orba's own text is translated into English, German, Spanish, French, Japanese, Brazilian Portuguese and Simplified Chinese.

## The app's strings

One TOML file per language. Tables nest into dotted keys; `{name}` is filled in when the text is shown.

```toml
# locales/en.toml
[notes]
title = "Notes"
greeting = "Hello, {name}"
count.one = "{count} note"
count.other = "{count} notes"
```

```toml
# locales/es.toml
[notes]
title = "Notas"
greeting = "Hola, {name}"
count.one = "{count} nota"
count.other = "{count} notas"
```

Give them to the app. English is always offered; each other language the app is given strings for is offered too.

```rust,ignore
Orba::new("Notes")
    .local_data("notes")?
    .translations("en", include_str!("../locales/en.toml"))
    .translations("es", include_str!("../locales/es.toml"))
    .run(|window, cx| /* ... */);
```

With more than one language, the app starts in the system's language if it has it (a Mexican Spanish system gets `es`), the General page of settings offers the choice, and the choice is kept. `Orba::language("es")` sets the language to start in instead of the system's.

Start the app's keys with its name. Keys starting `orba.` are Orba's own text; an app can replace any of them by giving the same key, and can supply them for a language Orba has no translation for.

## Looking text up

```rust
use orba::locale::{self, plural, t};

# locale::add("en", r#"
# [notes]
# title = "Notes"
# greeting = "Hello, {name}"
# count.one = "{count} note"
# count.other = "{count} notes"
# "#).unwrap();
assert_eq!(t("notes.title"), "Notes");
assert_eq!(orba::t!("notes.greeting", name = "Ada"), "Hello, Ada");
assert_eq!(plural("notes.count", 1), "1 note");
assert_eq!(plural("notes.count", 12_480), "12,480 notes");
```

- `t(key)` is the text in the current language. If the language lacks the key, the English text is used; if English lacks it too, the key itself is shown, so a missing string is noticed.
- `orba::t!(key, name = value, ..)` fills `{name}`.
- `plural(key, n)` picks `key.one`, `key.other` and, for languages that have them, `key.few` and `key.many`, by the language's own rules, and fills `{count}` with the number written the language's way. Japanese and Chinese need only `.other`.
- Never build a sentence by joining pieces: word order differs between languages. Write the whole sentence as one string with `{names}` in it.

Call `t` in `render`, not once when the view is made, and the text changes as soon as the user picks another language.

## Titles the shell is given

Where Orba takes a title (a page or group name in the shell, a command's name), a key can be given instead, and the title then follows the language while the app runs:

```rust,ignore
AppShell::new("Notes", window, cx)
    .page("notes", "notes.title", |_, cx| /* ... */)
```

Menus the app adds are built again in the new language if they are given with `Orba::menus_with(|cx| ..)` rather than `Orba::menus(..)`.

## Numbers, sizes and times

| Function | Gives |
|---|---|
| `locale::number(12480)` | `12,480`, or `12.480` in German |
| `locale::decimal(2.5, 1)` | `2.5`, or `2,5` in German |
| `format::bytes(2560)` | `2.5 KB` |
| `format::duration(d)` | `142 ms`, `2.50 s`, `1 min 35 s` |
| `format::duration_in(d, Unit::Milliseconds, 1)` | `142.0 ms`, `2500.0 ms`: one unit, for a column that lines up |
| `format::ago(time)` | `5 minutes ago` |
| `format::until(time)` | `in 5 minutes` |
| `format::time(moment, true)` | `14:02:11`, on this computer's clock |
| `format::date(moment)` | `Nov 3`, or `Nov 3, 2025` in another year; `3 nov` in Spanish |
| `format::date_time(moment, false)` | `Nov 3, 14:02`; only the time for today |
| `format::shortcut("cmd-s")` | `⌘S` on macOS, `Ctrl+S` elsewhere |

## In tests

Tests run in English whatever the machine's language, so a test can check the text it sees. To test another language, call `locale::use_language("es")`. The language is one setting for the whole test program, so tests that change it must not run beside tests that read text: give them their own test file and a lock, as `crates/orba/tests/locale.rs` in the Orba repository does.

## Limits

- Text read once when a view is made (the placeholder of an input, a title given as text rather than a key) changes when the app next starts.
- GPUI Kit's own text (the calendar, the search box in settings) is in English, Japanese, Brazilian Portuguese, Russian, Chinese and partly Italian. In German, Spanish and French those few pieces stay in English.
- Dates use each language's order and month names, but times are always by the 24-hour clock, and there are no weekday names or long forms.
- Text is laid out left to right. Right-to-left languages are not handled.
- Errors that come from outside the app (a database, a model provider) are shown as they arrive, usually in English.
- Orba's translations were written by a model and have not been read by native speakers.
