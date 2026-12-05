//! Phase 2: find a part number inside Phase 1 outputs and extract relationships.
use crate::util::*;
use anyhow::{Result, bail};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

pub struct PartMatcher {
    pub raw_data_dir: PathBuf,
    pub output_dir: PathBuf,
}

fn sorted_entries(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|r| r.filter_map(|e| e.ok().map(|e| e.path())).collect())
        .unwrap_or_default();
    v.sort_by(|a, b| a.file_name().cmp(&b.file_name()));
    v
}

impl PartMatcher {
    pub fn new(raw: impl AsRef<Path>, out: impl AsRef<Path>) -> Result<Self> {
        std::fs::create_dir_all(out.as_ref())?;
        Ok(Self {
            raw_data_dir: raw.as_ref().into(),
            output_dir: out.as_ref().into(),
        })
    }

    pub fn normalize_part_number(s: &str) -> String {
        normalize_part(s)
    }

    pub fn safe_part_dirname(p: &str) -> String {
        sanitize_part_token(p)
    }

    pub fn search_part(&self, part_number: &str) -> Result<Value> {
        if part_number.trim().is_empty() {
            bail!("part_number must be a non-empty string");
        }
        let mut matches: Vec<Value> = vec![];
        let mut apis_with_data: Vec<Value> = vec![];
        let mut results = json!({
            "part_number": part_number, "timestamp": iso_now(),
            "matches": [], "cross_references": [], "replacements": [],
            "summary": {"total_matches": 0, "apis_with_data": [], "has_replacement": false, "is_deprecated": false}
        });
        if !self.raw_data_dir.exists() {
            return Ok(results);
        }
        for api_dir in sorted_entries(&self.raw_data_dir) {
            if !api_dir.is_dir() {
                continue;
            }
            let found = self.search_in_api_data(&api_dir, part_number);
            if !found.is_empty() {
                matches.extend(found);
                apis_with_data.push(json!(api_dir.file_name().unwrap().to_string_lossy()));
            }
        }
        results["summary"]["total_matches"] = json!(matches.len());
        results["summary"]["apis_with_data"] = Value::Array(apis_with_data);
        results["matches"] = Value::Array(matches);
        extract_relationships(&mut results);
        self.save_match_results(&results, part_number)?;
        Ok(results)
    }

    fn search_in_api_data(&self, api_dir: &Path, part_number: &str) -> Vec<Value> {
        let mut out = vec![];
        // Newest session directory only (avoid duplicate historical matches). Deviation from the
        // Python original: empty sessions (created by every adapter construction) are skipped, so
        // a later `info`/`model` run no longer hides earlier results.
        let has_json = |d: &Path| {
            sorted_entries(d)
                .iter()
                .any(|f| f.extension().and_then(|e| e.to_str()) == Some("json"))
        };
        let mut sessions: Vec<PathBuf> = sorted_entries(api_dir)
            .into_iter()
            .filter(|p| p.is_dir() && has_json(p))
            .collect();
        sessions.reverse();
        let Some(session) = sessions.first() else {
            return out;
        };
        for f in sorted_entries(session) {
            if f.extension().and_then(|e| e.to_str()) != Some("json") || !f.is_file() {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&f) else {
                continue;
            };
            let Ok(data) = serde_json::from_str::<Value>(&text) else {
                continue;
            };
            if contains_part_number(&data, &normalize_part(part_number)) {
                out.push(json!({
                    "api": api_dir.file_name().unwrap().to_string_lossy(),
                    "session": session.file_name().unwrap().to_string_lossy(),
                    "file": f.file_name().unwrap().to_string_lossy(),
                    "data": data
                }));
            }
        }
        out
    }

    pub fn find_cross_references(&self, part_number: &str) -> Result<Value> {
        let r = self.search_part(part_number)?;
        let refs = r["cross_references"].clone();
        Ok(json!({"source_part": part_number, "timestamp": iso_now(),
            "total_found": refs.as_array().map_or(0, |a| a.len()), "cross_references": refs}))
    }

