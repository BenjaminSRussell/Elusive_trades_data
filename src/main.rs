use anyhow::{Context, Result};
use clap::{Parser, Subcommand, ValueEnum};
use hvac_parts::classifier::Backend;
use hvac_parts::enricher::PartEnricher;
use hvac_parts::index::PartsIndex;
use hvac_parts::matcher::PartMatcher;
use hvac_parts::orchestrator::Orchestrator;
use hvac_parts::{export, html_fetch, pdf};
use serde_json::Value;
use std::path::PathBuf;

#[derive(Parser)]
#[command(
    name = "hvac",
    version,
    about = "HVAC parts search: acquire, match, enrich, export, index"
)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Clone, Copy, ValueEnum)]
enum ClassifierArg {
    /// bart-large-mnli if the model is found (default, like the original), else unavailable
    Auto,
    /// Always fail classification (Python without `transformers`)
    Unavailable,
    /// Offline keyword scorer
    Keyword,
    /// bart-large-mnli zero-shot in pure Rust (needs `--features zeroshot` and the model files)
    Bart,
}

#[derive(Subcommand)]
enum Cmd {
    /// Phase 1: search a part number across vendor APIs
    Search {
        part: String,
        #[arg(long, value_delimiter = ',')]
        apis: Option<Vec<String>>,
        #[arg(long, default_value = "data/raw")]
        output_dir: PathBuf,
    },
    /// Phase 1: part details from all vendors
    Details {
        part: String,
        #[arg(long, default_value = "data/raw")]
        output_dir: PathBuf,
    },
    /// Phase 1: equipment model search
    Model {
        model: String,
        #[arg(long, default_value = "data/raw")]
        output_dir: PathBuf,
    },
    /// Phase 1: adapter info
    Info {
        #[arg(long, default_value = "data/raw")]
        output_dir: PathBuf,
    },
    /// Phase 2: match a part across Phase 1 data
    Match {
        part: String,
        #[arg(long, default_value = "data/raw")]
        raw_dir: PathBuf,
        #[arg(long, default_value = "data/processed")]
        out_dir: PathBuf,
    },
    /// Phase 2: cross references for a part
    Xref {
        part: String,
        #[arg(long, default_value = "data/raw")]
        raw_dir: PathBuf,
        #[arg(long, default_value = "data/processed")]
        out_dir: PathBuf,
    },
    /// Phase 2: replacements for a part
    Replacements {
        part: String,
        #[arg(long, default_value = "data/raw")]
        raw_dir: PathBuf,
        #[arg(long, default_value = "data/processed")]
        out_dir: PathBuf,
    },
    /// Phase 2: match + classify + relationships
    Enrich {
        part: String,
        #[arg(long, default_value = "data/raw")]
        raw_dir: PathBuf,
        #[arg(long, default_value = "data/processed")]
        out_dir: PathBuf,
        #[arg(long, value_enum, default_value = "auto")]
        classifier: ClassifierArg,
    },
    /// Export match results to Parquet
    Export {
        #[arg(long, default_value = "data/processed")]
        processed_dir: PathBuf,
        #[arg(long, default_value = "data/processed/matches.parquet")]
        out: PathBuf,
    },
    /// FTS parts index
    Index {
        #[command(subcommand)]
        cmd: IndexCmd,
    },
    /// Fetch HTML (Splash if SPLASH_URL is set)
    Fetch {
        url: String,
        #[arg(long, default_value_t = 30.0)]
        timeout: f64,
        #[arg(long)]
        lua: Option<String>,
    },
    /// OCR an image with tesseract
    Ocr {
        image: PathBuf,
        #[arg(long, default_value = "eng")]
        lang: String,
    },
    /// Extract PDF text (OCR fallback) and store it in the index
    PdfIngest {
        pdf: PathBuf,
        #[arg(long, default_value = "data/parts_index.sqlite")]
        db: PathBuf,
        #[arg(long = "part")]
        parts: Vec<String>,
    },
}

#[derive(Subcommand)]
enum IndexCmd {
    Ingest {
        #[arg(long, default_value = "data/parts_index.sqlite")]
        db: PathBuf,
        #[arg(long)]
        document: String,
        #[arg(long)]
        parts_json: PathBuf,
    },
    Search {
        #[arg(long, default_value = "data/parts_index.sqlite")]
        db: PathBuf,
        query: String,
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
}

fn show(v: &Value) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(v)?);
    Ok(())
}

