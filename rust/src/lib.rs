//! Rust port of the Phase 2 matching core (`phase2_matching/matcher.py`) and the
//! filename sanitizer (`phase1_acquisition/safe_names.py`).
//!
//! Phase 1 of the migration covers the deterministic, I/O-light pieces:
//! * [`safe_names::sanitize_part_token`] for filesystem-safe path segments.
//! * [`matcher::normalize_part_number`] and [`matcher::contains_part_number`]
//!   for comparing part numbers across vendor JSON payloads.
//! * [`matcher::extract_relationships`] for cross-references and replacements.
//! * [`matcher::search_raw_dir`] for the newest-session search over
//!   `data/raw/{api}/{session}/*.json`.

pub mod matcher;
pub mod safe_names;

pub use matcher::{
    contains_part_number, extract_relationships, normalize_part_number, search_raw_dir,
    MatcherError, PartMatch, Relationships, SearchResults,
};
pub use safe_names::{sanitize_part_token, sanitize_part_token_with};
