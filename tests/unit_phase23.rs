//! Ports of classifier / pdf-ocr / index tests.
use hvac_parts::classifier::*;
use hvac_parts::index::PartsIndex;
use hvac_parts::pdf::extract_with_ocr_fallback_with;
use std::path::Path;

#[test]
fn labels_defined_and_keyword_threshold() {
    assert!(
        DEPRECATION_LABELS.contains(&"discontinued")
            && REPLACEMENT_LABELS.contains(&"replaced by")
            && COMPATIBILITY_LABELS.contains(&"equivalent to")
    );
    let c = PartStatusClassifier::new(Backend::Keyword);
    let r = c
        .classify_deprecation_status("This part has been discontinued.", 0.5)
        .unwrap();
    assert_eq!(r["is_deprecated"], true);
    assert_eq!(r["deprecation_indicators"][0]["label"], "discontinued");
    let r = c
        .classify_deprecation_status("A fine capacitor.", 0.5)
        .unwrap();
    assert_eq!(r["is_deprecated"], false);
    assert!(
        PartStatusClassifier::new(Backend::Unavailable)
            .classify_all("x", 0.5)
            .is_err()
    );
}

#[test]
fn extract_part_numbers_filters_common_words() {
    let v = extract_part_numbers_from_text("THE AND FOR 0131M00008P P291-4053RS");
    assert!(v.contains(&"0131M00008P".to_string()));
    assert!(!v.iter().any(|s| s == "THE" || s == "AND" || s == "FOR"));
}

#[test]
fn native_text_skips_ocr() {
    let long = "word ".repeat(50);
    let (t, s) =
        extract_with_ocr_fallback_with(Path::new("x.pdf"), 40, false, &|_| long.clone(), &|_| {
            panic!("ocr must not run")
        });
    assert_eq!(s, "native");
    assert!(t.contains("word"));
}

#[test]
fn empty_native_attempts_ocr_and_degrades() {
    let (t, s) =
        extract_with_ocr_fallback_with(Path::new("s.pdf"), 40, false, &|_| String::new(), &|_| {
            Ok("SERIAL 0131M00008P".into())
        });
    assert_eq!((s, t.contains("0131M00008P")), ("ocr", true));
    let (_, s) =
        extract_with_ocr_fallback_with(Path::new("s.pdf"), 40, false, &|_| String::new(), &|_| {
            anyhow::bail!("no ocr")
        });
    assert_eq!(s, "empty");
    let (t, s) =
        extract_with_ocr_fallback_with(Path::new("s.pdf"), 40, false, &|_| "short".into(), &|_| {
            anyhow::bail!("no ocr")
        });
    assert_eq!((t.as_str(), s), ("short", "native"));
    let (_, s) =
        extract_with_ocr_fallback_with(Path::new("s.pdf"), 40, true, &|_| "x".repeat(100), &|_| {
            Ok("o".into())
        });
    assert_eq!(s, "ocr");
}

#[test]
fn fts_search_subsecond_and_hits() {
    let tmp = tempfile::tempdir().unwrap();
    let idx = PartsIndex::open(tmp.path().join("p.sqlite")).unwrap();
    idx.ingest_parts(
        "manual.pdf",
        &[serde_json::json!({"part_number":"0131M00008P","description":"Cap","page_ref":12})],
        None,
    )
    .unwrap();
    let t0 = std::time::Instant::now();
    let hits = idx.search("0131M00008P", 50).unwrap();
    assert!(t0.elapsed().as_secs_f64() < 1.0);
    assert_eq!(hits[0]["page_ref"], 12);
    assert!(idx.search("", 5).unwrap().is_empty());
}
