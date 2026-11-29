use crate::config::Config;
use crate::router::EndpointHealthState;
use super::state::TuiApp;

#[derive(Clone, Debug)]
pub struct ModelChoice {
    pub group: &'static str,
    pub name: &'static str,
    pub provider_id: &'static str,
    pub model_id: &'static str,
    pub tag: &'static str,
}

#[derive(Clone, Debug)]
pub struct ModelChoiceItem {
    pub group: String,
    pub name: String,
    pub provider_id: String,
    pub model_id: String,
    pub tag: String,
}

pub const MODEL_CHOICES: &[ModelChoice] = &[
    // Recent / Popular Free Models
    ModelChoice { group: "Recent", name: "DeepSeek V4.1 Flash (Latest V4)", provider_id: "deepseek", model_id: "deepseek-flash", tag: "Free" },
    ModelChoice { group: "Recent", name: "Gemini 3.5 Flash-Lite", provider_id: "gemini", model_id: "gemini-3.5-flash-lite", tag: "Free" },
    ModelChoice { group: "Recent", name: "Z.AI GLM-4.5-Flash", provider_id: "z.ai", model_id: "glm-4.5-flash", tag: "Free" },
    ModelChoice { group: "Recent", name: "Llama 3.3 70B Versatile", provider_id: "groq", model_id: "llama-3.3-70b-versatile", tag: "Free" },
    ModelChoice { group: "Recent", name: "NVIDIA Nemotron 3.5 Lightning", provider_id: "openrouter", model_id: "nvidia/nemotron-3.5-lightning:free", tag: "Free" },

    // Google Gemini (Accurate 2026 Active Free Tier on Google AI Studio)
    ModelChoice { group: "Google Gemini", name: "Gemini 3.5 Flash-Lite (Active Free Tier)", provider_id: "gemini", model_id: "gemini-3.5-flash-lite", tag: "Free" },
    ModelChoice { group: "Google Gemini", name: "Gemini 3.5 Flash (Next-Gen Multimodal)", provider_id: "gemini", model_id: "gemini-3.5-flash", tag: "Free" },
    ModelChoice { group: "Google Gemini", name: "Gemini 3.8 Flash (Advanced Reasoning)", provider_id: "gemini", model_id: "gemini-3.8-flash", tag: "Free" },
    ModelChoice { group: "Google Gemini", name: "Gemini Flash Latest (Dynamic Active)", provider_id: "gemini", model_id: "gemini-flash-latest", tag: "Free" },

    // Z.AI / Zhipu (Free GLM Models)
    ModelChoice { group: "Z.AI (Zhipu)", name: "GLM-4.5-Flash (Free Zero-Cost)", provider_id: "z.ai", model_id: "glm-4.5-flash", tag: "Free" },
    ModelChoice { group: "Z.AI (Zhipu)", name: "GLM-4.7-Flash (Free Fast Reasoning)", provider_id: "z.ai", model_id: "glm-4.7-flash", tag: "Free" },

    // Groq Cloud (Ultra-fast LPU Inference)
    ModelChoice { group: "Groq Cloud", name: "Llama 3.3 70B Versatile (300+ tok/s)", provider_id: "groq", model_id: "llama-3.3-70b-versatile", tag: "Free" },
    ModelChoice { group: "Groq Cloud", name: "Llama 3.1 8B Instant (Ultra-fast)", provider_id: "groq", model_id: "llama-3.1-8b-instant", tag: "Free" },

    // DeepSeek (Official V4, R1 & V3)
    ModelChoice { group: "DeepSeek", name: "DeepSeek V4.1 Flash (Official V4 Default)", provider_id: "deepseek", model_id: "deepseek-flash", tag: "Free" },
    ModelChoice { group: "DeepSeek", name: "DeepSeek V4 Pro (Advanced Agent V4)", provider_id: "deepseek", model_id: "deepseek-v4-pro", tag: "Paid" },
    ModelChoice { group: "DeepSeek", name: "DeepSeek R1 (Reasoner / Deep Thinking)", provider_id: "deepseek", model_id: "deepseek-reasoner", tag: "Free" },
    ModelChoice { group: "DeepSeek", name: "DeepSeek V3 (Legacy Chat)", provider_id: "deepseek", model_id: "deepseek-chat", tag: "Free" },

    // OpenRouter Free Hub (Awesome Free LLM APIs)
    ModelChoice { group: "OpenRouter Free", name: "Nemotron 3.5 Lightning (:free - 1M Ctx)", provider_id: "openrouter", model_id: "nvidia/nemotron-3.5-lightning:free", tag: "Free" },
    ModelChoice { group: "OpenRouter Free", name: "Llama 3.3 70B Instruct (:free)", provider_id: "openrouter", model_id: "meta-llama/llama-3.3-70b-instruct:free", tag: "Free" },
    ModelChoice { group: "OpenRouter Free", name: "DeepSeek R1 Reasoner (:free)", provider_id: "openrouter", model_id: "deepseek/deepseek-r1:free", tag: "Free" },
    ModelChoice { group: "OpenRouter Free", name: "Google Gemma 4 26B (:free)", provider_id: "openrouter", model_id: "google/gemma-4-26b-a4b-it:free", tag: "Free" },

    // Hardware Accelerators & Others
    ModelChoice { group: "SambaNova", name: "Llama 3.3 70B (Fast RDU)", provider_id: "sambanova", model_id: "Meta-Llama-3.3-70B-Instruct", tag: "Free" },
    ModelChoice { group: "GitHub Models", name: "GPT-4o Mini (Free with PAT)", provider_id: "github", model_id: "gpt-4o-mini", tag: "Free" },
    ModelChoice { group: "Mistral AI", name: "Mistral Small Latest", provider_id: "mistral", model_id: "mistral-small-latest", tag: "Free" },
    ModelChoice { group: "Ollama (Offline)", name: "Llama 3.2 (Local Machine)", provider_id: "ollama", model_id: "llama3.2", tag: "Free" },

    // Commercial
    ModelChoice { group: "Commercial", name: "GPT-4o Mini", provider_id: "openai", model_id: "gpt-4o-mini", tag: "Paid" },
    ModelChoice { group: "Commercial", name: "Claude 3.5 Sonnet", provider_id: "anthropic", model_id: "claude-3-5-sonnet-20241022", tag: "Paid" },
];


