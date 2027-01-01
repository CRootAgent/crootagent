use super::{
    format_attachment_summary, LlmProvider, ProviderResponse, SseLineReader, StreamDelta,
    StreamDeltaCallback, TokenUsage,
};
use crate::media::{MediaEngine, INLINE_MEDIA_MAX_BYTES};
use crate::session::{ChatMessage, MediaAttachment, ToolCall};
use crate::tools::ToolDefinition;
use anyhow::{anyhow, bail, Context, Result};
use async_trait::async_trait;
use reqwest::Client;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use std::time::UNIX_EPOCH;
use uuid::Uuid;

fn cached_gemini_file_uri(path: &Path, base_url: &str) -> Option<String> {
    type FileUriCache = Mutex<HashMap<(String, u64, u128, String), String>>;
    static CACHE: OnceLock<FileUriCache> = OnceLock::new();
    let meta = std::fs::metadata(path).ok()?;
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let key = (
        std::fs::canonicalize(path)
            .unwrap_or_else(|_| path.to_path_buf())
            .to_string_lossy()
            .to_string(),
        meta.len(),
        mtime,
        base_url.trim_end_matches('/').to_string(),
    );
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    cache.lock().ok().and_then(|g| g.get(&key).cloned())
}

fn store_gemini_file_uri(path: &Path, base_url: &str, uri: String) {
    type FileUriCache = Mutex<HashMap<(String, u64, u128, String), String>>;
    static CACHE: OnceLock<FileUriCache> = OnceLock::new();
    let Ok(meta) = std::fs::metadata(path) else {
        return;
    };
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let key = (
        std::fs::canonicalize(path)
            .unwrap_or_else(|_| path.to_path_buf())
            .to_string_lossy()
            .to_string(),
        meta.len(),
        mtime,
        base_url.trim_end_matches('/').to_string(),
    );
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(mut guard) = cache.lock() {
        if guard.len() >= 64 {
            guard.clear();
        }
        guard.insert(key, uri);
    }
}

pub fn build_gemini_inline_part(att: &MediaAttachment) -> Result<Option<Value>> {
    let path = Path::new(&att.path);
    if !path.exists() {
        return Ok(None);
    }
    let size = std::fs::metadata(path)?.len();
    if size > INLINE_MEDIA_MAX_BYTES {
        return Ok(None);
    }
    let b64 = MediaEngine::encode_file_base64(path, INLINE_MEDIA_MAX_BYTES)?;
    Ok(Some(json!({
        "inlineData": {
            "mimeType": att.mime_type,
            "data": b64
        }
    })))
}

