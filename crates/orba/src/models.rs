//! Choosing a model inside the app: which provider, which model, and
//! where its key is kept. Nothing here needs a server.
//!
//! Providers are descriptions, not a fixed list. Orba comes with
//! Anthropic, OpenAI and other hosted services, Ollama, an Orba server,
//! an offline stand-in, and coding agents that run as their own program
//! (Claude Code, Codex, Gemini CLI, OpenCode, or any other that speaks
//! the Agent Client Protocol). A plugin adds more with
//! [`Registry::provider`](crate::Registry::provider).
//! Any service that speaks the OpenAI protocol takes one line:
//!
//! ```
//! use orba::models::ProviderSpec;
//!
//! # fn register(registry: &mut orba::Registry) {
//! registry.provider(ProviderSpec::openai_compatible("acme", "Acme AI", "https://api.acme.example/v1"));
//! # }
//! ```
//!
//! It then appears in the settings page with its own key in the
//! credential store.

use std::sync::Arc;

use anyhow::{Context as _, bail};
#[cfg(feature = "agents")]
use orba_acp::AcpAgent;
use orba_ai::{Anthropic, ChatModel, MockModel, OpenAiCompatible, RemoteModel};
use orba_data::{SecretStore, Settings};
use gpui_kit::{App, Global};
use serde::{Deserialize, Serialize};

/// The app's preferences, set by [`Orba::settings`](crate::Orba::settings).
pub struct AppSettings(pub Settings);

impl Global for AppSettings {}

/// The app's credential store, set by [`Orba::secrets`](crate::Orba::secrets).
pub struct AppSecrets(pub Arc<dyn SecretStore>);

impl Global for AppSecrets {}

/// The model the user chose in settings. Chat shells follow it: when it
/// changes, the next message goes to the new model. `None` means no choice
/// has been made, and shells fall back to models registered by plugins.
#[derive(Default)]
pub struct ActiveModel(pub Option<Arc<dyn ChatModel>>);

impl Global for ActiveModel {}

/// Where the setting [`ModelChoice`] is stored.
pub const MODEL_SETTING: &str = "orba.model";

/// What a provider is handed to build a model: the user's choices with
/// defaults filled in, and the credential from the credential store.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct ProviderInput {
    /// The model's name. Empty only if the provider allows that.
    pub model: String,
    /// The address the user gave, if any.
    pub address: Option<String>,
    /// The stored credential. Always present if the provider needs one.
    pub credential: Option<String>,
}

type Build = Arc<dyn Fn(ProviderInput) -> anyhow::Result<Arc<dyn ChatModel>> + Send + Sync>;

/// A service that runs models, described well enough for the settings page
/// to offer it and for the app to connect to it.
#[derive(Clone)]
#[non_exhaustive]
pub struct ProviderSpec {
    /// A short stable name, such as `anthropic`. Saved in settings and
    /// used to name the credential, so it must not change once shipped.
    pub id: String,
    /// What the user sees.
    pub label: String,
    /// What the credential is called, such as `API key`. `None` if the
    /// provider needs no credential.
    pub credential: Option<String>,
    /// The model used when the user names none. Empty if there is no
    /// sensible default.
    pub default_model: String,
    /// Whether the model name may be left empty with no default.
    pub model_optional: bool,
    /// Whether the provider cannot work without an address.
    pub address_required: bool,
    /// Shown under the model field.
    pub model_hint: String,
    /// Shown under the address field.
    pub address_hint: String,
    /// What the model field is called. `Model name` unless set.
    pub model_label: String,
    /// What the address field is called. `Address` unless set.
    pub address_label: String,
    /// Whether there is a model to name at all. False hides the field.
    pub uses_model: bool,
    build: Build,
}

