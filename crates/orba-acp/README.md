# orba-acp

Coding agents as a chat model. Part of [Orba](https://github.com/humweb/orba), a Rust framework for desktop apps with AI built in.

Runs Claude Code, Codex, Gemini CLI, OpenCode or any agent that speaks the Agent Client Protocol as its own program, shows what it says and does, and asks before it changes anything.

Most apps should depend on [`orba`](https://crates.io/crates/orba), which re-exports this crate as `orba::acp`. Depend on it directly to use this part without the UI.

See the [guides](https://github.com/humweb/orba/tree/main/docs) and [what is built and its known limits](https://github.com/humweb/orba/blob/main/PLAN.md).

Licence: Apache-2.0.
