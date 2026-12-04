//! Filesystem-level tests mirroring `tests/test_safe_names_and_matcher.py`
//! and `tests/test_matching/test_matcher.py`.

use hvac_parts_core::{search_raw_dir, MatcherError};
use serde_json::json;
use std::fs;
use std::path::Path;

fn write_json(path: &Path, value: &serde_json::Value) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, serde_json::to_string(value).unwrap()).unwrap();
}

#[test]
fn uses_latest_session_only() {
    let tmp = tempfile::tempdir().unwrap();
    let raw = tmp.path().join("raw");
    let payload = json!({
        "part_number": "ABC123",
        "cross_references": ["X1"],
        "data": {"cross_references": ["X2"]}
    });
    write_json(
        &raw.join("carrier/20200101_000000/part_ABC123.json"),
        &payload,
    );
    write_json(
        &raw.join("carrier/20260101_000000/part_ABC123.json"),
        &payload,
    );

    let res = search_raw_dir(&raw, "ABC123").unwrap();
    assert_eq!(res.total_matches, 1);
    assert_eq!(res.matches[0].session, "20260101_000000");
    assert_eq!(res.apis_with_data, vec!["carrier".to_string()]);
    assert_eq!(res.cross_references, vec![json!("X1"), json!("X2")]);
}

#[test]
fn finds_part_across_apis_and_collects_replacements() {
    let tmp = tempfile::tempdir().unwrap();
    let raw = tmp.path().join("raw");
    write_json(
        &raw.join("goodman/20240115_143022/part_0131M00008P.json"),
        &json!({
            "api": "goodman",
            "part_number": "0131M00008P",
            "data": {
                "part_number": "0131M00008P",
                "cross_references": [{"manufacturer": "Carrier", "part_number": "P291-4053RS"}],
                "replacements": []
            }
        }),
    );
    write_json(
        &raw.join("ferguson/20240115_143022/other.json"),
        &json!({"part_number": "ZZZ999", "superseded_by": "NEW-1"}),
    );
    // Vendor payload that matches the part number via a different spelling.
    write_json(
        &raw.join("johnstone/20240115_143022/alt.json"),
        &json!({"part_number": "0131-m00008p", "replaced_by": "REPL9"}),
    );

    let res = search_raw_dir(&raw, "0131M00008P").unwrap();
    assert_eq!(res.total_matches, 2);
    assert_eq!(
        res.apis_with_data,
        vec!["goodman".to_string(), "johnstone".to_string()]
    );
    assert!(res.has_replacement);
    assert_eq!(
        res.replacements,
        vec![json!({"type": "replaced_by", "part_number": "REPL9"})]
    );
}

#[test]
fn invalid_json_is_skipped_and_reported() {
    let tmp = tempfile::tempdir().unwrap();
    let raw = tmp.path().join("raw");
    let session = raw.join("carrier/20250101_000000");
    fs::create_dir_all(&session).unwrap();
    fs::write(session.join("broken.json"), "{not json").unwrap();
    write_json(&session.join("ok.json"), &json!({"part_number": "ABC123"}));

    let res = search_raw_dir(&raw, "ABC123").unwrap();
    assert_eq!(res.total_matches, 1);
    assert_eq!(res.skipped_files.len(), 1);
    assert!(res.skipped_files[0].ends_with("broken.json"));
}

#[test]
fn empty_part_number_is_rejected_on_disk_too() {
    let tmp = tempfile::tempdir().unwrap();
    let err = search_raw_dir(tmp.path(), "   ").unwrap_err();
    assert!(matches!(err, MatcherError::EmptyPartNumber));
}
