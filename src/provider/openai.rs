use super::{
    extract_video_keyframes_cached_b64, format_attachment_summary, inline_image_base64,
    provider_supports_vision, split_think_blocks, LlmProvider, ProviderResponse, SseLineReader,
    StreamDelta, StreamDeltaCallback, ThinkStreamFilter, TokenUsage,
};
use crate::media::MediaKind;
use crate::session::{ChatMessage, ToolCall};
use crate::tools::ToolDefinition;
use anyhow::{Context, Result};
use async_trait::async_trait;
use reqwest::Client;
use serde_json::{json, Value};
use std::collections::BTreeMap;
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

#[derive(Default)]
struct PartialToolCall {
    id: String,
    name: String,
    arguments: String,
}

pub struct OpenAiStreamAcc {
    provider_name: &'static str,
    requested_model: String,
    returned_model: Option<String>,
    think_filter: ThinkStreamFilter,
    explicit_reasoning: String,
    tool_calls: BTreeMap<usize, PartialToolCall>,
    finish_reason: Option<String>,
    usage: Option<TokenUsage>,
    progress_events: usize,
}

impl OpenAiStreamAcc {
    pub fn new(provider_name: &'static str, requested_model: String) -> Self {
        Self {
            provider_name,
            requested_model,
            returned_model: None,
            think_filter: ThinkStreamFilter::default(),
            explicit_reasoning: String::new(),
            tool_calls: BTreeMap::new(),
            finish_reason: None,
            usage: None,
            progress_events: 0,
        }
    }

    pub fn progress_events(&self) -> usize {
        self.progress_events
    }

    pub fn apply_sse_data(
        &mut self,
        data: &str,
        on_delta: Option<&StreamDeltaCallback>,
    ) -> Result<bool> {
        let trimmed = data.trim();
        if trimmed.is_empty() {
            return Ok(false);
        }
        if trimmed == "[DONE]" {
            return Ok(true);
        }
        let val: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(_) => return Ok(false), // Ignore non-JSON keepalive SSE frames
        };

