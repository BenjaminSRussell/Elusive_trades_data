//! HVAC parts search: vendor acquisition, matching/enrichment, parquet export, FTS index.
pub mod app;
#[cfg(feature = "zeroshot")]
pub mod bart;
pub mod base;
pub mod classifier;
pub mod enricher;
pub mod export;
pub mod html_fetch;
pub mod index;
pub mod matcher;
pub mod orchestrator;
pub mod pdf;
pub mod util;
pub mod vendors;
