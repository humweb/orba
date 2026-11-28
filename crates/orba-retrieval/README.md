# orba-retrieval

Document search for a model. Part of [Orba](https://github.com/humweb/orba), a Rust framework for desktop apps with AI built in.

Splits documents into passages, indexes them, and gives a model a tool to search them.

Most apps should depend on [`orba`](https://crates.io/crates/orba), which re-exports this crate as `orba::retrieval`. Depend on it directly to use this part without the UI.

See the [guides](https://github.com/humweb/orba/tree/main/docs) and [what is built and its known limits](https://github.com/humweb/orba/blob/main/PLAN.md).

Licence: Apache-2.0.
