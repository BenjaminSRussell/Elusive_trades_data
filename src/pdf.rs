//! PDF text extraction with optional OCR fallback (external `pdftoppm` + `tesseract`).
use crate::index::PartsIndex;
use anyhow::{Result, bail};
use serde_json::{Value, json};
use std::path::Path;
use std::process::Command;

/// Native text extraction; empty string on any failure.
pub fn extract_text_native(path: &Path) -> String {
    let p = path.to_path_buf();
    std::panic::catch_unwind(|| pdf_extract::extract_text(&p))
        .ok()
        .and_then(|r| r.ok())
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

/// OCR via `pdftoppm` + `tesseract`; errors if the tools are missing.
pub fn ocr_pdf(path: &Path, lang: &str) -> Result<String> {
    let tmp = tempdir()?;
    let _cleanup = RemoveOnDrop(tmp.clone());
    let prefix = tmp.join("page");
    let st = Command::new("pdftoppm")
        .arg("-png")
        .arg(path)
        .arg(&prefix)
        .status();
    if !matches!(st, Ok(s) if s.success()) {
        bail!("OCR requires poppler (pdftoppm) and tesseract on PATH");
    }
    let mut pages: Vec<_> = std::fs::read_dir(&tmp)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .collect();
    pages.sort();
    let mut texts = vec![];
    for img in pages {
        let out = Command::new("tesseract")
            .arg(&img)
            .arg("stdout")
            .arg("-l")
            .arg(lang)
            .output();
        match out {
            Ok(o) if o.status.success() => {
                texts.push(String::from_utf8_lossy(&o.stdout).into_owned())
            }
            _ => bail!("OCR requires poppler (pdftoppm) and tesseract on PATH"),
        }
    }
    Ok(texts.join("\n").trim().to_string())
}

/// Removes the OCR scratch dir on every exit path, including the `bail!`s.
struct RemoveOnDrop(std::path::PathBuf);

impl Drop for RemoveOnDrop {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn tempdir() -> Result<std::path::PathBuf> {
    let d = std::env::temp_dir().join(format!(
        "hvac-ocr-{}-{}",
        std::process::id(),
        crate::util::ts_now()
    ));
    std::fs::create_dir_all(&d)?;
    Ok(d)
}

/// OCR a single image with the `tesseract` CLI.
pub fn ocr_image(img: &Path, lang: &str) -> Result<String> {
    let o = Command::new("tesseract")
        .arg(img)
        .arg("stdout")
        .arg("-l")
        .arg(lang)
        .output();
    match o {
        Ok(o) if o.status.success() => Ok(String::from_utf8_lossy(&o.stdout).trim().to_string()),
        _ => bail!("OCR requires tesseract on PATH"),
    }
}

/// Returns `(text, source)` where source is `native`, `ocr` or `empty`.
/// Injectable extractors make the decision logic testable (as the Python tests mocked it).
pub fn extract_with_ocr_fallback_with(
    path: &Path,
    min_chars: usize,
    force_ocr: bool,
    native: &dyn Fn(&Path) -> String,
    ocr: &dyn Fn(&Path) -> Result<String>,
) -> (String, &'static str) {
    if !force_ocr {
        let n = native(path);
        if n.chars().count() >= min_chars {
            return (n, "native");
        }
    }
    match ocr(path) {
        Ok(t) => (t, "ocr"),
        Err(_) => {
            let n = native(path);
            let src = if n.is_empty() { "empty" } else { "native" };
            (n, src)
        }
    }
}

pub fn extract_with_ocr_fallback(
    path: &Path,
    min_chars: usize,
    force_ocr: bool,
) -> (String, &'static str) {
    extract_with_ocr_fallback_with(path, min_chars, force_ocr, &extract_text_native, &|p| {
        ocr_pdf(p, "eng")
    })
}

pub fn ingest_pdf_to_index(
    path: &Path,
    index: &PartsIndex,
    part_numbers: &[String],
) -> Result<Value> {
    let (text, source) = extract_with_ocr_fallback(path, 40, false);
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned());
    let doc = index.upsert_document(&path.to_string_lossy(), name.as_deref())?;
    let page = index.add_page(doc, 1, &text)?;
    for pn in part_numbers {
        index.add_part(doc, pn, &format!("source={source}"), Some(1), Some(page))?;
    }
    Ok(
        json!({"document_id": doc, "source": source, "chars": text.chars().count(), "parts": part_numbers.len()}),
    )
}
