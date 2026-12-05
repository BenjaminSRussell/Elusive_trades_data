//! Phase 2: combine matching with classification into enriched part data.
use crate::classifier::{PartStatusClassifier, Scorer, extract_part_numbers_from_text};
use crate::matcher::PartMatcher;
use crate::util::*;
use anyhow::Result;
use serde_json::{Map, Value, json};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

pub struct PartEnricher<S: Scorer> {
    pub matcher: PartMatcher,
    pub classifier: PartStatusClassifier<S>,
    pub output_dir: PathBuf,
}

impl<S: Scorer> PartEnricher<S> {
    pub fn new(raw: impl AsRef<Path>, out: impl AsRef<Path>, scorer: S) -> Result<Self> {
        Ok(Self {
            matcher: PartMatcher::new(raw, &out)?,
            classifier: PartStatusClassifier::new(scorer),
            output_dir: out.as_ref().into(),
        })
    }

    pub fn enrich_part(&self, part_number: &str) -> Result<Value> {
        let search = self.matcher.search_part(part_number)?;
        let texts = extract_all_text(&search);
        let status_results = self.classify_all_text(&texts);
        let enriched = json!({
            "part_number": part_number,
            "timestamp": iso_now(),
            "search_results": search,
            "status": aggregate_status(&status_results),
            "relationships": self.extract_all_relationships(&search, &status_results),
            "all_text_analyzed": texts,
            "confidence_scores": calculate_confidence_scores(&search, &status_results),
            "data_sources": search["summary"]["apis_with_data"],
        });
        self.save_enriched_data(&enriched, part_number)?;
        Ok(enriched)
    }

    pub fn classify_all_text(&self, texts: &[Value]) -> Vec<Value> {
        texts
            .iter()
            .map(|ti| {
                let text = ti["text"].as_str().unwrap_or("");
                match self.classifier.classify_all(text, 0.5) {
                    Ok(c) => json!({"text_info": ti, "classification": c}),
                    Err(e) => {
                        json!({"text_info": ti, "classification": null, "error": e.to_string()})
                    }
                }
            })
            .collect()
    }

