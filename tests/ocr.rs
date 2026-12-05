//! OCR against fixture image / image-only PDF. Needs `tesseract` (+ `pdftoppm` for the PDF).
//! Skips when missing unless HVAC_REQUIRE_OCR=1 (set in CI, which installs both).
use hvac_parts::pdf;
use std::path::PathBuf;

fn have(tool: &str) -> bool {
    std::process::Command::new(tool)
        .arg("--version")
        .output()
        .is_ok()
}
fn fx(n: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(n)
}
/// Tesseract confuses O/0 in this font; compare with O folded to 0.
fn norm(t: &str) -> String {
    t.replace(' ', "").to_uppercase().replace('O', "0")
}
fn gate(tools: &[&str]) -> bool {
    let ok = tools.iter().all(|t| have(t));
    if !ok {
        assert!(
            std::env::var("HVAC_REQUIRE_OCR").is_err(),
            "OCR tools required but missing"
        );
        eprintln!("SKIP: {tools:?} not installed");
    }
    ok
}

#[test]
fn tesseract_reads_fixture_image() {
    if !gate(&["tesseract"]) {
        return;
    }
    let t = pdf::ocr_image(&fx("ocr_serial.png"), "eng").unwrap();
    assert!(norm(&t).contains("0131M00008P"), "ocr text: {t:?}");
}

#[test]
fn scanned_pdf_falls_back_to_ocr() {
    if !gate(&["tesseract", "pdftoppm"]) {
        return;
    }
    let (t, src) = pdf::extract_with_ocr_fallback(&fx("ocr_scan.pdf"), 10, false);
    assert_eq!(src, "ocr", "text: {t:?}");
    assert!(norm(&t).contains("0131M00008P"), "ocr text: {t:?}");
}
