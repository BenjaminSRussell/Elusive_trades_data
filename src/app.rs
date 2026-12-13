//! GUI application state and rendering logic (display-free, so it is testable headless).
//! Port of the Tk `HVACSearchGUI`: search type, entry, enrich/raw options, status bar, results text,
//! FTS banner, clear and save actions.
use crate::classifier::Backend;
use crate::enricher::PartEnricher;
use crate::index::PartsIndex;
use crate::orchestrator::Orchestrator;
use crate::util::{iso_now, py_str, truthy, ts_now};
use anyhow::{Result, bail};
use serde_json::{Value, json};
use std::fmt::Write;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchType {
    Part,
    Model,
    Fts,
}

/// Everything a finished search produces (computed on a worker thread).
#[derive(Debug, Clone)]
pub struct Outcome {
    pub value: String,
    pub results: Value,
    pub enriched: Option<Value>,
}

pub struct AppState {
    pub search_type: SearchType,
    pub entry: String,
    pub enrich: bool,
    pub show_raw: bool,
    pub status: String,
    pub searching: bool,
    pub results_text: String,
    pub current_results: Option<Value>,
    pub last_fts_hits: Vec<Value>,
    pub raw_dir: PathBuf,
    pub processed_dir: PathBuf,
    pub output_dir: PathBuf,
    pub fts_db: PathBuf,
    pub classifier: Backend,
    /// Use `classifier::auto_scorer()` (BART when available) instead of `classifier`.
    pub auto_classifier: bool,
    /// Last modal message (title, text) the Tk version showed in a messagebox.
    pub dialog: Option<(String, String)>,
}

impl AppState {
    pub fn new(data_dir: impl AsRef<Path>) -> Self {
        let d = data_dir.as_ref();
        Self {
            search_type: SearchType::Part,
            entry: String::new(),
            enrich: true,
            show_raw: false,
            status: "Ready".into(),
            searching: false,
            results_text: String::new(),
            current_results: None,
            last_fts_hits: vec![],
            raw_dir: d.join("raw"),
            processed_dir: d.join("processed"),
            output_dir: d.join("output"),
            fts_db: std::env::var("PARTS_INDEX_DB")
                .map(PathBuf::from)
                .unwrap_or_else(|_| d.join("parts_index.sqlite")),
            classifier: Backend::Unavailable,
            auto_classifier: true,
            dialog: None,
        }
    }

    pub fn index_banner(&self) -> String {
        index_banner_text(&self.fts_db)
    }

    /// Validate and mark a search as started; returns the trimmed value to search for.
    pub fn begin_search(&mut self) -> Option<String> {
        if self.searching {
            self.dialog = Some((
                "Search in Progress".into(),
                "Please wait for the current search to complete.".into(),
            ));
            return None;
        }
        let v = self.entry.trim().to_string();
        if v.is_empty() {
            self.dialog = Some((
                "Input Required".into(),
                "Please enter a part or model number.".into(),
            ));
            return None;
        }
        self.searching = true;
        self.status = "Searching...".into();
        Some(v)
    }

    /// The blocking work of a search (run it on a worker thread).
    pub fn run_search(&self, value: &str) -> Result<Outcome> {
        if self.search_type == SearchType::Fts {
            return Ok(Outcome {
                value: value.into(),
                results: fts_search(&self.fts_db, value)?,
                enriched: None,
            });
        }
        let o = Orchestrator::new(&self.raw_dir)?;
        let results = if self.search_type == SearchType::Part {
            o.search_all_apis(value)?
        } else {
            o.search_by_model_all_apis(value)?
        };
        let enriched = if self.enrich && self.search_type == SearchType::Part {
            if self.auto_classifier {
                PartEnricher::new(
                    &self.raw_dir,
                    &self.processed_dir,
                    crate::classifier::auto_scorer(),
                )
                .and_then(|e| e.enrich_part(value))
                .ok()
            } else {
                PartEnricher::new(&self.raw_dir, &self.processed_dir, self.classifier)
                    .and_then(|e| e.enrich_part(value))
                    .ok()
            }
        } else {
            None
        };
        Ok(Outcome {
            value: value.into(),
            results,
            enriched,
        })
    }