        if let Some(err) = val.get("error") {
            anyhow::bail!("Stream error dari {}: {}", self.provider_name, err);
        }
        if let Some(mdl) = val.get("model").and_then(|v| v.as_str()) {
            if !mdl.is_empty() {
                self.returned_model = Some(mdl.to_string());
            }
        }
        if let Some(u) = val.get("usage").filter(|v| v.is_object()) {
            let prompt_tokens = u.get("prompt_tokens").and_then(|v| v.as_u64()).unwrap_or(0);
            let completion_tokens = u.get("completion_tokens").and_then(|v| v.as_u64()).unwrap_or(0);
            let total_tokens = u
                .get("total_tokens")
                .and_then(|v| v.as_u64())
                .unwrap_or(prompt_tokens + completion_tokens);
            if prompt_tokens > 0 || completion_tokens > 0 || total_tokens > 0 {
                self.usage = Some(TokenUsage {
                    prompt_tokens,
                    completion_tokens,
                    total_tokens,
                });
            }
        }
        if let Some(choice) = val.get("choices").and_then(|c| c.get(0)) {
            if let Some(fr) = choice.get("finish_reason").and_then(|v| v.as_str()) {
                if !fr.is_empty() {
                    self.finish_reason = Some(fr.to_string());
                    self.progress_events += 1;
                }
            }
            if let Some(delta) = choice.get("delta") {
                if let Some(r) = delta
                    .get("reasoning_content")
                    .or_else(|| delta.get("reasoning"))
                    .and_then(|v| v.as_str())
                {
                    let inc = super::extract_non_cumulative_delta(&self.explicit_reasoning, r);
                    if !inc.is_empty() {
                        let prev_bucket = self.explicit_reasoning.len() / 128;
                        self.progress_events += 1;
                        self.explicit_reasoning.push_str(inc);
                        if let Some(cb) = on_delta {
                            cb(StreamDelta::Reasoning(inc.to_string()));
                        }
                        if self.explicit_reasoning.len() / 128 > prev_bucket
                            && super::detect_reasoning_repetition_loop(&self.explicit_reasoning)
                        {
                            anyhow::bail!(
                                "Penalaran model terdeteksi berulang (repetition loop); stream dihentikan otomatis agar tidak macet."
                            );
                        }
                    }
                }
                if let Some(c) = delta.get("content").and_then(|v| v.as_str()) {
                    if !c.is_empty() {
                        self.progress_events += 1;
                    }
                    let prev_think_bucket = self.think_filter.reasoning.len() / 128;
                    self.think_filter.push_chunk(c, on_delta);
                    if self.think_filter.reasoning.len() / 128 > prev_think_bucket
                        && super::detect_reasoning_repetition_loop(&self.think_filter.reasoning)
                    {
                        anyhow::bail!(
                            "Penalaran model terdeteksi berulang (repetition loop); stream dihentikan otomatis agar tidak macet."
                        );
                    }
                }
                if let Some(calls) = delta.get("tool_calls").and_then(|v| v.as_array()) {
                    for tc in calls {
                        let idx = tc.get("index").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                        let entry = self.tool_calls.entry(idx).or_default();
                        if let Some(id) = tc.get("id").and_then(|v| v.as_str()) {
                            if !id.is_empty() {
                                entry.id = id.to_string();
                                self.progress_events += 1;
                            }
                        }
                        if let Some(func) = tc.get("function") {
                            if let Some(name) = func.get("name").and_then(|v| v.as_str()) {
                                if !name.is_empty() {
                                    self.progress_events += 1;
                                }
                                entry.name.push_str(name);
                            }
                            if let Some(args) = func.get("arguments").and_then(|v| v.as_str()) {
                                if !args.is_empty() {
                                    self.progress_events += 1;
                                }
                                entry.arguments.push_str(args);
                            }
                        }
                    }
                }
            }
        }
        Ok(false)
    }

    pub fn into_response(mut self, on_delta: Option<&StreamDeltaCallback>) -> ProviderResponse {
        self.think_filter.finish(on_delta);
        let vis_trim = self.think_filter.visible.trim().to_string();
        let content = if vis_trim.is_empty() { None } else { Some(vis_trim) };
        let exp_trim = self.explicit_reasoning.trim().to_string();
        let inf_trim = self.think_filter.reasoning.trim().to_string();
        let reasoning = if !exp_trim.is_empty() {
            Some(exp_trim)
        } else if !inf_trim.is_empty() {
            Some(inf_trim)
        } else {
            None
        };
        let calls: Vec<ToolCall> = self
            .tool_calls
            .into_values()
            .filter(|c| !c.name.trim().is_empty())
            .map(|c| ToolCall {
                id: if c.id.is_empty() {
                    format!("call_{}", &Uuid::new_v4().to_string()[..8])
                } else {
                    c.id
                },
                name: c.name,
                arguments: if c.arguments.trim().is_empty() {
                    "{}".to_string()
                } else {
                    c.arguments
                },
            })
            .collect();
        let returned_model = self.returned_model.unwrap_or(self.requested_model);
        ProviderResponse {
            content,
            reasoning,
            tool_calls: if calls.is_empty() { None } else { Some(calls) },
            model_name: format!("{}:{}", self.provider_name, returned_model),
            finish_reason: self.finish_reason,
            usage: self.usage,
            failover: None,
        }
    }
}

pub fn parse_openai_json_response(
    provider_name: &'static str,
    requested_model: &str,
    res_json: &Value,
) -> Result<ProviderResponse> {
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
        .unwrap_or(requested_model)
        .to_string();

    Ok(ProviderResponse {
        content,
        reasoning,
        tool_calls,
        model_name: format!("{}:{}", provider_name, returned_model),
        finish_reason,
        usage,
        failover: None,
    })
}

pub struct OpenAiProvider {
    name: &'static str,
    api_key: String,
    model: String,
    base_url: String,
    temperature: Option<f32>,
    client: Client,
}

impl OpenAiProvider {
    pub fn new(name: &'static str, api_key: String, model: String, base_url: String) -> Self {
        Self {
            name,
            api_key,
            model,
            base_url,
            temperature: None,
            client: super::shared_http_client().clone(),
        }
    }

    pub fn with_temperature(mut self, temperature: Option<f32>) -> Self {
        self.temperature = temperature;
        self
    }

    fn build_request_body(&self, messages: &[ChatMessage], tools: &[ToolDefinition], stream: bool) -> Value {
        let formatted_messages = build_openai_messages(self.name, &self.model, messages);
        let mut body = json!({
            "model": self.model,
            "messages": formatted_messages,
        });
        if stream {
            body["stream"] = json!(true);
            if matches!(self.name, "openai" | "openrouter" | "groq" | "deepseek" | "mistral") {
                body["stream_options"] = json!({ "include_usage": true });
            }
        }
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
        super::apply_openai_reasoning_effort(
            &mut body,
            self.name,
            &self.model,
            super::active_reasoning_effort(),
        );
        super::apply_openai_temperature(&mut body, self.name, &self.model, self.temperature);
        body
    }