async fn upload_gemini_file(
    client: &Client,
    base_url: &str,
    api_key: &str,
    path: &Path,
    mime_type: &str,
) -> Result<String> {
    if let Some(uri) = cached_gemini_file_uri(path, base_url) {
        return Ok(uri);
    }

    let bytes = tokio::fs::read(path)
        .await
        .with_context(|| format!("Gagal membaca file '{}' untuk upload Gemini Files API", path.display()))?;
    let num_bytes = bytes.len();
    let display_name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "lontar_media".to_string());

    let start_url = format!("{}/upload/v1beta/files", base_url.trim_end_matches('/'));
    let init_res = client
        .post(&start_url)
        .header("x-goog-api-key", api_key)
        .header("X-Goog-Upload-Protocol", "resumable")
        .header("X-Goog-Upload-Command", "start")
        .header("X-Goog-Upload-Header-Content-Length", num_bytes.to_string())
        .header("X-Goog-Upload-Header-Content-Type", mime_type)
        .header("Content-Type", "application/json")
        .json(&json!({ "file": { "display_name": display_name } }))
        .send()
        .await
        .map_err(|e| anyhow!("Gagal memulai upload Gemini Files API: {}", e.without_url()))?;

    if !init_res.status().is_success() {
        let err = init_res.text().await.unwrap_or_default();
        bail!("Gemini Files API init gagal: {}", err);
    }

    let upload_url = init_res
        .headers()
        .get("x-goog-upload-url")
        .and_then(|v| v.to_str().ok())
        .ok_or_else(|| anyhow!("Gemini Files API tidak mengembalikan x-goog-upload-url"))?
        .to_string();

    let upload_res = client
        .post(&upload_url)
        .header("Content-Length", num_bytes.to_string())
        .header("X-Goog-Upload-Offset", "0")
        .header("X-Goog-Upload-Command", "upload, finalize")
        .body(bytes)
        .send()
        .await
        .map_err(|e| anyhow!("Gagal mengunggah byte ke Gemini Files API: {}", e.without_url()))?;

    if !upload_res.status().is_success() {
        let err = upload_res.text().await.unwrap_or_default();
        bail!("Gemini Files API finalize gagal: {}", err);
    }

    let file_info: Value = upload_res.json().await?;
    let file_obj = file_info.get("file").unwrap_or(&file_info);
    let file_uri = file_obj
        .get("uri")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow!("Gemini Files API tidak mengembalikan file.uri"))?
        .to_string();
    let file_name = file_obj
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let mut state = file_obj
        .get("state")
        .and_then(|v| v.as_str())
        .unwrap_or("ACTIVE")
        .to_string();

    // Poll until video/audio processing completes
    if state == "PROCESSING" && !file_name.is_empty() {
        let poll_url = format!(
            "{}/v1beta/{}",
            base_url.trim_end_matches('/'),
            file_name.trim_start_matches('/')
        );
        for _ in 0..30 {
            tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
            let poll_res = client
                .get(&poll_url)
                .header("x-goog-api-key", api_key)
                .send()
                .await
                .map_err(|e| anyhow!("Gagal polling Gemini Files API: {}", e.without_url()))?;
            let status = poll_res.status();
            if !status.is_success() {
                let err_txt = poll_res.text().await.unwrap_or_default();
                if status.as_u16() < 500 {
                    bail!("Polling Gemini Files API gagal (HTTP {}): {}", status, err_txt);
                }
                continue;
            }
            let poll_json: Value = poll_res.json().await?;
            state = poll_json
                .get("state")
                .or_else(|| poll_json.pointer("/file/state"))
                .and_then(|v| v.as_str())
                .unwrap_or("PROCESSING")
                .to_string();
            if state == "ACTIVE" || state == "FAILED" {
                break;
            }
        }
    }

    if state == "FAILED" {
        bail!("Pemrosesan file media oleh Gemini Files API gagal (state=FAILED)");
    }
    if state != "ACTIVE" {
        bail!(
            "Timeout menunggu pemrosesan file media oleh Gemini Files API (state terakhir: {})",
            state
        );
    }

    store_gemini_file_uri(path, base_url, file_uri.clone());
    Ok(file_uri)
}

pub struct GeminiProvider {
    api_key: String,
    model: String,
    base_url: String,
    temperature: Option<f32>,
    client: Client,
}

