use super::{
    extract_video_keyframes_cached_b64, format_attachment_summary, inline_image_base64,
    LlmProvider, ProviderResponse, SseLineReader, StreamDelta, StreamDeltaCallback, TokenUsage,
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

pub fn build_anthropic_messages(messages: &[ChatMessage]) -> (String, Vec<Value>) {
    let mut system_prompt = String::new();
    let mut formatted_messages = Vec::new();

    for msg in messages {
        if msg.role == "system" {
            if let Some(c) = &msg.content {
                if !system_prompt.is_empty() {
                    system_prompt.push_str("\n\n");
                }
                system_prompt.push_str(c);
            }
            continue;
        }

        if msg.role == "tool" {
            let tool_call_id = msg.tool_call_id.clone().unwrap_or_default();
            let content = msg.content.clone().unwrap_or_default();
            formatted_messages.push(json!({
                "role": "user",
                "content": [{
                    "type": "tool_result",
                    "tool_use_id": tool_call_id,
                    "content": content
                }]
            }));
            continue;
        }

        if msg.role == "assistant" && msg.tool_calls.is_some() {
            let mut blocks = Vec::new();
            if let Some(c) = &msg.content {
                if !c.is_empty() {
                    blocks.push(json!({
                        "type": "text",
                        "text": c
                    }));
                }
            }
            if let Some(calls) = &msg.tool_calls {
                for call in calls {
                    let parsed_input: Value = serde_json::from_str(&call.arguments)
                        .unwrap_or_else(|_| json!({}));
                    blocks.push(json!({
                        "type": "tool_use",
                        "id": call.id,
                        "name": call.name,
                        "input": parsed_input
                    }));
                }
            }
            formatted_messages.push(json!({
                "role": "assistant",
                "content": blocks
            }));
            continue;
        }

        let role = if msg.role == "assistant" { "assistant" } else { "user" };
        if msg.attachments.is_empty() {
            formatted_messages.push(json!({
                "role": role,
                "content": msg.content.clone().unwrap_or_default()
            }));
        } else {
            let mut blocks = Vec::new();
            let mut text_notes = Vec::new();
            if let Some(c) = &msg.content {
                if !c.trim().is_empty() {
                    text_notes.push(c.clone());
                }
            }
            for att in &msg.attachments {
                let path = Path::new(&att.path);
                match att.kind {
                    MediaKind::Image => {
                        if let Some(b64) = inline_image_base64(path) {
                            blocks.push(json!({
                                "type": "image",
                                "source": {
                                    "type": "base64",
                                    "media_type": att.mime_type,
                                    "data": b64
                                }
                            }));
                        } else {
                            text_notes.push(format_attachment_summary(att));
                        }
                    }
                    MediaKind::Video => {
                        text_notes.push(format_attachment_summary(att));
                        if let Some(frames_b64) = extract_video_keyframes_cached_b64(path, 4) {
                            text_notes.push(format!(
                                "[Diekstrak {} keyframe representatif dari video '{}']",
                                frames_b64.len(),
                                att.path
                            ));
                            for b64 in frames_b64 {
                                blocks.push(json!({
                                    "type": "image",
                                    "source": {
                                        "type": "base64",
                                        "media_type": "image/png",
                                        "data": b64
                                    }
                                }));
                            }
                        }
                    }
                    MediaKind::Audio => {
                        text_notes.push(format!(
                            "{} (Catatan: Anthropic Messages tidak mendukung audio langsung; gunakan tool `media_inspect` atau konversi.)",
                            format_attachment_summary(att)
                        ));
                    }
                }
            }
            if !text_notes.is_empty() {
                blocks.push(json!({
                    "type": "text",
                    "text": text_notes.join("\n")
                }));
            }
            formatted_messages.push(json!({
                "role": role,
                "content": blocks
            }));
        }
    }

    (system_prompt, formatted_messages)
}

pub struct AnthropicProvider {
    api_key: String,
    model: String,
    base_url: String,
    temperature: Option<f32>,
    client: Client,
}

impl AnthropicProvider {
    pub fn new(api_key: String, model: String, base_url: String) -> Self {
        Self {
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
}

#[derive(Default)]
struct AnthropicPartialTool {
    id: String,
    name: String,
    arguments: String,
}

pub struct AnthropicStreamAcc {
    model: String,
    text: String,
    thinking: String,
    tool_calls: BTreeMap<usize, AnthropicPartialTool>,
    stop_reason: Option<String>,
    input_tokens: u64,
    output_tokens: u64,
    progress_events: usize,
}

impl AnthropicStreamAcc {
    pub fn new(model: String) -> Self {
        Self {
            model,
            text: String::new(),
            thinking: String::new(),
            tool_calls: BTreeMap::new(),
            stop_reason: None,
            input_tokens: 0,
            output_tokens: 0,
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
    ) -> Result<()> {
        let trimmed = data.trim();
        if trimmed.is_empty() || trimmed == "[DONE]" {
            return Ok(());
        }
        let val: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(_) => return Ok(()), // Ignore non-JSON keepalive SSE frames
        };
        let ev_type = val.get("type").and_then(|v| v.as_str()).unwrap_or("");
        match ev_type {
            "error" => anyhow::bail!("Stream error Anthropic: {}", val),
            "message_start" => {
                if let Some(u) = val.pointer("/message/usage") {
                    self.input_tokens = u.get("input_tokens").and_then(|v| v.as_u64()).unwrap_or(self.input_tokens);
                }
            }
            "content_block_start" => {
                let idx = val.get("index").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                if let Some(block) = val.get("content_block") {
                    if block.get("type").and_then(|v| v.as_str()) == Some("tool_use") {
                        let id = block.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
                        let name = block.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string();
                        self.progress_events += 1;
                        self.tool_calls.insert(
                            idx,
                            AnthropicPartialTool {
                                id,
                                name,
                                arguments: String::new(),
                            },
                        );
                    }
                }
            }
            "content_block_delta" => {
                let idx = val.get("index").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                if let Some(delta) = val.get("delta") {
                    match delta.get("type").and_then(|v| v.as_str()).unwrap_or("") {
                        "text_delta" => {
                            if let Some(t) = delta.get("text").and_then(|v| v.as_str()) {
                                if !t.is_empty() {
                                    self.progress_events += 1;
                                }
                                self.text.push_str(t);
                                if let Some(cb) = on_delta {
                                    cb(StreamDelta::Text(t.to_string()));
                                }
                            }
                        }
                        "thinking_delta" => {
                            if let Some(t) = delta.get("thinking").and_then(|v| v.as_str()) {
                                if !t.is_empty() {
                                    self.progress_events += 1;
                                }
                                self.thinking.push_str(t);
                                if let Some(cb) = on_delta {
                                    cb(StreamDelta::Reasoning(t.to_string()));
                                }
                            }
                        }
                        "input_json_delta" => {
                            if let Some(pj) = delta.get("partial_json").and_then(|v| v.as_str()) {
                                if !pj.is_empty() {
                                    self.progress_events += 1;
                                }
                                if let Some(entry) = self.tool_calls.get_mut(&idx) {
                                    entry.arguments.push_str(pj);
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            "message_delta" => {
                if let Some(sr) = val.pointer("/delta/stop_reason").and_then(|v| v.as_str()) {
                    self.stop_reason = Some(sr.to_string());
                    self.progress_events += 1;
                }
                if let Some(out_tok) = val.pointer("/usage/output_tokens").and_then(|v| v.as_u64()) {
                    self.output_tokens = out_tok;
                }
            }
            _ => {}
        }
        Ok(())
    }

    pub fn into_response(self) -> ProviderResponse {
        let trimmed_text = self.text.trim().to_string();
        let trimmed_think = self.thinking.trim().to_string();
        let calls: Vec<ToolCall> = self
            .tool_calls
            .into_values()
            .filter(|c| !c.name.trim().is_empty())
            .map(|c| ToolCall {
                id: c.id,
                name: c.name,
                arguments: if c.arguments.trim().is_empty() {
                    "{}".to_string()
                } else {
                    c.arguments
                },
            })
            .collect();
        let total = self.input_tokens + self.output_tokens;
        ProviderResponse {
            content: if trimmed_text.is_empty() { None } else { Some(trimmed_text) },
            reasoning: if trimmed_think.is_empty() { None } else { Some(trimmed_think) },
            tool_calls: if calls.is_empty() { None } else { Some(calls) },
            model_name: format!("anthropic:{}", self.model),
            finish_reason: self.stop_reason,
            usage: if total == 0 {
                None
            } else {
                Some(TokenUsage {
                    prompt_tokens: self.input_tokens,
                    completion_tokens: self.output_tokens,
                    total_tokens: total,
                })
            },
            failover: None,
        }
    }
}

pub fn parse_anthropic_json_response(model: &str, res_json: &Value) -> ProviderResponse {
    let content_arr = res_json.get("content").and_then(|c| c.as_array());

    let mut text_parts = Vec::new();
    let mut thinking_parts = Vec::new();
    let mut tool_calls = Vec::new();

    if let Some(blocks) = content_arr {
        for block in blocks {
            let block_type = block.get("type").and_then(|t| t.as_str()).unwrap_or("");
            if block_type == "text" {
                if let Some(t) = block.get("text").and_then(|v| v.as_str()) {
                    text_parts.push(t.to_string());
                }
            } else if block_type == "thinking" {
                if let Some(t) = block.get("thinking").and_then(|v| v.as_str()) {
                    let trimmed = t.trim();
                    if !trimmed.is_empty() {
                        thinking_parts.push(trimmed.to_string());
                    }
                }
            } else if block_type == "tool_use" {
                let id = block.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
                let name = block.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string();
                let input = block.get("input").unwrap_or(&json!({})).to_string();
                tool_calls.push(ToolCall {
                    id,
                    name,
                    arguments: input,
                });
            }
        }
    }

    let content = if !text_parts.is_empty() {
        Some(text_parts.join("\n"))
    } else {
        None
    };
    let reasoning = if !thinking_parts.is_empty() {
        Some(thinking_parts.join("\n\n"))
    } else {
        None
    };

    let stop_reason = res_json
        .get("stop_reason")
        .and_then(|s| s.as_str())
        .map(|s| s.to_string());

    let usage = res_json.get("usage").and_then(|u| {
        let prompt_tokens = u.get("input_tokens").and_then(|v| v.as_u64()).unwrap_or(0);
        let completion_tokens = u.get("output_tokens").and_then(|v| v.as_u64()).unwrap_or(0);
        let total_tokens = prompt_tokens + completion_tokens;
        if total_tokens == 0 {
            None
        } else {
            Some(TokenUsage {
                prompt_tokens,
                completion_tokens,
                total_tokens,
            })
        }
    });

    ProviderResponse {
        content,
        reasoning,
        tool_calls: if !tool_calls.is_empty() { Some(tool_calls) } else { None },
        model_name: format!("anthropic:{}", model),
        finish_reason: stop_reason,
        usage,
        failover: None,
    }
}

impl AnthropicProvider {
    fn build_request_body(&self, messages: &[ChatMessage], tools: &[ToolDefinition], stream: bool) -> Value {
        let (system_prompt, formatted_messages) = build_anthropic_messages(messages);

        let mut body = json!({
            "model": self.model,
            "max_tokens": 16384,
            "messages": formatted_messages,
        });
        if stream {
            body["stream"] = json!(true);
        }
        if !system_prompt.is_empty() {
            body["system"] = json!([{
                "type": "text",
                "text": system_prompt,
                "cache_control": { "type": "ephemeral" }
            }]);
        }
        if !tools.is_empty() {
            let mut tools_json: Vec<Value> = tools
                .iter()
                .map(|t| {
                    json!({
                        "name": t.name,
                        "description": t.description,
                        "input_schema": t.parameters
                    })
                })
                .collect();
            if let Some(last) = tools_json.last_mut() {
                last["cache_control"] = json!({ "type": "ephemeral" });
            }
            body["tools"] = json!(tools_json);
        }
        super::apply_anthropic_reasoning_effort(
            &mut body,
            &self.model,
            super::active_reasoning_effort(),
        );
        super::apply_anthropic_temperature(&mut body, self.temperature);
        body
    }
}

#[async_trait]
impl LlmProvider for AnthropicProvider {
    fn name(&self) -> &'static str {
        "anthropic"
    }

    fn model(&self) -> &str {
        &self.model
    }

    async fn chat(
        &self,
        messages: &[ChatMessage],
        tools: &[ToolDefinition],
    ) -> Result<ProviderResponse> {
        let url = format!("{}/v1/messages", self.base_url.trim_end_matches('/'));
        let body = self.build_request_body(messages, tools, false);

        let res = super::send_with_ttfb_timeout(
            self.client
                .post(&url)
                .header("Content-Type", "application/json")
                .header("x-api-key", &self.api_key)
                .header("anthropic-version", "2023-06-01")
                .json(&body),
            "anthropic",
            &url,
        )
        .await?;

        let status = res.status();
        let headers = res.headers().clone();
        let res_text = super::read_response_text_guarded(res, "anthropic").await?;

        if !status.is_success() {
            anyhow::bail!(
                "{}",
                super::format_provider_http_error("Anthropic API", status, &headers, &res_text)
            );
        }

        let res_json: Value = serde_json::from_str(&res_text)
            .with_context(|| "Gagal parse respons JSON dari Anthropic")?;
        Ok(parse_anthropic_json_response(&self.model, &res_json))
    }

    async fn chat_stream(
        &self,
        messages: &[ChatMessage],
        tools: &[ToolDefinition],
        on_delta: Option<&StreamDeltaCallback>,
    ) -> Result<ProviderResponse> {
        let url = format!("{}/v1/messages", self.base_url.trim_end_matches('/'));
        let body = self.build_request_body(messages, tools, true);

        let mut res = super::send_with_ttfb_timeout(
            self.client
                .post(&url)
                .header("Content-Type", "application/json")
                .header("x-api-key", &self.api_key)
                .header("anthropic-version", "2023-06-01")
                .json(&body),
            "anthropic",
            &url,
        )
        .await?;

        let status = res.status();
        if !status.is_success() {
            let headers = res.headers().clone();
            let res_text = res.text().await.unwrap_or_default();
            anyhow::bail!(
                "{}",
                super::format_provider_http_error("Anthropic API", status, &headers, &res_text)
            );
        }

        let is_sse = res
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .map(|s| s.to_lowercase().contains("text/event-stream"))
            .unwrap_or(false);

        if !is_sse {
            let res_text = super::read_response_text_guarded(res, "anthropic").await?;
            let res_json: Value = serde_json::from_str(&res_text)
                .with_context(|| "Gagal parse respons JSON dari Anthropic")?;
            let resp = parse_anthropic_json_response(&self.model, &res_json);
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

        let mut reader = SseLineReader::default();
        let mut acc = AnthropicStreamAcc::new(self.model.clone());
        let stream_started = tokio::time::Instant::now();
        let mut last_data_at = stream_started;
        while let Some(chunk) = super::next_sse_chunk_guarded(
            &mut res,
            "anthropic",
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
                    acc.apply_sse_data(data, on_delta)?;
                    if acc.progress_events() > prev_progress {
                        last_data_at = tokio::time::Instant::now();
                    }
                }
            }
        }
        for line in reader.finish() {
            if let Some(data) = line.strip_prefix("data:") {
                acc.apply_sse_data(data, on_delta)?;
            }
        }
        Ok(acc.into_response())
    }
}