    pub fn extract_all_relationships(&self, search: &Value, status: &[Value]) -> Value {
        let mut cross = search["cross_references"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let mut reps = search["replacements"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let mut compat: Vec<Value> = vec![];
        for r in status {
            let c = &r["classification"];
            if c.is_null() {
                continue;
            }
            let text = r["text_info"]["text"].as_str().unwrap_or("");
            if c["replacement"]["has_replacement_info"].as_bool() == Some(true) {
                let conf = c["replacement"]
                    .get("replacement_confidence")
                    .cloned()
                    .unwrap_or(json!(0.5));
                for pn in extract_part_numbers_from_text(text) {
                    reps.push(
                        json!({"part_number": pn, "source": "classification", "confidence": conf}),
                    );
                }
            }
            if c["compatibility"]["has_compatibility_info"].as_bool() == Some(true) {
                let conf = c["compatibility"]
                    .get("compatibility_confidence")
                    .cloned()
                    .unwrap_or(json!(0.5));
                for pn in extract_part_numbers_from_text(text) {
                    compat.push(
                        json!({"part_number": pn, "source": "classification", "confidence": conf}),
                    );
                }
            }
        }
        cross = dedupe(cross);
        reps = dedupe(reps);
        compat = dedupe(compat);
        json!({"cross_references": cross, "replacements": reps, "compatible_parts": compat})
    }

    fn save_enriched_data(&self, enriched: &Value, part_number: &str) -> Result<()> {
        // Sanitized (Python used the bare normalized string, allowing path traversal).
        let dir = self
            .output_dir
            .join(sanitize_part_token(&normalize_part(part_number)));
        std::fs::create_dir_all(&dir)?;
        write_json(&dir.join(format!("enriched_{}.json", ts_now())), enriched)
    }
}

/// Collect text fields (description/status and nested description fields) from matches.
pub fn extract_all_text(search: &Value) -> Vec<Value> {
    let mut texts = vec![];
    for m in search["matches"].as_array().cloned().unwrap_or_default() {
        let api = m.get("api").cloned().unwrap_or(json!("unknown"));
        let Some(data) = m.get("data").and_then(|d| d.as_object()) else {
            continue;
        };
        for field in ["description", "status"] {
            if let Some(v) = data.get(field) {
                texts.push(
                    json!({"text": py_str(v), "field": field, "api": api, "source": "match_data"}),
                );
            }
        }
        if let Some(Value::Object(nested)) = data.get("data") {
            for key in ["description", "full_description", "notes", "lifecycle"] {
                if let Some(v) = nested.get(key) {
                    texts.push(json!({"text": py_str(v), "field": key, "api": api, "source": "nested_data"}));
                }
            }
        }
    }
    texts
}

fn indicators_of(vote: &Value) -> Vec<Value> {
    for k in [
        "deprecation_indicators",
        "replacement_indicators",
        "compatibility_indicators",
    ] {
        if let Some(a) = vote.get(k).filter(|v| truthy(v)) {
            return a.as_array().cloned().unwrap_or_default();
        }
    }
    vec![]
}

fn average_confidence(votes: &[Value]) -> f64 {
    let (mut total, mut n) = (0.0, 0usize);
    for v in votes {
        for i in indicators_of(v) {
            total += i["confidence"].as_f64().unwrap_or(0.0);
            n += 1;
        }
    }
    if n > 0 { total / n as f64 } else { 0.0 }
}

fn unique_indicators(votes: &[Value]) -> Vec<Value> {
    let mut seen = HashSet::new();
    let mut out = vec![];
    for v in votes {
        for i in indicators_of(v) {
            if seen.insert(py_str(&i["label"])) {
                out.push(i);
            }
        }
    }
    out
}

/// Aggregate per-text classifications into an overall status.
pub fn aggregate_status(results: &[Value]) -> Value {
    let (mut dep, mut rep, mut com) = (vec![], vec![], vec![]);
    for r in results {
        let c = &r["classification"];
        if c.is_null() {
            continue;
        }
        if c["deprecation"]["is_deprecated"].as_bool() == Some(true) {
            dep.push(c["deprecation"].clone());
        }
        if c["replacement"]["has_replacement_info"].as_bool() == Some(true) {
            rep.push(c["replacement"].clone());
        }
        if c["compatibility"]["has_compatibility_info"].as_bool() == Some(true) {
            com.push(c["compatibility"].clone());
        }
    }
    let mut o = Map::new();
    o.insert("is_deprecated".into(), json!(!dep.is_empty()));
    o.insert(
        "deprecation_confidence".into(),
        json!(average_confidence(&dep)),
    );
    o.insert(
        "deprecation_indicators".into(),
        json!(unique_indicators(&dep)),
    );
    o.insert("has_replacement".into(), json!(!rep.is_empty()));
    o.insert(
        "replacement_confidence".into(),
        json!(average_confidence(&rep)),
    );
    o.insert(
        "replacement_indicators".into(),
        json!(unique_indicators(&rep)),
    );
    o.insert("has_compatibility_info".into(), json!(!com.is_empty()));
    o.insert(
        "compatibility_confidence".into(),
        json!(average_confidence(&com)),
    );
    o.insert(
        "compatibility_indicators".into(),
        json!(unique_indicators(&com)),
    );
    Value::Object(o)
}

pub fn dedupe(parts: Vec<Value>) -> Vec<Value> {
    let mut seen = HashSet::new();
    let mut out = vec![];
    for p in parts {
        let id = match &p {
            Value::Object(o) => o
                .get("part_number")
                .map(py_str)
                .unwrap_or_else(|| py_repr(&p)),
            other => py_str(other),
        };
        if seen.insert(id) {
            out.push(p);
        }
    }
    out
}

pub fn calculate_confidence_scores(search: &Value, status: &[Value]) -> Value {
    let len = |k: &str| search[k].as_array().map_or(0, |a| a.len()) as f64;
    let mut confs = vec![];
    for r in status {
        let c = &r["classification"];
        if c.is_null() {
            continue;
        }
        for key in ["deprecation", "replacement", "compatibility"] {
            if let Some(a) = c[key]
                .get(format!("{key}_indicators"))
                .and_then(|v| v.as_array())
            {
                confs.extend(a.iter().map(|i| i["confidence"].as_f64().unwrap_or(0.0)));
            }
        }
    }
    let avg = if confs.is_empty() {
        0.0
    } else {
        confs.iter().sum::<f64>() / confs.len() as f64
    };
    json!({
        "data_availability": (len("matches") / 4.0).min(1.0),
        "classification_confidence": avg,
        "relationship_confidence": ((len("cross_references") + len("replacements")) / 5.0).min(1.0),
    })
}