    fn send_authorized(&self, url: &str, body: &Value) -> reqwest::RequestBuilder {
        let mut req = self
            .client
            .post(url)
            .header("Content-Type", "application/json")
            .json(body);
        if !self.api_key.is_empty() && self.api_key != "ollama" && self.api_key != "anonymous" {
            req = req.header("Authorization", format!("Bearer {}", self.api_key));
        }
        req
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
        let body = self.build_request_body(messages, tools, false);

        let res = super::send_with_ttfb_timeout(
            self.send_authorized(&url, &body),
            self.name,
            &url,
        )
        .await?;

        let status = res.status();
        let headers = res.headers().clone();
        let res_text = super::read_response_text_guarded(res, self.name).await?;

        if !status.is_success() {
            anyhow::bail!(
                "{}",
                super::format_provider_http_error(
                    &format!("provider {}", self.name),
                    status,
                    &headers,
                    &res_text
                )
            );
        }

        let res_json: Value = serde_json::from_str(&res_text)
            .with_context(|| format!("Gagal parse respons JSON dari provider {}", self.name))?;
        parse_openai_json_response(self.name, &self.model, &res_json)
    }

    async fn chat_stream(
        &self,
        messages: &[ChatMessage],
        tools: &[ToolDefinition],
        on_delta: Option<&StreamDeltaCallback>,
    ) -> Result<ProviderResponse> {
        let url = format!("{}/chat/completions", self.base_url.trim_end_matches('/'));
        let mut body = self.build_request_body(messages, tools, true);
        let mut res = super::send_with_ttfb_timeout(
            self.send_authorized(&url, &body),
            self.name,
            &url,
        )
        .await?;

        if res.status().as_u16() == 400 && body.get("stream_options").is_some() {
            let err_text = res.text().await.unwrap_or_default();
            if err_text.to_lowercase().contains("stream_options") {
                if let Some(obj) = body.as_object_mut() {
                    obj.remove("stream_options");
                }
                res = super::send_with_ttfb_timeout(
                    self.send_authorized(&url, &body),
                    self.name,
                    &url,
                )
                .await?;
            } else {
                anyhow::bail!("Error dari provider {} (HTTP 400): {}", self.name, err_text);
            }
        }

        let status = res.status();
        if !status.is_success() {
            let headers = res.headers().clone();
            let res_text = res.text().await.unwrap_or_default();
            anyhow::bail!(
                "{}",
                super::format_provider_http_error(
                    &format!("provider {}", self.name),
                    status,
                    &headers,
                    &res_text
                )
            );
        }

        let is_sse = res
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .map(|s| s.to_lowercase().contains("text/event-stream"))
            .unwrap_or(false);

        if !is_sse {
            let res_text = super::read_response_text_guarded(res, self.name).await?;
            if let Ok(res_json) = serde_json::from_str::<Value>(&res_text) {
                let resp = parse_openai_json_response(self.name, &self.model, &res_json)?;
                if let Some(cb) = on_delta {
                    if let Some(ref r) = resp.reasoning {
                        cb(StreamDelta::Reasoning(r.clone()));
                    }
                    if let Some(ref c) = resp.content {
                        cb(StreamDelta::Text(c.clone()));
                    }
                }
                return Ok(resp);
            }
            // Some endpoints send SSE frames without text/event-stream content-type
            let mut acc = OpenAiStreamAcc::new(self.name, self.model.clone());
            for line in res_text.lines() {
                if let Some(data) = line.strip_prefix("data:") {
                    if acc.apply_sse_data(data, on_delta)? {
                        break;
                    }
                }
            }
            return Ok(acc.into_response(on_delta));
        }

        let mut reader = SseLineReader::default();
        let mut acc = OpenAiStreamAcc::new(self.name, self.model.clone());
        let mut done = false;
        let stream_started = tokio::time::Instant::now();
        let mut last_data_at = stream_started;
        while let Some(chunk) = super::next_sse_chunk_guarded(
            &mut res,
            self.name,
            stream_started,
            last_data_at,
            super::PROVIDER_STREAM_IDLE_TIMEOUT,
            super::PROVIDER_STREAM_MAX_DURATION,
        )
        .await?
        {
            for line in reader.push_bytes(&chunk) {
                if let Some(data) = line.strip_prefix("data:") {
                    let prev_progress = acc.progress_events();
                    if acc.apply_sse_data(data, on_delta)? {
                        last_data_at = tokio::time::Instant::now();
                        done = true;
                        break;
                    }
                    if acc.progress_events() > prev_progress {
                        last_data_at = tokio::time::Instant::now();
                    }
                }
            }
            if done {
                break;
            }
        }
        if !done {
            for line in reader.finish() {
                if let Some(data) = line.strip_prefix("data:") {
                    if acc.apply_sse_data(data, on_delta)? {
                        break;
                    }
                }
            }
        }
        Ok(acc.into_response(on_delta))
    }
}
