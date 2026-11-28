# orba-mcp

Model Context Protocol servers. Part of [Orba](https://github.com/humweb/orba), a Rust framework for desktop apps with AI built in.

Turns an MCP server's tools into tools a model can call, and loads the skills a server publishes, checking each file against what the server listed before it is used.

Most apps should depend on [`orba`](https://crates.io/crates/orba), which re-exports this crate as `orba::mcp`. Depend on it directly to use this part without the UI.

See the [guides](https://github.com/humweb/orba/tree/main/docs) and [what is built and its known limits](https://github.com/humweb/orba/blob/main/PLAN.md).

Licence: Apache-2.0.