impl GeminiProvider {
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

pub struct GeminiStreamAcc {
    model: String,
    text: String,
    thought: String,
    tool_calls: Vec<ToolCall>,
    finish_reason: Option<String>,
    usage: Option<TokenUsage>,
    progress_events: usize,
}

impl GeminiStreamAcc {
    pub fn new(model: String) -> Self {
        Self {
            model,
            text: String::new(),
            thought: String::new(),
            tool_calls: Vec::new(),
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
    ) -> Result<()> {
        let trimmed = data.trim();
        if trimmed.is_empty() || trimmed == "[DONE]" {
            return Ok(());
        }
        let val: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(_) => return Ok(()), // Ignore non-JSON keepalive SSE comments/frames
        };
        if let Some(err) = val.get("error") {
            anyhow::bail!("Stream error Gemini: {}", err);
        }
        if let Some(u) = parse_gemini_usage(&val) {
            self.usage = Some(u);
        }
        if let Some(candidate) = val.get("candidates").and_then(|c| c.get(0)) {
            if let Some(fr) = candidate.get("finishReason").and_then(|v| v.as_str()) {
                if !fr.is_empty() {
                    self.finish_reason = Some(fr.to_string());
                    self.progress_events += 1;
                }
            }
            if let Some(parts) = candidate.pointer("/content/parts").and_then(|v| v.as_array()) {
                for part in parts {
                    let is_thought = part.get("thought").and_then(|v| v.as_bool()).unwrap_or(false);
                    if let Some(t) = part.get("text").and_then(|v| v.as_str()) {
                        if !t.is_empty() {
                            self.progress_events += 1;
                        }
                        if is_thought {
                            let inc = super::extract_non_cumulative_delta(&self.thought, t);
                            if !inc.is_empty() {
                                let prev_bucket = self.thought.len() / 128;
                                self.thought.push_str(inc);
                                if let Some(cb) = on_delta {
                                    cb(StreamDelta::Reasoning(inc.to_string()));
                                }
                                if self.thought.len() / 128 > prev_bucket
                                    && super::detect_reasoning_repetition_loop(&self.thought)
                                {
                                    anyhow::bail!(
                                        "Penalaran model terdeteksi berulang (repetition loop); stream dihentikan otomatis agar tidak macet."
                                    );
                                }
                            }
                        } else {
                            self.text.push_str(t);
                            if let Some(cb) = on_delta {
                                cb(StreamDelta::Text(t.to_string()));
                            }
                        }
                    }
                    if let Some(fcall) = part.get("functionCall") {
                        let name = fcall.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string();
                        if !name.is_empty() {
                            self.progress_events += 1;
                            let args = fcall.get("args").unwrap_or(&json!({})).to_string();
                            let id = format!("call_{}", &Uuid::new_v4().to_string()[..8]);
                            self.tool_calls.push(ToolCall {
                                id,
                                name,
                                arguments: args,
                            });
                        }
                    }
                }
            }
        }
        Ok(())
    }

