# Quick Start

```bash
cargo build --release
export ACQUISITION_MODE=mock
./target/release/hvac search 0131M00008P          # Phase 1 -> data/raw/
./target/release/hvac enrich 0131M00008P          # Phase 2 -> data/processed/
./target/release/hvac export                      # -> data/processed/matches.parquet
echo '[{"part_number":"0131M00008P","description":"Cap","page_ref":12}]' > parts.json
./target/release/hvac index ingest --document manual.pdf --parts-json parts.json
./target/release/hvac index search 0131M00008P
cargo test
```

See `hvac --help` and README.md.
