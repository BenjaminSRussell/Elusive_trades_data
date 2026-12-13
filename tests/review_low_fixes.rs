//! Regression tests for low-severity review findings: a quote in a full-text query, and a bad
//! fetch timeout (which used to panic inside Duration::from_secs_f64).
use hvac_parts::html_fetch::fetch_html;
use hvac_parts::index::PartsIndex;

#[test]
fn fts_search_survives_a_quote_in_the_query() {
    let tmp = tempfile::tempdir().unwrap();
    let idx = PartsIndex::open(tmp.path().join("p.sqlite")).unwrap();
    idx.ingest_parts(
        "manual.pdf",
        &[serde_json::json!({"part_number": "X1", "description": "Widget AB\"C here", "page_ref": 3})],
        None,
    )
    .unwrap();
    // The exact part-number lookup misses, so the full-text fallback runs with the quote in the term.
    let hits = idx.search("AB\"C", 10).unwrap();
    assert_eq!(
        hits.len(),
        1,
        "a quote in the query must not turn the search into an empty result"
    );
}

#[test]
fn fetch_rejects_a_bad_timeout_instead_of_panicking() {
    for bad in [-1.0_f64, f64::NAN, f64::INFINITY] {
        let r = std::panic::catch_unwind(|| fetch_html("http://127.0.0.1:9/", bad, None));
        assert!(
            matches!(r, Ok(Err(_))),
            "timeout {bad} must be an error, got {r:?}"
        );
    }
}
