use anyhow::{Context, Result};
use flate2::read::DeflateDecoder;
use std::fs;
use std::io::Read;
use std::path::Path;

use super::DocumentEngine;

impl DocumentEngine {
    fn read_le_u16(slice: &[u8], offset: usize) -> Option<u16> {
        let b = slice.get(offset..offset + 2)?;
        Some(u16::from_le_bytes([b[0], b[1]]))
    }

    fn read_le_u32(slice: &[u8], offset: usize) -> Option<u32> {
        let b = slice.get(offset..offset + 4)?;
        Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    /// Read `word/*.xml` entries using the ZIP Central Directory.
    pub(super) fn read_zip_xml_entries(bytes: &[u8]) -> Result<Vec<(String, Vec<u8>)>> {
        Self::read_zip_entries_filtered(
            bytes,
            |name| {
                name == "word/document.xml"
                    || (name.starts_with("word/header") && name.ends_with(".xml"))
                    || (name.starts_with("word/footer") && name.ends_with(".xml"))
                    || name == "word/footnotes.xml"
                    || name == "word/endnotes.xml"
            },
            64 * 1024 * 1024,
            64 * 1024 * 1024,
            128,
        )
    }

    /// Generic bounded ZIP Central Directory reader with anti zip-bomb caps.
    fn read_zip_entries_filtered<F>(
        bytes: &[u8],
        mut filter: F,
        max_entry_bytes: usize,
        max_total_bytes: usize,
        max_entries: usize,
    ) -> Result<Vec<(String, Vec<u8>)>>
    where
        F: FnMut(&str) -> bool,
    {
        const EOCD_SIG: [u8; 4] = [0x50, 0x4b, 0x05, 0x06];
        const CD_SIG: u32 = 0x0201_4b50;
        const LFH_SIG: u32 = 0x0403_4b50;

        if bytes.len() < 22 {
            anyhow::bail!("Berkas terlalu kecil untuk format arsip ZIP.");
        }

        let min_pos = bytes.len().saturating_sub(65_557);
        let mut eocd_pos = None;
        let mut i = bytes.len() - 22;
        loop {
            if bytes[i..i + 4] == EOCD_SIG {
                let comment_len = Self::read_le_u16(bytes, i + 20).unwrap_or(0) as usize;
                if i + 22 + comment_len == bytes.len() {
                    eocd_pos = Some(i);
                    break;
                }
            }
            if i == min_pos {
                break;
            }
            i -= 1;
        }

        let eocd = eocd_pos.ok_or_else(|| anyhow::anyhow!("Signature ZIP EOCD tidak ditemukan (bukan berkas ZIP valid)."))?;
        let cd_size = Self::read_le_u32(bytes, eocd + 12).unwrap_or(0) as usize;
        let cd_offset = Self::read_le_u32(bytes, eocd + 16).unwrap_or(0) as usize;
        let cd_end = cd_offset.saturating_add(cd_size);
        if cd_offset >= bytes.len() || cd_end > bytes.len() {
            anyhow::bail!("Offset Central Directory ZIP tidak valid.");
        }

        let mut results = Vec::new();
        let mut total_extracted: usize = 0;
        let mut cursor = cd_offset;
        while cursor + 46 <= cd_end {
            if Self::read_le_u32(bytes, cursor) != Some(CD_SIG) {
                break;
            }
            let method = Self::read_le_u16(bytes, cursor + 10).unwrap_or(0);
            let comp_size = Self::read_le_u32(bytes, cursor + 20).unwrap_or(0) as usize;
            let uncomp_size = Self::read_le_u32(bytes, cursor + 24).unwrap_or(0) as usize;
            let name_len = Self::read_le_u16(bytes, cursor + 28).unwrap_or(0) as usize;
            let extra_len = Self::read_le_u16(bytes, cursor + 30).unwrap_or(0) as usize;
            let comment_len = Self::read_le_u16(bytes, cursor + 32).unwrap_or(0) as usize;
            let local_offset = Self::read_le_u32(bytes, cursor + 42).unwrap_or(0) as usize;

            let name_start = cursor + 46;
            let next_entry = name_start + name_len + extra_len + comment_len;
            if next_entry > bytes.len() {
                break;
            }
            let name = String::from_utf8_lossy(&bytes[name_start..name_start + name_len]).to_string();
            cursor = next_entry;

            if results.len() >= max_entries {
                break;
            }
            if !filter(&name) || local_offset + 30 > bytes.len() {
                continue;
            }
            if Self::read_le_u32(bytes, local_offset) != Some(LFH_SIG) {
                continue;
            }
            let lfh_name_len = Self::read_le_u16(bytes, local_offset + 26).unwrap_or(0) as usize;
            let lfh_extra_len = Self::read_le_u16(bytes, local_offset + 28).unwrap_or(0) as usize;
            let data_start = local_offset + 30 + lfh_name_len + lfh_extra_len;
            let data_end = data_start.saturating_add(comp_size);
            if data_end > bytes.len() {
                continue;
            }

            let compressed = &bytes[data_start..data_end];
            if uncomp_size > max_entry_bytes || total_extracted.saturating_add(uncomp_size) > max_total_bytes {
                continue;
            }
            let out_bytes = match method {
                0 => {
                    if compressed.len() > max_entry_bytes {
                        continue;
                    }
                    compressed.to_vec()
                }
                8 => {
                    let mut decoder = DeflateDecoder::new(compressed).take((max_entry_bytes + 1) as u64);
                    let mut buf = Vec::with_capacity(uncomp_size.min(256 * 1024));
                    if decoder.read_to_end(&mut buf).is_err() || buf.len() > max_entry_bytes {
                        continue;
                    }
                    buf
                }
                _ => continue,
            };

            if total_extracted.saturating_add(out_bytes.len()) > max_total_bytes {
                break;
            }
            total_extracted += out_bytes.len();
            results.push((name, out_bytes));
        }

        results.sort_by(|a, b| a.0.cmp(&b.0));
        Ok(results)
    }

    fn numeric_suffix_key(path: &str) -> (usize, String) {
        let digits: String = path
            .rsplit('/')
            .next()
            .unwrap_or(path)
            .chars()
            .filter(|c| c.is_ascii_digit())
            .collect();
        let num = digits.parse::<usize>().unwrap_or(usize::MAX);
        (num, path.to_string())
    }

    fn strip_xml_or_html_tags(raw: &str) -> String {
        let mut s = raw.to_string();
        for tag in ["script", "style"] {
            loop {
                let low = s.to_ascii_lowercase();
                let open = format!("<{}", tag);
                let close = format!("</{}>", tag);
                let Some(start) = low.find(&open) else { break };
                if let Some(end_rel) = low[start..].find(&close) {
                    s.replace_range(start..start + end_rel + close.len(), " ");
                } else {
                    s.truncate(start);
                    break;
                }
            }
        }
        let mut out = String::with_capacity(s.len());
        let mut in_tag = false;
        let mut tag_buf = String::new();
        for ch in s.chars() {
            if ch == '<' {
                in_tag = true;
                tag_buf.clear();
            } else if ch == '>' && in_tag {
                in_tag = false;
                let tl = tag_buf.trim().to_ascii_lowercase();
                if tl.starts_with("/p")
                    || tl.starts_with("/div")
                    || tl.starts_with("/li")
                    || tl.starts_with("/tr")
                    || tl.starts_with("/h")
                    || tl.starts_with("br")
                {
                    out.push('\n');
                } else {
                    out.push(' ');
                }
            } else if !in_tag {
                out.push(ch);
            } else {
                tag_buf.push(ch);
            }
        }
        Self::decode_xml_entities(&out)
    }

    fn extract_xml_attr(tag: &str, attr_name: &str) -> Option<String> {
        let lower_tag = tag.to_ascii_lowercase();
        let needle_eq = format!("{}=", attr_name.to_ascii_lowercase());
        let mut search_from = 0usize;
        while let Some(rel) = lower_tag[search_from..].find(&needle_eq) {
            let abs = search_from + rel;
            let boundary_ok = abs == 0
                || tag.as_bytes()[abs - 1].is_ascii_whitespace()
                || tag.as_bytes()[abs - 1] == b'<';
            search_from = abs + needle_eq.len();
            if !boundary_ok {
                continue;
            }
            let after = tag[search_from..].trim_start();
            let quote = after.as_bytes().first().copied()?;
            if quote != b'"' && quote != b'\'' {
                continue;
            }
            let rest = &after[1..];
            let end = rest.find(quote as char)?;
            return Some(Self::decode_xml_entities(&rest[..end]));
        }
        None
    }

    fn resolve_zip_relative_path(base_dir: &str, href: &str) -> String {
        let no_frag = href.split('#').next().unwrap_or(href).trim();
        let decoded = no_frag.replace("%20", " ").replace('\\', "/");
        let combined = if decoded.starts_with('/') || base_dir.is_empty() {
            decoded.trim_start_matches('/').to_string()
        } else {
            format!("{}/{}", base_dir.trim_end_matches('/'), decoded)
        };
        let mut parts: Vec<&str> = Vec::new();
        for seg in combined.split('/') {
            match seg {
                "" | "." => {}
                ".." => {
                    parts.pop();
                }
                other => parts.push(other),
            }
        }
        parts.join("/")
    }

    fn extract_drawingml_a_t(xml: &str, strip_slide_num_fields: bool) -> Vec<String> {
        let mut cleaned = xml.to_string();
        if strip_slide_num_fields {
            loop {
                let low = cleaned.to_ascii_lowercase();
                let Some(start) = low.find("<p:fld") else { break };
                if let Some(end_rel) = low[start..].find("</p:fld>") {
                    cleaned.replace_range(start..start + end_rel + 8, " ");
                } else {
                    break;
                }
            }
        }
        let mut texts = Vec::new();
        let mut rest = cleaned.as_str();
        while let Some(pos) = rest.find("<a:t") {
            let after_tag = rest.as_bytes().get(pos + 4).copied();
            if !matches!(after_tag, Some(b' ') | Some(b'>') | Some(b'\t') | Some(b'\n') | Some(b'\r')) {
                rest = &rest[pos + 4..];
                continue;
            }
            let after = &rest[pos + 4..];
            let Some(gt) = after.find('>') else { break };
            let content_start = &after[gt + 1..];
            let Some(end) = content_start.find("</a:t>") else { break };
            let piece = Self::decode_xml_entities(&content_start[..end]);
            if !piece.trim().is_empty() {
                texts.push(piece.trim().to_string());
            }
            rest = &content_start[end + 6..];
        }
        texts
    }

    fn xlsx_col_ref_to_index(col_ref: &str) -> Option<usize> {
        let mut idx: usize = 0;
        let mut seen = false;
        for ch in col_ref.chars() {
            let up = ch.to_ascii_uppercase();
            if up.is_ascii_uppercase() {
                idx = idx.checked_mul(26)?.checked_add((up as u8 - b'A' + 1) as usize)?;
                seen = true;
            } else {
                break;
            }
        }
        if seen && idx > 0 { Some(idx - 1) } else { None }
    }

    /// Extract slide text and speaker notes (`ppt/notesSlides/notesSlide*.xml`) from a `.pptx` OOXML archive.
    pub fn extract_pptx_text(bytes: &[u8]) -> Result<String> {
        let entries = Self::read_zip_entries_filtered(
            bytes,
            |name| {
                (name.starts_with("ppt/slides/slide") && name.ends_with(".xml"))
                    || (name.starts_with("ppt/notesSlides/notesSlide") && name.ends_with(".xml"))
                    || (name.starts_with("ppt/slides/_rels/slide") && name.ends_with(".xml.rels"))
            },
            16 * 1024 * 1024,
            40 * 1024 * 1024,
            600,
        )?;
        let mut slide_entries: Vec<(String, Vec<u8>)> = Vec::new();
        let mut notes_by_path: std::collections::HashMap<String, String> = std::collections::HashMap::new();
        let mut slide_to_note_path: std::collections::HashMap<String, String> = std::collections::HashMap::new();

        for (name, data) in entries {
            if name.starts_with("ppt/slides/slide") && name.ends_with(".xml") {
                slide_entries.push((name, data));
            } else if name.starts_with("ppt/notesSlides/notesSlide") && name.ends_with(".xml") {
                let xml = String::from_utf8_lossy(&data);
                let notes = Self::extract_drawingml_a_t(&xml, true);
                if !notes.is_empty() {
                    notes_by_path.insert(name.to_ascii_lowercase(), notes.join(" "));
                }
            } else if name.starts_with("ppt/slides/_rels/slide") && name.ends_with(".xml.rels") {
                let rels_xml = String::from_utf8_lossy(&data);
                let slide_file = name
                    .trim_start_matches("ppt/slides/_rels/")
                    .trim_end_matches(".rels");
                let slide_path = format!("ppt/slides/{}", slide_file).to_ascii_lowercase();
                let mut rest = rels_xml.as_ref();
                while let Some(pos) = rest.find("<Relationship") {
                    let after = &rest[pos..];
                    let Some(gt) = after.find('>') else { break };
                    let tag = &after[..=gt];
                    if let Some(target) = Self::extract_xml_attr(tag, "Target") {
                        if target.to_ascii_lowercase().contains("notesslides/") {
                            let resolved = Self::resolve_zip_relative_path("ppt/slides", &target);
                            slide_to_note_path.insert(slide_path.clone(), resolved.to_ascii_lowercase());
                            break;
                        }
                    }
                    rest = &after[gt + 1..];
                }
            }
        }

        slide_entries.sort_by_key(|(name, _)| Self::numeric_suffix_key(name));
        let mut slides = Vec::new();
        for (idx, (name, xml_bytes)) in slide_entries.into_iter().enumerate() {
            let xml = String::from_utf8_lossy(&xml_bytes);
            let texts = Self::extract_drawingml_a_t(&xml, false);
            let slide_key = name.to_ascii_lowercase();
            let note_text = slide_to_note_path
                .get(&slide_key)
                .and_then(|p| notes_by_path.get(p))
                .or_else(|| {
                    let num = Self::numeric_suffix_key(&name).0;
                    if num != usize::MAX {
                        notes_by_path.get(&format!("ppt/notesslides/notesslide{}.xml", num))
                    } else {
                        None
                    }
                });

            let mut block = String::new();
            if !texts.is_empty() {
                block.push_str(&texts.join(" "));
            }
            if let Some(notes) = note_text {
                if !block.is_empty() {
                    block.push('\n');
                }
                block.push_str(&format!("[Catatan Pembicara]: {}", notes));
            }
            if !block.is_empty() {
                slides.push(format!("[Slide {}]\n{}", idx + 1, block));
            }
        }
        if slides.is_empty() {
            anyhow::bail!("Berkas PPTX tidak berisi teks slide yang dapat diekstrak.");
        }
        Ok(Self::normalize_extracted_text(&slides.join("\n\n")))
    }

    /// Extract sheet rows from a `.xlsx` OOXML archive (`xl/sharedStrings.xml` + `xl/worksheets/sheet*.xml`).
    pub fn extract_xlsx_text(bytes: &[u8]) -> Result<String> {
        let entries = Self::read_zip_entries_filtered(
            bytes,
            |name| {
                name == "xl/sharedStrings.xml"
                    || (name.starts_with("xl/worksheets/sheet") && name.ends_with(".xml"))
            },
            16 * 1024 * 1024,
            32 * 1024 * 1024,
            64,
        )?;

        let mut shared_strings: Vec<String> = Vec::new();
        let mut sheet_entries: Vec<(String, Vec<u8>)> = Vec::new();
        for (name, data) in entries {
            if name == "xl/sharedStrings.xml" {
                let xml = String::from_utf8_lossy(&data);
                let mut rest = xml.as_ref();
                while let Some(si_start) = rest.find("<si") {
                    let after_si = &rest[si_start..];
                    let Some(si_end) = after_si.find("</si>") else { break };
                    let si_block = &after_si[..si_end];
                    let mut acc = String::new();
                    let mut r2 = si_block;
                    while let Some(t_pos) = r2.find("<t") {
                        let a2 = &r2[t_pos + 2..];
                        let Some(gt) = a2.find('>') else { break };
                        let cs = &a2[gt + 1..];
                        let Some(te) = cs.find("</t>") else { break };
                        acc.push_str(&Self::decode_xml_entities(&cs[..te]));
                        r2 = &cs[te + 4..];
                    }
                    shared_strings.push(acc);
                    rest = &after_si[si_end + 5..];
                }
            } else {
                sheet_entries.push((name, data));
            }
        }
        sheet_entries.sort_by_key(|(name, _)| Self::numeric_suffix_key(name));

        let mut sheets_out = Vec::new();
        const MAX_ROWS_PER_SHEET: usize = 500;
        for (idx, (_name, data)) in sheet_entries.into_iter().enumerate() {
            let xml = String::from_utf8_lossy(&data);
            let mut rows = Vec::new();
            let mut rest = xml.as_ref();
            while let Some(row_pos) = rest.find("<row") {
                if rows.len() >= MAX_ROWS_PER_SHEET {
                    rows.push("... [baris tambahan dipotong demi batas konteks]".to_string());
                    break;
                }
                let after_row = &rest[row_pos..];
                let Some(row_end) = after_row.find("</row>") else { break };
                let row_block = &after_row[..row_end];
                let mut cells: Vec<String> = Vec::new();
                let mut c_rest = row_block;
                while let Some(c_pos) = c_rest.find("<c") {
                    let after_c_tag = c_rest.as_bytes().get(c_pos + 2).copied();
                    if !matches!(after_c_tag, Some(b' ') | Some(b'>')) {
                        c_rest = &c_rest[c_pos + 2..];
                        continue;
                    }
                    let a_c = &c_rest[c_pos..];
                    let Some(c_end) = a_c.find("</c>") else { break };
                    let c_block = &a_c[..c_end];
                    let open_tag = c_block.split('>').next().unwrap_or("");
                    let is_shared = open_tag.contains("t=\"s\"") || open_tag.contains("t='s'");
                    let val = if let Some(v_start) = c_block.find("<v>") {
                        let vs = &c_block[v_start + 3..];
                        if let Some(v_end) = vs.find("</v>") {
                            let raw_v = vs[..v_end].trim();
                            if is_shared {
                                raw_v
                                    .parse::<usize>()
                                    .ok()
                                    .and_then(|i| shared_strings.get(i))
                                    .cloned()
                                    .unwrap_or_default()
                            } else {
                                Self::decode_xml_entities(raw_v)
                            }
                        } else {
                            String::new()
                        }
                    } else {
                        let mut acc = String::new();
                        let mut tr = c_block;
                        while let Some(t_start) = tr.find("<t") {
                            let after_t_ch = tr.as_bytes().get(t_start + 2).copied();
                            if !matches!(after_t_ch, Some(b' ') | Some(b'>')) {
                                tr = &tr[t_start + 2..];
                                continue;
                            }
                            let ts = &tr[t_start + 2..];
                            let Some(gt) = ts.find('>') else { break };
                            let cs = &ts[gt + 1..];
                            let Some(te) = cs.find("</t>") else { break };
                            acc.push_str(&Self::decode_xml_entities(&cs[..te]));
                            tr = &cs[te + 4..];
                        }
                        acc
                    };
                    let trimmed_val = val.trim().to_string();
                    if let Some(col_idx) = Self::extract_xml_attr(open_tag, "r")
                        .and_then(|r| Self::xlsx_col_ref_to_index(&r))
                        .filter(|&i| i < 256)
                    {
                        if cells.len() <= col_idx {
                            cells.resize(col_idx + 1, String::new());
                        }
                        cells[col_idx] = trimmed_val;
                    } else if !trimmed_val.is_empty() {
                        cells.push(trimmed_val);
                    }
                    c_rest = &a_c[c_end + 4..];
                }
                while cells.last().map(|s| s.is_empty()).unwrap_or(false) {
                    cells.pop();
                }
                if cells.iter().any(|c| !c.is_empty()) {
                    rows.push(cells.join("\t"));
                }
                rest = &after_row[row_end + 6..];
            }
            if !rows.is_empty() {
                sheets_out.push(format!("[Sheet {}]\n{}", idx + 1, rows.join("\n")));
            }
        }
        if sheets_out.is_empty() {
            anyhow::bail!("Berkas XLSX tidak berisi data sel yang dapat diekstrak.");
        }
        Ok(Self::normalize_extracted_text(&sheets_out.join("\n\n")))
    }

    fn parse_epub_spine_order(entries: &[(String, Vec<u8>)]) -> Vec<String> {
        let mut opf_path: Option<String> = None;
        for (name, data) in entries {
            if name.eq_ignore_ascii_case("META-INF/container.xml") {
                let xml = String::from_utf8_lossy(data);
                let mut rest = xml.as_ref();
                while let Some(pos) = rest.to_ascii_lowercase().find("<rootfile") {
                    let after = &rest[pos..];
                    let Some(gt) = after.find('>') else { break };
                    if let Some(fp) = Self::extract_xml_attr(&after[..=gt], "full-path") {
                        opf_path = Some(Self::resolve_zip_relative_path("", &fp));
                        break;
                    }
                    rest = &after[gt + 1..];
                }
                break;
            }
        }
        let opf_entry = opf_path
            .as_deref()
            .and_then(|p| entries.iter().find(|(n, _)| n.eq_ignore_ascii_case(p)))
            .or_else(|| entries.iter().find(|(n, _)| n.to_ascii_lowercase().ends_with(".opf")));

        let Some((resolved_opf_path, opf_bytes)) = opf_entry else {
            return Vec::new();
        };
        let opf_dir = resolved_opf_path
            .rsplit_once('/')
            .map(|(d, _)| d)
            .unwrap_or("");
        let opf_xml = String::from_utf8_lossy(opf_bytes);

        let mut manifest: std::collections::HashMap<String, String> = std::collections::HashMap::new();
        let mut rest = opf_xml.as_ref();
        while let Some(pos) = rest.to_ascii_lowercase().find("<item") {
            let after_ch = rest.as_bytes().get(pos + 5).copied();
            if !matches!(after_ch, Some(b' ') | Some(b'\t') | Some(b'\n') | Some(b'\r')) {
                rest = &rest[pos + 5..];
                continue;
            }
            let after = &rest[pos..];
            let Some(gt) = after.find('>') else { break };
            let tag = &after[..=gt];
            if let (Some(id), Some(href)) = (
                Self::extract_xml_attr(tag, "id"),
                Self::extract_xml_attr(tag, "href"),
            ) {
                let full_path = Self::resolve_zip_relative_path(opf_dir, &href);
                manifest.insert(id, full_path.to_ascii_lowercase());
            }
            rest = &after[gt + 1..];
        }

        let mut spine_paths = Vec::new();
        let mut s_rest = opf_xml.as_ref();
        while let Some(pos) = s_rest.to_ascii_lowercase().find("<itemref") {
            let after = &s_rest[pos..];
            let Some(gt) = after.find('>') else { break };
            let tag = &after[..=gt];
            if let Some(idref) = Self::extract_xml_attr(tag, "idref") {
                if let Some(path) = manifest.get(&idref) {
                    spine_paths.push(path.clone());
                }
            }
            s_rest = &after[gt + 1..];
        }
        spine_paths
    }

    /// Extract chapter text from a `.epub` archive following OPF `<spine>` reading order when present.
    pub fn extract_epub_text(bytes: &[u8]) -> Result<String> {
        let entries = Self::read_zip_entries_filtered(
            bytes,
            |name| {
                let low = name.to_ascii_lowercase();
                low == "meta-inf/container.xml"
                    || low.ends_with(".opf")
                    || ((low.ends_with(".xhtml") || low.ends_with(".html") || low.ends_with(".htm"))
                        && !low.contains("toc.")
                        && !low.contains("nav."))
            },
            8 * 1024 * 1024,
            24 * 1024 * 1024,
            160,
        )?;

        let spine_order = Self::parse_epub_spine_order(&entries);
        let mut html_by_key: std::collections::HashMap<String, Vec<u8>> = std::collections::HashMap::new();
        let mut fallback_keys: Vec<String> = Vec::new();
        for (name, data) in entries {
            let low = name.to_ascii_lowercase();
            if low.ends_with(".xhtml") || low.ends_with(".html") || low.ends_with(".htm") {
                let norm = Self::resolve_zip_relative_path("", &name).to_ascii_lowercase();
                fallback_keys.push(norm.clone());
                html_by_key.insert(norm, data);
            }
        }

        let mut ordered_keys: Vec<String> = Vec::new();
        let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
        for sp in spine_order {
            if html_by_key.contains_key(&sp) && seen.insert(sp.clone()) {
                ordered_keys.push(sp);
            }
        }
        fallback_keys.sort_by_key(|k| Self::numeric_suffix_key(k));
        for fk in fallback_keys {
            if seen.insert(fk.clone()) {
                ordered_keys.push(fk);
            }
        }

        let mut chapters = Vec::new();
        for key in ordered_keys {
            if let Some(data) = html_by_key.get(&key) {
                let html = String::from_utf8_lossy(data);
                let cleaned = Self::normalize_extracted_text(&Self::strip_xml_or_html_tags(&html));
                if !cleaned.is_empty() {
                    chapters.push(format!("[Bab {}]\n{}", chapters.len() + 1, cleaned));
                }
            }
        }
        if chapters.is_empty() {
            anyhow::bail!("Berkas EPUB tidak berisi bab XHTML/HTML yang dapat diekstrak.");
        }
        Ok(Self::normalize_extracted_text(&chapters.join("\n\n")))
    }

    /// Extract readable text from legacy binary `.doc` / `.xls` files using local OS tools when available,
    /// falling back to a bounded printable UTF-16LE / ASCII text extractor.
    pub fn extract_legacy_office_text(path: &Path, file_type: &str) -> Result<String> {
        let ext = file_type.to_ascii_lowercase();
        if ext == "doc" {
            #[cfg(target_os = "macos")]
            {
                if let Ok(out) = std::process::Command::new("textutil")
                    .args(["-convert", "txt", "-stdout"])
                    .arg(path)
                    .output()
                {
                    if out.status.success() {
                        let s = Self::normalize_extracted_text(&String::from_utf8_lossy(&out.stdout));
                        if !s.is_empty() {
                            return Ok(s);
                        }
                    }
                }
            }
            if let Ok(out) = std::process::Command::new("antiword").arg(path).output() {
                if out.status.success() {
                    let s = Self::normalize_extracted_text(&String::from_utf8_lossy(&out.stdout));
                    if !s.is_empty() {
                        return Ok(s);
                    }
                }
            }
        }

        let bytes = fs::read(path)
            .with_context(|| format!("Gagal membaca file legacy .{} {:?}", ext, path))?;
        let capped = &bytes[..bytes.len().min(6 * 1024 * 1024)];
        let extracted = Self::extract_printable_strings_from_binary(capped);
        if extracted.is_empty() {
            anyhow::bail!(
                "Tidak dapat mengekstrak teks dari file legacy .{}. Konversikan ke .docx/.xlsx/.pdf untuk hasil optimal.",
                ext
            );
        }
        Ok(format!(
            "[Ekstraksi fallback biner legacy .{} — disarankan konversi ke .docx/.xlsx untuk struktur penuh]\n\n{}",
            ext, extracted
        ))
    }

    fn extract_printable_strings_from_binary(bytes: &[u8]) -> String {
        let mut chunks = Vec::new();
        // 1. Scan ASCII printable runs >= 6 chars
        let mut cur = String::new();
        for &b in bytes {
            if (0x20..=0x7E).contains(&b) || b == b'\n' || b == b'\t' {
                cur.push(b as char);
            } else {
                if cur.trim().len() >= 6 && cur.chars().any(|c| c.is_alphabetic()) {
                    chunks.push(cur.trim().to_string());
                }
                cur.clear();
            }
            if chunks.len() >= 800 {
                break;
            }
        }
        if cur.trim().len() >= 6 && cur.chars().any(|c| c.is_alphabetic()) {
            chunks.push(cur.trim().to_string());
        }
        Self::normalize_extracted_text(&chunks.join("\n"))
    }

    /// Strict archive entry safety filter shared by safe ZIP and RAR extractors.
    pub fn is_safe_archive_entry_path(raw_name: &str) -> Result<bool, &'static str> {
        let norm = raw_name.replace('\\', "/");
        if norm.ends_with('/') || norm.trim().is_empty() {
            return Ok(false);
        }
        if norm.starts_with('/') || norm.contains("..") || norm.contains(':') {
            return Err("path traversal diblokir");
        }
        let low = norm.to_ascii_lowercase();
        let file_name = low.rsplit('/').next().unwrap_or(&low);
        // Block actual sensitive secrets, VCS internals, and heavy build/dependency directories
        // without falsely hiding normal code files like `CredentialValidator.kt` or `SecretService.ts`.
        let is_code_file = matches!(
            file_name.rsplit('.').next().unwrap_or(""),
            "rs" | "ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs" | "py" | "kt" | "java" | "go" | "c" | "cpp" | "h" | "hpp" | "cs" | "rb" | "php" | "swift" | "dart" | "vue" | "svelte"
        );
        let is_secret_name = file_name == ".env"
            || file_name.starts_with(".env.")
            || file_name == "credentials.json"
            || file_name == "secrets.json"
            || file_name == "secrets.yaml"
            || file_name == "secrets.yml"
            || file_name.contains("id_rsa")
            || file_name.contains("id_ed25519")
            || (!is_code_file && (file_name.contains("credential") || file_name.contains("secret")))
            || file_name.ends_with(".pem")
            || file_name.ends_with(".key")
            || file_name.ends_with(".p12")
            || file_name.ends_with(".pfx");
        if low.starts_with(".git/")
            || low.contains("/.git/")
            || low.contains("node_modules/")
            || low.contains("/target/")
            || low.starts_with("target/")
            || is_secret_name
            || file_name.ends_with(".zip")
            || file_name.ends_with(".rar")
            || file_name.ends_with(".7z")
        {
            return Err("berkas sensitif/arsip bersarang dilewati");
        }

        let ext = file_name.rsplit('.').next().unwrap_or("");
        let is_known_text_name = matches!(
            file_name,
            "dockerfile" | "makefile" | "readme" | "license" | "procfile" | "gemfile" | "rakefile" | "cargo.lock"
        );
        let allowed = is_known_text_name
            || matches!(
                ext,
                "txt"
                    | "md"
                    | "markdown"
                    | "csv"
                    | "tsv"
                    | "json"
                    | "toml"
                    | "yaml"
                    | "yml"
                    | "xml"
                    | "rs"
                    | "js"
                    | "mjs"
                    | "cjs"
                    | "jsx"
                    | "ts"
                    | "tsx"
                    | "vue"
                    | "svelte"
                    | "astro"
                    | "py"
                    | "kt"
                    | "kts"
                    | "java"
                    | "go"
                    | "rb"
                    | "php"
                    | "cs"
                    | "swift"
                    | "dart"
                    | "c"
                    | "cpp"
                    | "h"
                    | "hpp"
                    | "html"
                    | "css"
                    | "scss"
                    | "sql"
                    | "sh"
                    | "bash"
                    | "tex"
                    | "docx"
                    | "pptx"
                    | "xlsx"
                    | "epub"
            );
        Ok(allowed)
    }

