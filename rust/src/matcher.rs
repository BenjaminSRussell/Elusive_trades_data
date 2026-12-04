//! Port of the search and relationship logic in `phase2_matching/matcher.py`.
//!
//! Behaviour mirrored from the Python original:
//! * Part numbers are compared after removing whitespace and hyphens and
//!   upper-casing (`_normalize_part_number`). Matching is exact on the
//!   normalized string, not a substring test.
//! * Only the newest session directory (by name, descending) of each API
//!   directory is searched, so historical duplicates are not counted (#14).
//! * Relationships are read from the top-level payload and from the nested
//!   `data` object, when present.
//!
//! Deliberate differences: output is returned as a value and not written to
//! `data/processed/`; unreadable or invalid JSON files are skipped and listed
//! in [`SearchResults::skipped_files`] instead of being logged; directory
//! iteration is sorted so results are deterministic.

use serde::Serialize;
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum MatcherError {
    #[error("part_number must be a non-empty string")]
    EmptyPartNumber,
    #[error("I/O error at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
}

/// One vendor JSON file that contains the requested part number.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PartMatch {
    pub api: String,
    pub session: String,
    pub file: String,
    pub data: Value,
}

/// Cross-references and replacements gathered from a set of matches.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Relationships {
    pub cross_references: Vec<Value>,
    pub replacements: Vec<Value>,
    pub has_replacement: bool,
}

/// Result of [`search_raw_dir`].
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SearchResults {
    pub part_number: String,
    pub matches: Vec<PartMatch>,
    pub total_matches: usize,
    pub apis_with_data: Vec<String>,
    pub cross_references: Vec<Value>,
    pub replacements: Vec<Value>,
    pub has_replacement: bool,
    pub skipped_files: Vec<String>,
}

/// Normalize a part number for comparison: strip whitespace and `-`, then upper-case.
pub fn normalize_part_number(part_number: &str) -> String {
    part_number
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .flat_map(char::to_uppercase)
        .collect()
}

/// Return true when any string leaf of `data` normalizes to the same value as `part_number`.
pub fn contains_part_number(data: &Value, part_number: &str) -> bool {
    let needle = normalize_part_number(part_number);
    contains_normalized(data, &needle)
}

fn contains_normalized(data: &Value, needle: &str) -> bool {
    match data {
        Value::Object(map) => map.values().any(|v| contains_normalized(v, needle)),
        Value::Array(items) => items.iter().any(|v| contains_normalized(v, needle)),
        Value::String(s) => normalize_part_number(s) == needle,
        _ => false,
    }
}

/// Python-style truthiness for JSON values.
fn is_truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().map(|f| f != 0.0).unwrap_or(true),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// Collect cross-references and replacements from each match's payload and
/// its nested `data` object.
pub fn extract_relationships<'a, I>(payloads: I) -> Relationships
where
    I: IntoIterator<Item = &'a Value>,
{
    let mut rel = Relationships::default();

    for payload in payloads {
        let mut layers: Vec<&Value> = vec![payload];
        if let Some(nested @ Value::Object(_)) = payload.get("data") {
            layers.push(nested);
        }

        for layer in layers {
            let Value::Object(map) = layer else { continue };

            if let Some(Value::Array(refs)) = map.get("cross_references") {
                rel.cross_references.extend(refs.iter().cloned());
            }

            if map.contains_key("replaces") || map.contains_key("replacements") {
                let repl = if map.contains_key("replaces") {
                    map.get("replaces")
                } else {
                    map.get("replacements")
                };
                if let Some(repl) = repl.filter(|v| is_truthy(v)) {
                    match repl {
                        Value::Array(items) => rel.replacements.extend(items.iter().cloned()),
                        other => rel.replacements.push(other.clone()),
                    }
                    rel.has_replacement = true;
                }
            }

            let replacement = map
                .get("replaced_by")
                .filter(|v| is_truthy(v))
                .or_else(|| map.get("superseded_by").filter(|v| is_truthy(v)));
            if let Some(replacement) = replacement {
                rel.replacements
                    .push(json!({"type": "replaced_by", "part_number": replacement}));
                rel.has_replacement = true;
            }
        }
    }

    rel
}

fn io_err(path: &Path, source: std::io::Error) -> MatcherError {
    MatcherError::Io {
        path: path.to_path_buf(),
        source,
    }
}

/// Sorted child directories of `dir`.
fn child_dirs(dir: &Path) -> Result<Vec<PathBuf>, MatcherError> {
    let mut out = Vec::new();
    for entry in fs::read_dir(dir).map_err(|e| io_err(dir, e))? {
        let path = entry.map_err(|e| io_err(dir, e))?.path();
        if path.is_dir() {
            out.push(path);
        }
    }
    out.sort();
    Ok(out)
}

