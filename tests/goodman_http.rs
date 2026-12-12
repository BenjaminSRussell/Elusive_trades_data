//! Goodman live-HTTP path against a local server replaying the same responses the Python golden used.
mod common;
use common::*;
use hvac_parts::base::Adapter;
use hvac_parts::vendors::{Vendor, VendorApi};
use serde_json::{Value, json};
use std::io::{Read, Write};

fn server() -> String {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let Ok(mut s) = s else { continue };
            let mut buf = [0u8; 4096];
            let n = s.read(&mut buf).unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]).to_string();
            let line = req.lines().next().unwrap_or("");
            assert!(
                line.contains("/parts/search?partNumber="),
                "unexpected request {line}"
            );
            let pn = line
                .split("partNumber=")
                .nth(1)
                .unwrap()
                .split(' ')
                .next()
                .unwrap();
            let (code, body, ct) = match pn {
                "OK" => (
                    200,
                    r#"{"part_number":"OK","description":"Cap","status":"active"}"#,
                    "application/json",
                ),
                "NOSTATUS" => (
                    200,
                    r#"{"part_number":"NOSTATUS","description":"d"}"#,
                    "application/json",
                ),
                "LIST" => (200, "[1,2]", "application/json"),
                "MISSING" => (404, "{}", "application/json"),
                "BOOM" => (500, "{}", "application/json"),
                _ => (200, "not json", "text/plain"),
            };
            let _ = write!(
                s,
                "HTTP/1.1 {code} X\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    format!("http://{addr}")
}

#[test]
fn goodman_live_matches_python() {
    unsafe {
        std::env::set_var("ACQUISITION_MODE", "live");
        std::env::set_var("VENDOR_RPM", "100000");
    }
    let tmp = tempfile::tempdir().unwrap();
    let mut api = VendorApi::new(Vendor::Goodman, tmp.path()).unwrap();
    api.base_url = server();
    let g = golden("goodman_http.json");
    let norm = |mut v: Value| {
        if v.get("error").is_some() {
            v["error"] = json!("<err>");
        }
        v
    };
    for pn in ["OK", "NOSTATUS", "LIST", "MISSING", "BOOM", "BADJSON"] {
        assert_parity(&norm(api.search_by_part_number(pn).unwrap()), &g[pn], pn);
    }
    api.base_url = "http://127.0.0.1:1".into();
    assert_parity(
        &norm(api.search_by_part_number("DOWN").unwrap()),
        &g["DOWN"],
        "DOWN",
    );
}