fn main() -> Result<()> {
    match Cli::parse().cmd {
        Cmd::Search {
            part,
            apis,
            output_dir,
        } => {
            let o = Orchestrator::new(output_dir)?;
            show(&match apis {
                Some(a) => o.search_specific_apis(&part, &a),
                None => o.search_all_apis(&part)?,
            })
        }
        Cmd::Details { part, output_dir } => {
            show(&Orchestrator::new(output_dir)?.get_part_details_from_all(&part)?)
        }
        Cmd::Model { model, output_dir } => {
            show(&Orchestrator::new(output_dir)?.search_by_model_all_apis(&model)?)
        }
        Cmd::Info { output_dir } => show(&Orchestrator::new(output_dir)?.get_api_info()),
        Cmd::Match {
            part,
            raw_dir,
            out_dir,
        } => show(&PartMatcher::new(raw_dir, out_dir)?.search_part(&part)?),
        Cmd::Xref {
            part,
            raw_dir,
            out_dir,
        } => show(&PartMatcher::new(raw_dir, out_dir)?.find_cross_references(&part)?),
        Cmd::Replacements {
            part,
            raw_dir,
            out_dir,
        } => show(&PartMatcher::new(raw_dir, out_dir)?.find_replacements(&part)?),
        Cmd::Enrich {
            part,
            raw_dir,
            out_dir,
            classifier,
        } => match classifier {
            ClassifierArg::Auto => show(
                &PartEnricher::new(raw_dir, out_dir, hvac_parts::classifier::auto_scorer())?
                    .enrich_part(&part)?,
            ),
            ClassifierArg::Unavailable => show(
                &PartEnricher::new(raw_dir, out_dir, Backend::Unavailable)?.enrich_part(&part)?,
            ),
            ClassifierArg::Keyword => {
                show(&PartEnricher::new(raw_dir, out_dir, Backend::Keyword)?.enrich_part(&part)?)
            }
            #[cfg(feature = "zeroshot")]
            ClassifierArg::Bart => show(
                &PartEnricher::new(
                    raw_dir,
                    out_dir,
                    hvac_parts::bart::BartZeroShot::from_default_location()?,
                )?
                .enrich_part(&part)?,
            ),
            #[cfg(not(feature = "zeroshot"))]
            ClassifierArg::Bart => anyhow::bail!("rebuild with --features zeroshot"),
        },
        Cmd::Export { processed_dir, out } => {
            let n = export::export_matches(&processed_dir, &out)?;
            println!("wrote {n} rows → {}", out.display());
            println!("columns: {}", export::COLUMNS.join(", "));
            Ok(())
        }
        Cmd::Index {
            cmd:
                IndexCmd::Ingest {
                    db,
                    document,
                    parts_json,
                },
        } => {
            let idx = PartsIndex::open(&db)?;
            let mut data: Value = serde_json::from_str(
                &std::fs::read_to_string(&parts_json).context("reading parts json")?,
            )?;
            if let Value::Object(m) = &data {
                data = m
                    .get("parts")
                    .filter(|v| hvac_parts::util::truthy(v))
                    .or_else(|| m.get("items"))
                    .cloned()
                    .unwrap_or(Value::Array(vec![]));
            }
            let n = idx.ingest_parts(
                &document,
                data.as_array().map(|a| a.as_slice()).unwrap_or(&[]),
                None,
            )?;
            println!("ingested {n} parts → {}", db.display());
            Ok(())
        }
        Cmd::Index {
            cmd: IndexCmd::Search { db, query, limit },
        } => {
            for r in PartsIndex::open(db)?.search(&query, limit)? {
                let pr = if r["page_ref"].is_null() {
                    "None".to_string()
                } else {
                    r["page_ref"].to_string()
                };
                println!(
                    "{}\tpage={}\t{}\t{}",
                    r["part_number"].as_str().unwrap_or(""),
                    pr,
                    r["description"].as_str().unwrap_or(""),
                    r["document"].as_str().unwrap_or("")
                );
            }
            Ok(())
        }
        Cmd::Ocr { image, lang } => {
            println!("{}", pdf::ocr_image(&image, &lang)?);
            Ok(())
        }
        Cmd::Fetch { url, timeout, lua } => {
            show(&html_fetch::fetch_html(&url, timeout, lua.as_deref())?)
        }
        Cmd::PdfIngest { pdf: p, db, parts } => show(&pdf::ingest_pdf_to_index(
            &p,
            &PartsIndex::open(db)?,
            &parts,
        )?),
    }
}
