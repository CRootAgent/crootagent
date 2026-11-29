use image::{ImageBuffer, Rgba};
use std::path::Path;
use std::process::Command;
use tempfile::tempdir;

use lontar::media::{MediaEngine, MediaKind};

#[test]
fn test_media_kind_and_mime_detection() {
    assert_eq!(MediaEngine::detect_kind(Path::new("photo.PNG")), Some(MediaKind::Image));
    assert_eq!(MediaEngine::detect_kind(Path::new("clip.mp4")), Some(MediaKind::Video));
    assert_eq!(MediaEngine::detect_kind(Path::new("voice.mp3")), Some(MediaKind::Audio));
    assert_eq!(MediaEngine::detect_kind(Path::new("notes.md")), None);

    assert_eq!(MediaEngine::mime_for_path(Path::new("a.jpg")).as_deref(), Some("image/jpeg"));
    assert_eq!(MediaEngine::mime_for_path(Path::new("b.webp")).as_deref(), Some("image/webp"));
    assert_eq!(MediaEngine::mime_for_path(Path::new("c.mp4")).as_deref(), Some("video/mp4"));
    assert_eq!(MediaEngine::mime_for_path(Path::new("d.wav")).as_deref(), Some("audio/wav"));
}

#[test]
fn test_image_probe_halfblock_and_base64() {
    let dir = tempdir().unwrap();
    let img_path = dir.path().join("sample.png");

    let img: ImageBuffer<Rgba<u8>, Vec<u8>> = ImageBuffer::from_fn(32, 16, |x, y| {
        Rgba([(x * 7) as u8, (y * 15) as u8, 200, 255])
    });
    img.save(&img_path).unwrap();

    let meta = MediaEngine::probe(&img_path).unwrap();
    assert_eq!(meta.kind, MediaKind::Image);
    assert_eq!(meta.mime_type, "image/png");
    assert_eq!(meta.width, Some(32));
    assert_eq!(meta.height, Some(16));
    assert!(meta.size_bytes > 0);

    let preview = MediaEngine::render_halfblock_preview(&img_path, 20, 8).unwrap();
    assert!(!preview.is_empty());
    let has_halfblock = preview
        .iter()
        .any(|line| line.spans.iter().any(|sp| sp.content.contains('▀')));
    assert!(has_halfblock, "Half-block preview must contain Unicode '▀' cells");

    let b64 = MediaEngine::encode_file_base64(&img_path, 1024 * 1024).unwrap();
    assert!(!b64.is_empty());

    let too_small = MediaEngine::encode_file_base64(&img_path, 4);
    assert!(too_small.is_err(), "Files exceeding max_bytes must fail cleanly");
}

