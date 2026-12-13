//! Review Low (OCR): the page-image temp dir must be removed when OCR fails.
use hvac_parts::pdf::ocr_pdf;

#[test]
fn ocr_failure_removes_its_temp_dir() {
    let prefix = format!("hvac-ocr-{}-", std::process::id());
    let ours = || -> Vec<_> {
        std::fs::read_dir(std::env::temp_dir())
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().starts_with(&prefix))
            .map(|e| e.path())
            .collect()
    };
    let before = ours();
    // Missing input: fails whether or not pdftoppm/tesseract are installed.
    assert!(ocr_pdf(std::path::Path::new("no-such-file-r7h.pdf"), "eng").is_err());
    let leaked: Vec<_> = ours().into_iter().filter(|p| !before.contains(p)).collect();
    for p in &leaked {
        let _ = std::fs::remove_dir_all(p);
    }
    assert!(leaked.is_empty(), "OCR temp dir left behind: {leaked:?}");
}
