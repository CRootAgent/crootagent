use lontar::db::Database;
use lontar::document::DocumentEngine;
use std::fs;
use tempfile::tempdir;

#[test]
fn test_document_chunk_text() {
    let sample = "Satu dua tiga empat lima enam tujuh delapan sembilan sepuluh";
    let chunks = DocumentEngine::chunk_text(sample, 4, 1);

    // chunk 1: "Satu dua tiga empat" (0..4)
    // chunk 2: "empat lima enam tujuh" (3..7)
    // chunk 3: "tujuh delapan sembilan sepuluh" (6..10)
    assert_eq!(chunks.len(), 3);
    assert_eq!(chunks[0], "Satu dua tiga empat");
    assert_eq!(chunks[1], "empat lima enam tujuh");
    assert_eq!(chunks[2], "tujuh delapan sembilan sepuluh");
}

#[test]
fn test_document_ingest_and_retrieve_context() {
    let db = Database::open_in_memory().expect("Failed to open DB");
    db.insert_session(&lontar::db::DbSession {
        id: "test-sess".to_string(),
        name: "Test Session".to_string(),
        created_at: "2026-11-23T10:00:00Z".to_string(),
        updated_at: "2026-11-23T10:00:00Z".to_string(),
        provider: "groq".to_string(),
        model: "llama-3.3-70b-versatile".to_string(),
        total_tokens: 0,
    }).unwrap();

    let dir = tempdir().expect("Failed to create tempdir");
    let file_path = dir.path().join("panduan.md");

    fs::write(
        &file_path,
        "# Panduan Belajar Rust\nRust memiliki sistem kepemilikan (ownership) dan borrow checker untuk keamanan memori tanpa garbage collector.\nLontar CLI dibangun dengan Rust murni.",
    )
    .unwrap();

    let doc = DocumentEngine::ingest_file(&db, "test-sess", file_path.to_str().unwrap())
        .expect("Ingest failed");
    assert_eq!(doc.file_type, "md");
    assert!(doc.chunk_count >= 1);

    // Query matching terms
    let context = DocumentEngine::retrieve_context(&db, "test-sess", "ownership borrow checker", 2)
        .expect("Retrieve failed");
    assert!(context.contains("GROUNDED CONTEXT"));
    assert!(context.contains("panduan.md"));
    assert!(context.contains("ownership"));
}

#[test]
fn test_build_study_guide_prompt() {
    let prompt = DocumentEngine::build_study_guide_prompt("Kompilasi Kernel Linux", "Konteks kernel linux...");
    assert!(prompt.contains("STUDY GUIDE: Kompilasi Kernel Linux"));
    assert!(prompt.contains("Ikhtisar Eksekutif"));
    assert!(prompt.contains("Glosarium"));
    assert!(prompt.contains("Pertanyaan Evaluasi Diri"));
}

#[test]
fn test_build_prd_prompt() {
    let prompt = DocumentEngine::build_prd_prompt("Lontar CLI Agent", "Konteks requirements...");
    assert!(prompt.contains("PRODUCT REQUIREMENT DOCUMENT (PRD): Lontar CLI Agent"));
    assert!(prompt.contains("Problem Statement"));
    assert!(prompt.contains("User Personas"));
    assert!(prompt.contains("Acceptance Criteria"));
}

#[test]
fn test_build_tasklist_prompt() {
    let prompt = DocumentEngine::build_tasklist_prompt("PRD text here");
    assert!(prompt.contains("IMPLEMENTATION TASKLIST & ROADMAP"));
    assert!(prompt.contains("Phase 1"));
    assert!(prompt.contains("Phase 2"));
    assert!(prompt.contains("Phase 3"));
}

#[test]
fn test_parse_path_and_prompt() {
    let dir = tempdir().expect("Failed to create tempdir");
    let file_path = dir.path().join("soal_uts.pdf");
    fs::write(&file_path, b"test content").unwrap();

    let raw_input = format!("{} jelaskan ini sacsa ascas", file_path.to_str().unwrap());
    let (parsed_path, prompt) = DocumentEngine::parse_path_and_prompt(&raw_input);
    assert_eq!(parsed_path, file_path);
    assert_eq!(prompt, Some("jelaskan ini sacsa ascas".to_string()));

    // Escaped folder test
    let subfolder = dir.path().join("Pemograman II");
    fs::create_dir_all(&subfolder).unwrap();
    let nested_file = subfolder.join("bab10.pdf");
    fs::write(&nested_file, b"bab 10").unwrap();

    let escaped_input = format!("{}/bab10.pdf baca ini", subfolder.to_str().unwrap().replace(" ", "\\ "));
    let (parsed_nested, nested_prompt) = DocumentEngine::parse_path_and_prompt(&escaped_input);
    assert_eq!(parsed_nested, nested_file);
    assert_eq!(nested_prompt, Some("baca ini".to_string()));
}

