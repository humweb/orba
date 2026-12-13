# orba-term

A terminal for Orba apps. Ghostty's terminal core (libghostty-vt) runs on a thread of its own, over a program on a local PTY or any byte stream the app already has (a shell in a container, on another machine), and `TerminalView` draws it with GPUI: colours and font from the theme (or `set_options`: font, size, copy on select), selection, copy and paste, the mouse and the keyboard protocols, input methods.

Building needs **Zig 0.15.2** on `PATH`: libghostty-vt builds Ghostty from source. (`brew install zig@0.15 && brew link --force zig@0.15` on macOS.)

In an app, turn on Orba's `terminal` feature and use `orba::term`. See the guide's "A terminal" section in `docs/app-shell.md`, and `examples/terminal`.