    pub fn into_response(self) -> ProviderResponse {
        let trimmed_text = self.text.trim().to_string();
        let trimmed_thought = self.thought.trim().to_string();
        ProviderResponse {
            content: if trimmed_text.is_empty() { None } else { Some(trimmed_text) },
            reasoning: if trimmed_thought.is_empty() { None } else { Some(trimmed_thought) },
            tool_calls: if self.tool_calls.is_empty() { None } else { Some(self.tool_calls) },
            model_name: format!("gemini:{}", self.model),
            finish_reason: self.finish_reason,
            usage: self.usage,
            failover: None,
        }
    }
}

fn parse_gemini_usage(res_json: &Value) -> Option<TokenUsage> {
    res_json.get("usageMetadata").and_then(|u| {
        let prompt_tokens = u.get("promptTokenCount").and_then(|v| v.as_u64()).unwrap_or(0);
        let completion_tokens = u.get("candidatesTokenCount").and_then(|v| v.as_u64()).unwrap_or(0);
        let total_tokens = u
            .get("totalTokenCount")
            .and_then(|v| v.as_u64())
            .unwrap_or(prompt_tokens + completion_tokens);
        if total_tokens == 0 {
            None
        } else {
            Some(TokenUsage {
                prompt_tokens,
                completion_tokens,
                total_tokens,
            })
        }
    })
}

pub fn parse_gemini_json_response(model: &str, res_json: &Value) -> Result<ProviderResponse> {
    let candidate = res_json
        .get("candidates")
        .and_then(|c| c.get(0))
        .ok_or_else(|| anyhow::anyhow!("Gemini tidak mengembalikan kandidat"))?;

    let parts = candidate
        .get("content")
        .and_then(|c| c.get("parts"))
        .and_then(|p| p.as_array());

    let mut text_parts = Vec::new();
    let mut thought_parts = Vec::new();
    let mut tool_calls = Vec::new();

    if let Some(parts_arr) = parts {
        for part in parts_arr {
            let is_thought = part.get("thought").and_then(|v| v.as_bool()).unwrap_or(false);
            if let Some(t) = part.get("text").and_then(|v| v.as_str()) {
                if is_thought {
                    if !t.trim().is_empty() {
                        thought_parts.push(t.trim().to_string());
                    }
                } else {
                    text_parts.push(t.to_string());
                }
            }
            if let Some(fcall) = part.get("functionCall") {
                let name = fcall.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string();
                let args = fcall.get("args").unwrap_or(&json!({})).to_string();
                let id = format!("call_{}", &Uuid::new_v4().to_string()[..8]);
                tool_calls.push(ToolCall {
                    id,
                    name,
                    arguments: args,
                });
            }
        }
    }

    let content = if !text_parts.is_empty() {
        Some(text_parts.join("\n"))
    } else {
        None
    };
    let reasoning = if !thought_parts.is_empty() {
        Some(thought_parts.join("\n\n"))
    } else {
        None
    };

    let finish_reason = candidate
        .get("finishReason")
        .and_then(|f| f.as_str())
        .map(|s| s.to_string());

    Ok(ProviderResponse {
        content,
        reasoning,
        tool_calls: if !tool_calls.is_empty() { Some(tool_calls) } else { None },
        model_name: format!("gemini:{}", model),
        finish_reason,
        usage: parse_gemini_usage(res_json),
        failover: None,
    })
}

impl GeminiProvider {
    async fn build_request_body(
        &self,
        messages: &[ChatMessage],
        tools: &[ToolDefinition],
    ) -> Result<Value> {
        let mut system_parts: Vec<Value> = Vec::new();
        let mut contents = Vec::new();
        let mut call_id_to_name: HashMap<String, String> = HashMap::new();

        for msg in messages {
            if msg.role == "system" {
                if let Some(c) = &msg.content {
                    if !c.trim().is_empty() {
                        system_parts.push(json!({ "text": c }));
                    }
                }
                continue;
            }

            if msg.role == "tool" {
                let content_str = msg.content.clone().unwrap_or_default();
                let parsed_resp: Value = serde_json::from_str(&content_str)
                    .unwrap_or_else(|_| json!({ "output": content_str }));
                let function_name = msg
                    .tool_call_id
                    .as_deref()
                    .and_then(|id| call_id_to_name.get(id).cloned())
                    .or_else(|| msg.tool_call_id.clone())
                    .unwrap_or_else(|| "tool".to_string());
                contents.push(json!({
                    "role": "function",
                    "parts": [{
                        "functionResponse": {
                            "name": function_name,
                            "response": parsed_resp
                        }
                    }]
                }));
                continue;
            }

            let role = if msg.role == "assistant" { "model" } else { "user" };
            let mut parts = Vec::new();

            if let Some(c) = &msg.content {
                if !c.is_empty() {
                    parts.push(json!({ "text": c }));
                }
            }

            for att in &msg.attachments {
                match build_gemini_inline_part(att) {
                    Ok(Some(inline_part)) => parts.push(inline_part),
                    _ => {
                        let path = Path::new(&att.path);
                        if path.exists() {
                            let uri = upload_gemini_file(
                                &self.client,
                                &self.base_url,
                                &self.api_key,
                                path,
                                &att.mime_type,
                            )
                            .await
                            .with_context(|| {
                                format!("Gagal mengunggah lampiran '{}' ke Gemini Files API", att.path)
                            })?;
                            parts.push(json!({
                                "fileData": {
                                    "mimeType": att.mime_type,
                                    "fileUri": uri
                                }
                            }));
                        } else {
                            parts.push(json!({ "text": format_attachment_summary(att) }));
                        }
                    }
                }
            }

            if let Some(calls) = &msg.tool_calls {
                for call in calls {
                    call_id_to_name.insert(call.id.clone(), call.name.clone());
                    let parsed_args: Value = serde_json::from_str(&call.arguments)
                        .unwrap_or_else(|_| json!({}));
                    parts.push(json!({
                        "functionCall": {
                            "name": call.name,
                            "args": parsed_args
                        }
                    }));
                }
            }

            contents.push(json!({
                "role": role,
                "parts": parts
            }));
        }

        let mut body = json!({
            "contents": contents,
        });

        if !system_parts.is_empty() {
            body["systemInstruction"] = json!({
                "parts": system_parts
            });
        }

        if !tools.is_empty() {
            let decls: Vec<Value> = tools
                .iter()
                .map(|t| {
                    json!({
                        "name": t.name,
                        "description": t.description,
                        "parameters": t.parameters
                    })
                })
                .collect();
            body["tools"] = json!([{
                "functionDeclarations": decls
            }]);
        }

        super::apply_gemini_reasoning_effort(
            &mut body,
            &self.model,
            super::active_reasoning_effort(),
        );
        super::apply_gemini_temperature(&mut body, self.temperature);
        Ok(body)
    }
}

#[async_trait]
impl LlmProvider for GeminiProvider {
    fn name(&self) -> &'static str {
        "gemini"
    }

