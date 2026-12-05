//! Phase 1 parity vs goldens produced by the original Python (see parity/README.md).
mod common;
use common::*;
use hvac_parts::base::Adapter;
use hvac_parts::orchestrator::Orchestrator;
use hvac_parts::util::sanitize_part_token;
use serde_json::{Value, json};

#[test]
fn sanitize_matches_python() {
    let g = golden("sanitize.json");
    for c in g.as_array().unwrap() {
        let input = c["in"].as_str().unwrap_or("");
        assert_eq!(
            sanitize_part_token(input),
            c["out"].as_str().unwrap(),
            "input {input:?}"
        );
    }
}

// Env vars are process-global, so everything env-dependent runs sequentially in one test.
#[test]
fn phase1_matches_python() {
    unsafe {
        std::env::set_var("VENDOR_RPM", "100000");
        std::env::set_var("ACQUISITION_MODE", "mock");
    }
    let tmp = tempfile::tempdir().unwrap();
    let o = Orchestrator::new(tmp.path().join("raw")).unwrap();
    let g = golden("phase1.json");
    let get = |n: &str| g[n].clone();
    assert_parity(
        &o.search_all_apis("0131M00008P").unwrap(),
        &get("search_hit"),
        "search_hit",
    );
    assert_parity(
        &o.search_all_apis("NOPE-1").unwrap(),
        &get("search_miss"),
        "search_miss",
    );
    assert_parity(
        &o.search_all_apis("../x y").unwrap(),
        &get("search_weird"),
        "search_weird",
    );
    assert_parity(
        &o.get_part_details_from_all("0131M00008P").unwrap(),
        &get("details"),
        "details",
    );
    assert_parity(
        &o.search_by_model_all_apis("ARUF37C14").unwrap(),
        &get("model"),
        "model",
    );
    assert_parity(
        &o.search_specific_apis("0131M00008P", &["goodman".into(), "nosuch".into()]),
        &get("specific"),
        "specific",
    );
    // api info: output_dir/session scrubbed; compare endpoint lists and names.
    assert_parity(&o.get_api_info(), &get("info"), "info");

    // goodman xref / johnstone category were produced after the first snapshot in Python; compare returned values
    let by = |n: &str| {
        o.apis
            .iter()
            .find(|(k, _)| k == n)
            .unwrap()
            .1
            .as_vendor()
            .unwrap()
    };
    assert_parity(
        &by("goodman")
            .search_cross_references("0131M00008P")
            .unwrap(),
        &get("goodman_xref"),
        "xref",
    );
    assert_parity(
        &by("johnstone").search_by_category("capacitors").unwrap(),
        &get("johnstone_cat"),
        "category",
    );
    // Saved files on disk (stamped copies) and consolidated file names.
    let mut saved = serde_json::Map::new();
    let mut raw: Vec<_> = std::fs::read_dir(tmp.path().join("raw"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    raw.sort();
    for api in raw
        .iter()
        .filter(|p| p.file_name().unwrap() != "consolidated")
    {
        let session = std::fs::read_dir(api)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let mut files: Vec<_> = std::fs::read_dir(session)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        files.sort();
        let mut m = serde_json::Map::new();
        for f in files {
            m.insert(
                f.file_name().unwrap().to_string_lossy().into(),
                serde_json::from_str(&std::fs::read_to_string(&f).unwrap()).unwrap(),
            );
        }
        saved.insert(
            api.file_name().unwrap().to_string_lossy().into(),
            Value::Object(m),
        );
    }
    let gs = golden("phase1_saved_files.json");
    for (api, files) in gs.as_object().unwrap() {
        for (name, content) in files.as_object().unwrap() {
            let mine = &saved[api][name];
            assert_parity(mine, content, &format!("saved {api}/{name}"));
        }
        assert_eq!(
            saved[api].as_object().unwrap().len(),
            files.as_object().unwrap().len(),
            "file set for {api}"
        );
    }
    let mut cons: Vec<String> = std::fs::read_dir(tmp.path().join("raw/consolidated"))
        .unwrap()
        .map(|e| {
            let n = e.unwrap().file_name().to_string_lossy().into_owned();
            let stem = n.trim_end_matches(".json");
            format!("{}.json", &stem[..stem.len() - 16])
        })
        .collect();
    cons.sort();
    assert_eq!(json!(cons), golden("phase1_consolidated_names.json"));

    unsafe { std::env::set_var("ACQUISITION_MODE", "live") };
    // Live mode: carrier/ferguson fall back to fixtures (goodman would do real HTTP; not exercised).
    let carrier = hvac_parts::vendors::VendorApi::new(
        hvac_parts::vendors::Vendor::Carrier,
        tmp.path().join("raw"),
    )
    .unwrap();
    let ferguson = hvac_parts::vendors::VendorApi::new(
        hvac_parts::vendors::Vendor::Ferguson,
        tmp.path().join("raw"),
    )
    .unwrap();
    let live = json!({"carrier": carrier.search_by_part_number("P291-4053RS").unwrap(), "ferguson_miss": ferguson.search_by_part_number("NOPE").unwrap()});
    assert_parity(&live, &golden("phase1_live_fallback.json"), "live fallback");
    unsafe { std::env::set_var("ACQUISITION_MODE", "bogus") };
    let j = hvac_parts::vendors::VendorApi::new(
        hvac_parts::vendors::Vendor::Johnstone,
        tmp.path().join("raw"),
    )
    .unwrap();
    assert_parity(
        &j.search_by_part_number("0131M00008P").unwrap(),
        &golden("phase1_bogus_mode.json"),
        "bogus mode",
    );
}
