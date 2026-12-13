//! Review Low (FTS): a real database error in the full-text fallback must surface, not read as
//! "no results"; queries that tokenize to nothing stay a clean empty result.
use hvac_parts::index::PartsIndex;

#[test]
fn fts_fallback_reports_database_errors() {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("p.sqlite");
    let idx = PartsIndex::open(&db).unwrap();
    idx.ingest_parts(
        "manual.pdf",
        &[serde_json::json!({"part_number": "ABC123", "description": "blower motor"})],
        None,
    )
    .unwrap();
    assert!(idx.search("-", 10).unwrap().is_empty());
    assert!(idx.search("\"", 10).unwrap().is_empty());
    assert_eq!(idx.search("blower", 10).unwrap().len(), 1);

    rusqlite::Connection::open(&db)
        .unwrap()
        .execute_batch("DROP TABLE parts_fts")
        .unwrap();
    assert!(
        idx.search("blower", 10).is_err(),
        "a broken FTS table must be an error, not an empty result"
    );
}
