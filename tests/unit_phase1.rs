//! Ports of the Python phase-1 unit/integration tests (rate limiter, base adapter, mock mode, html fetch).
use hvac_parts::base::{Adapter, Base, RateLimiter};
use hvac_parts::orchestrator::Orchestrator;
use hvac_parts::vendors::{Vendor, VendorApi};
use serde_json::json;
use std::sync::{Arc, Mutex};
use std::time::Duration;

fn rec_sleep(lim: &mut RateLimiter) -> Arc<Mutex<Vec<f64>>> {
    let log = Arc::new(Mutex::new(vec![]));
    let l = log.clone();
    lim.sleep = Box::new(move |d| l.lock().unwrap().push(d.as_secs_f64()));
    log
}

#[test]
fn rpm_delays_second_call() {
    let mut lim = RateLimiter::new(Some(60.0), 3);
    let log = rec_sleep(&mut lim);
    lim.wait_turn();
    lim.wait_turn();
    let s = log.lock().unwrap();
    assert!(!s.is_empty() && s[0] > 0.0 && s[0] <= 1.0);
}

#[test]
fn http_429_backs_off_then_succeeds() {
    let mut lim = RateLimiter::new(Some(1000.0), 3);
    let log = rec_sleep(&mut lim);
    let mut n = 0;
    let status = lim.request_with_retry(|| {
        n += 1;
        (
            if n < 3 { 429 } else { 200 },
            if n < 3 { 429u16 } else { 200 },
        )
    });
    assert_eq!((status, n), (200, 3));
    let backoffs: Vec<f64> = log
        .lock()
        .unwrap()
        .iter()
        .copied()
        .filter(|d| *d >= 1.0)
        .collect();
    assert_eq!(backoffs, vec![1.0, 2.0]);
}

#[test]
fn http_429_gives_up_after_max_retries() {
    let mut lim = RateLimiter::new(Some(1000.0), 2);
    lim.max_retries = 2;
    rec_sleep(&mut lim);
    let mut n = 0;
    let s = lim.request_with_retry(|| {
        n += 1;
        (429, 429u16)
    });
    assert_eq!((s, n), (429, 3));
}

#[test]
fn base_save_load_and_traversal() {
    unsafe { std::env::set_var("ACQUISITION_MODE", "mock") };
    let tmp = tempfile::tempdir().unwrap();
    let b = Base::new("concrete", tmp.path()).unwrap();
    assert!(tmp.path().join("concrete").is_dir());
    let p = b
        .save_response(&json!({"part_number": "TEST123"}), "test_part")
        .unwrap();
    assert_eq!(p.extension().unwrap(), "json");
    let loaded = b.load_response("test_part").unwrap().unwrap();
    assert_eq!(loaded["part_number"], "TEST123");
    assert_eq!(loaded["source"], "mock");
    assert!(loaded["fetched_at"].as_str().unwrap().ends_with('Z'));
    assert!(b.load_response("nonexistent").unwrap().is_none());
    // Traversal attempts are neutralised into a safe file name inside the session dir.
    let p = b.save_response(&json!({}), "../../evil").unwrap();
    assert!(p.starts_with(&b.api_output_dir));
    assert_eq!(b.api_info(vec!["e".into()])["name"], "concrete");
}

#[test]
fn mock_mode_never_invents_unknown_parts() {
    unsafe { std::env::set_var("ACQUISITION_MODE", "mock") };
    let tmp = tempfile::tempdir().unwrap();
    for v in Vendor::ALL {
        let a = VendorApi::new(v, tmp.path()).unwrap();
        let miss = a.search_by_part_number("DOES-NOT-EXIST").unwrap();
        assert_eq!(miss["status"], "not_found", "{v:?}");
        assert!(miss["data"].is_null());
        let hit = a.search_by_part_number("0131M00008P");
        let hit = hit.unwrap();
        assert!(hit["status"] == "found" || v != Vendor::Goodman);
        assert_eq!(
            a.get_available_endpoints().len(),
            if matches!(v, Vendor::Goodman | Vendor::Johnstone) {
                4
            } else {
                3
            }
        );
    }
}

#[test]
fn orchestrator_isolates_unknown_api_names() {
    unsafe { std::env::set_var("ACQUISITION_MODE", "mock") };
    let tmp = tempfile::tempdir().unwrap();
    let o = Orchestrator::new(tmp.path()).unwrap();
    let r = o.search_specific_apis("X", &["nosuch".into()]);
    assert_eq!(r["results"]["nosuch"]["status"], "error");
    assert_eq!(o.get_api_info()["total_apis"], 4);
}

#[test]
fn concurrent_searches_share_one_orchestrator() {
    unsafe { std::env::set_var("ACQUISITION_MODE", "mock") };
    let tmp = tempfile::tempdir().unwrap();
    let o = Arc::new(Orchestrator::new(tmp.path()).unwrap());
    let handles: Vec<_> = (0..8)
        .map(|i| {
            let o = o.clone();
            std::thread::spawn(move || o.search_all_apis(&format!("PART{i}")).unwrap())
        })
        .collect();
    for (i, h) in handles.into_iter().enumerate() {
        let r = h.join().unwrap();
        assert_eq!(r["part_number"], format!("PART{i}"));
        assert_eq!(r["results"].as_object().unwrap().len(), 4);
    }
}

// --- html fetch against a local server -------------------------------------------------
fn serve_once(body: &'static str) -> String {
    use std::io::{Read, Write};
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap();
    std::thread::spawn(move || {
        for _ in 0..2 {
            if let Ok((mut s, _)) = l.accept() {
                let mut buf = [0u8; 2048];
                let _ = s.read(&mut buf);
                let _ = write!(
                    s,
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
            }
        }
    });
    format!("http://{addr}/page")
}

#[test]
fn html_fetch_http_fallback_and_splash() {
    unsafe { std::env::remove_var("SPLASH_URL") };
    assert!(!hvac_parts::html_fetch::splash_enabled());
    let url = serve_once("<html>hello</html>");
    let r = hvac_parts::html_fetch::fetch_html(&url, 5.0, None).unwrap();
    assert_eq!(
        (
            r["status_code"].as_i64(),
            r["html"].as_str(),
            r["splash"].as_bool()
        ),
        (Some(200), Some("<html>hello</html>"), Some(false))
    );
    // Splash mode talks to SPLASH_URL's /render.html
    let splash = serve_once("<html>rendered</html>");
    unsafe { std::env::set_var("SPLASH_URL", splash.trim_end_matches("/page")) };
    let r = hvac_parts::html_fetch::fetch_html("http://example.invalid/", 5.0, None).unwrap();
    unsafe { std::env::remove_var("SPLASH_URL") };
    assert_eq!(
        (r["backend"].as_str(), r["html"].as_str()),
        (Some("splash"), Some("<html>rendered</html>"))
    );
    assert!(
        hvac_parts::html_fetch::splash_script("wait_for_element.lua")
            .unwrap()
            .contains("function")
    );
    let _ = Duration::from_secs(0);
}
