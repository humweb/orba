# orba-net

Typed calls between app and server. Part of [Orba](https://github.com/humweb/orba), a Rust framework for desktop apps with AI built in.

Endpoints described once as types and used from both sides, with streaming.

Most apps should depend on [`orba`](https://crates.io/crates/orba), which re-exports this crate as `orba::net`. Depend on it directly to use this part without the UI.

See the [guides](https://github.com/humweb/orba/tree/main/docs) and [what is built and its known limits](https://github.com/humweb/orba/blob/main/PLAN.md).

Licence: Apache-2.0.