    pub fn finish_search(&mut self, r: Result<Outcome>) {
        self.searching = false;
        match r {
            Ok(o) => self.display_results(&o.value, o.results, o.enriched),
            Err(e) => self.display_error(&e.to_string()),
        }
    }

    /// Convenience for tests/CLI: begin, run and finish synchronously.
    pub fn perform_search_blocking(&mut self) {
        if let Some(v) = self.begin_search() {
            let r = self.run_search(&v);
            self.finish_search(r);
        }
    }

    pub fn display_results(&mut self, value: &str, results: Value, enriched: Option<Value>) {
        let mut text = mock_banner(&results);
        let cur = json!({"search_value": value, "timestamp": iso_now(), "api_results": results, "enriched": enriched});
        if self.show_raw {
            text.push_str(&serde_json::to_string_pretty(&cur).unwrap());
        } else if results.get("source").and_then(|s| s.as_str()) == Some("fts") {
            self.last_fts_hits = results["hits"].as_array().cloned().unwrap_or_default();
            text.push_str(&format_fts(&self.last_fts_hits));
        } else {
            text.push_str(&format_results(value, &results, enriched.as_ref()));
        }
        self.results_text = text;
        self.current_results = Some(cur);
        self.status =
            if results.get("source").and_then(|s| s.as_str()) == Some("fts") && !self.show_raw {
                format!("FTS: {} hits", self.last_fts_hits.len())
            } else {
                format!("Search complete for: {value}")
            };
        // Python sets the FTS status then immediately overwrites it with "Search complete".
        self.status = format!("Search complete for: {value}");
    }

    pub fn display_error(&mut self, msg: &str) {
        self.results_text = format!("ERROR:\n\n{msg}");
        self.status = "Error occurred".into();
        self.dialog = Some((
            "Search Error".into(),
            format!("An error occurred:\n\n{msg}"),
        ));
    }

    pub fn clear_results(&mut self) {
        self.results_text.clear();
        self.entry.clear();
        self.current_results = None;
        self.status = "Ready".into();
    }

    pub fn save_results(&mut self) -> Option<PathBuf> {
        let Some(cur) = &self.current_results else {
            self.dialog = Some((
                "No Results".into(),
                "No results to save. Perform a search first.".into(),
            ));
            return None;
        };
        let value = cur["search_value"].as_str().unwrap_or("").to_string();
        let name = format!(
            "gui_search_{}_{}.json",
            crate::util::sanitize_part_token(&value),
            ts_now()
        );
        let res = std::fs::create_dir_all(&self.output_dir).and_then(|_| {
            std::fs::write(
                self.output_dir.join(&name),
                serde_json::to_string_pretty(cur).unwrap(),
            )
        });
        match res {
            Ok(()) => {
                let p = self.output_dir.join(name);
                self.status = format!("Results saved to: {}", p.display());
                self.dialog = Some((
                    "Saved".into(),
                    format!("Results saved to:\n{}", p.display()),
                ));
                Some(p)
            }
            Err(e) => {
                self.dialog = Some(("Save Error".into(), format!("Failed to save results:\n{e}")));
                None
            }
        }
    }

    /// Best-effort jump to a PDF page with a system viewer (Ctrl+O / Open button).
    pub fn open_pdf_at_page(&mut self, document: &str, page_ref: Option<i64>) -> Result<()> {
        let path = Path::new(document);
        if !path.exists() {
            self.dialog = Some((
                "PDF".into(),
                format!("Document not found locally: {document}"),
            ));
            bail!("not found");
        }
        for c in viewer_commands(document, page_ref.unwrap_or(1)) {
            if std::process::Command::new(&c[0])
                .args(&c[1..])
                .spawn()
                .is_ok()
            {
                return Ok(());
            }
        }
        bail!("no viewer available")
    }
}