    fn model(&self) -> &str {
        &self.model
    }

    async fn chat(
        &self,
        messages: &[ChatMessage],
        tools: &[ToolDefinition],
    ) -> Result<ProviderResponse> {
        let url = format!(
            "{}/v1beta/models/{}:generateContent",
            self.base_url.trim_end_matches('/'),
            self.model
        );
        let body = self.build_request_body(messages, tools).await?;

        let res = super::send_with_ttfb_timeout(
            self.client
                .post(&url)
                .header("x-goog-api-key", &self.api_key)
                .header("Content-Type", "application/json")
                .json(&body),
            "gemini",
            &self.base_url,
        )
        .await?;

        let status = res.status();
        let headers = res.headers().clone();
        let res_text = super::read_response_text_guarded(res, "gemini").await?;

        if !status.is_success() {
            anyhow::bail!(
                "{}",
                super::format_provider_http_error("Google Gemini API", status, &headers, &res_text)
            );
        }

        let res_json: Value = serde_json::from_str(&res_text)
            .with_context(|| "Gagal parse respons JSON dari Gemini")?;
        parse_gemini_json_response(&self.model, &res_json)
    }

    async fn chat_stream(
        &self,
        messages: &[ChatMessage],
        tools: &[ToolDefinition],
        on_delta: Option<&StreamDeltaCallback>,
    ) -> Result<ProviderResponse> {
        let url = format!(
            "{}/v1beta/models/{}:streamGenerateContent?alt=sse",
            self.base_url.trim_end_matches('/'),
            self.model
        );
        let body = self.build_request_body(messages, tools).await?;

        let mut res = super::send_with_ttfb_timeout(
            self.client
                .post(&url)
                .header("x-goog-api-key", &self.api_key)
                .header("Content-Type", "application/json")
                .json(&body),
            "gemini",
            &self.base_url,
        )
        .await?;

        let status = res.status();
        if !status.is_success() {
            let headers = res.headers().clone();
            let res_text = res.text().await.unwrap_or_default();
            anyhow::bail!(
                "{}",
                super::format_provider_http_error("Google Gemini API", status, &headers, &res_text)
            );
        }

        let is_sse = res
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .map(|s| s.to_lowercase().contains("text/event-stream"))
            .unwrap_or(false);

        if !is_sse {
            let res_text = super::read_response_text_guarded(res, "gemini").await?;
            let res_json: Value = serde_json::from_str(&res_text)
                .with_context(|| "Gagal parse respons JSON dari Gemini")?;
            let resp = parse_gemini_json_response(&self.model, &res_json)?;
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
        let mut acc = GeminiStreamAcc::new(self.model.clone());
        let stream_started = tokio::time::Instant::now();
        let mut last_data_at = stream_started;
        while let Some(chunk) = super::next_sse_chunk_guarded(
            &mut res,
            "gemini",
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
