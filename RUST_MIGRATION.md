# Rust Migration Plan

Status: Phase 1 is on branch `rust-conversion` in the `rust/` crate (`hvac_parts_core`). Nothing in the existing Python code was modified or removed.

## Current stack

- **Language:** Python 3, with `requests`, `python-dateutil`, and `pytest` in `requirements.txt`. Zero-shot classification (`transformers`, `torch`, `sentencepiece`) is optional and commented out.
- **Phase 1 (`phase1_acquisition/`):** One adapter per supplier (`goodman`, `carrier`, `johnstone`, `ferguson`) behind `BaseAPI`, coordinated by `orchestrator.py`. All adapters return mock data today. Responses are written as JSON under `data/raw/{api}/{session}/`.
- **Phase 2 (`phase2_matching/`):** `matcher.py` (part-number search over Phase 1 JSON), `classifier.py` (regex and optional transformer-based deprecation and replacement detection), `enricher.py` (combines both into `data/processed/`).
- **Phase 3 (`phase3_index/`):** `parts_index.py` (part index with a `sqlite3` backend) and `pdf_ocr.py` (native PDF text with OCR fallback).
- **UI and tooling:** `gui.py` (tkinter), `demo.py`, `run_tests.py`, and a GitHub Actions workflow that fails if runtime paths are tracked.

## What converts to Rust and why

| Component | Why Rust | Phase |
|---|---|---|
| `phase1_acquisition/safe_names.py` (filename sanitizer) | Pure function, security-sensitive path handling. Strong types make the invariants explicit. | 1 (done) |
| `phase2_matching/matcher.py` core: normalization, recursive matching, relationship extraction, newest-session search | CPU-bound scan over every JSON file in the raw directory. `serde_json::Value` gives typed traversal without ad hoc `isinstance` checks. | 1 (done) |
| `phase2_matching/enricher.py` and `classifier.py` regex extraction | Pure text processing. Rust `regex` is a drop-in for the part-number patterns. | 2 |
| `phase3_index/parts_index.py` | Index build and lookup over large datasets. `rusqlite` replaces `sqlite3`. | 2 |
| Phase 1 HTTP adapters and rate limiter | Concurrent I/O. `reqwest` with `tokio` and a bounded semaphore. | 3 |
| CLI entry points (`demo.py`, `run_tests.py`) | `clap` subcommands replace argparse-style scripts. | 3 |

## What stays and why

- **`gui.py` (tkinter):** Desktop UI. Rust options (`egui`, `iced`) would be a rewrite of the front end with no functional gain. Keep Python for now. If the UI is needed in Rust later, a Rust core exposed through a Python binding (PyO3) would let `gui.py` call it without changing the UI.
- **Optional zero-shot classifier (`transformers`, `torch`):** Model inference is best served by the existing Python ecosystem. Rust could load the same models through `candle` or `ort` later, but only if the classifier is a measured bottleneck.
- **Data files and tests fixtures:** Keep JSON layout unchanged so both stacks can read the same `data/raw/` tree during the transition.

## Crate choices (Phase 1)

- `serde`, `serde_json`: JSON parsing and typed values for vendor payloads.
- `thiserror`: error enum for `MatcherError`.
- `tempfile` (dev only): filesystem tests in `rust/tests/matcher_fs.rs`.

Planned for later phases: `clap` (CLI), `tokio` and `reqwest` (adapters), `regex` (classifier patterns), `rusqlite` (index), `pyo3` or `maturin` (Python interop).

## Phase plan

- **Phase 1 (this branch):** `rust/` crate with `safe_names` and the `matcher` core. 18 tests: 14 unit tests and 4 filesystem tests. They mirror `tests/test_safe_names_and_matcher.py` and `tests/test_matching/test_matcher.py`.
- **Phase 2:** Port `classifier.extract_part_numbers_from_text`, `enricher`, and `parts_index` to Rust. Add parity tests that run the same fixture JSON through Python and Rust and compare the outputs.
- **Phase 3:** Port the Phase 1 adapters and orchestrator to `tokio` and `reqwest`. Replace the rate limiter with a Rust equivalent, and add a `clap` CLI.
- **Phase 4:** Decide on the Python interop surface (PyO3 wheel) or retire the Python code path once parity is proven.

## Build and test

```bash
cd rust
cargo build
cargo test
cargo clippy --all-targets
```

The Python suite is unchanged and still runs with `python run_tests.py` or `pytest` from the repo root.

## Behavioural differences in Phase 1

- Results are returned as a value. The Python `_save_match_results` step that writes to `data/processed/` is not ported yet.
- Unreadable or invalid JSON files are listed in `SearchResults::skipped_files` instead of being logged.
- Directory iteration is sorted, so output is deterministic. Python `iterdir()` order is arbitrary.
- `extract_relationships` pushes a truthy non-list `replacements` value as one element. Python `list.extend` would split a string into characters, which is a bug and is not reproduced.
- The Python `summary.is_deprecated` field is not ported, because the Python code always sets it to `False`.

## Risks

- **Two sources of truth during transition:** Python and Rust could diverge on matching rules. Mitigation: Phase 2 parity fixtures.
- **Unicode edge cases:** Python `str.upper()` and `str.isspace()` differ slightly from Rust `to_uppercase` and `char::is_whitespace` on rare code points. The Phase 1 tests cover ASCII and typical separators only.
- **Mock data:** All adapters return mock responses, so there is no real vendor payload to test against yet. Phase 3 needs real fixtures.
- **Tooling:** The Python `.github/workflows/forbid-artifacts.yml` check does not know about `rust/target/`. The root `.gitignore` now ignores `target/` at any depth, so build output is not tracked.