/// Viewer commands tried in order to open `document` (at `page` where supported).
///
/// No candidate goes through a shell: the path is always exactly one argv element,
/// so metacharacters such as `&`, `|`, `^` or `>` in a filename cannot start a
/// second command. On Windows the fallback is `explorer.exe <path>`, which opens
/// the file with its associated viewer (it used to be `cmd /C start "" <path>`).
pub fn viewer_commands(document: &str, page: i64) -> Vec<Vec<String>> {
    let system: Vec<String> = if cfg!(windows) {
        vec!["explorer.exe".into(), document.into()]
    } else if cfg!(target_os = "macos") {
        vec!["open".into(), document.into()]
    } else {
        vec!["xdg-open".into(), document.into()]
    };
    vec![
        vec![
            "evince".into(),
            format!("--page-index={page}"),
            document.into(),
        ],
        vec![
            "okular".into(),
            "-p".into(),
            page.to_string(),
            document.into(),
        ],
        system,
    ]
}

pub fn index_banner_text(db: &Path) -> String {
    if !db.exists() {
        return "FTS index: missing (run `hvac index ingest`)".into();
    }
    let mtime: chrono::DateTime<chrono::Local> = std::fs::metadata(db)
        .and_then(|m| m.modified())
        .map(Into::into)
        .unwrap_or_else(|_| chrono::Local::now());
    let age_h = (chrono::Local::now() - mtime).num_seconds() as f64 / 3600.0;
    let stale = if age_h > 24.0 { " STALE" } else { "" };
    let docs = PartsIndex::open(db)
        .ok()
        .and_then(|i| i.count_documents().ok())
        .map(|n| n.to_string())
        .unwrap_or_else(|| "?".into());
    format!(
        "FTS index: {} | docs={docs} | mtime={}{stale}",
        db.display(),
        mtime.format("%Y-%m-%dT%H:%M:%S")
    )
}

pub fn fts_search(db: &Path, q: &str) -> Result<Value> {
    if !db.exists() {
        return Ok(json!({"status": "error", "error": "FTS index not available", "hits": []}));
    }
    let hits = PartsIndex::open(db)?.search(q, 50)?;
    Ok(json!({"status": "ok", "source": "fts", "count": hits.len(), "hits": hits}))
}

/// "MOCK DATA" banner when any top-level payload is mock-sourced (same scan as the Python:
/// only direct dict values / dicts inside direct list values are inspected).
pub fn mock_banner(results: &Value) -> String {
    let mut payloads: Vec<&Value> = vec![];
    if let Some(o) = results.as_object() {
        for v in o.values() {
            match v {
                Value::Object(_) => payloads.push(v),
                Value::Array(a) => payloads.extend(a.iter().filter(|x| x.is_object())),
                _ => {}
            }
        }
    }
    let mockish = payloads.iter().any(|p| {
        p.get("source").and_then(|s| s.as_str()) == Some("mock")
            || p.get("live_fallback").is_some_and(truthy)
    });
    if mockish {
        "\n*** MOCK DATA — not live vendor prices/stock ***\n\n".into()
    } else {
        String::new()
    }
}

pub fn format_fts(hits: &[Value]) -> String {
    let mut s = format!(
        "FTS hits: {}\n(Select a hit line and press Ctrl+O to open PDF at page)\n\n",
        hits.len()
    );
    for (i, h) in hits.iter().enumerate() {
        let g = |k: &str| h.get(k).map(py_str).unwrap_or_else(|| "None".into());
        let desc = h
            .get("description")
            .filter(|v| truthy(v))
            .map(py_str)
            .unwrap_or_default();
        let _ = writeln!(
            s,
            "{}. {}  page={}  {}  [{}]",
            i + 1,
            g("part_number"),
            g("page_ref"),
            desc,
            g("document")
        );
    }
    s
}

fn pct(v: &Value) -> String {
    format!("{:.1}%", v.as_f64().unwrap_or(0.0) * 100.0)
}