fn build_test_zip(entries: &[(&str, &[u8], bool)]) -> Vec<u8> {
    use flate2::write::DeflateEncoder;
    use flate2::Compression;
    use std::io::Write;

    let mut out = Vec::new();
    let mut cd = Vec::new();

    for &(name, data, compress) in entries {
        let local_offset = out.len() as u32;
        let (method, payload): (u16, Vec<u8>) = if compress {
            let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
            enc.write_all(data).unwrap();
            (8, enc.finish().unwrap())
        } else {
            (0, data.to_vec())
        };
        let name_bytes = name.as_bytes();
        let crc = 0u32;

        // Local file header
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&method.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(&payload);

        // Central directory header
        cd.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        cd.extend_from_slice(&20u16.to_le_bytes());
        cd.extend_from_slice(&20u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&method.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&crc.to_le_bytes());
        cd.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        cd.extend_from_slice(&(data.len() as u32).to_le_bytes());
        cd.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u32.to_le_bytes());
        cd.extend_from_slice(&local_offset.to_le_bytes());
        cd.extend_from_slice(name_bytes);
    }

    let cd_offset = out.len() as u32;
    let cd_size = cd.len() as u32;
    out.extend_from_slice(&cd);

    // End of central directory record
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

#[test]
fn test_extract_docx_deflated_paragraphs_tables_and_entities() {
    let xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>
    <w:p><w:r><w:t>Bab 1: Dunia &amp; Akal Sehat</w:t></w:r></w:p>
    <w:p><w:r><w:instrText>HYPERLINK "ignored"</w:instrText><w:t>Isi cerita &quot;Change World Common Sense 21&quot;.</w:t></w:r></w:p>
    <w:tbl>
      <w:tr>
        <w:tc><w:p><w:r><w:t>Tokoh</w:t></w:r></w:p></w:tc>
        <w:tc><w:p><w:r><w:t>Peran</w:t></w:r></w:p></w:tc>
      </w:tr>
      <w:tr>
        <w:tc><w:p><w:r><w:t>Ryu</w:t></w:r></w:p></w:tc>
        <w:tc><w:p><w:r><w:t>Protagonis</w:t></w:r></w:p></w:tc>
      </w:tr>
    </w:tbl>
  </w:body>
</w:document>"#;

    let docx_bytes = build_test_zip(&[
        ("word/header1.xml", b"<w:hdr><w:p><w:r><w:t>Judul Atas</w:t></w:r></w:p></w:hdr>", false),
        ("word/document.xml", xml, true),
    ]);

    let dir = tempdir().unwrap();
    let docx_path = dir.path().join("Change World Common Sense 21.docx");
    std::fs::write(&docx_path, docx_bytes).unwrap();

    let text = DocumentEngine::extract_text(&docx_path, "docx").unwrap();
    assert!(text.contains("Judul Atas"));
    assert!(text.contains("Bab 1: Dunia & Akal Sehat"));
    assert!(text.contains("\"Change World Common Sense 21\""));
    assert!(text.contains("Tokoh | Peran"));
    assert!(text.contains("Ryu | Protagonis"));
    assert!(!text.contains("HYPERLINK"));
}

#[test]
fn test_extract_pptx_xlsx_epub_and_safe_zip_guardrails() {
    let dir = tempdir().unwrap();

    // PPTX
    let pptx = build_test_zip(&[
        ("ppt/slides/slide1.xml", b"<p:sld><a:t>Judul Presentasi</a:t><a:t>Lontar v4.2</a:t></p:sld>", true),
        ("ppt/slides/slide2.xml", b"<p:sld><a:t>Arsitektur Lokal</a:t></p:sld>", true),
    ]);
    let pptx_path = dir.path().join("deck.pptx");
    std::fs::write(&pptx_path, pptx).unwrap();
    let pptx_text = DocumentEngine::extract_text(&pptx_path, "pptx").unwrap();
    assert!(pptx_text.contains("[Slide 1]"));
    assert!(pptx_text.contains("Judul Presentasi"));
    assert!(pptx_text.contains("[Slide 2]"));
    assert!(pptx_text.contains("Arsitektur Lokal"));

    // XLSX
    let xlsx = build_test_zip(&[
        ("xl/sharedStrings.xml", b"<sst><si><t>Modul</t></si><si><t>Coverage</t></si><si><t>db.rs</t></si></sst>", true),
        ("xl/worksheets/sheet1.xml", b"<worksheet><sheetData><row><c t=\"s\"><v>0</v></c><c t=\"s\"><v>1</v></c></row><row><c t=\"s\"><v>2</v></c><c><v>93.1</v></c></row></sheetData></worksheet>", true),
    ]);
    let xlsx_path = dir.path().join("metrics.xlsx");
    std::fs::write(&xlsx_path, xlsx).unwrap();
    let xlsx_text = DocumentEngine::extract_text(&xlsx_path, "xlsx").unwrap();
    assert!(xlsx_text.contains("[Sheet 1]"));
    assert!(xlsx_text.contains("Modul\tCoverage"));
    assert!(xlsx_text.contains("db.rs\t93.1"));

    // EPUB
    let epub = build_test_zip(&[
        ("OEBPS/ch1.xhtml", b"<html><body><h1>Bab Pertama</h1><p>Naskah Lontar Digital.</p><script>alert(1)</script></body></html>", true),
    ]);
    let epub_path = dir.path().join("book.epub");
    std::fs::write(&epub_path, epub).unwrap();
    let epub_text = DocumentEngine::extract_text(&epub_path, "epub").unwrap();
    assert!(epub_text.contains("[Bab 1]"));
    assert!(epub_text.contains("Naskah Lontar Digital."));
    assert!(!epub_text.contains("alert(1)"));

    // Safe ZIP with sensitive & traversal entries blocked
    let safe_zip = build_test_zip(&[
        ("docs/catatan.txt", b"Catatan penting proyek Lontar.", true),
        (".env", b"SECRET_KEY=should_never_leak", false),
        ("../outside.txt", b"traversal_should_block", false),
        ("bin/app.exe", b"\x00\x01\x02binary", false),
    ]);
    let zip_path = dir.path().join("paket.zip");
    std::fs::write(&zip_path, safe_zip).unwrap();
    let zip_text = DocumentEngine::extract_text(&zip_path, "zip").unwrap();
    assert!(zip_text.contains("Catatan penting proyek Lontar."));
    assert!(!zip_text.contains("should_never_leak"));
    assert!(!zip_text.contains("traversal_should_block"));
    assert!(zip_text.contains("diblokir"));
}

