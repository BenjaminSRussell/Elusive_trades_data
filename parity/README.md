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

## Added after the first review round
- **Zero-shot classifier**: `src/bart.rs` re-implements bart-large-mnli in pure Rust (candle; feature `zeroshot`).
  `tests/parity_zeroshot.rs`: 36 (text, label-set) cases vs HuggingFace pipeline goldens; max abs score diff 7.8e-6, same label order. Needs the model (`HVAC_BART_DIR` or HF cache); CI downloads it.
- **GUI**: `src/app.rs` (state + rendering, headless) with text parity vs the Tk `gui.py` goldens (`tests/gui_state.rs`); `hvac-gui` (egui/eframe, feature `gui`). Local launch screenshot: `parity/gui_screenshot.png`.
- **Goodman HTTP**: `tests/goodman_http.rs` replays 200/list/404/500/bad-JSON/refused against a local server; goldens from the Python. Live smoke on this PC (`parity/LOCAL_RUN_2.txt`): api.goodmanmfg.com answers 404, which maps to `not_found`.
- **OCR**: `hvac ocr <image>` (tesseract CLI) and scanned-PDF fallback tested with fixtures in `tests/ocr.rs`; run in CI with tesseract + poppler installed. Not run locally (tesseract is not installed on this PC; installing system software was not done).

## Deliberate differences / remaining caveats
- The GUI's "MOCK DATA" banner scans only top-level payloads (as the Python does), so it never fires for Phase 1 results; ported faithfully.
- Rust GUI differences: egui widgets instead of Tk; status/progress behaviour matches; PDF-open uses per-hit Open buttons (Ctrl+O line selection has no equivalent in a read-only text view).
- Default classifier is `auto`, matching the Python original (which used BART zero-shot whenever `transformers` + the model were present): the Rust build tries BART first (feature `zeroshot`, on by default; model via `HVAC_BART_DIR` or the Hugging Face cache) and falls back to the same `unavailable` behaviour Python had without transformers. Force a backend with `--classifier bart|keyword|unavailable`.
- Matcher skips empty session dirs when choosing the newest session (Python picked the newest even if empty).
- Enriched output dir uses a sanitized name (Python used the raw normalized part number; path traversal possible).
- `extract_part_numbers_from_text` returns a sorted list (Python: arbitrary set order).
- Parquet: all-null score columns are `Float64` in Rust (pyarrow wrote a null-typed column).
- Original Python suite on pristine `73e40cd`: 121 passed, 3 failed (stale expectations); not carried over.