#[test]
fn test_video_probe_frames_audio_and_trim_when_ffmpeg_available() {
    if !MediaEngine::has_ffmpeg() || !MediaEngine::has_ffprobe() {
        return;
    }

    let dir = tempdir().unwrap();
    let vid_path = dir.path().join("test_clip.mp4");

    let gen = Command::new("ffmpeg")
        .args([
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc=duration=2:size=64x64:rate=10",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=2",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-shortest",
            vid_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(gen.status.success(), "Failed generating synthetic test video: {}", String::from_utf8_lossy(&gen.stderr));

    let meta = MediaEngine::probe(&vid_path).unwrap();
    assert_eq!(meta.kind, MediaKind::Video);
    assert_eq!(meta.width, Some(64));
    assert_eq!(meta.height, Some(64));
    assert!(meta.duration_secs.unwrap_or(0.0) >= 1.5);
    assert_eq!(meta.has_audio, Some(true));

    let frames_dir = dir.path().join("frames");
    let frames = MediaEngine::extract_video_keyframes(&vid_path, 3, &frames_dir).unwrap();
    assert!(!frames.is_empty());
    assert!(frames.len() <= 3);
    assert!(frames[0].exists());

    let preview = MediaEngine::render_halfblock_preview(&vid_path, 16, 8).unwrap();
    assert!(preview.iter().any(|l| l.spans.iter().any(|s| s.content.contains('▀'))));

    let audio_out = dir.path().join("audio.mp3");
    let extracted = MediaEngine::extract_audio(&vid_path, &audio_out, "mp3").unwrap();
    assert!(extracted.exists());

    let trimmed_out = dir.path().join("trimmed.mp4");
    let trimmed = MediaEngine::trim_video(&vid_path, "00:00:00", "1", &trimmed_out).unwrap();
    assert!(trimmed.exists());
}

#[test]
fn test_legacy_chat_message_deserialization_and_db_media_crud() {
    use lontar::db::{Database, DbMediaAsset, DbSession};
    use lontar::session::ChatMessage;

    let legacy_json = r#"{
        "role": "user",
        "content": "Halo Lontar",
        "timestamp": "2026-11-26T00:00:00Z"
    }"#;
    let parsed: ChatMessage = serde_json::from_str(legacy_json).unwrap();
    assert_eq!(parsed.role, "user");
    assert_eq!(parsed.content.as_deref(), Some("Halo Lontar"));
    assert!(parsed.attachments.is_empty());

    let db = Database::open_in_memory().unwrap();
    db.insert_session(&DbSession {
        id: "sess-media-1".to_string(),
        name: "Media Test".to_string(),
        created_at: "2026-11-26T00:00:00Z".to_string(),
        updated_at: "2026-11-26T00:00:00Z".to_string(),
        provider: "gemini".to_string(),
        model: "gemini-3.5-flash".to_string(),
        total_tokens: 0,
    })
    .unwrap();

    db.insert_media_asset(&DbMediaAsset {
        id: "asset-1".to_string(),
        session_id: "sess-media-1".to_string(),
        file_path: "/tmp/demo.mp4".to_string(),
        media_kind: "video".to_string(),
        mime_type: "video/mp4".to_string(),
        file_size: 2048,
        duration_secs: Some(4.2),
        width: Some(1280),
        height: Some(720),
        created_at: "2026-11-26T00:00:01Z".to_string(),
    })
    .unwrap();

    let list = db.list_media_assets("sess-media-1").unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].media_kind, "video");
    assert_eq!(list[0].width, Some(1280));

    assert!(db.delete_media_asset("asset-1").unwrap());
    assert!(db.list_media_assets("sess-media-1").unwrap().is_empty());
}

#[test]
fn test_multimodal_provider_serialization_and_router_modality_priority() {
    use lontar::config::Config;
    use lontar::provider::anthropic::build_anthropic_messages;
    use lontar::provider::gemini::build_gemini_inline_part;
    use lontar::provider::openai::build_openai_messages;
    use lontar::provider::{provider_supports_video, provider_supports_vision};
    use lontar::router::LlmRouter;
    use lontar::session::{ChatMessage, MediaAttachment};

    assert!(provider_supports_video("gemini"));
    assert!(!provider_supports_video("openai"));
    assert!(provider_supports_vision("openai", "gpt-4o-mini"));
    assert!(!provider_supports_vision("deepseek", "deepseek-flash"));

    let dir = tempdir().unwrap();
    let img_path = dir.path().join("ui.png");
    let img: ImageBuffer<Rgba<u8>, Vec<u8>> = ImageBuffer::from_fn(8, 8, |_, _| Rgba([10, 200, 100, 255]));
    img.save(&img_path).unwrap();

    let meta = MediaEngine::probe(&img_path).unwrap();
    let att = MediaAttachment {
        path: img_path.to_string_lossy().to_string(),
        mime_type: "image/png".to_string(),
        kind: MediaKind::Image,
        metadata: Some(meta),
        caption: None,
    };
    let msg = ChatMessage::user_with_attachments("Tolong analisis gambar ini", vec![att.clone()]);

    // OpenAI vision model gets image_url array
    let oai_msgs = build_openai_messages("openai", "gpt-4o-mini", std::slice::from_ref(&msg));
    let parts = oai_msgs[0]["content"].as_array().unwrap();
    assert!(parts.iter().any(|p| p["type"] == "image_url"));

    // Text-only model degrades gracefully to text string (avoids HTTP 400)
    let ds_msgs = build_openai_messages("deepseek", "deepseek-flash", std::slice::from_ref(&msg));
    assert!(ds_msgs[0]["content"].is_string());
    assert!(ds_msgs[0]["content"].as_str().unwrap().contains("Lampiran Media"));

    // Anthropic gets base64 image block
    let (_sys, ant_msgs) = build_anthropic_messages(std::slice::from_ref(&msg));
    let ant_blocks = ant_msgs[0]["content"].as_array().unwrap();
    assert!(ant_blocks.iter().any(|b| b["type"] == "image"));

    // Gemini inline part builds inlineData
    let gem_part = build_gemini_inline_part(&att).unwrap().unwrap();
    assert_eq!(gem_part["inlineData"]["mimeType"], "image/png");

    // Router prioritizes multimodal providers when has_media = true
    let mut cfg = Config::default();
    cfg.deepseek_api_key = Some("sk-ds".to_string());
    cfg.groq_api_key = Some("gsk-grq".to_string());
    cfg.gemini_api_key = Some("AIza-gem".to_string());
    let router = LlmRouter::new("deepseek", Some("deepseek-flash"), &cfg).unwrap();
    let media_cands = router.build_candidates_for_messages("HTTP 429", true);
    assert_eq!(media_cands[0].0, "gemini");
}