    /// Safely inspect & extract readable text/docs from a `.zip` archive with strict caps:
    /// no path traversal, sensitive files blocked, max 50 files, 256 KiB/file, 2 MiB total, depth=1.
    /// Always reports a manifest of skipped/blocked/capped entries so deep research knows what was omitted.
    pub fn extract_zip_archive_safe(bytes: &[u8]) -> Result<String> {
        const MAX_FILES: usize = 50;
        const MAX_ENTRY_BYTES: usize = 256 * 1024;
        const MAX_TOTAL_BYTES: usize = 2 * 1024 * 1024;

        let mut blocked_count: usize = 0;
        let mut skipped_binary: usize = 0;
        let mut matched_names: Vec<String> = Vec::new();
        let mut blocked_names: Vec<String> = Vec::new();
        let entries = Self::read_zip_entries_filtered(
            bytes,
            |name| match Self::is_safe_archive_entry_path(name) {
                Ok(true) => {
                    matched_names.push(name.to_string());
                    true
                }
                Ok(false) => {
                    if !name.ends_with('/') {
                        skipped_binary += 1;
                    }
                    false
                }
                Err(_) => {
                    blocked_count += 1;
                    if blocked_names.len() < 12 {
                        blocked_names.push(name.to_string());
                    }
                    false
                }
            },
            MAX_ENTRY_BYTES,
            MAX_TOTAL_BYTES,
            MAX_FILES,
        )?;

        let read_names: std::collections::HashSet<String> =
            entries.iter().map(|(n, _)| n.clone()).collect();
        let omitted_matches: Vec<String> = matched_names
            .into_iter()
            .filter(|n| !read_names.contains(n))
            .collect();

        let mut sections = Vec::new();
        for (name, data) in entries {
            let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
            let text_res = match ext.as_str() {
                "docx" => Self::extract_docx_text(&data),
                "pptx" => Self::extract_pptx_text(&data),
                "xlsx" => Self::extract_xlsx_text(&data),
                "epub" => Self::extract_epub_text(&data),
                _ => Ok(Self::normalize_extracted_text(&String::from_utf8_lossy(&data))),
            };
            if let Ok(t) = text_res {
                if !t.trim().is_empty() {
                    sections.push(format!("=== [ZIP: {}] ===\n{}", name, t.trim()));
                }
            }
        }

        if sections.is_empty() {
            anyhow::bail!(
                "Arsip ZIP tidak berisi berkas teks/dokumen aman yang dapat dibaca (diblokir: {}, dilewati: {}).",
                blocked_count,
                skipped_binary
            );
        }

        let mut summary = format!(
            "[Ringkasan Arsip ZIP Aman: {} berkas dibaca | {} berkas sensitif/berbahaya diblokir | {} berkas biner dilewati | batas maks {} berkas & 2 MB]",
            sections.len(),
            blocked_count,
            skipped_binary,
            MAX_FILES
        );
        if !blocked_names.is_empty() {
            summary.push_str(&format!("\n[Diblokir: {}]", blocked_names.join(", ")));
        }
        if !omitted_matches.is_empty() {
            let sample: Vec<&str> = omitted_matches.iter().take(25).map(String::as_str).collect();
            let extra = omitted_matches.len().saturating_sub(sample.len());
            let tail = if extra > 0 {
                format!(" (+{} lagi)", extra)
            } else {
                String::new()
            };
            summary.push_str(&format!(
                "\n[Tidak terbaca karena batas ukuran/jumlah ({} berkas): {}{}]",
                omitted_matches.len(),
                sample.join(", "),
                tail
            ));
        }
        Ok(format!("{}\n\n{}", summary, sections.join("\n\n")))
    }

