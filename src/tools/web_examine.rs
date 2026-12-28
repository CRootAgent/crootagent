use super::Tool;
use crate::config::Config;
use anyhow::{anyhow, Context, Result};
use async_trait::async_trait;
use reqwest::Client;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::time::Duration;

pub struct WebSearchTool;
pub struct WebFetchTool;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchHit {
    pub title: String,
    pub url: String,
    pub snippet: String,
    pub source: &'static str,
}

fn build_http_client(timeout_secs: u64) -> Client {
    Client::builder()
        .timeout(Duration::from_secs(timeout_secs))
        .user_agent("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36")
        .build()
        .unwrap_or_default()
}

pub fn resolve_exa_api_key() -> Option<String> {
    if let Ok(env_key) = std::env::var("EXA_API_KEY") {
        let trimmed = env_key.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    Config::load()
        .ok()
        .and_then(|c| c.exa_api_key)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

pub fn decode_html_entities(input: &str) -> String {
    input
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&nbsp;", " ")
        .replace("&rsaquo;", "›")
        .replace("&#0183;", "·")
        .replace("&middot;", "·")
}

/// Convert raw HTML into clean readable plain text/Markdown, dropping scripts and styles.
/// Uses ASCII lowercasing byte-by-byte so byte offsets always match `html` safely even with Unicode.
pub fn html_to_readable_text(html: &str, max_chars: usize) -> String {
    let lower_bytes: Vec<u8> = html.bytes().map(|b| b.to_ascii_lowercase()).collect();
    let html_bytes = html.as_bytes();
    let mut cleaned_bytes = Vec::with_capacity(html_bytes.len());
    let mut i = 0usize;

    while i < html_bytes.len() {
        let rest_lower = &lower_bytes[i..];
        let mut skipped = false;
        for tag in [b"<script".as_slice(), b"<style", b"<noscript", b"<svg"] {
            if rest_lower.starts_with(tag) {
                let close_tag = format!("</{}>", std::str::from_utf8(&tag[1..]).unwrap_or(""));
                let close_bytes = close_tag.as_bytes();
                if let Some(end_rel) = rest_lower
                    .windows(close_bytes.len())
                    .position(|w| w == close_bytes)
                {
                    i += end_rel + close_bytes.len();
                    cleaned_bytes.push(b'\n');
                    skipped = true;
                    break;
                }
            }
        }
        if skipped {
            continue;
        }
        cleaned_bytes.push(html_bytes[i]);
        i += 1;
    }
    let cleaned = String::from_utf8_lossy(&cleaned_bytes);

    let mut stripped = String::with_capacity(cleaned.len());
    let mut in_tag = false;
    let mut tag_buf = String::new();
    for ch in cleaned.chars() {
        if ch == '<' {
            in_tag = true;
            tag_buf.clear();
        } else if ch == '>' && in_tag {
            in_tag = false;
            let t = tag_buf.trim().to_ascii_lowercase();
            let is_heading = (t.starts_with('h') || t.starts_with("/h"))
                && t.trim_start_matches('/')
                    .chars()
                    .nth(1)
                    .map(|c| matches!(c, '1'..='6'))
                    .unwrap_or(false);
            if t == "p"
                || t.starts_with("p ")
                || t == "/p"
                || t == "div"
                || t.starts_with("div ")
                || t == "/div"
                || t.starts_with("br")
                || t == "li"
                || t.starts_with("li ")
                || t == "tr"
                || t.starts_with("tr ")
                || is_heading
            {
                stripped.push('\n');
            }
        } else if in_tag {
            tag_buf.push(ch);
        } else {
            stripped.push(ch);
        }
    }

    let decoded = decode_html_entities(&stripped);
    let mut out_lines = Vec::new();
    let mut blank_streak = 0;
    for line in decoded.lines() {
        let trimmed = line.split_whitespace().collect::<Vec<_>>().join(" ");
        if trimmed.is_empty() {
            blank_streak += 1;
            if blank_streak <= 1 && !out_lines.is_empty() {
                out_lines.push(String::new());
            }
        } else {
            blank_streak = 0;
            out_lines.push(trimmed);
        }
    }

    let joined = out_lines.join("\n").trim().to_string();
    truncate_with_note(&joined, max_chars)
}

fn truncate_with_note(text: &str, max_chars: usize) -> String {
    let total_chars = text.chars().count();
    if total_chars > max_chars {
        let truncated: String = text.chars().take(max_chars).collect();
        format!(
            "{}\n\n[... dipotong pada {} karakter dari total {} karakter]",
            truncated, max_chars, total_chars
        )
    } else {
        text.to_string()
    }
}

/// Extract clean search hits from DuckDuckGo HTML results.
pub fn parse_ddg_html_results(html: &str, max_results: usize) -> Vec<(String, String, String)> {
    let mut results = Vec::new();
    let mut rest = html;

    while let Some(pos) = rest.find("class=\"result__a\"") {
        let after = &rest[pos..];
        let href = after
            .find("href=\"")
            .and_then(|h_idx| {
                let s = &after[h_idx + 6..];
                s.find('"').map(|end| decode_html_entities(&s[..end]))
            })
            .unwrap_or_default();

        let title = after
            .find('>')
            .and_then(|gt| {
                let s = &after[gt + 1..];
                s.find("</a>").map(|end| html_to_readable_text(&s[..end], 300))
            })
            .unwrap_or_default();

        let snippet = after
            .find("result__snippet")
            .and_then(|sp| {
                let s = &after[sp..];
                s.find('>').and_then(|gt| {
                    let body = &s[gt + 1..];
                    body.find("</a>")
                        .or_else(|| body.find("</span>"))
                        .or_else(|| body.find("</div>"))
                        .map(|end| html_to_readable_text(&body[..end], 400))
                })
            })
            .unwrap_or_default();

        if !title.is_empty() && !href.is_empty() {
            let clean_url = if let Some(uddg_pos) = href.find("uddg=") {
                let encoded = &href[uddg_pos + 5..];
                let raw_part = encoded.split('&').next().unwrap_or(encoded);
                url_decode_simple(raw_part)
            } else if href.starts_with("//") {
                format!("https:{}", href)
            } else {
                href
            };
            results.push((title, clean_url, snippet));
            if results.len() >= max_results {
                break;
            }
        }

        rest = &after["class=\"result__a\"".len()..];
    }

    results
}

fn reconstruct_brave_cite_url(raw_cite: &str) -> Option<String> {
    let clean = html_to_readable_text(raw_cite, 400)
        .replace('\n', " ")
        .trim()
        .to_string();
    if !clean.starts_with("http://") && !clean.starts_with("https://") {
        return None;
    }
    let parts: Vec<&str> = clean
        .split('›')
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.ends_with("...") && !s.ends_with('…'))
        .collect();
    if parts.is_empty() {
        return None;
    }
    let base = parts[0].trim_end_matches('/');
    if parts.len() == 1 {
        Some(base.to_string())
    } else {
        let tail = parts[1..]
            .iter()
            .map(|p| p.trim_matches('/'))
            .filter(|p| !p.is_empty())
            .collect::<Vec<_>>()
            .join("/");
        if tail.is_empty() {
            Some(base.to_string())
        } else {
            Some(format!("{}/{}", base, tail))
        }
    }
}

/// Extract clean search hits from Brave Search HTML (`data-type="web"`).
pub fn parse_brave_html_results(html: &str, max_results: usize) -> Vec<SearchHit> {
    let mut results = Vec::new();
    for block in html.split("data-type=\"web\"").skip(1) {
        if results.len() >= max_results {
            break;
        }
        let chunk: String = block.chars().take(6500).collect();

        let title = chunk
            .find("search-snippet-title")
            .and_then(|pos| {
                let s = &chunk[pos..];
                s.find('>').and_then(|gt| {
                    let body = &s[gt + 1..];
                    body.find("</div>")
                        .map(|end| html_to_readable_text(&body[..end], 240))
                })
            })
            .unwrap_or_default();

        let direct_href = chunk
            .find("href=\"http")
            .and_then(|pos| {
                let s = &chunk[pos + 6..];
                s.find('"').map(|end| decode_html_entities(&s[..end]))
            });

        let cite_url = chunk
            .find("<cite")
            .and_then(|pos| {
                let s = &chunk[pos..];
                s.find('>').and_then(|gt| {
                    let body = &s[gt + 1..];
                    body.find("</cite>")
                        .and_then(|end| reconstruct_brave_cite_url(&body[..end]))
                })
            });

        let url = direct_href.or(cite_url).unwrap_or_default();

        let snippet = chunk
            .find("class=\"content ")
            .and_then(|pos| {
                let s = &chunk[pos..];
                s.find('>').and_then(|gt| {
                    let body = &s[gt + 1..];
                    body.find("</div>")
                        .map(|end| html_to_readable_text(&body[..end], 360))
                })
            })
            .unwrap_or_default();

        if !title.is_empty() && !url.is_empty() {
            results.push(SearchHit {
                title,
                url,
                snippet,
                source: "Brave Search",
            });
        }
    }
    results
}

pub fn parse_exa_search_json(json: &Value, max_results: usize) -> Vec<SearchHit> {
    let Some(items) = json.get("results").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    let mut hits = Vec::new();
    for item in items.iter().take(max_results) {
        let url = item
            .get("url")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        if url.is_empty() {
            continue;
        }
        let title = item
            .get("title")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&url)
            .to_string();
        let snippet = item
            .get("highlights")
            .and_then(|v| v.as_array())
            .and_then(|arr| arr.first())
            .and_then(|v| v.as_str())
            .or_else(|| item.get("text").and_then(|v| v.as_str()))
            .unwrap_or("")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(420)
            .collect();
        hits.push(SearchHit {
            title,
            url,
            snippet,
            source: "Exa AI",
        });
    }
    hits
}