#[tokio::test]
async fn test_media_inspect_tool_and_inline_media_mentions() {
    use lontar::agent::Agent;
    use lontar::tools::{MediaInspectTool, Tool};
    use serde_json::json;

    let dir = tempdir().unwrap();
    let img_path = dir.path().join("diagram.png");
    let img: ImageBuffer<Rgba<u8>, Vec<u8>> = ImageBuffer::from_fn(24, 12, |_, _| Rgba([255, 120, 0, 255]));
    img.save(&img_path).unwrap();

    let tool = MediaInspectTool;
    let out = tool
        .execute(&json!({ "path": img_path.to_str().unwrap() }))
        .await
        .unwrap();
    assert!(out.contains("24x12"));
    assert!(out.contains("image/png"));

    let prompt = format!(
        "Hubungi user@example.com dan periksa @\"{}\" serta @nonexistent_clip.mp4",
        img_path.display()
    );
    let (processed, attachments) = Agent::process_inline_mentions_with_media(&prompt);
    assert!(processed.contains("Lampiran Media"));
    assert_eq!(attachments.len(), 1);
    assert_eq!(attachments[0].kind, MediaKind::Image);
    assert_eq!(attachments[0].mime_type, "image/png");
}

#[test]
fn test_vision_capability_excludes_text_only_nemotron_and_old_openai() {
    use lontar::provider::provider_supports_vision;

    assert!(!provider_supports_vision(
        "openrouter",
        "nvidia/nemotron-3.5-lightning:free"
    ));
    assert!(provider_supports_vision(
        "openrouter",
        "nvidia/llama-3.1-nemotron-nano-8b-vl:free"
    ));
    assert!(!provider_supports_vision("openai", "gpt-3.5-turbo"));
    assert!(!provider_supports_vision("openai", "o3-mini"));
    assert!(provider_supports_vision("openai", "gpt-4o"));
}

#[test]
fn test_media_engine_rejects_directories_across_entrypoints() {
    let dir = tempdir().unwrap();
    let subdir = dir.path().join("folder.png");
    std::fs::create_dir_all(&subdir).unwrap();

    assert!(MediaEngine::probe(&subdir).is_err());
    assert!(MediaEngine::encode_file_base64(&subdir, 1024 * 1024).is_err());
    assert!(MediaEngine::render_halfblock_preview(&subdir, 20, 8).is_err());
}

