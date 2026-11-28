# orba-sync

Offline changes, reconciled later. Part of [Orba](https://github.com/humweb/orba), a Rust framework for desktop apps with AI built in.

Sends what changed on this machine and takes in what changed elsewhere; the later edit to a document wins.

Most apps should depend on [`orba`](https://crates.io/crates/orba), which re-exports this crate as `orba::sync`. Depend on it directly to use this part without the UI.

See the [guides](https://github.com/humweb/orba/tree/main/docs) and [what is built and its known limits](https://github.com/humweb/orba/blob/main/PLAN.md).

Licence: Apache-2.0.
