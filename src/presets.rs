//! A03 provider presets: endpoint, key-variable name and thinking dialect.
//! A preset only fills fields; connections store a key's name, never the key.
use crate::{config::Provider, inference::Dialect};

#[derive(Debug, Clone, Copy)]
pub struct Preset {
    pub id: &'static str,
    pub name: &'static str,
    pub provider: Provider,
    pub endpoint: &'static str,
    /// The variable name for the key; never the key itself.
    pub key_env: Option<&'static str>,
    pub dialect: Dialect,
    pub hosted: bool,
    /// The model maker's own API: replies stream live instead of being held for
    /// the garbled-output check that shared open-model hosts need.
    pub first_party: bool,
    /// Newer models here refuse `max_tokens`.
    pub completion_tokens: bool,
    /// A sensible context for a hosted model; 0 keeps this computer's setting.
    pub context: u32,
    pub note: &'static str,
}

#[allow(clippy::too_many_arguments)]
const fn hosted(
    id: &'static str,
    name: &'static str,
    provider: Provider,
    endpoint: &'static str,
    key: &'static str,
    dialect: Dialect,
    first_party: bool,
    context: u32,
    note: &'static str,
) -> Preset {
    Preset {
        id,
        name,
        provider,
        endpoint,
        key_env: Some(key),
        dialect,
        hosted: true,
        first_party,
        completion_tokens: false,
        context,
        note,
    }
}
const fn local(
    id: &'static str,
    name: &'static str,
    provider: Provider,
    endpoint: &'static str,
    dialect: Dialect,
    note: &'static str,
) -> Preset {
    Preset {
        id,
        name,
        provider,
        endpoint,
        key_env: None,
        dialect,
        hosted: false,
        first_party: false,
        completion_tokens: false,
        context: 0,
        note,
    }
}
const fn newer(mut preset: Preset) -> Preset {
    preset.completion_tokens = true;
    preset
}

