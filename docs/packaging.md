# Packaging

```sh
cargo build --profile dist     # the optimised build
orba package                  # a .app in target/package (macOS)
orba package --dmg            # and a disk image to hand out
orba package --dmg --sign "Developer ID Application: Your Name (TEAMID)"
orba doctor                   # what makes the build bigger or slower than it needs to be
```

## Build doctor

```sh
orba doctor           # what makes the build bigger or slower than it needs to be
orba doctor --fix     # make the safe fixes to Cargo.toml
orba doctor --build   # build what you ship and say how big it is, and which crates take the room
```

`orba doctor`, run in the app's folder, reads `Cargo.toml` and the code and reports on three things:

| Looks at | Finds |
|---|---|
| The size of what you ship | A `[profile.dist]` without link-time optimisation, one codegen unit or stripped symbols; Orba features the code does not use (a database driver with no `orba::db`, MCP, document search or syncing nobody calls, `full`); GPUI Kit's every-language bundle; GPUI Kit's inspector or profiler left on |
| Build speed | Dependencies built with debug info in debug builds; a slow linker on Linux |
| The running app | A `render` that reads a file, queries a database, runs a program or waits on a future, with the file and line; debug builds of the UI toolkit that stutter |

`--fix` changes only `Cargo.toml`, keeps its comments, and makes only the safe changes: the profiles, and turning off features the code plainly does not use. It never turns off `sqlite`, which would move where the app keeps its settings, and keeps it on when it turns off `retrieval` or `sync`, which brought it. In a workspace, profiles belong in the workspace's `Cargo.toml`, and that is where it puts them. What it cannot fix (a slow `render`) it lists with where to look.

Its judgement of features is by what the code names: a feature used only through text the app reads at run time (a connection string typed by the user, say) looks unused to it. Apps that connect to databases they are told about at run time should keep their drivers whatever it says, and so it only reports drivers as unused when nothing uses `orba::db` at all.

## Details for the installer

`orba package` reads the app's details from `Cargo.toml`:

```toml
[package.metadata.orba]
name = "My App"                    # shown under the icon
identifier = "com.example.my-app"  # unique to the app; never change it once shipped
icon = "assets/icon.png"          # a square PNG, 1024 pixels a side
```

What to know:

- Packaging is macOS only so far. On Windows and Linux, ship the binary from `cargo build --profile dist`.
- Without `--sign`, the app is signed for this machine only: other Macs refuse it until their owner allows it, and each build asks once again for access to the secrets the last one saved ("Always Allow" answers it until the next build). Sign with a Developer ID to hand it out.
- Notarization is not automated.
- The app is built for the kind of Mac it is packaged on.
- A shipping build of a typical app is about 25 MB; most of it is GPUI and Rust's standard library. `orba doctor --build` says which crates take the room (with `cargo install cargo-bloat`).

## Updates

With the `updates` feature, `orba::update` reads the feed Tauri's updater reads (`latest.json`: the newest
`version`, `notes`, `pub_date`, and per platform a `url` and a minisign `signature`), so releases made for a
Tauri app keep working.

```rust,ignore
use orba::update::{self, Channel};

// Somewhere that can wait: a task the app spawns.
if let Some(found) = update::check("https://example.com/latest.json", env!("CARGO_PKG_VERSION"), Channel::Stable).await? {
    let archive = update::download(&found, PUBLIC_KEY, |done, total| { /* progress */ }).await?;
    update::install(&archive)?;          // the .app.tar.gz takes the running app's place (macOS)
    update::restart(cx);                 // and it starts again
}
```

- `Channel::Stable` never offers a pre-release; `Channel::Beta` offers anything newer.
- A platform is named `darwin-aarch64`, `darwin-x86_64`, `windows-x86_64`… (`update::target()`); an entry
  named `<target>-…` serves when there is no plain one.
- Feeds and downloads go over https only (plain http to this machine is allowed, for a test server); an
  answer of 204 means there is no update.
- `PUBLIC_KEY` is the minisign public key (the `.pub` file's text, or base64 of it as Tauri keeps it); a
  download that doesn't match its signature is refused.
- Install replaces the bundle the app runs from, so it needs to be somewhere the user can write (like
  Applications). Other platforms check but don't install yet.
- Nothing installs by itself: the app says an update is there and installs when asked.

## Coming from a Tauri app

`orba::tauri` reads what a Tauri version of the app kept, so its users keep their settings: `store(identifier, "settings.json")` is a `tauri-plugin-store` file from the app's data folder (`data_dir(identifier)`), as JSON (`Null` when there is none). `fill_missing(&mut ours, &theirs)` fills in the fields of an object that are not set (missing, `null`, blank, an empty list) from the old one and leaves the rest alone. Do it once (keep a setting that says it was done), so what the user changes afterwards stays changed.

```rust,ignore
use orba::tauri;

let earlier = tauri::store("com.example.app", "app.json");
let mut profile = serde_json::to_value(&my_profile)?;
if tauri::fill_missing(&mut profile, &earlier["profile"]) {
    my_profile = serde_json::from_value(profile)?;
}
```
