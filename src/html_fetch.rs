//! HTML fetch helpers: optional Splash, plain HTTP fallback.
use anyhow::Result;
use serde_json::{Value, json};
use std::time::Duration;

pub fn splash_enabled() -> bool {
    std::env::var("SPLASH_URL")
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false)
}

/// Lua scripts shipped for Splash.
pub fn splash_script(name: &str) -> Option<&'static str> {
    match name {
        "click_tab_and_scroll.lua" => {
            Some(include_str!("../splash_scripts/click_tab_and_scroll.lua"))
        }
        "wait_for_element.lua" => Some(include_str!("../splash_scripts/wait_for_element.lua")),
        _ => None,
    }
}

pub fn fetch_html(url: &str, timeout: f64, lua_script: Option<&str>) -> Result<Value> {
    // Duration::from_secs_f64 panics on a negative, NaN, infinite or overflowing value (the Splash
    // client adds 5 s); refuse those as an error.
    anyhow::ensure!(
        timeout > 0.0 && Duration::try_from_secs_f64(timeout + 5.0).is_ok(),
        "timeout must be a positive number of seconds, got {timeout}"
    );
    if splash_enabled() {
        fetch_via_splash(url, timeout, lua_script)
    } else {
        fetch_via_http(url, timeout)
    }
}

fn fetch_via_http(url: &str, timeout: f64) -> Result<Value> {
    let c = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs_f64(timeout))
        .build()?;
    let r = c.get(url).send()?;
    let (final_url, status) = (r.url().to_string(), r.status().as_u16());
    Ok(
        json!({"url": final_url, "status_code": status, "html": r.text()?, "backend": "reqwest", "splash": false}),
    )
}

fn fetch_via_splash(url: &str, timeout: f64, lua: Option<&str>) -> Result<Value> {
    let base = std::env::var("SPLASH_URL")?
        .trim_end_matches('/')
        .to_string();
    let c = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs_f64(timeout + 5.0))
        .build()?;
    let (status, html) = if let Some(name) = lua {
        let src =
            splash_script(name).ok_or_else(|| anyhow::anyhow!("unknown splash script {name}"))?;
        let r = c
            .post(format!("{base}/execute"))
            .json(&json!({"lua_source": src, "url": url, "timeout": timeout}))
            .send()?;
        let status = r.status().as_u16();
        let is_json = r
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.starts_with("application/json"));
        let text = r.text()?;
        let html = if is_json {
            serde_json::from_str::<Value>(&text)
                .ok()
                .and_then(|v| v.get("html").and_then(|h| h.as_str().map(String::from)))
                .unwrap_or(text)
        } else {
            text
        };
        (status, html)
    } else {
        let r = c
            .get(format!("{base}/render.html"))
            .query(&[("url", url), ("timeout", &(timeout as i64).to_string())])
            .send()?;
        (r.status().as_u16(), r.text()?)
    };
    Ok(
        json!({"url": url, "status_code": status, "html": html, "backend": "splash", "splash": true, "lua_script": lua}),
    )
}