pub const PRESETS: [Preset; 35] = [
    hosted(
        "anthropic",
        "Anthropic (Claude API)",
        Provider::Anthropic,
        "https://api.anthropic.com/v1",
        "ANTHROPIC_API_KEY",
        Dialect::Auto,
        true,
        200000,
        "Claude models, native API with prompt caching",
    ),
    newer(hosted(
        "openai",
        "OpenAI",
        Provider::Openai,
        "https://api.openai.com/v1",
        "OPENAI_API_KEY",
        Dialect::OpenaiEffort,
        true,
        200000,
        "GPT models, billed per token",
    )),
    hosted(
        "nvidia",
        "NVIDIA NIM",
        Provider::Openai,
        "https://integrate.api.nvidia.com/v1",
        "NVIDIA_API_KEY",
        Dialect::ChatTemplate,
        false,
        64000,
        "Hosted catalog; key from build.nvidia.com",
    ),
    hosted(
        "gemini",
        "Google Gemini",
        Provider::Openai,
        "https://generativelanguage.googleapis.com/v1beta/openai",
        "GEMINI_API_KEY",
        Dialect::OpenaiEffort,
        true,
        200000,
        "Gemini models; key from AI Studio",
    ),
    hosted(
        "openrouter",
        "OpenRouter",
        Provider::Openai,
        "https://openrouter.ai/api/v1",
        "OPENROUTER_API_KEY",
        Dialect::OpenaiEffort,
        false,
        64000,
        "Hundreds of models behind one key",
    ),
    hosted(
        "xai",
        "xAI (Grok)",
        Provider::Openai,
        "https://api.x.ai/v1",
        "XAI_API_KEY",
        Dialect::OpenaiEffort,
        true,
        128000,
        "Grok models",
    ),
    hosted(
        "groq",
        "Groq",
        Provider::Openai,
        "https://api.groq.com/openai/v1",
        "GROQ_API_KEY",
        Dialect::OpenaiEffort,
        false,
        64000,
        "Very fast hosted open models",
    ),
    hosted(
        "deepseek",
        "DeepSeek",
        Provider::Openai,
        "https://api.deepseek.com/v1",
        "DEEPSEEK_API_KEY",
        Dialect::OpenaiEffort,
        true,
        64000,
        "DeepSeek's own API",
    ),
    hosted(
        "mistral",
        "Mistral",
        Provider::Openai,
        "https://api.mistral.ai/v1",
        "MISTRAL_API_KEY",
        Dialect::OpenaiEffort,
        true,
        128000,
        "Mistral's own API",
    ),
    hosted(
        "moonshot",
        "Moonshot (Kimi)",
        Provider::Openai,
        "https://api.moonshot.ai/v1",
        "MOONSHOT_API_KEY",
        Dialect::Auto,
        false,
        128000,
        "Kimi models",
    ),
    hosted(
        "zai",
        "Z.ai (GLM)",
        Provider::Openai,
        "https://api.z.ai/api/paas/v4",
        "ZAI_API_KEY",
        Dialect::Auto,
        false,
        128000,
        "GLM models, billed per token",
    ),
    hosted(
        "zai-plan",
        "Z.ai coding plan",
        Provider::Openai,
        "https://api.z.ai/api/coding/paas/v4",
        "ZAI_API_KEY",
        Dialect::Auto,
        false,
        128000,
        "GLM models on a coding subscription",
    ),
    hosted(
        "minimax",
        "MiniMax",
        Provider::Openai,
        "https://api.minimax.io/v1",
        "MINIMAX_API_KEY",
        Dialect::Auto,
        false,
        128000,
        "MiniMax models",
    ),
    hosted(
        "qwen",
        "Alibaba (Qwen)",
        Provider::Openai,
        "https://dashscope-intl.aliyuncs.com/compatible-mode/v1",
        "DASHSCOPE_API_KEY",
        Dialect::Auto,
        false,
        128000,
        "Qwen models, international endpoint",
    ),
    hosted(
        "together",
        "Together AI",
        Provider::Openai,
        "https://api.together.xyz/v1",
        "TOGETHER_API_KEY",
        Dialect::OpenaiEffort,
        false,
        64000,
        "Hosted open models",
    ),
    hosted(
        "fireworks",
        "Fireworks",
        Provider::Openai,
        "https://api.fireworks.ai/inference/v1",
        "FIREWORKS_API_KEY",
        Dialect::OpenaiEffort,
        false,
        64000,
        "Hosted open models",
    ),
    hosted(
        "cerebras",
        "Cerebras",
        Provider::Openai,
        "https://api.cerebras.ai/v1",
        "CEREBRAS_API_KEY",
        Dialect::OpenaiEffort,
        false,
        64000,
        "Very fast hosted open models",
    ),
    hosted(
        "sambanova",
        "SambaNova",
        Provider::Openai,
        "https://api.sambanova.ai/v1",
        "SAMBANOVA_API_KEY",
        Dialect::OpenaiEffort,
        false,
        64000,
        "Fast hosted open models",
    ),
    hosted(
        "huggingface",
        "Hugging Face",
        Provider::Openai,
        "https://router.huggingface.co/v1",
        "HF_TOKEN",
        Dialect::OpenaiEffort,
        false,
        64000,
        "Inference Providers with one token",
    ),
    hosted(
        "deepinfra",
        "DeepInfra",
        Provider::Openai,
        "https://api.deepinfra.com/v1/openai",
        "DEEPINFRA_API_KEY",
        Dialect::OpenaiEffort,
        false,
        64000,
        "Hosted open models",
    ),
    hosted(
        "nebius",
        "Nebius",
        Provider::Openai,
        "https://api.tokenfactory.nebius.com/v1",
        "NEBIUS_API_KEY",
        Dialect::OpenaiEffort,
        false,
        64000,
        "Hosted open models",
    ),
    hosted(
        "vercel",
        "Vercel AI Gateway",
        Provider::Openai,
        "https://ai-gateway.vercel.sh/v1",
        "AI_GATEWAY_API_KEY",
        Dialect::OpenaiEffort,
        false,
        64000,
        "Many providers behind one key",
    ),
    hosted(
        "opencode",
        "OpenCode Zen",
        Provider::Openai,
        "https://opencode.ai/zen/v1",
        "OPENCODE_API_KEY",
        Dialect::OpenaiEffort,
        false,
        64000,
        "Models picked for coding agents",
    ),
    hosted(
        "cohere",
        "Cohere",
        Provider::Openai,
        "https://api.cohere.ai/compatibility/v1",
        "COHERE_API_KEY",
        Dialect::OpenaiEffort,
        false,
        64000,
        "Command models",
    ),
    hosted(
        "chutes",
        "Chutes",
        Provider::Openai,
        "https://llm.chutes.ai/v1",
        "CHUTES_API_KEY",
        Dialect::ChatTemplate,
        false,
        64000,
        "Hosted open models",
    ),
    hosted(
        "ollama-cloud",
        "Ollama Cloud",
        Provider::Openai,
        "https://ollama.com/v1",
        "OLLAMA_API_KEY",
        Dialect::OpenaiEffort,
        false,
        64000,
        "Larger models hosted by Ollama",
    ),
    hosted(
        "bedrock",
        "Amazon Bedrock",
        Provider::Openai,
        "https://bedrock-runtime.us-east-1.amazonaws.com/openai/v1",
        "AWS_BEARER_TOKEN_BEDROCK",
        Dialect::OpenaiEffort,
        false,
        64000,
        "Bedrock API key; edit the region in the address",
    ),
    newer(hosted(
        "azure",
        "Azure OpenAI",
        Provider::Openai,
        "https://YOUR-RESOURCE.openai.azure.com/openai/v1",
        "AZURE_OPENAI_API_KEY",
        Dialect::OpenaiEffort,
        false,
        128000,
        "Your deployment; edit the address",
    )),
    local(
        "ollama",
        "Ollama",
        Provider::Ollama,
        "http://127.0.0.1:11434",
        Dialect::Auto,
        "A model already installed in Ollama",
    ),
    local(
        "lmstudio",
        "LM Studio",
        Provider::Openai,
        "http://127.0.0.1:1234/v1",
        Dialect::Auto,
        "LM Studio's local server",
    ),
    local(
        "llamacpp",
        "llama.cpp server",
        Provider::Openai,
        "http://127.0.0.1:8080/v1",
        Dialect::LlamaCpp,
        "An external llama-server you run",
    ),
    local(
        "vllm",
        "vLLM / SGLang",
        Provider::Openai,
        "http://127.0.0.1:8000/v1",
        Dialect::ChatTemplate,
        "Self-hosted vLLM or SGLang",
    ),
    local(
        "jan",
        "Jan",
        Provider::Openai,
        "http://127.0.0.1:1337/v1",
        Dialect::Auto,
        "Jan's local server",
    ),
    local(
        "litellm",
        "LiteLLM proxy",
        Provider::Openai,
        "http://127.0.0.1:4000/v1",
        Dialect::Auto,
        "Your own gateway",
    ),
    local(
        "custom",
        "Any other address",
        Provider::Openai,
        "http://127.0.0.1:8080/v1",
        Dialect::Auto,
        "Any OpenAI-compatible address",
    ),
];