impl ProviderSpec {
    /// A provider that needs nothing but a model name. Add what else it
    /// needs with the methods below. `build` turns the user's input into a
    /// model.
    pub fn new(
        id: impl Into<String>,
        label: impl Into<String>,
        build: impl Fn(ProviderInput) -> anyhow::Result<Arc<dyn ChatModel>> + Send + Sync + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            credential: None,
            default_model: String::new(),
            model_optional: false,
            address_required: false,
            model_hint: String::new(),
            address_hint: crate::locale::t("orba.settings.model.address_hint").into(),
            model_label: crate::locale::t("orba.settings.model.model_name").into(),
            address_label: crate::locale::t("orba.settings.model.address").into(),
            uses_model: true,
            build: Arc::new(build),
        }
    }

    /// Any service that speaks the OpenAI chat protocol and takes an API
    /// key, which covers most hosted providers. `base_url` includes the
    /// version path, such as `https://api.example.com/v1`.
    pub fn openai_compatible(id: impl Into<String>, label: impl Into<String>, base_url: impl Into<String>) -> Self {
        let base_url = base_url.into();
        let label = label.into();
        let hint = crate::t!("orba.settings.model.model_hint", provider = label);
        Self::new(id, label, move |input| {
            let address = input.address.unwrap_or_else(|| base_url.clone());
            let model = OpenAiCompatible::new(address, input.model);
            Ok(Arc::new(match input.credential {
                Some(key) => model.api_key(key),
                None => model,
            }))
        })
        .credential(crate::locale::t("orba.settings.model.api_key"))
        .model_hint(hint)
    }

    /// Says the provider needs a credential, and what to call it.
    pub fn credential(mut self, name: impl Into<String>) -> Self {
        self.credential = Some(name.into());
        self
    }

    pub fn default_model(mut self, model: impl Into<String>) -> Self {
        self.default_model = model.into();
        self
    }

    /// Lets the model name be left empty even with no default.
    pub fn model_optional(mut self) -> Self {
        self.model_optional = true;
        self
    }

    pub fn address_required(mut self) -> Self {
        self.address_required = true;
        self
    }

    pub fn model_hint(mut self, hint: impl Into<String>) -> Self {
        self.model_hint = hint.into();
        self
    }

    pub fn address_hint(mut self, hint: impl Into<String>) -> Self {
        self.address_hint = hint.into();
        self
    }

    /// The name this provider's credential is kept under, if it has one.
    pub fn secret_name(&self) -> Option<String> {
        self.credential.as_ref().map(|_| format!("{}-credential", self.id))
    }

    /// Whether the provider has nothing to configure at all.
    pub fn needs_nothing(&self) -> bool {
        self.credential.is_none() && self.model_optional && !self.address_required && self.default_model.is_empty() && self.address_label == crate::locale::t("orba.settings.model.address").as_ref()
    }

    #[cfg(feature = "agents")]
    /// A coding agent that runs as its own program on this computer and
    /// speaks the Agent Client Protocol. It brings its own tools and
    /// sign-in. The folder it works in can be chosen, and its model where
    /// it offers a choice.
    pub fn agent(id: impl Into<String>, agent: AcpAgent) -> Self {
        use orba_ai::ChatModel as _;
        let label = agent.name();
        let mut spec = Self::new(id, label.clone(), move |input| {
            // An empty name leaves the choice to the agent.
            let agent = agent.clone().model(input.model);
            Ok(Arc::new(match input.address {
                Some(folder) => agent.cwd(folder),
                None => agent,
            }))
        })
        .model_optional()
        .model_hint(crate::t!("orba.settings.model.agent_model_hint", provider = label))
        .address_hint(crate::t!("orba.settings.model.agent_folder_hint", provider = label));
        spec.model_label = crate::locale::t("orba.settings.model.agent_model").into();
        spec.address_label = crate::locale::t("orba.settings.model.working_folder").into();
        spec
    }

    #[cfg(feature = "agents")]
    /// Claude Code, as installed and signed in on this computer.
    pub fn claude_code() -> Self {
        Self::agent("claude-code", AcpAgent::claude_code())
    }

    #[cfg(feature = "agents")]
    /// OpenAI's Codex agent, as signed in on this computer.
    pub fn codex() -> Self {
        Self::agent("codex", AcpAgent::codex())
    }

    #[cfg(feature = "agents")]
    /// Google's Gemini CLI, as installed and signed in on this computer.
    pub fn gemini_cli() -> Self {
        Self::agent("gemini-cli", AcpAgent::gemini())
    }

    #[cfg(feature = "agents")]
    /// OpenCode, as installed on this computer.
    pub fn opencode() -> Self {
        Self::agent("opencode", AcpAgent::opencode())
    }

    #[cfg(feature = "agents")]
    /// Any other agent that speaks the Agent Client Protocol, started by
    /// a command the user gives.
    pub fn other_agent() -> Self {
        let mut spec = Self::new("acp", crate::locale::t("orba.settings.model.other_agent"), |input| {
            let agent = AcpAgent::command_line("Agent", input.model);
            Ok(Arc::new(match input.address {
                Some(folder) => agent.cwd(folder),
                None => agent,
            }))
        })
        .model_hint(crate::locale::t("orba.settings.model.other_agent_command_hint"))
        .address_hint(crate::locale::t("orba.settings.model.other_agent_folder_hint"));
        spec.model_label = crate::locale::t("orba.settings.model.command").into();
        spec.address_label = crate::locale::t("orba.settings.model.working_folder").into();
        spec
    }

    /// Hosted services that speak the OpenAI protocol, each with the
    /// user's own key: xAI (Grok), Google Gemini, Mistral, DeepSeek, Groq
    /// and OpenRouter.
    pub fn hosted() -> Vec<Self> {
        [
            ("xai", "xAI (Grok)", "https://api.x.ai/v1"),
            ("gemini", "Google Gemini", "https://generativelanguage.googleapis.com/v1beta/openai"),
            ("mistral", "Mistral", "https://api.mistral.ai/v1"),
            ("deepseek", "DeepSeek", "https://api.deepseek.com/v1"),
            ("groq", "Groq", "https://api.groq.com/openai/v1"),
            ("openrouter", "OpenRouter", "https://openrouter.ai/api/v1"),
        ]
        .into_iter()
        .map(|(id, label, address)| Self::openai_compatible(id, label, address))
        .collect()
    }

    /// Claude, straight from Anthropic's API with the user's own key.
    pub fn anthropic() -> Self {
        Self::new("anthropic", "Anthropic", |input| {
            let key = input.credential.context("no API key")?;
            let claude = Anthropic::new(key).model(input.model);
            Ok(Arc::new(match input.address {
                Some(address) => claude.base_url(address),
                None => claude,
            }))
        })
        .credential(crate::locale::t("orba.settings.model.api_key"))
        .default_model("claude-opus-5-5")
        .model_hint(crate::t!("orba.settings.model.anthropic_hint", model = "claude-opus-5-5"))
    }

    /// OpenAI's API with the user's own key.
    pub fn openai() -> Self {
        Self { id: "openai".into(), ..Self::openai_compatible("openai", "OpenAI", "https://api.openai.com/v1") }
    }

    /// A model running on this machine through Ollama. Works offline.
    pub fn ollama() -> Self {
        Self::new("ollama", crate::locale::t("orba.settings.model.ollama"), |input| {
            Ok(Arc::new(match input.address {
                Some(address) => OpenAiCompatible::new(address, input.model),
                None => OpenAiCompatible::ollama(input.model),
            }))
        })
        .model_hint(crate::locale::t("orba.settings.model.ollama_model_hint"))
        .address_hint(crate::locale::t("orba.settings.model.ollama_address_hint"))
    }

    /// An Orba server, which holds the provider keys itself.
    pub fn orba_server() -> Self {
        Self::new("server", crate::locale::t("orba.settings.model.server"), |input| {
            let server = RemoteModel::new(input.address.context("no address")?);
            let server = match input.credential {
                Some(token) => server.token(token),
                None => server,
            };
            Ok(Arc::new(if input.model.is_empty() { server } else { server.model(input.model) }))
        })
        .credential(crate::locale::t("orba.settings.model.access_token"))
        .model_optional()
        .address_required()
        .model_hint(crate::locale::t("orba.settings.model.server_model_hint"))
        .address_hint(crate::locale::t("orba.settings.model.server_address_hint"))
    }

    /// The built-in stand-in that needs no model at all.
    pub fn offline() -> Self {
        Self::new("offline", crate::locale::t("orba.settings.model.offline"), |_| Ok(Arc::new(MockModel::default()))).model_optional()
    }

    /// The providers every Orba app offers.
    pub fn built_in() -> Vec<Self> {
        let mut all = vec![Self::anthropic(), Self::openai()];
        all.extend(Self::hosted());
        all.push(Self::ollama());
        #[cfg(feature = "agents")]
        all.extend([Self::claude_code(), Self::codex(), Self::gemini_cli(), Self::opencode(), Self::other_agent()]);
        all.extend([Self::orba_server(), Self::offline()]);
        all
    }
}