/// Human-readable Phase 1 + Phase 2 rendering.
pub fn format_results(value: &str, results: &Value, enriched: Option<&Value>) -> String {
    let (eq, dash) = ("=".repeat(70), "-".repeat(70));
    let mut s = format!(
        "{eq}\n  Search Results for: {value}\n{eq}\n\nPHASE 1: API SEARCH RESULTS\n{dash}\n\n"
    );
    if let Some(r) = results.get("results").and_then(|r| r.as_object()) {
        for (name, ar) in r {
            let status = ar
                .get("status")
                .map(py_str)
                .unwrap_or_else(|| "unknown".into());
            let _ = write!(s, "  {}:\n    Status: {status}\n", name.to_uppercase());
            if status == "success"
                && let Some(Value::Object(pd)) = ar.get("data").and_then(|d| d.get("data"))
            {
                if let Some(v) = pd.get("description") {
                    let _ = writeln!(s, "    Description: {}", py_str(v));
                }
                if let Some(v) = pd.get("manufacturer") {
                    let _ = writeln!(s, "    Manufacturer: {}", py_str(v));
                }
                if let Some(v) = pd.get("price") {
                    let _ = writeln!(s, "    Price: ${}", py_str(v));
                }
                if let Some(v) = pd.get("in_stock") {
                    let _ = writeln!(s, "    In Stock: {}", if truthy(v) { "Yes" } else { "No" });
                }
                if let Some(Value::Object(sp)) = pd.get("specifications") {
                    s.push_str("    Specifications:\n");
                    for (k, v) in sp {
                        let _ = writeln!(s, "      - {k}: {}", py_str(v));
                    }
                }
            }
            s.push('\n');
        }
    }
    if let Some(e) = enriched.filter(|e| truthy(e)) {
        let _ = write!(s, "\n{eq}\nPHASE 2: ENRICHED DATA\n{dash}\n\n");
        if let Some(st) = e.get("status") {
            let g = |k: &str| st.get(k).map(py_str).unwrap_or_else(|| "Unknown".into());
            let _ = write!(
                s,
                "  Part Status:\n    Deprecated: {}\n    Has Replacement: {}\n",
                g("is_deprecated"),
                g("has_replacement")
            );
            if let Some(c) = st.get("deprecation_confidence").filter(|v| truthy(v)) {
                let _ = writeln!(s, "    Deprecation Confidence: {}", pct(c));
            }
        }
        if let Some(rel) = e.get("relationships") {
            let list = |k: &str| {
                rel.get(k)
                    .and_then(|v| v.as_array())
                    .cloned()
                    .unwrap_or_default()
            };
            let cross = list("cross_references");
            if !cross.is_empty() {
                let _ = write!(s, "\n  Cross-References ({}):\n", cross.len());
                for r in cross.iter().take(5).filter(|r| r.is_object()) {
                    let g = |k: &str| r.get(k).map(py_str).unwrap_or_else(|| "Unknown".into());
                    let _ = writeln!(s, "    - {}: {}", g("manufacturer"), g("part_number"));
                }
            }
            let reps = list("replacements");
            if !reps.is_empty() {
                let _ = write!(s, "\n  Replacements ({}):\n", reps.len());
                for r in reps.iter().take(5).filter(|r| r.is_object()) {
                    let _ = writeln!(
                        s,
                        "    - {}",
                        r.get("part_number")
                            .map(py_str)
                            .unwrap_or_else(|| "Unknown".into())
                    );
                }
            }
        }
        if let Some(Value::Object(sc)) = e.get("confidence_scores") {
            s.push_str("\n  Confidence Scores:\n");
            for (k, v) in sc {
                let _ = writeln!(s, "    {k}: {}", pct(v));
            }
        }
    }
    let _ = write!(
        s,
        "\n{eq}\nDATA LOCATIONS\n{dash}\n  Raw API data: data/raw/\n"
    );
    if enriched.is_some_and(truthy) {
        let _ = writeln!(s, "  Processed data: data/processed/{value}/");
    }
    s
}
