use forge::ai::{Anthropic, MockModel, OpenAiCompatible};
use forge::chat::ChatShell;
use forge::{Forge, Plugin, Registry};

/// Contributes the chat model, chosen from the environment:
/// `ANTHROPIC_API_KEY` selects Claude, `OLLAMA_MODEL` a local Ollama model,
/// and with neither set an offline mock replies.
struct Models;

impl Plugin for Models {
    fn id(&self) -> &'static str {
        "example.models"
    }

    fn register(&self, registry: &mut Registry) {
        if let Ok(claude) = Anthropic::from_env() {
            registry.model(claude);
        } else if let Ok(model) = std::env::var("OLLAMA_MODEL") {
            registry.model(OpenAiCompatible::ollama(model));
        } else {
            registry.model(MockModel::default());
        }
    }
}

fn main() {
    Forge::new("Forge Chat").plugin(Models).run(ChatShell::new);
}