/// Every provider the app offers: the built-in ones, then those plugins
/// registered. A plugin's provider replaces a built-in one with the same id.
pub fn providers(cx: &App) -> Vec<ProviderSpec> {
    let added = cx.try_global::<crate::Registry>().map(|registry| registry.providers().to_vec()).unwrap_or_default();
    let mut all: Vec<ProviderSpec> =
        ProviderSpec::built_in().into_iter().filter(|built_in| !added.iter().any(|spec| spec.id == built_in.id)).collect();
    all.extend(added);
    all
}

/// The user's choice of model.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ModelChoice {
    /// A [`ProviderSpec::id`].
    pub provider: String,
    /// The model's name as the provider knows it. Empty means the
    /// provider's default.
    #[serde(default)]
    pub model: String,
    /// The provider's address, for an Orba server, a gateway, or an Ollama
    /// that is not on this machine. Empty means the provider's usual one.
    #[serde(default)]
    pub address: String,
}

impl ModelChoice {
    pub fn new(provider: impl Into<String>) -> Self {
        Self { provider: provider.into(), model: String::new(), address: String::new() }
    }

    /// The model's name, as the provider lists it.
    pub fn model(mut self, model: impl Into<String>) -> Self {
        self.model = model.into();
        self
    }

    /// The address of a gateway or server, instead of the provider's own.
    pub fn address(mut self, address: impl Into<String>) -> Self {
        self.address = address.into();
        self
    }