pub fn parse_github_repos_json(json: &Value, max_results: usize) -> Vec<SearchHit> {
    let Some(items) = json.get("items").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    let mut hits = Vec::new();
    for item in items.iter().take(max_results) {
        let name = item
            .get("full_name")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim();
        let url = item
            .get("html_url")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim();
        if name.is_empty() || url.is_empty() {
            continue;
        }
        let desc = item
            .get("description")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim();
        let lang = item
            .get("language")
            .and_then(|v| v.as_str())
            .unwrap_or("Unknown");
        let stars = item
            .get("stargazers_count")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        let snippet = if desc.is_empty() {
            format!("[GitHub · {} · ★ {}]", lang, stars)
        } else {
            format!("[GitHub · {} · ★ {}] {}", lang, stars, desc)
        };
        hits.push(SearchHit {
            title: name.to_string(),
            url: url.to_string(),
            snippet,
            source: "GitHub API",
        });
    }
    hits
}

pub fn parse_wikipedia_opensearch_json(json: &Value, max_results: usize) -> Vec<SearchHit> {
    let Some(arr) = json.as_array() else {
        return Vec::new();
    };
    if arr.len() < 4 {
        return Vec::new();
    }
    let Some(titles) = arr[1].as_array() else {
        return Vec::new();
    };
    let descs = arr[2].as_array();
    let Some(urls) = arr[3].as_array() else {
        return Vec::new();
    };

    let mut hits = Vec::new();
    for i in 0..titles.len().min(urls.len()).min(max_results) {
        let title = titles[i].as_str().unwrap_or("").trim();
        let url = urls[i].as_str().unwrap_or("").trim();
        let snippet = descs
            .and_then(|d| d.get(i))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        if !title.is_empty() && !url.is_empty() {
            hits.push(SearchHit {
                title: format!("{} (Wikipedia)", title),
                url: url.to_string(),
                snippet,
                source: "Wikipedia",
            });
        }
    }
    hits
}

