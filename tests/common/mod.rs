#![allow(dead_code)]
use serde_json::{Value, json};
use std::path::PathBuf;

pub fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}
pub fn golden(name: &str) -> Value {
    serde_json::from_str(&std::fs::read_to_string(root().join("parity/golden").join(name)).unwrap())
        .unwrap()
}
pub fn fixtures() -> PathBuf {
    root().join("parity/fixtures")
}

const SCRUB: [&str; 5] = [
    "timestamp",
    "fetched_at",
    "session_timestamp",
    "output_dir",
    "indexed_at",
];
pub fn scrub(v: &Value) -> Value {
    match v {
        Value::Object(m) => Value::Object(
            m.iter()
                .map(|(k, x)| {
                    (
                        k.clone(),
                        if SCRUB.contains(&k.as_str()) {
                            json!("<scrubbed>")
                        } else {
                            scrub(x)
                        },
                    )
                })
                .collect(),
        ),
        Value::Array(a) => Value::Array(a.iter().map(scrub).collect()),
        o => o.clone(),
    }
}

/// Structural equality; floats compared with relative tolerance 1e-9. Key order ignored.
pub fn approx_eq(a: &Value, b: &Value, path: &str) -> Result<(), String> {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => {
            let (x, y) = (x.as_f64().unwrap(), y.as_f64().unwrap());
            if (x - y).abs() <= 1e-9 * x.abs().max(y.abs()).max(1.0) {
                Ok(())
            } else {
                Err(format!("{path}: {x} != {y}"))
            }
        }
        (Value::Object(x), Value::Object(y)) => {
            let kx: std::collections::BTreeSet<_> = x.keys().collect();
            let ky: std::collections::BTreeSet<_> = y.keys().collect();
            if kx != ky {
                return Err(format!("{path}: keys differ: rust={kx:?} python={ky:?}"));
            }
            for k in x.keys() {
                approx_eq(&x[k], &y[k], &format!("{path}.{k}"))?;
            }
            Ok(())
        }
        (Value::Array(x), Value::Array(y)) => {
            if x.len() != y.len() {
                return Err(format!("{path}: len {} != {}", x.len(), y.len()));
            }
            for (i, (p, q)) in x.iter().zip(y).enumerate() {
                approx_eq(p, q, &format!("{path}[{i}]"))?;
            }
            Ok(())
        }
        _ if a == b => Ok(()),
        _ => Err(format!("{path}: {a} != {b}")),
    }
}

pub fn assert_parity(rust: &Value, golden: &Value, what: &str) {
    if let Err(e) = approx_eq(&scrub(rust), golden, "$") {
        panic!("parity mismatch in {what}: {e}");
    }
}