impl TuiApp {
    pub fn open_models_modal(&mut self) {
        self.show_models_modal = true;
        self.model_search.clear();
        let items = self.get_filtered_models();
        let active_idx = items
            .iter()
            .position(|item| item.tag == "● Active")
            .unwrap_or(0);
        self.selected_model_index = active_idx;
        self.model_scroll_offset = active_idx.saturating_sub(3);
    }

    pub fn get_filtered_models(&self) -> Vec<ModelChoiceItem> {
        let q = self.model_search.to_lowercase();
        let mut list = Vec::new();
        let active_canon = Config::canonical_provider_name(&self.active_provider);

        let is_visible_for_recent = |prov_canon: &str, mdl: &str| -> bool {
            if mdl.trim().is_empty() || self.agent.config.is_model_hidden(prov_canon, mdl) {
                return false;
            }
            if let Some(live_models) = self.agent.config.get_synced_models(prov_canon) {
                return live_models.iter().any(|lm| lm.eq_ignore_ascii_case(mdl));
            }
            true
        };

        // 1. Recent models FIRST (always above every other group: active model -> config.recent_models -> popular defaults)
        let mut seen_recent: std::collections::HashSet<(String, String)> =
            std::collections::HashSet::new();
        let mut push_recent = |prov_id: &str, mdl_id: &str, name: String, tag: String| {
            let p_canon = Config::canonical_provider_name(prov_id);
            if !is_visible_for_recent(&p_canon, mdl_id) {
                return;
            }
            let dedup_key = (p_canon.clone(), mdl_id.to_lowercase());
            if seen_recent.insert(dedup_key) {
                list.push(ModelChoiceItem {
                    group: "Recent".to_string(),
                    name,
                    provider_id: p_canon,
                    model_id: mdl_id.to_string(),
                    tag,
                });
            }
        };

        if !self.active_model.trim().is_empty() {
            push_recent(
                &active_canon,
                &self.active_model,
                self.active_model.clone(),
                "Active".to_string(),
            );
        }
        for rec in &self.agent.config.recent_models {
            let display_name = MODEL_CHOICES
                .iter()
                .find(|m| {
                    Config::canonical_provider_name(m.provider_id)
                        == Config::canonical_provider_name(&rec.provider_id)
                        && m.model_id.eq_ignore_ascii_case(&rec.model_id)
                })
                .map(|m| m.name.to_string())
                .unwrap_or_else(|| rec.model_id.clone());
            push_recent(&rec.provider_id, &rec.model_id, display_name, "Recent".to_string());
        }
        for m in MODEL_CHOICES.iter().filter(|m| m.group == "Recent") {
            push_recent(
                m.provider_id,
                m.model_id,
                m.name.to_string(),
                m.tag.to_string(),
            );
        }

        // 2. Live-synced providers
        let mut synced_providers: Vec<String> = self.agent.config.synced_models.keys().cloned().collect();
        synced_providers.sort();
        for prov_key in &synced_providers {
            if let Some(live_models) = self.agent.config.synced_models.get(prov_key) {
                let group_label = format!("{} (Synced Live)", prov_key.to_uppercase());
                for mdl in live_models {
                    if self.agent.config.is_model_hidden(prov_key, mdl) {
                        continue;
                    }
                    list.push(ModelChoiceItem {
                        group: group_label.clone(),
                        name: mdl.clone(),
                        provider_id: prov_key.clone(),
                        model_id: mdl.clone(),
                        tag: "Live".to_string(),
                    });
                }
            }
        }

        // 3. Builtin models (skip Recent which is already top-ranked, and skip providers with live-synced lists)
        for m in MODEL_CHOICES {
            if m.group == "Recent" {
                continue;
            }
            let canon = Config::canonical_provider_name(m.provider_id);
            if self.agent.config.get_synced_models(&canon).is_some() {
                continue;
            }
            if self.agent.config.is_model_hidden(&canon, m.model_id) {
                continue;
            }
            list.push(ModelChoiceItem {
                group: m.group.to_string(),
                name: m.name.to_string(),
                provider_id: m.provider_id.to_string(),
                model_id: m.model_id.to_string(),
                tag: m.tag.to_string(),
            });
        }

        // 4. Custom configured providers (skip built-in names and already-synced providers to avoid duplicates)
        let mut custom_keys: Vec<String> = self.agent.config.custom_providers.keys().cloned().collect();
        custom_keys.sort();
        for key in custom_keys {
            if Config::is_builtin_provider(&key) || self.agent.config.synced_models.contains_key(&key) {
                continue;
            }
            if let Some(custom) = self.agent.config.custom_providers.get(&key) {
                if self.agent.config.is_model_hidden(&custom.name, &custom.model) {
                    continue;
                }
                list.push(ModelChoiceItem {
                    group: "Custom Providers".to_string(),
                    name: format!("{} ({})", custom.name, custom.model),
                    provider_id: custom.name.clone(),
                    model_id: custom.model.clone(),
                    tag: "Custom".to_string(),
                });
            }
        }

        // Enrich entries with active badge, live endpoint health, or credential status.
        let health_guard = self.health.lock().ok();
        for item in &mut list {
            let item_canon = Config::canonical_provider_name(&item.provider_id);
            if item_canon.eq_ignore_ascii_case(&active_canon)
                && item.model_id.eq_ignore_ascii_case(&self.active_model)
            {
                item.tag = "● Active".to_string();
            } else if let Some(ref reg) = health_guard {
                if let Some(st) = reg.status_for(&item_canon, &item.model_id) {
                    item.tag = match st {
                        EndpointHealthState::Ready => "● Ready".to_string(),
                        EndpointHealthState::QuotaExhausted => "⚠ Habis".to_string(),
                        EndpointHealthState::Unavailable => "✖ 404".to_string(),
                        EndpointHealthState::AuthError => "✖ Key".to_string(),
                        EndpointHealthState::NetworkError => "⚠ Error".to_string(),
                    };
                } else if !self.agent.config.has_configured_provider(&item_canon) {
                    item.tag = "○ No Key".to_string();
                }
            }
        }
        drop(health_guard);

        if q.is_empty() {
            list
        } else {
            list.into_iter()
                .filter(|m| {
                    m.name.to_lowercase().contains(&q)
                        || m.model_id.to_lowercase().contains(&q)
                        || m.provider_id.to_lowercase().contains(&q)
                        || m.group.to_lowercase().contains(&q)
                })
                .collect()
        }
    }
}