    /// Builds the model this choice describes, reading its credential from
    /// `secrets`. Fails with a message for the user when something needed
    /// is missing, before any request is made.
    pub fn build(&self, providers: &[ProviderSpec], secrets: &dyn SecretStore) -> anyhow::Result<Arc<dyn ChatModel>> {
        let Some(spec) = providers.iter().find(|spec| spec.id == self.provider) else {
            bail!("the provider `{}` is not available in this version of the app; choose another", self.provider);
        };
        let address = (!self.address.trim().is_empty()).then(|| self.address.trim().to_owned());
        if spec.address_required && address.is_none() {
            bail!("say where the {} is", spec.label);
        }
        let credential = match (&spec.credential, spec.secret_name()) {
            (Some(called), Some(name)) => {
                let stored = secrets.get(&name)?.filter(|secret| !secret.is_empty());
                Some(stored.with_context(|| format!("add your {} {called} first", spec.label))?)
            }
            _ => None,
        };
        let model = match self.model.trim() {
            "" => spec.default_model.clone(),
            named => named.to_owned(),
        };
        if model.is_empty() && !spec.model_optional {
            bail!("say which {} model to use", spec.label);
        }
        (spec.build)(ProviderInput { model, address, credential })
    }
}

/// The saved choice of model, if the app has settings and one was made.
pub fn saved_choice(cx: &App) -> Option<ModelChoice> {
    cx.try_global::<AppSettings>()?.0.get(MODEL_SETTING).ok().flatten()
}

/// Rebuilds [`ActiveModel`] from the saved choice. Returns why the model
/// could not be built, if it could not; the old model stays in that case.
pub fn activate_saved(cx: &mut App) -> anyhow::Result<()> {
    let Some(choice) = saved_choice(cx) else { return Ok(()) };
    let secrets = cx.try_global::<AppSecrets>().map(|secrets| secrets.0.clone()).context("this app has no credential store")?;
    let model = choice.build(&providers(cx), secrets.as_ref())?;
    cx.set_global(ActiveModel(Some(model)));
    Ok(())
}
