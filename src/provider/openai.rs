use super::{
    extract_video_keyframes_cached_b64, format_attachment_summary, inline_image_base64,
    provider_supports_vision, split_think_blocks, LlmProvider, ProviderResponse, TokenUsage,
};
use crate::media::MediaKind;
use crate::session::{ChatMessage, ToolCall};
use crate::tools::ToolDefinition;
use anyhow::{Context, Result};
use async_trait::async_trait;
use reqwest::Client;
use serde_json::{json, Value};
use std::path::Path;
use uuid::Uuid;

pub fn build_openai_messages(
    provider_name: &str,
    model: &str,
    messages: &[ChatMessage],
) -> Vec<Value> {
    let vision_ok = provider_supports_vision(provider_name, model);
    let mut formatted_messages = Vec::new();

    for msg in messages {
        let mut obj = json!({
            "role": msg.role,
        });

        if msg.attachments.is_empty() {
            if let Some(content) = &msg.content {
                obj["content"] = json!(content);
            } else if msg.role == "assistant" && msg.tool_calls.is_some() {
                obj["content"] = Value::Null;
            }
        } else if !vision_ok {
            let mut text = msg.content.clone().unwrap_or_default();
            for att in &msg.attachments {
                text.push_str("\n");
                text.push_str(&format_attachment_summary(att));
            }
            obj["content"] = json!(text);
        } else {
            let mut parts: Vec<Value> = Vec::new();
            let mut text_notes: Vec<String> = Vec::new();
            if let Some(c) = &msg.content {
                if !c.trim().is_empty() {
                    text_notes.push(c.clone());
                }
            }

            let mut image_urls: Vec<String> = Vec::new();
            for att in &msg.attachments {
                let path = Path::new(&att.path);
                match att.kind {
                    MediaKind::Image => {
                        if let Some(b64) = inline_image_base64(path) {
                            image_urls.push(format!("data:{};base64,{}", att.mime_type, b64));
                        } else {
                            text_notes.push(format_attachment_summary(att));
                        }
                    }
                    MediaKind::Video => {
                        text_notes.push(format_attachment_summary(att));
                        if let Some(frames_b64) = extract_video_keyframes_cached_b64(path, 4) {
                            text_notes.push(format!(
                                "[Diekstrak {} keyframe representatif dari video '{}' untuk analisis visual]",
                                frames_b64.len(),
                                att.path
                            ));
                            for b64 in frames_b64 {
                                image_urls.push(format!("data:image/png;base64,{}", b64));
                            }
                        }
                    }
                    MediaKind::Audio => {
                        text_notes.push(format!(
                            "{} (Catatan: endpoint ini tidak mendukung audio input langsung; gunakan tool `media_inspect` atau konversi bila perlu.)",
                            format_attachment_summary(att)
                        ));
                    }
                }
            }

            if !text_notes.is_empty() {
                parts.push(json!({ "type": "text", "text": text_notes.join("\n") }));
            }
            for url in image_urls {
                parts.push(json!({
                    "type": "image_url",
                    "image_url": { "url": url }
                }));
            }
            if parts.is_empty() {
                obj["content"] = json!(msg.content.clone().unwrap_or_default());
            } else {
                obj["content"] = Value::Array(parts);
            }
        }

        if let Some(calls) = &msg.tool_calls {
            let tool_calls_json: Vec<Value> = calls
                .iter()
                .map(|c| {
                    json!({
                        "id": c.id,
                        "type": "function",
                        "function": {
                            "name": c.name,
                            "arguments": c.arguments
                        }
                    })
                })
                .collect();
            obj["tool_calls"] = json!(tool_calls_json);
        }

        if let Some(t_id) = &msg.tool_call_id {
            obj["tool_call_id"] = json!(t_id);
        }

        formatted_messages.push(obj);
    }

    formatted_messages
}

pub struct OpenAiProvider {
    name: &'static str,
    api_key: String,
    model: String,
    base_url: String,
    client: Client,
}

impl OpenAiProvider {
    pub fn new(name: &'static str, api_key: String, model: String, base_url: String) -> Self {
        Self {
            name,
            api_key,
            model,
            base_url,
            client: Client::builder().build().unwrap_or_default(),
        }
    }
}