impl Preset {
    /// A connection with this preset's address and limits; the model is chosen
    /// next. `preferences` supplies the limits for local servers.
    pub fn profile(&self, preferences: &crate::config::Preferences) -> crate::config::Profile {
        use crate::inference::{OutputGuard, OutputParameter, Settings};
        let hosted = self.context > 0;
        let context = if hosted {
            self.context
        } else {
            preferences.context_tokens
        };
        let mut settings = Settings::legacy(context);
        settings.dialect = self.dialect;
        if hosted {
            settings.output_tokens = if self.first_party { 32_000 } else { 8192 };
            settings.action_headroom = 1024;
        }
        if self.first_party {
            settings.output_guard = OutputGuard::Off;
        }
        if self.completion_tokens {
            settings.output_parameter = OutputParameter::MaxCompletionTokens;
        }
        crate::config::Profile {
            provider: self.provider,
            endpoint: self.endpoint.into(),
            model: "choose-next".into(),
            context_tokens: context,
            max_turns: if hosted { 60 } else { preferences.max_turns },
            uncensored: false,
            api_key_env: self.key_env.map(str::to_owned),
            local_model: None,
            inference: Some(settings),
            agent_options: Default::default(),
            runtime_key: None,
        }
    }
}

pub fn find(id: &str) -> anyhow::Result<&'static Preset> {
    let id = id.trim().to_ascii_lowercase();
    PRESETS
        .iter()
        .find(|p| p.id == id || p.name.eq_ignore_ascii_case(&id))
        .ok_or_else(|| {
            anyhow::anyhow!(
                "Unknown preset `{id}`. Choose one of: {}",
                PRESETS.iter().map(|p| p.id).collect::<Vec<_>>().join(", ")
            )
        })
}

/// Case-insensitive search over model ids for long hosted catalogs.
pub fn filter_models<'a>(
    models: &'a [crate::models::ServerModel],
    query: &str,
) -> Vec<&'a crate::models::ServerModel> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    models
        .iter()
        .filter(|m| {
            let id = m.id.to_lowercase();
            words.iter().all(|w| id.contains(w))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn presets_are_unique_and_hosted_ones_name_a_key_variable() {
        let mut ids = std::collections::BTreeSet::new();
        for p in PRESETS {
            assert!(ids.insert(p.id), "duplicate {}", p.id);
            assert!(reqwest::Url::parse(p.endpoint).is_ok());
            if p.hosted {
                assert!(p.endpoint.starts_with("https://"), "{}", p.id);
                let key = p.key_env.unwrap();
                assert!(key.chars().all(|c| c.is_ascii_uppercase() || c == '_'));
            }
        }
        assert_eq!(find("NVIDIA").unwrap().key_env, Some("NVIDIA_API_KEY"));
        assert!(find("nope").is_err());
        let preferences = crate::config::Preferences::default();
        for p in PRESETS {
            p.profile(&preferences).validate().unwrap();
        }
    }
}
