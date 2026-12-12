//! End-to-end: the real `hvac` binary, chained across all phases on a temp data dir.
use std::process::Command;

fn hvac(dir: &std::path::Path, args: &[&str]) -> (bool, String, String) {
    let o = Command::new(env!("CARGO_BIN_EXE_hvac"))
        .current_dir(dir)
        .env("ACQUISITION_MODE", "mock")
        .env("VENDOR_RPM", "100000")
        .args(args)
        .output()
        .unwrap();
    (
        o.status.success(),
        String::from_utf8_lossy(&o.stdout).into(),
        String::from_utf8_lossy(&o.stderr).into(),
    )
}

fn minimal_pdf(text: &str) -> Vec<u8> {
    let stream = format!("BT /F1 12 Tf 72 720 Td ({text}) Tj ET");
    let objs = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>".to_string(),
        format!("<< /Length {} >>\nstream\n{stream}\nendstream", stream.len()),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
    ];
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offs = vec![];
    for (i, o) in objs.iter().enumerate() {
        offs.push(out.len());
        out.extend(format!("{} 0 obj\n{o}\nendobj\n", i + 1).bytes());
    }
    let xref = out.len();
    out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).bytes());
    for o in offs {
        out.extend(format!("{o:010} 00000 n \n").bytes());
    }
    out.extend(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objs.len() + 1
        )
        .bytes(),
    );
    out
}

#[test]
fn full_pipeline_via_cli() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();

    let (ok, out, err) = hvac(d, &["search", "0131M00008P"]);
    assert!(ok, "{err}");
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["results"]["goodman"]["data"]["status"], "found");
    assert_eq!(v["results"]["ferguson"]["data"]["status"], "not_found");
    for sub in [
        &["details", "0131M00008P"][..],
        &["model", "ARUF37C14"],
        &["info"],
    ] {
        assert!(hvac(d, sub).0, "{sub:?}");
    }

    let (ok, out, err) = hvac(d, &["match", "0131M00008P"]);
    assert!(ok, "{err}");
    let m: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert!(
        m["summary"]["total_matches"].as_i64().unwrap() >= 1,
        "{out}"
    );
    assert!(hvac(d, &["xref", "0131M00008P"]).0 && hvac(d, &["replacements", "0131M00008P"]).0);

    let (ok, out, err) = hvac(d, &["enrich", "0131M00008P", "--classifier", "keyword"]);
    assert!(ok, "{err}");
    let e: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert!(!e["all_text_analyzed"].as_array().unwrap().is_empty());
    assert!(e["status"]["is_deprecated"].is_boolean());

    let (ok, out, err) = hvac(d, &["export"]);
    assert!(ok, "{err}");
    assert!(
        out.contains("columns: part, vendor, score, url, fetched_at"),
        "{out}"
    );
    assert!(
        d.join("data/processed/matches.parquet")
            .metadata()
            .unwrap()
            .len()
            > 0
    );

    std::fs::write(
        d.join("parts.json"),
        r#"{"parts":[{"part_number":"0131M00008P","description":"Cap","page_ref":12}]}"#,
    )
    .unwrap();
    let (ok, out, err) = hvac(
        d,
        &[
            "index",
            "ingest",
            "--document",
            "manual.pdf",
            "--parts-json",
            "parts.json",
        ],
    );
    assert!(ok && out.starts_with("ingested 1 parts"), "{out}{err}");
    let (ok, out, _) = hvac(d, &["index", "search", "0131-m00008p"]);
    assert!(
        ok && out.trim() == "0131M00008P\tpage=12\tCap\tmanual.pdf",
        "{out}"
    );

    // Real PDF: native text extraction -> index
    std::fs::write(
        d.join("doc.pdf"),
        minimal_pdf("Capacitor part 0131M00008P dual run forty plus five MFD"),
    )
    .unwrap();
    let (ok, out, err) = hvac(d, &["pdf-ingest", "doc.pdf", "--part", "0131M00008P"]);
    assert!(ok, "{err}");
    let p: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(p["source"], "native", "{out}");
    assert!(p["chars"].as_i64().unwrap() >= 40);

    let (ok, _, err) = hvac(d, &["match", "  "]);
    assert!(!ok && err.contains("non-empty"), "{err}");
}