fn url_decode_simple(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex_str) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(val) = u8::from_str_radix(hex_str, 16) {
                    out.push(val);
                    i += 3;
                    continue;
                }
            }
        } else if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

fn url_encode_query(input: &str) -> String {
    let mut out = String::new();
    for b in input.as_bytes() {
        match *b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*b as char);
            }
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

async fn search_exa(client: &Client, api_key: &str, query: &str, max_results: usize) -> Result<Vec<SearchHit>> {
    let resp = client
        .post("https://api.exa.ai/search")
        .header("x-api-key", api_key)
        .header("Content-Type", "application/json")
        .json(&json!({
            "query": query,
            "numResults": max_results,
            "contents": {
                "text": { "maxCharacters": 900 }
            }
        }))
        .send()
        .await
        .context("Gagal terhubung ke Exa AI API")?;

    let status = resp.status();
    let body: Value = resp.json().await.context("Gagal membaca JSON respons Exa AI")?;
    if !status.is_success() {
        let msg = body
            .get("error")
            .or_else(|| body.get("message"))
            .and_then(|v| v.as_str())
            .unwrap_or("Exa API error");
        anyhow::bail!("Exa AI HTTP {}: {}", status, msg);
    }

    Ok(parse_exa_search_json(&body, max_results))
}

