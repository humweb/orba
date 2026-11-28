# orba-data

Local data. Part of [Orba](https://github.com/humweb/orba), a Rust framework for desktop apps with AI built in.

SQLite with migrations, settings, credentials in the system keychain, a vector store, chat history, and documents that sync.

Most apps should depend on [`orba`](https://crates.io/crates/orba), which re-exports this crate as `orba::data`. Depend on it directly to use this part without the UI.

See the [guides](https://github.com/humweb/orba/tree/main/docs) and [what is built and its known limits](https://github.com/humweb/orba/blob/main/PLAN.md).

Licence: Apache-2.0.
