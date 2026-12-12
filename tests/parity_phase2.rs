//! Phase 2/3 parity vs Python goldens: matcher, enricher, classifier, export, index.
mod common;
use common::*;
use hvac_parts::classifier::{
    Backend, PartStatusClassifier, Scorer, extract_part_numbers_from_text,
};
use hvac_parts::enricher::PartEnricher;
use hvac_parts::export;
use hvac_parts::index::PartsIndex;
use hvac_parts::matcher::PartMatcher;
use serde_json::{Value, json};

/// Same deterministic fake as the Python generator's `fake_pipeline`.
struct Fake;
impl Scorer for Fake {
    fn score(&self, text: &str, labels: &[&str]) -> anyhow::Result<Vec<(String, f64)>> {
        let t = text.to_lowercase();
        let mut v: Vec<(String, f64)> = labels
            .iter()
            .map(|l| (l.to_string(), if t.contains(l) { 0.9 } else { 0.05 }))
            .collect();
        v.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap());
        Ok(v)
    }
}

#[test]
fn matcher_matches_python() {
    let tmp = tempfile::tempdir().unwrap();
    let m = PartMatcher::new(fixtures().join("raw"), tmp.path()).unwrap();
    let g = golden("matcher.json");
    for p in [
        "0131M00008P",
        "0131m-00008p",
        "P291-4053RS",
        "ZZZ999",
        "ARUF37C14",
        "nothing-here",
    ] {
        assert_parity(&m.search_part(p).unwrap(), &g[p], &format!("matcher {p}"));
    }
    assert_parity(
        &m.find_cross_references("0131M00008P").unwrap(),
        &golden("matcher_xref.json"),
        "xref",
    );
    assert_parity(
        &m.find_replacements("0131M00008P").unwrap(),
        &golden("matcher_repl.json"),
        "repl",
    );
    let err = m.search_part("  ").unwrap_err().to_string();
    assert_eq!(
        err,
        golden("matcher_empty_err.json")["error"].as_str().unwrap()
    );
    assert!(!m.get_part_history("0131M00008P").is_empty());
}

#[test]
fn enricher_with_scorer_matches_python() {
    let tmp = tempfile::tempdir().unwrap();
    let e = PartEnricher::new(fixtures().join("raw"), tmp.path(), Fake).unwrap();
    let g = golden("enrich_keyword.json");
    for p in ["0131M00008P", "P291-4053RS", "nothing-here"] {
        assert_parity(&e.enrich_part(p).unwrap(), &g[p], &format!("enrich {p}"));
    }
    let c = PartStatusClassifier::new(Fake);
    let text = "Part B1340021 is obsolete. Use replacement part B1340021S instead, replaced by it. Equivalent to Carrier P291-4053RS.";
    assert_parity(
        &c.classify_all(text, 0.5).unwrap(),
        &golden("classify_all.json"),
        "classify_all",
    );
}

#[test]
fn enricher_unavailable_matches_python_without_transformers() {
    let tmp = tempfile::tempdir().unwrap();
    let e = PartEnricher::new(fixtures().join("raw"), tmp.path(), Backend::Unavailable).unwrap();
    let got = e.enrich_part("0131M00008P").unwrap();
    // Error strings differ by design (Python: ImportError text); compare everything else.
    let got = scrub(&got);
    let want = golden("enrich_unavailable.json");
    assert_eq!(got["status"], want["status"]);
    assert_eq!(got["relationships"], want["relationships"]);
    assert_eq!(got["confidence_scores"], want["confidence_scores"]);
    assert_eq!(got["all_text_analyzed"], want["all_text_analyzed"]);
    assert_eq!(got["data_sources"], want["data_sources"]);
    assert_parity(
        &got["search_results"],
        &want["search_results"],
        "search_results",
    );
}

#[test]
fn extract_part_numbers_matches_python() {
    for c in golden("extract_part_numbers.json").as_array().unwrap() {
        assert_eq!(
            json!(extract_part_numbers_from_text(c["text"].as_str().unwrap())),
            c["out"],
            "{}",
            c["text"]
        );
    }
}

#[test]
fn export_rows_and_parquet_match_python() {
    let rows = export::collect_rows(&fixtures().join("processed"));
    let got: Vec<Value> = rows
        .iter()
        .map(|r| json!({"part": r.part, "vendor": r.vendor, "score": r.score, "url": r.url, "fetched_at": r.fetched_at}))
        .collect();
    assert_parity(&Value::Array(got), &golden("export_rows.json"), "rows");

    // Rust-written parquet vs Python(pyarrow)-written parquet: same schema names, values within tolerance.
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("m.parquet");
    assert_eq!(
        export::export_matches(&fixtures().join("processed"), &out).unwrap(),
        rows.len()
    );
    let mine = export::read_parquet(&out).unwrap();
    let theirs = export::read_parquet(&root().join("parity/golden/matches.parquet")).unwrap();
    assert_eq!(mine.get_column_names(), theirs.get_column_names());
    assert_eq!(mine.height(), theirs.height());
    for col in ["part", "vendor", "url", "fetched_at"] {
        let a = mine
            .column(col)
            .unwrap()
            .str()
            .unwrap()
            .iter()
            .collect::<Vec<_>>();
        let b = theirs
            .column(col)
            .unwrap()
            .str()
            .unwrap()
            .iter()
            .collect::<Vec<_>>();
        assert_eq!(a, b, "column {col}");
    }
    let a = mine
        .column("score")
        .unwrap()
        .f64()
        .unwrap()
        .iter()
        .collect::<Vec<_>>();
    let b = theirs
        .column("score")
        .unwrap()
        .f64()
        .unwrap()
        .iter()
        .collect::<Vec<_>>();
    for (x, y) in a.iter().zip(&b) {
        match (x, y) {
            (Some(x), Some(y)) => assert!((x - y).abs() < 1e-12),
            (None, None) => {}
            _ => panic!("null mismatch {a:?} vs {b:?}"),
        }
    }
}

#[test]
fn index_matches_python() {
    let tmp = tempfile::tempdir().unwrap();
    let idx = PartsIndex::open(tmp.path().join("i.sqlite")).unwrap();
    let items: Value = serde_json::from_str(
        &std::fs::read_to_string(fixtures().join("parts_index_input.json")).unwrap(),
    )
    .unwrap();
    let n = idx
        .ingest_parts("manual.pdf", items.as_array().unwrap(), None)
        .unwrap();
    let g = golden("index.json");
    assert_eq!(json!(n), g["ingested"]);
    for (q, want) in g["searches"].as_object().unwrap() {
        let got = Value::Array(idx.search(q, 50).unwrap());
        assert_parity(&got, want, &format!("search {q:?}"));
    }
}
