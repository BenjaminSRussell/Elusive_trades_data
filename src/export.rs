//! Flatten nested `match_results_*.json` into a Parquet table (polars).
use crate::util::{py_str, truthy};
use anyhow::{Context, Result};
use polars::prelude::*;
use serde_json::Value;
use std::path::{Path, PathBuf};

pub const COLUMNS: [&str; 5] = ["part", "vendor", "score", "url", "fetched_at"];

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub part: String,
    pub vendor: String,
    pub score: Option<f64>,
    pub url: String,
    pub fetched_at: String,
}

fn as_float(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::Bool(b) => Some(*b as u8 as f64),
        Value::String(s) => s.trim().parse::<f64>().ok(),
        _ => None,
    }
}

fn dig_url(p: &Value) -> String {
    if let Value::Object(m) = p {
        for k in ["url", "product_url", "link", "href"] {
            if let Some(Value::String(s)) = m.get(k)
                && !s.trim().is_empty()
            {
                return s.trim().to_string();
            }
        }
        if let Some(d @ Value::Object(_)) = m.get("data") {
            return dig_url(d);
        }
    }
    String::new()
}

fn dig_score(p: &Value) -> Option<f64> {
    if let Value::Object(m) = p {
        for k in ["score", "match_score", "confidence", "similarity"] {
            if let Some(s) = m.get(k).and_then(as_float) {
                return Some(s);
            }
        }
        if let Some(d @ Value::Object(_)) = m.get("data") {
            return dig_score(d);
        }
    }
    None
}

fn first_str(rec: &Value, keys: &[&str]) -> String {
    for k in keys {
        if let Some(v) = rec.get(*k).filter(|v| truthy(v)) {
            return py_str(v).trim().to_string();
        }
    }
    String::new()
}

/// Flatten one match-results document into rows.
pub fn match_record_to_rows(rec: &Value) -> Vec<Row> {
    let part = first_str(rec, &["part_number", "part"]);
    let fetched = rec
        .get("timestamp")
        .filter(|v| truthy(v))
        .or_else(|| rec.get("fetched_at").filter(|v| truthy(v)))
        .map(py_str)
        .unwrap_or_default();
    let mut rows = vec![];
    for m in rec
        .get("matches")
        .and_then(|v| v.as_array())
        .into_iter()
        .flatten()
    {
        if !m.is_object() {
            continue;
        }
        let vendor = first_str(m, &["api", "vendor"]);
        let payload = match m.get("data") {
            Some(d @ Value::Object(_)) => d,
            _ => m,
        };
        let fetched_at = if !fetched.is_empty() {
            fetched.clone()
        } else {
            payload
                .get("fetched_at")
                .filter(|v| truthy(v))
                .map(py_str)
                .unwrap_or_default()
        };
        rows.push(Row {
            part: part.clone(),
            vendor,
            score: dig_score(payload),
            url: dig_url(payload),
            fetched_at,
        });
    }
    rows
}

pub fn iter_match_json_files(dir: &Path) -> Vec<PathBuf> {
    if !dir.exists() {
        return vec![];
    }
    let mut v: Vec<PathBuf> = walkdir::WalkDir::new(dir)
        .into_iter()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_file())
        .map(|e| e.into_path())
        .filter(|p| {
            let n = p.file_name().unwrap().to_string_lossy();
            n.starts_with("match_results_") && n.ends_with(".json")
        })
        .collect();
    v.sort_by(|a, b| a.components().cmp(b.components()));
    v
}

pub fn collect_rows(dir: &Path) -> Vec<Row> {
    let mut rows = vec![];
    for p in iter_match_json_files(dir) {
        if let Ok(s) = std::fs::read_to_string(&p)
            && let Ok(v @ Value::Object(_)) = serde_json::from_str::<Value>(&s)
        {
            rows.extend(match_record_to_rows(&v));
        }
    }
    rows
}

pub fn rows_to_df(rows: &[Row]) -> Result<DataFrame> {
    Ok(df!(
        "part" => rows.iter().map(|r| r.part.as_str()).collect::<Vec<_>>(),
        "vendor" => rows.iter().map(|r| r.vendor.as_str()).collect::<Vec<_>>(),
        "score" => rows.iter().map(|r| r.score).collect::<Vec<Option<f64>>>(),
        "url" => rows.iter().map(|r| r.url.as_str()).collect::<Vec<_>>(),
        "fetched_at" => rows.iter().map(|r| r.fetched_at.as_str()).collect::<Vec<_>>(),
    )?)
}

pub fn write_parquet(rows: &[Row], out: &Path) -> Result<()> {
    if let Some(p) = out.parent() {
        std::fs::create_dir_all(p)?;
    }
    let mut df = rows_to_df(rows)?;
    let f = std::fs::File::create(out).with_context(|| format!("creating {}", out.display()))?;
    ParquetWriter::new(f).finish(&mut df)?;
    Ok(())
}

pub fn read_parquet(path: &Path) -> Result<DataFrame> {
    Ok(ParquetReader::new(std::fs::File::open(path)?).finish()?)
}

/// Export; returns the number of rows written.
pub fn export_matches(processed: &Path, out: &Path) -> Result<usize> {
    let rows = collect_rows(processed);
    write_parquet(&rows, out)?;
    Ok(rows.len())
}