async fn search_brave(client: &Client, query: &str, max_results: usize) -> Result<Vec<SearchHit>> {
    let url = format!("https://search.brave.com/search?q={}", url_encode_query(query));
    let resp = client
        .get(&url)
        .header("Accept", "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8")
        .header("Accept-Language", "en-US,en;q=0.9,id;q=0.8")
        .send()
        .await
        .context("Brave Search koneksi gagal")?;
    let status = resp.status();
    let html = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        anyhow::bail!("Brave HTTP {}", status);
    }
    Ok(parse_brave_html_results(&html, max_results))
}

async fn search_ddg(client: &Client, query: &str, max_results: usize) -> Result<Vec<SearchHit>> {
    let url = format!("https://html.duckduckgo.com/html/?q={}", url_encode_query(query));
    let resp = client.get(&url).send().await.context("DuckDuckGo tidak terjangkau / diblokir ISP")?;
    let status = resp.status();
    let html = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        anyhow::bail!("DuckDuckGo HTTP {}", status);
    }
    Ok(parse_ddg_html_results(&html, max_results)
        .into_iter()
        .map(|(title, url, snippet)| SearchHit {
            title,
            url,
            snippet,
            source: "DuckDuckGo",
        })
        .collect())
}

async fn search_github(client: &Client, query: &str, max_results: usize) -> Result<Vec<SearchHit>> {
    let url = format!(
        "https://api.github.com/search/repositories?q={}&per_page={}",
        url_encode_query(query),
        max_results.clamp(1, 5)
    );
    let resp = client
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .context("GitHub API koneksi gagal")?;
    let status = resp.status();
    let json_val: Value = resp.json().await.context("GitHub JSON error")?;
    if !status.is_success() {
        anyhow::bail!("GitHub HTTP {}", status);
    }
    Ok(parse_github_repos_json(&json_val, max_results))
}

async fn search_wikipedia(client: &Client, query: &str, max_results: usize) -> Result<Vec<SearchHit>> {
    let url = format!(
        "https://en.wikipedia.org/w/api.php?action=opensearch&search={}&limit={}&format=json",
        url_encode_query(query),
        max_results.clamp(1, 4)
    );
    let resp = client.get(&url).send().await.context("Wikipedia API koneksi gagal")?;
    let status = resp.status();
    let json_val: Value = resp.json().await.context("Wikipedia JSON error")?;
    if !status.is_success() {
        anyhow::bail!("Wikipedia HTTP {}", status);
    }
    Ok(parse_wikipedia_opensearch_json(&json_val, max_results))
}

fn push_unique_hits(dest: &mut Vec<SearchHit>, incoming: Vec<SearchHit>, seen_urls: &mut HashSet<String>, max_total: usize) {
    for hit in incoming {
        if dest.len() >= max_total {
            break;
        }
        let norm = hit.url.trim_end_matches('/').to_lowercase();
        if seen_urls.insert(norm) {
            dest.push(hit);
        }
    }
}