#[async_trait]
impl LlmProvider for OpenAiProvider {
    fn name(&self) -> &'static str {
        self.name
    }

    fn model(&self) -> &str {
        &self.model
    }

    async fn chat(
        &self,
        messages: &[ChatMessage],
        tools: &[ToolDefinition],
    ) -> Result<ProviderResponse> {
        let url = format!("{}/chat/completions", self.base_url.trim_end_matches('/'));
        let formatted_messages = build_openai_messages(self.name, &self.model, messages);

        let mut body = json!({
            "model": self.model,
            "messages": formatted_messages,
        });

        if !tools.is_empty() {
            let tools_json: Vec<Value> = tools
                .iter()
                .map(|t| {
                    json!({
                        "type": "function",
                        "function": {
                            "name": t.name,
                            "description": t.description,
                            "parameters": t.parameters
                        }
                    })
                })
                .collect();
            body["tools"] = json!(tools_json);
            body["tool_choice"] = json!("auto");
        }

        let mut req = self
            .client
            .post(&url)
            .header("Content-Type", "application/json")
            .json(&body);

        if !self.api_key.is_empty() && self.api_key != "ollama" && self.api_key != "anonymous" {
            req = req.header("Authorization", format!("Bearer {}", self.api_key));
        }

        let res = req
            .send()
            .await
            .with_context(|| format!("Gagal memanggil API provider {} di {}", self.name, url))?;

        let status = res.status();
        let res_text = res.text().await.unwrap_or_default();

        if !status.is_success() {
            anyhow::bail!(
                "Error dari provider {} (HTTP {}): {}",
                self.name,
                status,
                res_text
            );
        }

        let res_json: Value = serde_json::from_str(&res_text)
            .with_context(|| format!("Gagal parse respons JSON dari provider {}", self.name))?;

        let choice = res_json
            .get("choices")
            .and_then(|c| c.get(0))
            .ok_or_else(|| anyhow::anyhow!("Respons provider tidak memuat choice"))?;

        let message = choice
            .get("message")
            .ok_or_else(|| anyhow::anyhow!("Choice tidak memuat message"))?;

        let raw_content = match message.get("content") {
            Some(Value::String(s)) => Some(s.clone()),
            Some(Value::Array(arr)) => {
                let joined: Vec<String> = arr
                    .iter()
                    .filter_map(|p| p.get("text").and_then(|t| t.as_str()).map(|s| s.to_string()))
                    .collect();
                if joined.is_empty() {
                    None
                } else {
                    Some(joined.join("\n"))
                }
            }
            _ => None,
        };

        let explicit_reasoning = message
            .get("reasoning_content")
            .or_else(|| message.get("reasoning"))
            .and_then(|r| r.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        let (inline_reasoning, content) = match raw_content {
            Some(raw) => {
                let (r, cleaned) = split_think_blocks(&raw);
                let c = if cleaned.is_empty() { None } else { Some(cleaned) };
                (r, c)
            }
            None => (None, None),
        };
        let reasoning = explicit_reasoning.or(inline_reasoning);

        let finish_reason = choice
            .get("finish_reason")
            .and_then(|f| f.as_str())
            .map(|s| s.to_string());

        let tool_calls = message.get("tool_calls").and_then(|calls| {
            calls.as_array().map(|arr| {
                arr.iter()
                    .filter_map(|item| {
                        let id = item
                            .get("id")
                            .and_then(|v| v.as_str())
                            .filter(|s| !s.is_empty())
                            .map(|s| s.to_string())
                            .unwrap_or_else(|| format!("call_{}", &Uuid::new_v4().to_string()[..8]));
                        let func = item.get("function")?;
                        let name = func.get("name").and_then(|v| v.as_str())?.to_string();
                        let arguments = match func.get("arguments") {
                            Some(Value::String(s)) => s.clone(),
                            Some(v) if !v.is_null() => v.to_string(),
                            _ => "{}".to_string(),
                        };
                        Some(ToolCall { id, name, arguments })
                    })
                    .collect()
            })
        });

        let usage = res_json.get("usage").and_then(|u| {
            let prompt_tokens = u.get("prompt_tokens").and_then(|v| v.as_u64()).unwrap_or(0);
            let completion_tokens = u.get("completion_tokens").and_then(|v| v.as_u64()).unwrap_or(0);
            let total_tokens = u
                .get("total_tokens")
                .and_then(|v| v.as_u64())
                .unwrap_or(prompt_tokens + completion_tokens);
            if prompt_tokens == 0 && completion_tokens == 0 && total_tokens == 0 {
                None
            } else {
                Some(TokenUsage {
                    prompt_tokens,
                    completion_tokens,
                    total_tokens,
                })
            }
        });

        let returned_model = res_json
            .get("model")
            .and_then(|m| m.as_str())
            .unwrap_or(&self.model)
            .to_string();

        Ok(ProviderResponse {
            content,
            reasoning,
            tool_calls,
            model_name: format!("{}:{}", self.name, returned_model),
            finish_reason,
            usage,
            failover: None,
        })
    }
}
