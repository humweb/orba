# Getting started

## A new app

```sh
orba new my-app                    # pages, an assistant, a tool, settings
orba new my-console --template data   # a table of records and a log
orba new tiny --template minimal      # one window, one view
cd my-app && cargo run
```

`orba new` also writes a `CLAUDE.md`, these guides under `docs/orba/`, and skills under `.claude/skills/`, so an AI coding agent opened in the project knows the framework. `orba skills` refreshes them in an existing project.

Orba needs Rust 1.100 or later; the project pins it in `rust-toolchain.toml`.

Orba is developed on macOS, where nothing else is needed. Its tests also pass on Linux and nearly all on Windows, though no app has been run on either. On Linux it needs these libraries first (Debian and Ubuntu names):

```sh
sudo apt-get install pkg-config libxkbcommon-dev libxkbcommon-x11-dev libxcb1-dev libwayland-dev libvulkan-dev libfontconfig-dev libasound2-dev libssl-dev libdbus-1-dev
```

## The smallest app

```rust,no_run
use orba::Orba;
use orba::kit::*;
use orba::ui::button::{Button, ButtonVariants as _};
use orba::ui::{ActiveTheme as _, StyledExt as _};

struct Home {
    clicks: usize,
}

impl Render for Home {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap_4()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(format!("Clicked {} times", self.clicks))
            .child(Button::new("click").primary().label("Click me").on_click(cx.listener(|this, _, _, cx| {
                this.clicks += 1;
                cx.notify();
            })))
    }
}

fn main() {
    Orba::new("My App").run(|_, _| Home { clicks: 0 });
}
```

`Orba::new(title)` is the app. `.run(build)` opens a window showing the view `build` returns. A view is a struct that implements `Render`. See [Views and state](views.md).

## A real app

Most apps want pages, a place to keep data, and an assistant:

```rust,no_run
use orba::chat::ChatShell;
use orba::icons::Lucide;
use orba::kit::*;
use orba::shell::AppShell;
use orba::ui::StyledExt as _;
use orba::Orba;

struct Home;

impl Render for Home {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().v_flex().size_full().p_6().child("Welcome")
    }
}

fn main() -> anyhow::Result<()> {
    Orba::new("My App")
        // One database in the user's app-data folder for settings and chat
        // history, and the system keychain for credentials. The name is
        // the folder and the keychain entry: do not change it once shipped.
        .local_data("my-app")?
        .run(|window, cx| {
            AppShell::new("My App", window, cx)
                .page("home", "Home", |_, cx| cx.new(|_| Home).into())
                .icon(Lucide::House)
                .page("assistant", "Assistant", |window, cx| cx.new(|cx| ChatShell::new(window, cx)).into())
                .icon(Lucide::Bot)
                // A settings page: appearance, and which model to use.
                .with_settings()
        });
    Ok(())
}
```

The user picks a model provider and enters its key on the settings page. Nothing needs a server.

## Layout of a project

```text
my-app/
  Cargo.toml          depends on orba, anyhow and gpui-kit (the toolkit Orba is built on)
  src/main.rs         the app; split into modules as it grows
  CLAUDE.md           notes for AI coding agents
  docs/orba/         these guides
  .claude/skills/     skills for Claude Code
```

Suggested modules once `main.rs` gets long: one file per page (`src/pages/orders.rs`), `src/tools.rs` for the assistant's tools, `src/store.rs` for the app's own data.

## The commands you will use

```sh
cargo run                      # run the app
cargo check                    # fast feedback on whether it compiles
cargo test                     # run tests, including ones that drive a window
orba package --dmg            # build what you ship (macOS)
orba doctor                   # what makes the build bigger or slower; --fix to fix it
```

The first build compiles the UI toolkit and takes a few minutes. Later builds take seconds.