    /// Safely inspect & extract readable entries from a `.rar` archive using local `bsdtar`/`unrar`/`7z`
    /// via stdout pipe only (never writes to disk), enforcing the same strict allowlist & caps.
    pub fn extract_rar_archive_safe(path: &Path) -> Result<String> {
        const MAX_FILES: usize = 20;
        const MAX_TOTAL_CHARS: usize = 240_000;

        // Try `bsdtar` (macOS/BSD built-in), then `unrar`, then `7z`
        let list_cmd = if let Ok(out) = std::process::Command::new("bsdtar").arg("-tf").arg(path).output() {
            if out.status.success() {
                Some(("bsdtar", String::from_utf8_lossy(&out.stdout).to_string()))
            } else {
                None
            }
        } else {
            None
        }
        .or_else(|| {
            std::process::Command::new("unrar")
                .args(["lb"])
                .arg(path)
                .output()
                .ok()
                .filter(|o| o.status.success())
                .map(|o| ("unrar", String::from_utf8_lossy(&o.stdout).to_string()))
        });

        let Some((tool, listing)) = list_cmd else {
            anyhow::bail!(
                "Format .rar memerlukan utilitas lokal `bsdtar` atau `unrar` di PATH sistem Anda."
            );
        };

        let mut blocked = 0usize;
        let mut skipped = 0usize;
        let mut allowed_entries = Vec::new();
        for line in listing.lines() {
            let name = line.trim();
            if name.is_empty() {
                continue;
            }
            match Self::is_safe_archive_entry_path(name) {
                Ok(true) if allowed_entries.len() < MAX_FILES => allowed_entries.push(name.to_string()),
                Ok(_) => skipped += 1,
                Err(_) => blocked += 1,
            }
        }

        let mut sections = Vec::new();
        let mut total_chars = 0usize;
        for entry in allowed_entries {
            let out = if tool == "bsdtar" {
                std::process::Command::new("bsdtar")
                    .args(["-xOf"])
                    .arg(path)
                    .arg(&entry)
                    .output()
            } else {
                std::process::Command::new("unrar")
                    .args(["p", "-inul"])
                    .arg(path)
                    .arg(&entry)
                    .output()
            };
            if let Ok(o) = out {
                if o.status.success() && o.stdout.len() <= 256 * 1024 {
                    let t = Self::normalize_extracted_text(&String::from_utf8_lossy(&o.stdout));
                    if !t.is_empty() {
                        if total_chars + t.len() > MAX_TOTAL_CHARS {
                            break;
                        }
                        total_chars += t.len();
                        sections.push(format!("=== [RAR: {}] ===\n{}", entry, t));
                    }
                }
            }
        }

        if sections.is_empty() {
            anyhow::bail!(
                "Arsip RAR tidak berisi berkas teks aman yang dapat dibaca (diblokir: {}, dilewati: {}).",
                blocked,
                skipped
            );
        }

        Ok(format!(
            "[Ringkasan Arsip RAR Aman ({}): {} berkas dibaca | {} diblokir | {} dilewati]\n\n{}",
            tool,
            sections.len(),
            blocked,
            skipped,
            sections.join("\n\n")
        ))
    }
}
