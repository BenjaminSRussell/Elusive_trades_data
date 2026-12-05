//! BART zero-shot parity vs the real HuggingFace pipeline (golden scores from Python/transformers).
//! Needs the model (HVAC_BART_DIR or HF cache); set HVAC_REQUIRE_MODEL=1 to fail instead of skip.
#![cfg(feature = "zeroshot")]
mod common;
use hvac_parts::bart::BartZeroShot;
use hvac_parts::classifier::{
    COMPATIBILITY_LABELS, DEPRECATION_LABELS, REPLACEMENT_LABELS, Scorer,
};

#[test]
fn bart_scores_match_transformers() {
    let Some(dir) = BartZeroShot::find_model_dir() else {
        assert!(
            std::env::var("HVAC_REQUIRE_MODEL").is_err(),
            "model required but not found"
        );
        eprintln!("SKIP: bart-large-mnli not available");
        return;
    };
    let m = BartZeroShot::load(&dir).unwrap();
    let mut worst = 0.0f64;
    for case in common::golden("zeroshot.json").as_array().unwrap() {
        let labels: Vec<&str> = match case["set"].as_str().unwrap() {
            "dep" => DEPRECATION_LABELS.to_vec(),
            "rep" => REPLACEMENT_LABELS.to_vec(),
            _ => COMPATIBILITY_LABELS.to_vec(),
        };
        let got = m.score(case["text"].as_str().unwrap(), &labels).unwrap();
        let want_labels: Vec<&str> = case["labels"]
            .as_array()
            .unwrap()
            .iter()
            .map(|l| l.as_str().unwrap())
            .collect();
        let want_scores: Vec<f64> = case["scores"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s.as_f64().unwrap())
            .collect();
        for (i, (l, s)) in got.iter().enumerate() {
            worst = worst.max((s - want_scores[i]).abs());
            assert!(
                (s - want_scores[i]).abs() < 1e-3,
                "{} / {}: {l} {s} vs {} {}",
                case["text"],
                case["set"],
                want_labels[i],
                want_scores[i]
            );
            // same label ranking except among near-ties
            if (want_scores[i] - want_scores.get(i + 1).copied().unwrap_or(-1.0)).abs() > 1e-3 {
                assert_eq!(l, want_labels[i], "label order for {}", case["text"]);
            }
        }
    }
    eprintln!("max abs score diff vs transformers: {worst:e}");
}