#[async_trait]
impl Tool for WebSearchTool {
    fn name(&self) -> &'static str {
        "web_search"
    }

    fn description(&self) -> &'static str {
        "Mencari informasi terbaru dari internet (Exa AI jika diset, atau multi-engine gratis Brave + GitHub + Wikipedia + DuckDuckGo) dan mengembalikan daftar judul, URL, serta ringkasan hasil."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "query": {
                    "type": "string",
                    "description": "Kata kunci pencarian internet (mis. 'rust reqwest 0.12 docs' atau 'croot.js')"
                },
                "max_results": {
                    "type": "integer",
                    "description": "Maksimum jumlah hasil (opsional, default: 6, maks: 12)"
                }
            },
            "required": ["query"]
        })
    }

    async fn execute(&self, args: &Value) -> Result<String> {
        let query = args
            .get("query")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| anyhow!("Argumen 'query' wajib diisi"))?;
        let max_results = args
            .get("max_results")
            .and_then(|v| v.as_u64())
            .unwrap_or(6)
            .clamp(1, 12) as usize;

        let client = build_http_client(14);
        let mut hits: Vec<SearchHit> = Vec::new();
        let mut seen_urls: HashSet<String> = HashSet::new();
        let mut engine_notes: Vec<String> = Vec::new();

        // 1. Prioritas utama jika `exa_api_key` tersedia
        if let Some(exa_key) = resolve_exa_api_key() {
            match search_exa(&client, &exa_key, query, max_results).await {
                Ok(exa_hits) if !exa_hits.is_empty() => {
                    push_unique_hits(&mut hits, exa_hits, &mut seen_urls, max_results);
                }
                Ok(_) => engine_notes.push("Exa AI: 0 hasil, beralih ke multi-engine gratis".to_string()),
                Err(e) => engine_notes.push(format!("Exa AI fallback ({})", e)),
            }
        }

        // 2. Multi-engine gratis tahan blokir ISP: Brave + GitHub + Wikipedia + DuckDuckGo
        if hits.len() < max_results {
            match search_brave(&client, query, max_results).await {
                Ok(b_hits) if !b_hits.is_empty() => {
                    push_unique_hits(&mut hits, b_hits, &mut seen_urls, max_results);
                }
                Ok(_) => engine_notes.push("Brave: tidak ada cuplikan web cocok".to_string()),
                Err(e) => engine_notes.push(format!("Brave: {}", e)),
            }
        }

        if hits.len() < max_results {
            match search_github(&client, query, 4).await {
                Ok(gh_hits) => push_unique_hits(&mut hits, gh_hits, &mut seen_urls, max_results),
                Err(e) => engine_notes.push(format!("GitHub: {}", e)),
            }
        }

        if hits.len() < max_results {
            match search_wikipedia(&client, query, 3).await {
                Ok(wiki_hits) => push_unique_hits(&mut hits, wiki_hits, &mut seen_urls, max_results),
                Err(e) => engine_notes.push(format!("Wikipedia: {}", e)),
            }
        }

        if hits.is_empty() {
            // Coba DuckDuckGo sebagai cadangan akhir (berjalan bila jaringan tidak memblokir DDG)
            let fast_client = build_http_client(6);
            match search_ddg(&fast_client, query, max_results).await {
                Ok(d_hits) => push_unique_hits(&mut hits, d_hits, &mut seen_urls, max_results),
                Err(e) => engine_notes.push(format!("DuckDuckGo: {}", e)),
            }
        }

        if hits.is_empty() {
            let note_str = if engine_notes.is_empty() {
                String::new()
            } else {
                format!("\nCatatan mesin: {}", engine_notes.join(" | "))
            };
            return Ok(format!(
                "Tidak ada hasil pencarian terstruktur untuk '{}'.{} Coba kata kunci lain, gunakan `web_fetch` pada URL spesifik, atau pasang `exa_api_key` lewat `/config set exa_api_key <KEY>`.",
                query, note_str
            ));
        }

        let mut out = format!("Hasil pencarian web untuk '{}':\n\n", query);
        for (i, hit) in hits.iter().enumerate() {
            out.push_str(&format!(
                "{}. **{}** [{}]\n   URL: {}\n",
                i + 1,
                hit.title,
                hit.source,
                hit.url
            ));
            if !hit.snippet.is_empty() {
                out.push_str(&format!("   Ringkasan: {}\n", hit.snippet));
            }
            out.push('\n');
        }
        if !engine_notes.is_empty() {
            out.push_str(&format!("Info fallback: {}\n", engine_notes.join(" | ")));
        }
        Ok(out)
    }
}

