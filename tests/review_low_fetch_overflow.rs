//! Review Low (fetch timeout): a finite but huge timeout overflows Duration and must be an error.
use hvac_parts::html_fetch::fetch_html;

#[test]
fn fetch_rejects_an_overflowing_timeout_instead_of_panicking() {
    for bad in [1e300_f64, f64::MAX, 1.9e19] {
        let r = std::panic::catch_unwind(|| fetch_html("http://127.0.0.1:9/", bad, None));
        assert!(
            matches!(r, Ok(Err(_))),
            "timeout {bad:e} must be an error, got {r:?}"
        );
    }
}
