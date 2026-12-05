# HVAC Parts Search (Rust)

A deterministic, file-based system for searching and enriching HVAC parts data across supplier APIs.
No database server, no Docker. Ported from Python to Rust (`clap`, `polars`, `rusqlite`, `reqwest`);
see [parity/README.md](parity/README.md) for how the port was verified and what is **not** covered.

## Pipeline

1. **Phase 1 – acquisition** (`hvac search|details|model|info`): Goodman, Carrier, Johnstone, Ferguson adapters.
   Default `ACQUISITION_MODE=mock` answers from `fixtures/vendor_mocks/*.json` and never invents unknown parts.
   Responses land in `data/raw/<vendor>/<timestamp>/` and `data/raw/consolidated/`.
2. **Phase 2 – matching/enrichment** (`hvac match|xref|replacements|enrich`): finds a part number in the newest
   Phase 1 session of each vendor, extracts cross-references/replacements, optionally classifies text.
   Output in `data/processed/<part>/`.
3. **Export** (`hvac export`): flattens match results to `data/processed/matches.parquet`
   (columns `part, vendor, score, url, fetched_at`).
4. **Index** (`hvac index ingest|search`, `hvac pdf-ingest`): SQLite FTS5 index of parts per document/page;
   PDF text is read natively, with OCR via `pdftoppm` + `tesseract` if they are on `PATH`.
5. `hvac fetch <url>`: HTML fetch, via Splash when `SPLASH_URL` is set (scripts in `splash_scripts/`).

## Build and run

```bash
cargo build --release
./target/release/hvac search 0131M00008P
./target/release/hvac match 0131M00008P
./target/release/hvac enrich 0131M00008P --classifier keyword
./target/release/hvac export
```

Environment: `ACQUISITION_MODE` (`mock`|`live`), `VENDOR_RPM[_<VENDOR>]`, `VENDOR_MAX_RETRIES`,
`SPLASH_URL`, `HVAC_FIXTURE_DIR` (override embedded vendor fixtures).

## Classification

The Python version used a HuggingFace zero-shot model (`bart-large-mnli`). That model is **not** ported.
`--classifier unavailable` (default) reproduces Python-without-`transformers` (classification errors are
recorded per text, status stays empty). `--classifier keyword` is a new offline keyword scorer.
A real model backend can be added by implementing `classifier::Scorer`.

## Tests

```bash
cargo test                       # unit, parity vs Python goldens, CLI end-to-end (incl. a real PDF)
cargo clippy --all-targets -- -D warnings && cargo fmt --check && cargo audit
```

The Tk desktop GUI (`gui.py`) was not ported; the CLI replaces it.
