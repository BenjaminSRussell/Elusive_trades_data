//! Part-status classification with a pluggable scoring backend.
//!
//! The Python original delegated to a HuggingFace zero-shot model (`facebook/bart-large-mnli`).
//! That model is not ported: `Backend::Unavailable` reproduces the Python behaviour when
//! `transformers` is not installed (every classification errors), and `Backend::Keyword`
//! is a new, offline, deterministic alternative. Thresholding/aggregation logic is ported 1:1.
use crate::util::iso_now;
use anyhow::{Result, bail};
use regex::Regex;
use serde_json::{Map, Value, json};
use std::collections::BTreeSet;
use std::sync::LazyLock;

pub const DEPRECATION_LABELS: [&str; 6] = [
    "discontinued",
    "deprecated",
    "obsolete",
    "no longer available",
    "end of life",
    "phased out",
];
pub const REPLACEMENT_LABELS: [&str; 6] = [
    "replaced by",
    "superseded by",
    "supersedes",
    "alternative",
    "substitute",
    "updated to",
];
pub const COMPATIBILITY_LABELS: [&str; 5] = [
    "compatible with",
    "equivalent to",
    "interchangeable with",
    "cross-reference",
    "same as",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backend {
    /// Mirrors Python without `transformers`: every call fails.
    Unavailable,
    /// Offline keyword scorer (new; not a parity feature).
    Keyword,
}

/// Anything that can score `text` against candidate labels (multi-label, scores in 0..=1).
pub trait Scorer {
    fn score(&self, text: &str, labels: &[&str]) -> Result<Vec<(String, f64)>>;
}

impl Scorer for Backend {
    fn score(&self, text: &str, labels: &[&str]) -> Result<Vec<(String, f64)>> {
        match self {
            Backend::Unavailable => {
                bail!("transformers library not installed; zero-shot model unavailable")
            }
            Backend::Keyword => {
                let t = text.to_lowercase();
                let mut v: Vec<(String, f64)> = labels
                    .iter()
                    .map(|l| (l.to_string(), if t.contains(l) { 0.9 } else { 0.05 }))
                    .collect();
                v.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap());
                Ok(v)
            }
        }
    }
}

impl<T: Scorer + ?Sized> Scorer for Box<T> {
    fn score(&self, text: &str, labels: &[&str]) -> Result<Vec<(String, f64)>> {
        (**self).score(text, labels)
    }
}
impl<T: Scorer + ?Sized> Scorer for std::sync::Arc<T> {
    fn score(&self, text: &str, labels: &[&str]) -> Result<Vec<(String, f64)>> {
        (**self).score(text, labels)
    }
}

/// The original's default: bart-large-mnli when the model is available, otherwise every
/// classification errors (Python without `transformers`). The model is loaded once per process.
pub fn auto_scorer() -> std::sync::Arc<dyn Scorer + Send + Sync> {
    static AUTO: std::sync::OnceLock<std::sync::Arc<dyn Scorer + Send + Sync>> =
        std::sync::OnceLock::new();
    AUTO.get_or_init(|| {
        #[cfg(feature = "zeroshot")]
        if let Ok(b) = crate::bart::BartZeroShot::from_default_location() {
            return std::sync::Arc::new(b);
        }
        std::sync::Arc::new(Backend::Unavailable)
    })
    .clone()
}

pub struct PartStatusClassifier<S: Scorer = Backend> {
    pub scorer: S,
}

impl<S: Scorer> PartStatusClassifier<S> {
    pub fn new(scorer: S) -> Self {
        Self { scorer }
    }

    fn classify(
        &self,
        text: &str,
        threshold: f64,
        labels: &[&str],
        flag: &str,
        ind: &str,
    ) -> Result<Value> {
        let scored = self.scorer.score(text, labels)?;
        let indicators: Vec<Value> = scored
            .iter()
            .filter(|(_, s)| *s >= threshold)
            .map(|(l, s)| json!({"label": l, "confidence": s}))
            .collect();
        let mut all = Map::new();
        for (l, s) in &scored {
            all.insert(l.clone(), json!(s));
        }
        let mut o = Map::new();
        o.insert("text".into(), json!(text));
        o.insert(flag.into(), json!(!indicators.is_empty()));
        o.insert(ind.into(), Value::Array(indicators));
        o.insert("all_scores".into(), Value::Object(all));
        o.insert("threshold".into(), json!(threshold));
        o.insert("timestamp".into(), json!(iso_now()));
        Ok(Value::Object(o))
    }

    pub fn classify_deprecation_status(&self, text: &str, t: f64) -> Result<Value> {
        self.classify(
            text,
            t,
            &DEPRECATION_LABELS,
            "is_deprecated",
            "deprecation_indicators",
        )
    }
    pub fn classify_replacement_info(&self, text: &str, t: f64) -> Result<Value> {
        self.classify(
            text,
            t,
            &REPLACEMENT_LABELS,
            "has_replacement_info",
            "replacement_indicators",
        )
    }
    pub fn classify_compatibility(&self, text: &str, t: f64) -> Result<Value> {
        self.classify(
            text,
            t,
            &COMPATIBILITY_LABELS,
            "has_compatibility_info",
            "compatibility_indicators",
        )
    }
    pub fn classify_all(&self, text: &str, t: f64) -> Result<Value> {
        Ok(json!({
            "text": text,
            "deprecation": self.classify_deprecation_status(text, t)?,
            "replacement": self.classify_replacement_info(text, t)?,
            "compatibility": self.classify_compatibility(text, t)?,
            "timestamp": iso_now()
        }))
    }
}

static PATTERNS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    [
        r"\b[A-Z0-9]{6,15}\b",
        r"\b[A-Z]+\d+[A-Z]*\d*\b",
        r"\b\d+[A-Z]+\d+\b",
        r"\b[A-Z]\d{3,}[A-Z]*\d*\b",
    ]
    .iter()
    .map(|p| Regex::new(p).unwrap())
    .collect()
});

/// Extract candidate part numbers (sorted, unique). Python returned an unordered set.
pub fn extract_part_numbers_from_text(text: &str) -> Vec<String> {
    let common = [
        "THE", "AND", "FOR", "WITH", "THIS", "THAT", "FROM", "HAVE", "BEEN",
    ];
    let mut set = BTreeSet::new();
    for p in PATTERNS.iter() {
        for m in p.find_iter(text) {
            set.insert(m.as_str().to_string());
        }
    }
    set.into_iter()
        .filter(|s| !common.contains(&s.as_str()))
        .collect()
}