#[tokio::test]
async fn test_gemini_requests_never_put_api_key_in_url_or_leak_in_errors() {
    use lontar::provider::gemini::GeminiProvider;
    use lontar::provider::LlmProvider;
    use lontar::session::ChatMessage;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    let secret = "AIzaSy-TEST-SECRET-LEAK-CHECK";
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let server = tokio::spawn(async move {
        if let Ok((mut stream, _)) = listener.accept().await {
            let mut buf = [0u8; 4096];
            let n = stream.read(&mut buf).await.unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]).to_string();
            let resp = "HTTP/1.1 500 Internal Server Error\r\nContent-Length: 4\r\n\r\nfail";
            let _ = stream.write_all(resp.as_bytes()).await;
            req
        } else {
            String::new()
        }
    });

    let prov = GeminiProvider::new(
        secret.to_string(),
        "gemini-2.5-flash".to_string(),
        format!("http://{}", addr),
    );
    let err = prov
        .chat(&[ChatMessage::user("halo")], &[])
        .await
        .unwrap_err();
    let req_raw = server.await.unwrap();
    let req_first_line = req_raw.lines().next().unwrap_or("");
    assert!(
        !req_first_line.contains(secret),
        "Gemini request path must not contain API key: {}",
        req_first_line
    );
    assert!(
        req_raw.to_lowercase().contains("x-goog-api-key"),
        "Gemini request must send x-goog-api-key header"
    );
    let err_chain = format!("{:#}", err);
    assert!(
        !err_chain.contains(secret),
        "Error chain must not leak Gemini API key: {}",
        err_chain
    );
}

#[tokio::test]
async fn test_router_chat_failover_with_media_prioritizes_multimodal_over_same_provider_text() {
    use lontar::config::Config;
    use lontar::provider::LlmProvider;
    use lontar::router::LlmRouter;
    use lontar::session::{ChatMessage, MediaAttachment};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    // Mock 1: DeepSeek (returns HTTP 429 on primary model; if hit on alternate model, returns WRONG text fallback)
    let ds_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let ds_addr = ds_listener.local_addr().unwrap();
    let ds_task = tokio::spawn(async move {
        for _ in 0..2 {
            if let Ok((mut stream, _)) = ds_listener.accept().await {
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).await.unwrap_or(0);
                let body_str = String::from_utf8_lossy(&buf[..n]).to_string();
                let resp = if body_str.contains("deepseek-flash") {
                    "HTTP/1.1 429 Too Many Requests\r\nContent-Length: 18\r\n\r\nrate limit reached"
                        .to_string()
                } else {
                    let payload = r#"{"choices":[{"message":{"content":"TEXT_ONLY_FALLBACK"},"finish_reason":"stop"}]}"#;
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                        payload.len(),
                        payload
                    )
                };
                let _ = stream.write_all(resp.as_bytes()).await;
            }
        }
    });

    // Mock 2: Gemini (returns native multimodal success)
    let gem_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let gem_addr = gem_listener.local_addr().unwrap();
    let gem_task = tokio::spawn(async move {
        if let Ok((mut stream, _)) = gem_listener.accept().await {
            let mut buf = [0u8; 8192];
            let _ = stream.read(&mut buf).await;
            let payload = r#"{"candidates":[{"content":{"parts":[{"text":"GEMINI_VISION_OK"}]},"finishReason":"STOP"}]}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                payload.len(),
                payload
            );
            let _ = stream.write_all(resp.as_bytes()).await;
        }
    });

    let dir = tempdir().unwrap();
    let img_path = dir.path().join("shot.png");
    let img: ImageBuffer<Rgba<u8>, Vec<u8>> = ImageBuffer::from_fn(4, 4, |_, _| Rgba([1, 2, 3, 255]));
    img.save(&img_path).unwrap();

    let mut cfg = Config::default();
    cfg.deepseek_api_key = Some("sk-ds-test".to_string());
    cfg.deepseek_base_url = Some(format!("http://{}", ds_addr));
    cfg.gemini_api_key = Some("AIza-gem-test".to_string());
    cfg.gemini_base_url = Some(format!("http://{}", gem_addr));

    let router = LlmRouter::new("deepseek", Some("deepseek-flash"), &cfg).unwrap();
    let att = MediaAttachment {
        path: img_path.to_string_lossy().to_string(),
        mime_type: "image/png".to_string(),
        kind: MediaKind::Image,
        metadata: None,
        caption: None,
    };
    let resp = router
        .chat(&[ChatMessage::user_with_attachments("Lihat gambar", vec![att])], &[])
        .await
        .unwrap();

    ds_task.abort();
    gem_task.abort();

    assert_eq!(resp.content.as_deref(), Some("GEMINI_VISION_OK"));
    assert!(resp.model_name.starts_with("gemini:"));
}