/// Search `raw_dir/{api}/{newest_session}/*.json` for `part_number`.
///
/// A missing `raw_dir` yields empty results, as in the Python original.
pub fn search_raw_dir(raw_dir: &Path, part_number: &str) -> Result<SearchResults, MatcherError> {
    if part_number.trim().is_empty() {
        return Err(MatcherError::EmptyPartNumber);
    }

    let mut results = SearchResults {
        part_number: part_number.to_string(),
        matches: Vec::new(),
        total_matches: 0,
        apis_with_data: Vec::new(),
        cross_references: Vec::new(),
        replacements: Vec::new(),
        has_replacement: false,
        skipped_files: Vec::new(),
    };

    if !raw_dir.is_dir() {
        return Ok(results);
    }

    for api_dir in child_dirs(raw_dir)? {
        let api_name = api_dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();

        // Only the newest session (lexicographically greatest name) is searched.
        let Some(session_dir) = child_dirs(&api_dir)?.into_iter().last() else {
            continue;
        };
        let session_name = session_dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();

        let mut json_files: Vec<PathBuf> = fs::read_dir(&session_dir)
            .map_err(|e| io_err(&session_dir, e))?
            .map(|e| e.map(|e| e.path()).map_err(|e| io_err(&session_dir, e)))
            .collect::<Result<_, _>>()?;
        json_files.retain(|p| p.is_file() && p.extension().is_some_and(|x| x == "json"));
        json_files.sort();

        let mut api_matches = 0usize;
        for json_file in json_files {
            let file_name = json_file
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let parsed = fs::read_to_string(&json_file)
                .ok()
                .and_then(|text| serde_json::from_str::<Value>(&text).ok());
            let Some(data) = parsed else {
                results.skipped_files.push(json_file.display().to_string());
                continue;
            };
            if contains_part_number(&data, part_number) {
                results.matches.push(PartMatch {
                    api: api_name.clone(),
                    session: session_name.clone(),
                    file: file_name,
                    data,
                });
                api_matches += 1;
            }
        }

        if api_matches > 0 {
            results.apis_with_data.push(api_name);
        }
    }

    results.total_matches = results.matches.len();
    let rel = extract_relationships(results.matches.iter().map(|m| &m.data));
    results.cross_references = rel.cross_references;
    results.replacements = rel.replacements;
    results.has_replacement = rel.has_replacement;
    Ok(results)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_strips_whitespace_and_hyphens_and_uppercases() {
        assert_eq!(normalize_part_number(" p291-4053 rs "), "P2914053RS");
        assert_eq!(normalize_part_number("0131m00008p"), "0131M00008P");
    }

    #[test]
    fn contains_matches_nested_string_leaves_exactly() {
        let data = json!({
            "api": "goodman",
            "data": {"cross_references": [{"part_number": "p291-4053rs"}]}
        });
        assert!(contains_part_number(&data, "P2914053RS"));
        // Exact equality on the normalized value, not a substring test.
        assert!(!contains_part_number(&data, "P291"));
    }

    #[test]
    fn contains_ignores_keys_and_non_string_scalars() {
        let data = json!({"ABC123": 1, "n": null, "flag": true});
        assert!(!contains_part_number(&data, "ABC123"));
    }

    #[test]
    fn extracts_top_level_and_nested_cross_references() {
        let payload = json!({
            "cross_references": ["X1"],
            "data": {"cross_references": ["X2"]}
        });
        let rel = extract_relationships([&payload]);
        assert_eq!(rel.cross_references, vec![json!("X1"), json!("X2")]);
        assert!(!rel.has_replacement);
    }

    #[test]
    fn extracts_replacements_and_replaced_by() {
        let payload = json!({"replacements": [{"part_number": "NEW1"}], "replaced_by": "NEW2"});
        let rel = extract_relationships([&payload]);
        assert!(rel.has_replacement);
        assert_eq!(rel.replacements.len(), 2);
        assert_eq!(
            rel.replacements[1],
            json!({"type": "replaced_by", "part_number": "NEW2"})
        );
    }

    #[test]
    fn replaces_key_takes_precedence_and_falsy_values_are_ignored() {
        let payload = json!({"replaces": [], "replacements": [{"part_number": "IGNORED"}]});
        let rel = extract_relationships([&payload]);
        assert!(!rel.has_replacement);
        assert!(rel.replacements.is_empty());

        let fallback = json!({"replaced_by": "", "superseded_by": "SUP1"});
        let rel = extract_relationships([&fallback]);
        assert_eq!(
            rel.replacements,
            vec![json!({"type": "replaced_by", "part_number": "SUP1"})]
        );
    }

    #[test]
    fn empty_part_number_is_rejected() {
        let err = search_raw_dir(Path::new("/nonexistent"), "  ").unwrap_err();
        assert!(matches!(err, MatcherError::EmptyPartNumber));
    }

    #[test]
    fn missing_raw_dir_yields_empty_results() {
        let res = search_raw_dir(Path::new("/nonexistent/raw/dir"), "ABC123").unwrap();
        assert_eq!(res.total_matches, 0);
        assert!(res.matches.is_empty());
    }
}