#[test]
fn test_epub_spine_order_pptx_speaker_notes_and_xlsx_empty_cells() {
    // 1. EPUB OPF <spine> puts z_prologue before a_epilogue despite alphabetical filenames
    let container_xml = br#"<?xml version="1.0"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles>
    <rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/>
  </rootfiles>
</container>"#;
    let opf_xml = br#"<?xml version="1.0"?>
<package xmlns="http://www.idpf.org/2007/opf">
  <manifest>
    <item id="ep" href="text/a_epilogue.xhtml" media-type="application/xhtml+xml"/>
    <item id="pr" href="text/z_prologue.xhtml" media-type="application/xhtml+xml"/>
  </manifest>
  <spine>
    <itemref idref="pr"/>
    <itemref idref="ep"/>
  </spine>
</package>"#;
    let epub = build_test_zip(&[
        ("META-INF/container.xml", container_xml, true),
        ("OEBPS/content.opf", opf_xml, true),
        ("OEBPS/text/a_epilogue.xhtml", b"<html><body><p>Penutup Cerita.</p></body></html>", true),
        ("OEBPS/text/z_prologue.xhtml", b"<html><body><p>Pembuka Naskah.</p></body></html>", true),
    ]);
    let epub_text = DocumentEngine::extract_epub_text(&epub).unwrap();
    let pos_open = epub_text.find("Pembuka Naskah.").expect("missing prologue");
    let pos_close = epub_text.find("Penutup Cerita.").expect("missing epilogue");
    assert!(pos_open < pos_close, "EPUB must follow OPF <spine> order:\n{}", epub_text);

    // 2. PPTX speaker notes via .rels mapping + stripping slide number fields
    let slide1_rels = br#"<?xml version="1.0"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/notesSlide" Target="../notesSlides/notesSlide7.xml"/>
</Relationships>"#;
    let notes7 = br#"<p:notes><p:txBody><a:p><a:r><a:t>Tekankan angka hemat RAM 78% saat demo.</a:t></a:r></a:p><a:p><p:fld type="slidenum"><a:t>1</a:t></p:fld></a:p></p:txBody></p:notes>"#;
    let pptx = build_test_zip(&[
        ("ppt/slides/slide1.xml", b"<p:sld><a:t>Benchmark Memori</a:t></p:sld>", true),
        ("ppt/slides/_rels/slide1.xml.rels", slide1_rels, true),
        ("ppt/notesSlides/notesSlide7.xml", notes7, true),
    ]);
    let pptx_text = DocumentEngine::extract_pptx_text(&pptx).unwrap();
    assert!(pptx_text.contains("Benchmark Memori"));
    assert!(pptx_text.contains("[Catatan Pembicara]: Tekankan angka hemat RAM 78% saat demo."));

    // 3. XLSX preserves empty columns (r="A1", r="C1") and joins multi-<t> inline runs
    let xlsx = build_test_zip(&[
        ("xl/sharedStrings.xml", b"<sst><si><t>Alpha</t></si><si><t>Gamma</t></si></sst>", true),
        ("xl/worksheets/sheet1.xml", b"<worksheet><sheetData><row r=\"1\"><c r=\"A1\" t=\"s\"><v>0</v></c><c r=\"C1\" t=\"s\"><v>1</v></c></row><row r=\"2\"><c r=\"A2\" t=\"inlineStr\"><is><r><t>Halo </t></r><r><t>Lontar</t></r></is></c><c r=\"B2\"><v>42</v></c></row></sheetData></worksheet>", true),
    ]);
    let xlsx_text = DocumentEngine::extract_xlsx_text(&xlsx).unwrap();
    assert!(xlsx_text.contains("Alpha\t\tGamma"), "Expected aligned empty column:\n{}", xlsx_text);
    assert!(xlsx_text.contains("Halo Lontar\t42"), "Expected joined inline runs:\n{}", xlsx_text);
}