#[tokio::test]
async fn test_media_process_tool_rejects_path_traversal_audio_format() {
    use lontar::tools::{MediaProcessTool, Tool};
    use serde_json::json;

    let dir = tempdir().unwrap();
    let fake_video = dir.path().join("clip.mp4");
    std::fs::write(&fake_video, b"not a real video").unwrap();

    let err = MediaProcessTool
        .execute(&json!({
            "action": "extract_audio",
            "path": fake_video.to_str().unwrap(),
            "format": "mp3/../../outside.mp3"
        }))
        .await
        .unwrap_err();
    assert!(
        err.to_string().contains("Format audio") || err.to_string().contains("tidak didukung"),
        "Unexpected error: {}",
        err
    );
}

#[tokio::test]
async fn test_gemini_files_api_polling_fails_cleanly_on_poll_error_without_key_leak() {
    use lontar::provider::gemini::GeminiProvider;
    use lontar::provider::LlmProvider;
    use lontar::session::{ChatMessage, MediaAttachment};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    let secret = "AIzaSy-FILES-API-SECRET";
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let server = tokio::spawn(async move {
        let mut captured_paths = Vec::new();
        // Expect 3 requests: 1) start resumable, 2) upload finalize, 3) poll status -> 403 error
        for idx in 0..3 {
            if let Ok((mut stream, _)) = listener.accept().await {
                let mut buf = Vec::new();
                let mut tmp = [0u8; 4096];
                // Read headers first (and consume finalize body if idx == 1)
                loop {
                    let n = stream.read(&mut tmp).await.unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    buf.extend_from_slice(&tmp[..n]);
                    if let Some(hdr_end) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        let headers = String::from_utf8_lossy(&buf[..hdr_end]).to_string();
                        if idx == 0 {
                            captured_paths.push(headers.lines().next().unwrap_or("").to_string());
                        }
                        if idx == 2 {
                            captured_paths.push(headers.lines().next().unwrap_or("").to_string());
                        }
                        let content_len: usize = headers
                            .lines()
                            .find_map(|l| {
                                let (k, v) = l.split_once(':')?;
                                if k.eq_ignore_ascii_case("content-length") {
                                    v.trim().parse().ok()
                                } else {
                                    None
                                }
                            })
                            .unwrap_or(0);
                        let body_have = buf.len().saturating_sub(hdr_end + 4);
                        if body_have >= content_len {
                            break;
                        }
                    }
                }
                let resp = match idx {
                    0 => format!(
                        "HTTP/1.1 200 OK\r\nX-Goog-Upload-URL: http://{}/upload_session\r\nContent-Length: 2\r\n\r\nok",
                        addr
                    ),
                    1 => {
                        let body = r#"{"file":{"name":"files/test123","uri":"https://example.invalid/files/test123","state":"PROCESSING"}}"#;
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                            body.len(),
                            body
                        )
                    }
                    _ => "HTTP/1.1 403 Forbidden\r\nContent-Length: 9\r\n\r\nforbidden"
                        .to_string(),
                };
                let _ = stream.write_all(resp.as_bytes()).await;
            }
        }
        captured_paths
    });

    let dir = tempdir().unwrap();
    let big_vid = dir.path().join("big_clip.mp4");
    std::fs::write(&big_vid, vec![0u8; 15 * 1024 * 1024 + 64]).unwrap();

    let prov = GeminiProvider::new(
        secret.to_string(),
        "gemini-2.5-flash".to_string(),
        format!("http://{}", addr),
    );
    let att = MediaAttachment {
        path: big_vid.to_string_lossy().to_string(),
        mime_type: "video/mp4".to_string(),
        kind: MediaKind::Video,
        metadata: None,
        caption: None,
    };
    let err = prov
        .chat(&[ChatMessage::user_with_attachments("analisis", vec![att])], &[])
        .await
        .unwrap_err();
    let paths = server.await.unwrap();
    for p in &paths {
        assert!(!p.contains(secret), "Request URL leaked key: {}", p);
    }
    let err_str = format!("{:#}", err);
    assert!(
        err_str.contains("403") || err_str.contains("Polling Gemini Files API"),
        "Expected polling failure to surface cleanly, got: {}",
        err_str
    );
    assert!(!err_str.contains(secret), "Error leaked API key");
}
