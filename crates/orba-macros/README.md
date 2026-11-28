# orba-macros

The `#[tool]` macro. Part of [Orba](https://github.com/humweb/orba), a Rust framework for desktop apps with AI built in.

Turns a function into a tool a model can call, with its doc comments as the description. Use it through `orba::ai::tool`.

Most apps should depend on [`orba`](https://crates.io/crates/orba), which re-exports this crate as `orba::ai::tool`. Depend on it directly to use this part without the UI.

See the [guides](https://github.com/humweb/orba/tree/main/docs) and [what is built and its known limits](https://github.com/humweb/orba/blob/main/PLAN.md).

Licence: Apache-2.0.
