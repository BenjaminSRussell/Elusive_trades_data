# Parity with the original Python

`golden/` holds outputs captured from the original Python implementation at commit `73e40cd`
(`origin/main` before the port), using `gen_golden.py` (deleted with the Python; recover it with
`git show <port-commit>:parity/gen_golden.py`, run it in a checkout of `73e40cd`) on the inputs in `fixtures/`.
`tests/parity_phase1.rs` and `tests/parity_phase2.rs` run the Rust code on the same inputs and compare
(timestamps scrubbed, floats at 1e-9 relative tolerance, JSON key order ignored).

Covered: filename sanitizing, all four vendor adapters (mock, live-fallback, bogus mode, saved files,
consolidated file names), orchestrator, matcher, relationship extraction, enricher/classifier thresholding and
aggregation (with a deterministic fake scorer), part-number extraction, export rows + Parquet (Rust-written file
compared to the pyarrow-written golden), FTS index search.

## Deliberate differences / NOT verified
- **Zero-shot model not ported** (bart-large-mnli). Python with `transformers` installed would give real
  scores; Rust offers `unavailable` (matches Python without it) and a new `keyword` scorer.
- **Tk GUI (`gui.py`) not ported**; CLI replaces it. Behaviour of GUI-only paths is unverified.
- Goodman **live** HTTP path is implemented but not exercised (the original URL is a placeholder).
- OCR path (`pdftoppm` + `tesseract`) logic is unit-tested with injected extractors; not run against real tesseract in CI.
- Matcher skips empty session dirs when choosing the newest session (Python picked the newest even if empty,
  hiding earlier results after any later adapter construction).
- Enriched output dir uses a sanitized name (Python used the raw normalized part number; path traversal possible).
- `extract_part_numbers_from_text` returns a sorted list (Python: arbitrary set order).
- Parquet: all-null score columns are `Float64` in Rust (pyarrow wrote a null-typed column); empty exports
  keep the 5-column schema.
- Original Python suite on pristine `73e40cd`: 121 passed, 3 failed (stale expectations in save/load_response, a GUI formatting test), ~4.5 min. Those 3 expectations were not carried over; the other behaviours are ported in `tests/unit_*.rs` or covered by goldens.
