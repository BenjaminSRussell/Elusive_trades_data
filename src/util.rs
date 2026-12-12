//! Small helpers mirroring Python semantics (truthiness, str/repr, timestamps, safe names).
use regex::Regex;
use serde_json::Value;
use std::sync::LazyLock;

static WS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").unwrap());
static UNSAFE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^A-Za-z0-9._-]+").unwrap());
static NORM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\s\-]").unwrap());

/// Sanitize user-supplied part/model numbers for use as a single path segment.
pub fn sanitize_part_token(value: &str) -> String {
    sanitize_with(value, 120, "UNKNOWN")
}

pub fn sanitize_with(value: &str, max_len: usize, empty: &str) -> String {
    let text = value.trim();
    if text.is_empty() {
        return empty.to_string();
    }
    let text = WS.replace_all(text, "_").into_owned();
    let text = text.replace(['/', '\\'], "_").replace("..", "_");
    let text = UNSAFE.replace_all(&text, "_").into_owned();
    let mut text = text.trim_matches(|c| c == '.' || c == '_').to_string();
    if text.is_empty() {
        text = empty.to_string();
    }
    if text == "." || text == ".." {
        text = empty.to_string();
    }
    text.chars().take(max_len).collect()
}

/// Normalize a part number for comparison (strip whitespace/dashes, upper-case).
pub fn normalize_part(s: &str) -> String {
    NORM.replace_all(s, "").to_uppercase()
}

/// Python truthiness of a JSON value.
pub fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().map(|f| f != 0.0).unwrap_or(true),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

fn py_float(f: f64) -> String {
    if f.is_nan() {
        "nan".into()
    } else if f.is_infinite() {
        if f > 0.0 { "inf".into() } else { "-inf".into() }
    } else if f.fract() == 0.0 && f.abs() < 1e16 {
        format!("{f:.1}")
    } else {
        format!("{f}")
    }
}

fn py_str_repr(s: &str) -> String {
    let quote = if s.contains('\'') && !s.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut out = String::new();
    out.push(quote);
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == quote => {
                out.push('\\');
                out.push(c)
            }
            c => out.push(c),
        }
    }
    out.push(quote);
    out
}

/// Python `repr()` of a JSON-derived value.
pub fn py_repr(v: &Value) -> String {
    match v {
        Value::Null => "None".into(),
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        Value::Number(n) => {
            if n.is_f64() {
                py_float(n.as_f64().unwrap())
            } else {
                n.to_string()
            }
        }
        Value::String(s) => py_str_repr(s),
        Value::Array(a) => format!("[{}]", a.iter().map(py_repr).collect::<Vec<_>>().join(", ")),
        Value::Object(o) => format!(
            "{{{}}}",
            o.iter()
                .map(|(k, v)| format!("{}: {}", py_str_repr(k), py_repr(v)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

/// Python `str()` of a JSON-derived value.
pub fn py_str(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => py_repr(other),
    }
}

/// `datetime.now().isoformat()` (local, microseconds).
pub fn iso_now() -> String {
    chrono::Local::now()
        .format("%Y-%m-%dT%H:%M:%S%.6f")
        .to_string()
}

/// `datetime.now().strftime("%Y%m%d_%H%M%S")`.
pub fn ts_now() -> String {
    chrono::Local::now().format("%Y%m%d_%H%M%S").to_string()
}

/// UTC timestamp with seconds precision and trailing Z.
pub fn utc_now_z() -> String {
    chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

/// Write JSON like Python's `json.dump(indent=2, ensure_ascii=False)`.
pub fn write_json(path: &std::path::Path, v: &Value) -> anyhow::Result<()> {
    std::fs::write(path, serde_json::to_string_pretty(v)?)?;
    Ok(())
}
