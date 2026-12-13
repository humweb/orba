# Orba plan

Orba is a Rust framework for building desktop apps quickly, with AI built in. An app made with it can run entirely on the user's machine; a server is optional.

This file records what is built, what is left, and the known limits of what is built. The name reads as "Orba: Rust Blocks for Apps".

## Built

| Area | Crate | What it gives an app |
|---|---|---|
| UI | `orba` | GPUI Kit's components plus `Card`, `AspectRatio` and typography helpers |
| App shell | `orba::shell` | Sidebar navigation, pages that keep their state, command palette (with entries an app adds for what is open), sidebar sections of the app's own, status line |
| Chat | `orba::chat` | A complete chat view: streaming, tool cards with approval, attachments, thinking, usage, history |
| Data views | `orba::grid`, `orba::logs` | A sortable, searchable data grid with editors for each kind of value, rows kept up to date by key from a stream of changes, an app's own items in a row's right-click menu, status cells drawn as pills, meters drawn as bars, columns left out while the grid is narrow, row add/duplicate/delete, undo and pending changes, all usable from the keyboard; a log viewer |
| Look | `orba::theme`, `orba::icons` | Light, dark and follow-system; themes an app ships and the pair it starts in; the user's own themes in a folder every Orba app shares and watches, imported, exported, deleted, or made in the theme editor; a JSON Schema for theme files; compact, comfortable or relaxed density; every Lucide icon; custom icon sets |
| Shared pieces | `orba::ui`, `orba::dialog`, `orba::files`, `orba::format` | What every page is built from, so apps look alike: `Page` and `Section`, form fields, `segmented` and `select` bound to a value, `Prompt` asking for one value, `Form` for a form in a dialog that closes once its work is done, `EmptyState` and `Loading`, `pill` and `chip`, `Notice` (a message with the button that puts it right), tones for status colours, one spacing scale, confirmation before deleting, file dialogs that read and write off the UI thread, and sizes, durations, ages and shortcut hints as text. `docs/design.md` gives the rules; `examples/patterns` shows each |
| Charts | `orba::ui::chart` | `TimeSeriesChart`: values over time, several series lined up on one set of times, a legend, values written the app's way |
| Code | `orba::ui` | `CodeView` (a code editor that knows whether its text is saved, takes Cmd-S, and marks problems at their lines) and `DiffView` (two versions of a text side by side or in one column) |
| Editor pieces | `orba::ui` | `Tabs` and `TabStrip` for open documents, `TreeState` and `TreeView` for a list with folders and a filter, `Drawer` for a panel under or beside a page, `Pairs` for a table of keys and values, `Fields` for a form's text boxes, `Choice` for options with a mark, a group or switched off |
| IDE layout | `orba::ui` | `TabStrip` with the full tab menu (close others, unmodified, left and right; pin; copy path; split), a list of all tabs and dragging; `EditorArea` for groups of tabs split right or down; `ToolWindows` for tool windows at the left, right and bottom that open, hide, move between sides and resize, with the layout remembered |
| Interface size and look | `orba::scale`, `orba::look` | One setting (and Cmd-plus, Cmd-minus, Cmd-0) for how big text, icons and rows are, starting from the system's text size on Windows and GNOME; `Look` for the sizes of Orba's own parts a theme does not hold |
| Commands | `orba::MenuCommand` | One declaration puts a command in a menu, on a shortcut and in the palette, with its hint text |
| Memory and tasks | `orba::memory`, `orba::task` | The window's size and place, the shell's last page and sidebar, split sizes and anything a view asks to keep, remembered between runs; `Loader` for what a view loads (latest answer wins, cancel stops the work, the old value stays while reloading) and `Debounce` |
| Languages | `orba::locale` | One catalogue of strings per language for Orba's text and the app's; plural forms; numbers written the language's way; the system's language at first, the user's choice after. Orba's text is in English, German, Spanish, French, Japanese, Brazilian Portuguese and Simplified Chinese |
| Notifications | `orba::notify` | Toasts and operating-system notifications |
| Settings | `orba::settings`, `orba::models` | A settings page with a searchable menu of pages (General, Model, Appearance, and the app's own), where a change applies at once; preferences declared as `Setting<T>`; model providers chosen in-app and extensible by plugins. Built in: Anthropic, OpenAI, xAI, Gemini, Mistral, DeepSeek, Groq, OpenRouter, Ollama, the coding agents, an Orba server |
| Models | `orba-ai` | Claude, OpenAI-compatible servers, Ollama, an Orba server, an offline stand-in; agent loop with tools; structured output; batch; embeddings |
| Coding agents | `orba-acp` | Claude Code, Codex, Gemini CLI, OpenCode or any agent that speaks the Agent Client Protocol, run as its own program and used as a chat model: its replies, reasoning and tool use are shown, and it asks before changing anything |
| Terminal | `orba-term` (`terminal` feature) | Ghostty's terminal core (libghostty-vt) on a local PTY or any byte stream, drawn by `TerminalView` in the theme's colours: selection, copy and paste, mouse reporting, the alternate screen, wide characters, input methods |
| Tools | `orba-mcp`, `orba-plugin` | MCP servers, including the skills they publish, checked before use; JavaScript plugins with approval and their own tools |
| Local data | `orba-data` | Settings and chat history in JSON files, or in SQLite with the `sqlite` feature; SQLite with migrations; OS keychain; vector store; synced documents |
| Databases | `orba-db` | One interface to SQLite, PostgreSQL, MySQL and SQL Server: values bound apart from the SQL, all-or-nothing groups of statements, column details; other databases are added as drivers |
| Retrieval | `orba-retrieval` | Index documents and let a model search them |
| Sync | `orba-sync` | Work offline, reconcile with a server later |
| Networking | `orba-net` | Typed calls and streams between app and server |
| Server | `orba-server` | Model proxy, auth, usage tracking and limits, TLS, Anthropic and OpenAI wire formats |

An app turns on what it uses with Orba's features: `sqlite`, `postgres`, `mysql`, `sqlserver`, `agents`, `mcp`, `retrieval`, `sync`, `code` (code highlighting), `terminal`, or `full` for all. With none, it has the shell, chat, grid, logs, themes and the assistant, and keeps its settings and chat history in JSON files. HTTPS everywhere uses the system's TLS (`native-tls`); only the SQL Server driver brings a second TLS library.

Guides for people and AI coding agents are in `docs/`, with skills for Claude Code in `.claude/skills/`. `orba new` copies both into every new app, with a `CLAUDE.md`; `orba skills` refreshes them. The code in them is compiled with the tests.

Examples: `hello`, `chat`, `gallery`, `plugins`, `server`, `studio` (standalone app), `dbclient` (database client), `ops` (cluster console), `terminal`, `stream_bench`.

## Remaining

In order.

1. **Windows and Linux.** In CI, Orba compiles on both, every test passes on Linux, and all but one pass on Windows. No app has been run on either and nothing on screen has been seen there. Needs a machine of each kind.
2. **First run against live providers.** Every provider path is tested against fake servers only. Needs an API key.
3. **Packaging for Windows and Linux**, and notarization on macOS. `orba package` already makes a signed `.app` and `.dmg` on macOS.
4. **Publishing.** The crates are ready to publish and `scripts/release.sh` does a dry run of all fourteen, but nothing has been published to crates.io. Until it is, `orba new` points a new project at a local checkout or a git URL.

Done since this plan was first written: the `#[tool]` macro; the `orba` command with its `app`, `data` and `minimal` templates; `orba package` for macOS; and `orba doctor`, which checks an app's build size, build speed and slow drawing, and fixes what it safely can.

## Performance

Measured in an optimized build with `cargo test -p orba --release --test perf -- --ignored --nocapture --test-threads 1`. Run it again after changing anything on these paths.

| What | Size | Time |
|---|---|---|
| Data grid: load | 200,000 rows | 5 ms |
| Data grid: first search after loading | 200,000 rows | 15 ms |
| Data grid: each further keystroke of a search | 200,000 rows | 2 ms |
| Data grid: sort by a text column | 200,000 rows | 24 ms |
| Data grid: sort by a number column | 200,000 rows | 17 ms |
| Data grid: draw a frame | any | under 1 ms |
| Chat: draw a frame | 900 rows of history | 0.2 ms |
| Log view: add a line | 50,000 held | 0.1 microseconds |
| Log view: draw a frame | 50,000 held | 0.1 ms |
| Vector search | 50,000 passages of 512 numbers | 20 ms |

A shipping build (`cargo build --profile dist`, macOS on Apple silicon) of the `ops` and `studio` examples is about 25 MB each, with every Lucide icon and SQLite included, and takes about a minute and a half to compile from scratch. The `hello` example, with no features, is 16.8 MB (21.8 MB before the parts became features) and depends on 579 crates instead of 685.

Rules the code follows to stay there:

- Lists and tables draw only what is on screen.
- Work that depends on the data, such as a row's search text or a sort key, is done once and kept, not redone per keystroke or per comparison.
- Anything that waits on disk or network runs off the UI thread: history writes, file reads, model calls, sync.
- Large values that are passed around whole, such as attachments, are shared rather than copied.
- Model requests reuse the provider's cache: stable tool order, a marked system prompt, and automatic caching of the conversation.

## Known limits

These are gaps in what is already built. Each is a candidate for a later round.

### Releasing

- Nothing has been published. `scripts/release.sh` has only been run as far as its dry run.
- The crates are released together at one version. The script publishes them one at a time and can be run again after a failure, but that path has not been exercised.
- GitHub Actions run the tests on macOS and Linux on every push, check that everything compiles on Windows, and publish the guides as a website. The tests also run on Windows, where one fails (see Models and agents) and is allowed to.
- The tests that drive a window do so without showing one, so passing on Linux and Windows says the logic is right there, not that anything draws correctly.
- A release from a version tag is written (`.github/workflows/release.yml`) but has never run. It needs each crate published once by hand first, and this repository named as a trusted publisher in each crate's settings on crates.io.
- The website is a front page and the guides. API documentation is not on it; that will be on docs.rs once the crates are published.
- `orba-cli` carries its own copies of the templates, guides and skills (`crates/orba-cli/bundle`), since a published crate holds only its own folder. A test fails when they fall behind; `ORBA_UPDATE_BUNDLE=1 cargo test -p orba-cli bundle` updates them.

### Guides and skills

- The code samples are compiled, and the test file in the testing guide is run, but the rest are not run: a sample can compile and still describe behaviour wrongly.
- They were tried once: an agent with no other knowledge built an inventory app (an editable grid over SQLite, two assistant tools, a command, sixteen tests) from a generated project in about five compile-fix cycles. What it reported wrong or missing was fixed; the fixed guides have not been tried again.
- The guides cover what an app usually needs. The server, plugins written in JavaScript, batch processing, typed network endpoints and custom database drivers are documented only in their crates' own doc comments.
- The component table names the common components. The rest of the kit's components are not described; the `gallery` example shows some.
- An app's copy of the guides is as old as the Orba that made it, until `orba skills` is run again.
- The skills are written for Claude Code's skill format. Other coding agents can read the same files but will not pick them up by themselves.

### Packaging

- macOS only. There is no installer for Windows or Linux.
- The app is built for the Mac it is packaged on (Apple silicon here), not as a universal binary that also runs on Intel Macs.
- Signing with a Developer ID certificate is supported but has not been exercised, and notarization is not automated. An app signed without an identity is refused by other Macs until their owner allows it.
- An app signed without an identity gets a new signature on every build, so macOS asks again, once, for permission to read the secrets the previous build saved. All of an app's secrets are one keychain item on macOS for that reason; answering "Always Allow" stops the question until the next build.
- An app whose secrets were saved before they were kept as one item is asked about each old item one more time, as it is moved in.
- The disk image is plain: no background picture or arranged icons.
- About 0.5 MB of a shipping build (2 to 3%) is image formats nobody asked Orba for: WebP, OpenEXR, TIFF, GIF and QOI decoders, with rayon. GPUI (`gpui-pre`, a snapshot of Zed's GPUI, and `gpui-fast` alike) lists every format itself, with no feature to leave them out, and Cargo cannot take a feature away from outside; so an app cannot shed them without patching GPUI. They are also what lets `img()` show such files. Measured on `examples/hello` (21 MB) with `cargo bloat`.
- Test builds (GPUI Kit's `test-support`) turn on all of `image`'s default formats, among them AVIF with the rav1e encoder: about 5 seconds of a fresh `orba` test build's 263 seconds of compiling, and none of a shipping build.
- `orba doctor` judges which of Orba's features an app uses by what its code names (`orba::db`, `orba::mcp` and so on), so a feature used only through what the app reads at run time can look unused; it reports database drivers as unused only when nothing uses `orba::db`, and never touches `sqlite` or `agents`. Its check for slow calls in `render` is by pattern, not by type: it can miss a slow call hidden behind a function, and treats code in a closure given as an argument (a click handler) as running later. It has been run on the templates, api-tool and db-gui, all of which it passes.

### Databases

- Tested against PostgreSQL 17, MySQL 8 and SQL Server 2022 in local containers. Encrypted connections to them, and other versions or hosted variants, are untested.
- A connection runs one statement at a time; there is no connection pool for PostgreSQL or SQL Server.
- A transaction is a list of statements given up front (`Connection::transaction`). There is no way to read inside one and then decide what to write. On MySQL a statement that changes a table's structure commits whatever came before it, as MySQL always does.
- Bound values are text, numbers, true/false and no value. Binary data cannot be bound.
- On PostgreSQL, a statement that binds values gets its results in a different form from one that does not. Common types read the same either way (tested: numbers, text, dates and times, UUID, JSON, one-dimensional arrays, enums). Less common ones, such as ranges, intervals and nested arrays, come back as text only from a statement without bound values, and as a size otherwise. The `?` JSON operator cannot be written in a statement that binds values; `jsonb_exists` can.
- Values arrive as a small set of kinds (number, text, true/false, nothing, binary size). Dates, JSON, arrays and exact decimals too large for a float come back as text.
- SQL Server gives a count of changed rows for INSERT, UPDATE, DELETE and MERGE, but not for those using OUTPUT or for other statements.
- A column is recognized as a choice from a PostgreSQL enum, a MySQL `ENUM`, or a SQLite rule of the form `CHECK (column IN ('a', 'b'))`. SQL Server check constraints, other shapes of rule, and MySQL `SET` are not read, and those columns edit as text.
- The database client saves pending changes together and requires each to find exactly one row by its primary key, so a row someone else removed stops the save. It does not notice that someone else changed other columns of a row; the later save wins for the columns it writes.
- After a save the client reads the table again from the top, losing the scroll position and sort. A new row leaves its empty cells to the database, so it cannot put "no value" into a column that has a default. Tables without a primary key, and views, are read-only.
- In the app itself the editors were driven against PostgreSQL and SQLite. MySQL and SQL Server are covered by the driver tests only.

### Theming, icons, notifications and data views

- System notifications are tested only as far as handing them to the operating system. None has been confirmed appearing in the macOS notification centre.
- The grid's keyboard works on one cell at a time: there is no selecting a block of cells, so copy, cut, paste and emptying act on the current cell (or copy the chosen row when the grid is not editable). Pasting several rows or columns at once is not supported.
- In the time editor Tab walks hours, minutes and seconds and then leaves the cell without moving to the next one; a digit typed onto a time cell opens the editor but is not entered.
- The grid's shortcuts are fixed. An app cannot rebind them except by binding its own keys in the `OrbaGrid` context.
- Shortcuts were pressed for real on macOS only. Their Ctrl forms for Windows and Linux are bound but untested.
- The time editor works in whole seconds. The date-and-time editor picks the day from the calendar; the time is typed. Neither offers a time zone.
- Rows added to a grid stay at the bottom until saved. Pending changes live in memory: replacing the grid's data, or quitting, drops them.
- An `Age` column redraws the grid once a second while it holds one; searching it finds the stored seconds, not the `5m` shown.
- Rows given by key (`upsert_rows`, `remove_rows`) are arranged again in full for each call, sort included: a call per burst of changes, not per change. Removing rows renumbers those after them. Keyed rows and kept changes do not mix: keyed rows drop the changes.
- The data grid sorts and searches the rows it has been given. It can be fed a page at a time (`append_rows`, as the database client does), but sorting and searching then cover only the pages loaded so far, not the whole table.
- There is no Orba wrapper for a tree view or for dockable panels. The kit has both; the examples use a plain list and fixed splits.
- The database client's SQL box is a single line, with no highlighting or completion.
- Past notifications are kept (`notify::history`), but there is no ready-made panel that lists them.

### Design standards, settings and languages

- Checked against GPUI Kit's design and coding guides: Orba's pieces use no raw colours, the arrow cursor on controls (the pointing hand was taken off eleven), and show selection by fill rather than an edge bar (the sidebar's rail was taken off). The pieces' layout sizes are in rems; the `px(..)` left are physical (one-pixel lines, the grab area of a resize edge, window sizes, grid column widths the app gives in pixels) or added to a density size and scaled with it. `width::FORM`, `READING`, `SIDE_PANEL` and `LABEL` stay pixel constants, as apps pass them where GPUI Kit takes pixels; they do not grow with the interface size. Public structs with public fields are `#[non_exhaustive]` with constructors or builders (`Route::new`, `AppInfo::new`, `ModelChoice::new(..).model(..)`, `CellEdit::new`, `Look::default().sidebar_width(..)`); `ui::Pair` has `Pair::new(..).enabled(..).secret(..)`. `Loader`, `Job` and `Fields` detach the observation of an entity they own, which ends with it.

- The standards in `docs/design.md` are kept by using the shared pieces; nothing checks an app that lays a page out by hand.
- Orba's own older screens (the chat view, the grid's toolbar, the log view) were not rebuilt on `Page` and the spacing scale. Their text is translated.
- Keyboard reach and focus rings are the kit's. Nobody has run a screen reader over an Orba app, and contrast was checked by eye on the built-in themes only.
- Settings rows built with `SettingField::render` (the model form, the theme and density choices, the language) have no reset button; rows built from a `Setting<T>` do.
- A setting that fails to save is reported on standard error only.
- The settings page sits inside the shell beside the shell's own sidebar, so a narrow window shows two side menus.
- Translations were written by a model and not read by native speakers. They use macOS's terms where macOS and Windows differ ("Sichern", "Ajustes", "存储").
- GPUI Kit's own text (calendar, the search box in settings, a few dialogs) has no German, Spanish or French, so those pieces stay in English in those languages.
- Text read once when a view is made (an input's placeholder, a title given as text rather than a key, menus given with `Orba::menus` rather than `menus_with`) changes at the next start. Model provider names and hints registered by plugins are fixed when the settings page is first opened.
- Dates are not written per language. Right-to-left languages are not laid out. Plural rules cover English-like languages, French, Japanese, Chinese, Korean, Russian, Ukrainian, Polish, Czech and Slovak; others are treated like English.
- Errors from outside the app (databases, model providers, the file system) are shown as they arrive, mostly in English. So are the messages a model choice is refused with.
- The language is one setting for the whole process, so tests that change it need their own test file and a lock.

### Remembered state and background work

- The main window's size and place are remembered; other windows an app opens are not.
- A window opens at the size of its content but reports its size with its title bar, so Orba keeps the content's size. That was seen to reopen at the same size on macOS. Windows and Linux may measure differently and have not been tried; nor has reopening maximized or full screen.
- A window last seen on a screen that is gone opens where the system puts it. Changes of screen scale are not allowed for.
- A `Job` cannot be cancelled, by design: it is for saving and the like.
- `orba::app::bind` keeps each binding's keys for the life of the app, so it is for start-up, not for making bindings over and over.
- `Loader` stops replaced or cancelled work by dropping it. Work that ignores being dropped (a blocking call on a thread of its own) runs to its end unseen.
- What is remembered is written 400 ms after the last change and when the app quits; a crash inside that time loses it.

### Themes

- The theme editor offers 23 colours, the corner rounding, two fonts and the density; the rest (chart colours, the code editor's colours, shadows) are edited in the file. Fonts are typed by name, and one that is not installed falls back without a word.
- The themes folder is watched with the system's file watcher, tried on macOS only. A file edited by hand shows within about a second.
- A user's theme cannot take the name of one an app ships; if an app later ships a theme with a name the user already has, the app's is used and the Themes page says so.
- The JSON Schema is GPUI Kit's own with Orba's part added; it is regenerated by a test, and published with the website. Nothing checks theme files against it but an editor that reads JSON Schema.
- Zed themes are converted by a fixed table of Zed's interface colours to GPUI Kit's; a Zed colour with no counterpart is dropped, and GPUI Kit works the rest out. Tried with a hand-written Zed file in the tests and with Catppuccin on screen.
- Without its `tree-sitter` feature (Orba's `code`), GPUI Kit 0.11 highlights no code, reads the code editor's colours under underscored names (`editor_background`) and no status colours. Theme files always use Zed's dotted names and keep the status colours; Orba renames the editor colours as it loads a file into such a build, so a theme reads the same in apps built either way, and exporting keeps what that build could not read. GPUI Kit's own Default Light and Default Dark are read by Orba from a copy of GPUI Kit's theme file (`crates/orba/src/theme/gpui-kit-default-theme.json`, Apache-2.0) so they keep their editor colours in every build; a test fails if the copy drifts from the file of the GPUI Kit in use, and it is to be copied again when GPUI Kit is upgraded.
- The first read of the themes folder is done as the app starts, before the window opens, so the user's theme is there at once; later reads are off the UI thread.

### Interface size and look

- macOS has no system text-size setting an app can read, so there the interface starts at 100%. The Windows and GNOME readings run a command (`reg`, `gsettings`) once at start and have not been tried on either system.
- What is drawn in fixed pixels does not grow: GPUI Kit's own fixed sizes, an app's `px(..)`, and a side of tool windows the user dragged (kept at the size dragged).
- The code editor's text follows the theme's monospace size, which the interface size scales; an app's own editor font setting would be on top of that.

### Code and differences

- `CodeView` marks a problem from its column to the end of its line; there is no way to mark a range within a line. Problems are not listed anywhere but the editor.
- No completion or schema checking of its own: the app checks the text and gives the problems.
- `DiffView` compares two texts it is given once; it does not follow an editor as the user types. It shows three lines around each change.
- Seen on macOS in the gallery example, dark theme, with YAML.

### Tabs, trees and the other larger pieces

- `TreeView` builds only the rows in view (GPUI's `uniform_list`): a 303-row tree draws a frame in 0.48 ms against 2.53 ms when every row was built, and longer trees cost no more. Every row must be one height, which tree rows are. In a box whose height follows its content the tree is as tall as its rows and builds them all.

- `TreeView` draws every row it is given; a tree of many thousands of open rows is not drawn a screenful at a time as the data grid is.
- A tree's `count` is what the app gives it; it is not recounted for what a filter lets through.
- What is remembered per record under a key the app builds (`workspace.tabs.<id>`) stays until the app calls `memory::forget`.
- Tabs are dragged within a strip, between an `EditorArea`'s groups and onto a group's right or bottom edge to split it; not out of the window.
- The list of all tabs shows from the frame after the tabs first run past the strip's end.
- A split's sizes are kept by where the split is in the layout; a split that moves (because a group beside it closed) starts even again.
- Tool windows dock to two places on each of four sides, or float. A floating window's size and place are not kept, and it does not follow the main window when that moves. A tool window cannot be split into tabs of its own.
- Cmd-W closes a tab inside an `EditorArea` or a view that sets `TABS_CONTEXT`; elsewhere it still closes the window.
- `EditorArea`'s label and body closures are not given the app, so a label that needs it is worked out before drawing.
- `Pairs` has two columns. A table with more (a certificate's host, file and key) is still the app's own.
- `Choice`'s mark is one of the five tones, not any colour.
- `MenuCommand` titles and menus are read when the menus are built: at start and when the language changes. A command cannot be ticked, switched off or hidden while the app runs.
- `files::watch` is always there (the `watch` feature is kept, and does nothing, so apps that turned it on still build). Its test has passed on macOS only; Linux and Windows are untried. A watched folder is watched to any depth, with no way to leave parts out. A file that never stops changing is reported every two seconds. Files whose names start with `.` and end in `.tmp` are not reported, as `write_atomically` uses such names.
- `write_atomically` keeps a file's permissions and writes through a link, but not its owner, extended attributes or macOS's other metadata.
- Times of day are always by the 24-hour clock. Dates have no weekday names and no long form.
- `RecordSecrets` cannot make the database and the keychain one transaction; if the app is killed between the two writes, a row can be left without its secret.
- The reference app's Workbench page was looked at in dark mode on macOS only.

### Found in api-tool and db-gui, not yet in the framework

- A page's title edited in place has a slot (`Page::title_with`) but no ready-made control.
- A key and value table with more than two columns.
- Dragging to reorder tabs or tree rows.

### App shell

- No tray or menu-bar icon. An app can keep running with no window (`Orba::keep_running`) and be reached from its dock icon or menus, but cannot put an icon in the system tray.
- No tabs or dockable panels within a page.
- Menu items run actions defined in code; commands registered by plugins appear in the command palette but not in the menu bar.

### Standalone apps, settings and sync

- The keychain is verified on macOS only. Windows Credential Manager and the Linux Secret Service are untested.
- Sync resolves conflicts by "later edit wins" for the whole document. Edits are not merged, and "later" depends on each machine's clock.
- Chat history is not synced. Only documents an app puts in a `SyncStore` are.
- Without the `sqlite` feature, settings and each conversation are JSON files written whole on every change. That suits preferences and chats of ordinary length; a conversation of thousands of messages is rewritten each time one is added.
- Settings and chat history kept in JSON files are not moved into SQLite when an app later turns on `sqlite`, or back: the app starts with empty ones.
- Sync is pull-based. The server does not push changes.
- Deletion markers are only dropped when an app or server calls `forget_deletions`; nothing does it on a schedule. A copy that syncs after a marker is dropped keeps the deleted document.

### Terminal

- Building needs Zig 0.15.2 on `PATH` (libghostty-vt 0.2.2 builds Ghostty from source; Zig 0.16 does not work). CI installs it with `mlugg/setup-zig`, which has not run yet.
- Seen working on macOS: a zsh prompt with colours and a right-hand prompt, bold, underline, wide Japanese characters in their columns, `vi` on the alternate screen with the arrow keys, typing, and the window closing when the shell exits. Linux and Windows are untried; on Windows the PTY is ConPTY through `portable-pty`, untested here.
- Kitty graphics are decoded by the session (`Frame::placements`) but `TerminalView` does not draw images.
- The view draws every row each frame; it does not keep shaped rows between frames. Fine for a terminal's size, not measured against a busy full-screen program.
- No search box: the session can search its scrollback (`Session::search`), but the view has no bar for it. Hyperlinks are underlined but not opened by a click. No blinking cursor.
- Text being composed by an input method is drawn at the cursor; only typing through the platform's input path was tried, not a real CJK input method.
- Option is taken as making characters on macOS, never as Alt; there is no setting for it yet.
- The session code started as Witty's terminal crate (by the same author); fixes there are not shared automatically.

### Coding agents (Agent Client Protocol)

- Not yet run against Claude Code, Codex or Gemini CLI. The client is tested against a stand-in agent that speaks both versions of the protocol, and its version 1 greeting and session opening were checked against the real OpenCode, with no message sent. `cargo test -p orba-acp --test live -- --ignored claude_code --nocapture` sends two short messages to the real thing.
- Version 1 is spoken unless an app asks for version 2 with `AcpAgent::protocol(2)`. Version 2 is a preview that agents may still change, and it has been checked only against the stand-in, written from the published description. The settings page has no switch for it.
- Of version 2, a turn, permission, tool output in pieces, plans, usage, commands, settings and cancelling are handled. Sub-agent sessions, terminals shown by the agent, forms the agent asks the user to fill in, compaction notices, resuming a saved session and stopping a single background tool are not: such updates are passed over.
- The agent reads, writes and runs things itself in its working folder. The app does not offer it the editor-style services Zed does (reading unsaved files, running its commands in a terminal the user can see), and does not show a file change for review before it is made: only the agent's own request for permission, answered with Allow or Decline. "Always allow" is never chosen for the user.
- The agent's commands are offered after a `/` only once it has started, which is on the first message of an app run. Its model can be named in settings and its mode and other settings from code (`AcpAgent::mode`, `option`), but there is no menu of them in the chat, and a model name the agent does not have is only reported when the first message is sent.
- The chat shows how full the agent's memory is and what the conversation has cost, as the agent reports them. Token counts in and out are not reported by agents, so those totals, and the server-side usage records, stay empty.
- The app's own tools and MCP servers are not passed to the agent.
- A conversation continues in the agent's memory only while the app runs. Reopened later, or after the agent's program restarts, the earlier messages are sent again as text; the agent's own saved session is not resumed.
- A file attached in the chat reaches the agent only if it is an image and the agent takes images.
- The Claude Code and Codex adapters are fetched and started with `npx`, so they need Node.js and, the first time, a network connection. On Windows the program is started directly rather than through a shell, which is untested.

### Skills from MCP servers

- Tested against a hand-written server only. No real server that publishes skills has been connected.
- Loading a skill asks the user every time. An approval is not remembered, so nothing has to be re-checked when a skill changes, but a skill used often asks often.
- Verified files are not kept on disk: each load and each file read goes back to the server.
- Skills whose content the server makes up as it goes (no fixed list of files) are not offered or loaded.
- A skill's own permission requests, such as the tools it says it needs, are not acted on: the skill is text for the model and grants nothing.
- The list of skills is read once, when the tools are made. A server that adds a skill later is not noticed, though a new skill can still be loaded by its address.
- Only skills are taken from the newer MCP extensions. Long-running tasks, forms a server asks the user to fill in, and file uploads are not supported.
- Nothing in the app shell lists skills for the user to pick; the model chooses them, or code calls `McpServer::skills`.

### Models and agents

- xAI, Gemini, Mistral, DeepSeek, Groq and OpenRouter are offered through their OpenAI-style addresses, with no default model name and no request made to any of them yet.

- No provider has been exercised against its live API: prompt caching savings, thinking summaries, structured output, batch and attachments are built to documented request shapes.
- Compaction of long Claude conversations is opt-in and tested only against a canned response.
- Batch processing wraps Anthropic's API only.
- Tool input reaches JavaScript plugin tools without schema validation.
- On Windows a JavaScript plugin cannot read a file it was granted: the test for it fails in CI, with the path check in the plugin runtime (a dependency) refusing a path it should allow. Not investigated further.
- Plugins cannot contribute commands or menus, and the plugin permission prompt shows raw manifest text for detailed grants.

### Chat

- Image thumbnails in the chat have not been seen on screen, only tested.
- Attachments are stored inside the history database, so it grows with every file sent.
- PDFs can be attached to a chat but not indexed for retrieval.

### Retrieval

- Search compares the query with every stored passage: fine to tens of thousands, not beyond roughly a hundred thousand.
- The offline embedder matches on shared words, not meaning.

### Server

- Token limits are checked when a call starts, so a caller can overshoot by the calls already in flight.
- The per-chat limit only applies to requests that name their chat.
- Day and month limits are rolling windows, not calendar periods.
- A renewed TLS certificate is picked up from its files within five minutes. One supplied as text (`tls_pem`) still needs a restart.
- The operator view of usage (`GET /v1/admin/usage`) is totals per caller only, with no breakdown by model or day.
- In the Anthropic and OpenAI formats: sampling settings are ignored, forced tool choice and built-in vendor tools are refused, stored Responses conversations are refused, and prompt-caching markers on text are not forwarded.
