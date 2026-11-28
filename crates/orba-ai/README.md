# orba-ai

Models, tools and the agent loop. Part of [Orba](https://github.com/humweb/orba), a Rust framework for desktop apps with AI built in.

Claude, OpenAI-compatible services, Ollama and an offline stand-in behind one `ChatModel` trait; tools as plain functions with `#[tool]`; an agent loop with approval; structured output, batch processing and embeddings.

Most apps should depend on [`orba`](https://crates.io/crates/orba), which re-exports this crate as `orba::ai`. Depend on it directly to use this part without the UI.

See the [guides](https://github.com/humweb/orba/tree/main/docs) and [what is built and its known limits](https://github.com/humweb/orba/blob/main/PLAN.md).

Licence: Apache-2.0.
