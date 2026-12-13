//! Headless tests of the GUI state machine + text rendering parity with Python's gui.py.
mod common;
use common::*;
use hvac_parts::app::*;
use serde_json::{Value, json};

#[test]
fn rendering_matches_python_gui() {
    let g = golden("gui.json");
    let p1 = golden("phase1.json");
    let en = golden("enrich_keyword.json");
    let idx = golden("index.json");
    assert_eq!(
        format_results("0131M00008P", &p1["search_hit"], Some(&en["0131M00008P"])),
        g["formatted_enriched"]["text"]
    );
    assert_eq!(
        format_results("NOPE-1", &p1["search_miss"], None),
        g["formatted_plain"]["text"]
    );
    assert_eq!(
        format_results("ARUF37C14", &p1["model"], None),
        g["model"]["text"]
    );
    let hits = idx["searches"]["0131M00008P"].as_array().unwrap();
    assert_eq!(format_fts(hits), g["fts"]["text"]);
    assert_eq!(format_fts(&[]), g["fts_empty"]["text"]);
    assert_eq!(
        mock_banner(&json!({"a": {"source": "mock"}})),
        g["mock_banner_top"]
    );
    assert_eq!(mock_banner(&p1["search_hit"]), g["mock_banner_phase1"]);
    assert_eq!(
        mock_banner(&json!({"x": [{"live_fallback": true}]})),
        g["mock_banner_list"]
    );
    let mut st = AppState::new("/nonexistent");
    st.display_error("boom");
    assert_eq!(
        (st.results_text.as_str(), st.status.as_str()),
        (
            g["error"]["text"].as_str().unwrap(),
            g["error"]["status"].as_str().unwrap()
        )
    );
    // display_results through the state object (status + text incl. banner)
    for (name, res, enr, v) in [
        (
            "formatted_enriched",
            &p1["search_hit"],
            Some(en["0131M00008P"].clone()),
            "0131M00008P",
        ),
        ("model", &p1["model"], None, "ARUF37C14"),
    ] {
        let mut st = AppState::new("/nonexistent");
        st.display_results(v, res.clone(), enr);
        assert_eq!(st.results_text, g[name]["text"], "{name}");
        assert_eq!(st.status, g[name]["status"]);
    }
    let mut st = AppState::new("/nonexistent");
    let res = json!({"status": "ok", "source": "fts", "hits": hits, "count": 1});
    st.display_results("0131M00008P", res, None);
    assert_eq!(
        (st.results_text.as_str(), st.status.as_str()),
        (
            g["fts"]["text"].as_str().unwrap(),
            g["fts"]["status"].as_str().unwrap()
        )
    );
}

#[test]
fn state_machine_validation_clear_save() {
    unsafe { std::env::set_var("ACQUISITION_MODE", "mock") };
    let tmp = tempfile::tempdir().unwrap();
    let mut st = AppState::new(tmp.path());
    assert_eq!(st.status, "Ready");
    assert!(st.begin_search().is_none());
    assert_eq!(st.dialog.take().unwrap().0, "Input Required");
    assert!(st.save_results().is_none());
    assert_eq!(st.dialog.take().unwrap().0, "No Results");

    st.entry = "  0131M00008P ".into();
    st.auto_classifier = false;
    st.classifier = hvac_parts::classifier::Backend::Keyword;
    let v = st.begin_search().unwrap();
    assert!(st.searching && st.status == "Searching...");
    assert!(st.begin_search().is_none());
    assert_eq!(st.dialog.take().unwrap().0, "Search in Progress");
    let r = st.run_search(&v);
    st.finish_search(r);
    assert!(!st.searching);
    assert!(
        st.results_text.contains("PHASE 1: API SEARCH RESULTS")
            && st.results_text.contains("PHASE 2: ENRICHED DATA"),
        "{}",
        st.results_text
    );
    assert_eq!(st.status, "Search complete for: 0131M00008P");

    let p = st.save_results().unwrap();
    let saved: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    assert_eq!(saved["search_value"], "0131M00008P");
    assert!(
        p.file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("gui_search_0131M00008P_")
    );

    st.show_raw = true;
    st.display_results("X", json!({"a": 1}), None);
    assert!(st.results_text.contains("\"search_value\": \"X\""));

    st.clear_results();
    assert_eq!(
        (
            st.results_text.as_str(),
            st.entry.as_str(),
            st.status.as_str()
        ),
        ("", "", "Ready")
    );
    assert!(st.current_results.is_none());
}

#[test]
fn model_and_fts_searches() {
    unsafe { std::env::set_var("ACQUISITION_MODE", "mock") };
    let tmp = tempfile::tempdir().unwrap();
    let mut st = AppState::new(tmp.path());
    st.search_type = SearchType::Model;
    st.entry = "ARUF37C14".into();
    st.perform_search_blocking();
    assert!(st.results_text.contains("GOODMAN:") && !st.results_text.contains("PHASE 2"));

    st.search_type = SearchType::Fts;
    st.entry = "0131M00008P".into();
    assert!(st.index_banner().contains("missing"));
    st.perform_search_blocking();
    // Missing index: Python renders the error dict via the formatted view (no hits, no crash).
    assert!(st.results_text.contains("PHASE 1") && st.last_fts_hits.is_empty());
    let idx = hvac_parts::index::PartsIndex::open(&st.fts_db).unwrap();
    idx.ingest_parts(
        "manual.pdf",
        &[json!({"part_number": "0131M00008P", "description": "Cap", "page_ref": 12})],
        None,
    )
    .unwrap();
    st.perform_search_blocking();
    assert!(
        st.results_text
            .contains("1. 0131M00008P  page=12  Cap  [manual.pdf]"),
        "{}",
        st.results_text
    );
    assert_eq!(st.last_fts_hits.len(), 1);
    assert!(st.index_banner().contains("docs=1"));
}

/// Regression (review finding, Medium): opening a PDF must never go through a shell.
/// On Windows the old fallback was `cmd /C start "" <path>`, so a filename with `&`
/// or `|` ran a second command. Every candidate must pass the path as one argv element.
#[test]
fn open_pdf_never_uses_a_shell() {
    for doc in [
        r"C:\docs\manual&calc.pdf",
        r"C:\docs\a|b^c>d.pdf",
        "/tmp/x & touch pwned; y.pdf",
    ] {
        let cmds = viewer_commands(doc, 3);
        assert!(!cmds.is_empty());
        for c in &cmds {
            let prog = c[0].to_ascii_lowercase();
            for shell in ["cmd", "cmd.exe", "powershell", "pwsh", "sh", "bash"] {
                assert_ne!(prog, shell, "viewer command invokes a shell: {c:?}");
            }
            assert_eq!(
                c.iter()
                    .filter(|a| a.contains("manual") || a.contains("a|b") || a.contains("pwned"))
                    .count(),
                1,
                "path must be exactly one argv element: {c:?}"
            );
            assert_eq!(c.last().map(String::as_str), Some(doc), "{c:?}");
        }
    }
    let last = viewer_commands("x.pdf", 1).pop().unwrap();
    if cfg!(windows) {
        assert_eq!(last, vec!["explorer.exe".to_string(), "x.pdf".to_string()]);
    }
}