    pub fn find_replacements(&self, part_number: &str) -> Result<Value> {
        let r = self.search_part(part_number)?;
        let reps = r["replacements"].clone();
        Ok(json!({"original_part": part_number, "timestamp": iso_now(),
            "replacements": reps, "has_replacement": r["summary"]["has_replacement"],
            "total_found": reps.as_array().map_or(0, |a| a.len())}))
    }

    fn save_match_results(&self, results: &Value, part_number: &str) -> Result<()> {
        let dir = self.output_dir.join(Self::safe_part_dirname(part_number));
        std::fs::create_dir_all(&dir)?;
        write_json(
            &dir.join(format!("match_results_{}.json", ts_now())),
            results,
        )
    }

    pub fn get_part_history(&self, part_number: &str) -> Vec<Value> {
        let dir = self.output_dir.join(Self::safe_part_dirname(part_number));
        if !dir.exists() {
            return vec![];
        }
        sorted_entries(&dir)
            .into_iter()
            .filter(|p| {
                let n = p.file_name().unwrap().to_string_lossy();
                n.starts_with("match_results_") && n.ends_with(".json")
            })
            .filter_map(|p| serde_json::from_str(&std::fs::read_to_string(p).ok()?).ok())
            .collect()
    }
}

/// Recursively check if `data` holds a string equal (after normalization) to `normalized_search`.
/// Object keys are ignored; only values are compared.
pub fn contains_part_number(data: &Value, normalized_search: &str) -> bool {
    match data {
        Value::Object(m) => m
            .values()
            .any(|v| contains_part_number(v, normalized_search)),
        Value::Array(a) => a.iter().any(|v| contains_part_number(v, normalized_search)),
        Value::String(s) => normalize_part(s) == normalized_search,
        _ => false,
    }
}

fn extend_py(target: &mut Vec<Value>, v: &Value) {
    match v {
        Value::Array(a) => target.extend(a.iter().cloned()),
        Value::String(s) => target.extend(s.chars().map(|c| json!(c.to_string()))),
        Value::Object(o) => target.extend(o.keys().map(|k| json!(k))),
        _ => {}
    }
}

/// Populate `cross_references`, `replacements` and `summary.has_replacement` from matches.
pub fn extract_relationships(results: &mut Value) {
    let mut cross: Vec<Value> = vec![];
    let mut reps: Vec<Value> = vec![];
    let mut has_rep = results["summary"]["has_replacement"]
        .as_bool()
        .unwrap_or(false);
    for m in results["matches"].as_array().cloned().unwrap_or_default() {
        let data = m.get("data").cloned().unwrap_or(json!({}));
        let mut layers = vec![data.clone()];
        if let Some(n @ Value::Object(_)) = data.get("data") {
            layers.push(n.clone());
        }
        for layer in layers {
            let Value::Object(l) = &layer else { continue };
            if let Some(Value::Array(a)) = l.get("cross_references") {
                cross.extend(a.iter().cloned());
            }
            if l.contains_key("replaces") || l.contains_key("replacements") {
                let r = l.get("replaces").or_else(|| l.get("replacements")).unwrap();
                if truthy(r) {
                    extend_py(&mut reps, r);
                    has_rep = true;
                }
            }
            if l.contains_key("replaced_by") || l.contains_key("superseded_by") {
                let rb = l
                    .get("replaced_by")
                    .filter(|v| truthy(v))
                    .or_else(|| l.get("superseded_by"));
                if let Some(rb) = rb.filter(|v| truthy(v)) {
                    reps.push(json!({"type": "replaced_by", "part_number": rb}));
                    has_rep = true;
                }
            }
        }
    }
    results["cross_references"] = Value::Array(cross);
    results["replacements"] = Value::Array(reps);
    results["summary"]["has_replacement"] = json!(has_rep);
}
