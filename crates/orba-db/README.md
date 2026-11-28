# orba-db

One interface to four databases. Part of [Orba](https://github.com/humweb/orba), a Rust framework for desktop apps with AI built in.

SQLite, PostgreSQL, MySQL and SQL Server with bound parameters, all-or-nothing transactions and column details. Other databases are added as drivers.

Most apps should depend on [`orba`](https://crates.io/crates/orba), which re-exports this crate as `orba::db`. Depend on it directly to use this part without the UI.

See the [guides](https://github.com/humweb/orba/tree/main/docs) and [what is built and its known limits](https://github.com/humweb/orba/blob/main/PLAN.md).

Licence: Apache-2.0.