async fn fetch_via_exa_contents(client: &Client, api_key: &str, url: &str, max_chars: usize) -> Result<String> {
    let resp = client
        .post("https://api.exa.ai/contents")
        .header("x-api-key", api_key)
        .header("Content-Type", "application/json")
        .json(&json!({
            "urls": [url],
            "text": { "maxCharacters": max_chars }
        }))
        .send()
        .await?;
    if !resp.status().is_success() {
        anyhow::bail!("Exa contents HTTP {}", resp.status());
    }
    let val: Value = resp.json().await?;
    let text = val
        .get("results")
        .and_then(|v| v.as_array())
        .and_then(|arr| arr.first())
        .and_then(|item| item.get("text"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow!("Exa contents kosong"))?;
    Ok(truncate_with_note(text, max_chars))
}

async fn fetch_via_jina_reader(client: &Client, url: &str, max_chars: usize) -> Result<String> {
    let jina_url = format!("https://r.jina.ai/{}", url);
    let resp = client
        .get(&jina_url)
        .header("Accept", "text/markdown,text/plain,*/*")
        .send()
        .await
        .context("Gagal mengakses Jina Reader")?;
    let status = resp.status();
    let body = resp.text().await.unwrap_or_default();
    if !status.is_success() || body.trim().is_empty() {
        anyhow::bail!("Jina Reader HTTP {}", status);
    }
    Ok(truncate_with_note(body.trim(), max_chars))
}

#[async_trait]
impl Tool for WebFetchTool {
    fn name(&self) -> &'static str {
        "web_fetch"
    }

    fn description(&self) -> &'static str {
        "Mengambil dan mengekstrak isi halaman web (web examine) dari URL HTTP/HTTPS menjadi teks bersih (dengan fallback otomatis ke Exa Contents atau Jina Reader r.jina.ai untuk situs dinamis)."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "url": {
                    "type": "string",
                    "description": "URL lengkap yang dimulai dengan http:// atau https://"
                },
                "max_chars": {
                    "type": "integer",
                    "description": "Batas karakter output (opsional, default: 12000, maks: 50000)"
                },
                "start_char": {
                    "type": "integer",
                    "description": "Offset karakter awal untuk pagination halaman panjang (opsional, default: 0)"
                }
            },
            "required": ["url"]
        })
    }

    async fn execute(&self, args: &Value) -> Result<String> {
        let url = args
            .get("url")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| anyhow!("Argumen 'url' wajib diisi"))?;

        if !url.starts_with("http://") && !url.starts_with("https://") {
            anyhow::bail!("URL harus diawali http:// atau https://");
        }

        let max_chars = args
            .get("max_chars")
            .and_then(|v| v.as_u64())
            .unwrap_or(12_000)
            .clamp(500, 50_000) as usize;
        let start_char = args
            .get("start_char")
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as usize;
        let fetch_limit = start_char.saturating_add(max_chars).min(200_000);
        let slice_page = |full: &str| -> String {
            let total = full.chars().count();
            if start_char == 0 && total <= max_chars {
                return full.to_string();
            }
            let slice: String = full.chars().skip(start_char).take(max_chars).collect();
            let shown = slice.chars().count();
            if start_char + shown < total {
                format!(
                    "{}\n\n... [Menampilkan karakter {}-{} dari {} — lanjutkan dengan start_char={}]",
                    slice,
                    start_char,
                    start_char + shown,
                    total,
                    start_char + shown
                )
            } else {
                slice
            }
        };

        let client = build_http_client(18);
        let direct_attempt = client.get(url).send().await;

        if let Ok(resp) = direct_attempt {
            let status = resp.status();
            let content_type = resp
                .headers()
                .get("content-type")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("")
                .to_lowercase();
            let body = resp.text().await.unwrap_or_default();

            if status.is_success() {
                let raw_extracted = if content_type.contains("json")
                    || content_type.contains("text/plain")
                    || content_type.contains("markdown")
                {
                    truncate_with_note(&body, fetch_limit)
                } else {
                    html_to_readable_text(&body, fetch_limit)
                };
                let extracted = slice_page(&raw_extracted);

                let lower_ex = raw_extracted.to_lowercase();
                let looks_js_blocked = raw_extracted.trim().chars().count() < 160
                    && (lower_ex.contains("enable javascript") || lower_ex.is_empty());

                if !looks_js_blocked && !extracted.trim().is_empty() {
                    return Ok(format!(
                        "=== WEB EXAMINE: {} (HTTP {}) ===\n\n{}",
                        url, status, extracted
                    ));
                }
            }
        }

        // Fallback 1: Exa Contents API bila exa_api_key tersedia
        if let Some(exa_key) = resolve_exa_api_key() {
            if let Ok(exa_text) = fetch_via_exa_contents(&client, &exa_key, url, fetch_limit).await {
                return Ok(format!(
                    "=== WEB EXAMINE (Exa Contents): {} ===\n\n{}",
                    url,
                    slice_page(&exa_text)
                ));
            }
        }

        // Fallback 2: Jina Reader (r.jina.ai) gratis untuk halaman SPA/diblokir langsung
        if let Ok(jina_text) = fetch_via_jina_reader(&client, url, fetch_limit).await {
            return Ok(format!(
                "=== WEB EXAMINE (Jina Reader): {} ===\n\n{}",
                url,
                slice_page(&jina_text)
            ));
        }

        anyhow::bail!("Gagal memuat konten dari {} lewat HTTP langsung maupun fallback reader.", url)
    }
}
