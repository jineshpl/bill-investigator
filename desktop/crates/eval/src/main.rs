//! `bi-eval`: measure how well a local model reads bills, on a synthetic
//! corpus with known planted errors.
//!
//! ```sh
//! cargo run -p bi-eval -- --engine ollama --model qwen2.5:7b-instruct --format pdf
//! ```

mod corpus;
mod oracle;
mod score;

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use bi_core::backend::ModelBackend;
use bi_core::ingest::document_from_pages;
use bi_core::ingest::text_pages;
use bi_core::pipeline::{investigate_documents, investigate_files};
use bi_core::sample_reader::SampleReader;
use bi_llm::{CacheMode, CachingBackend, OllamaBackend, OllamaConfig, OpenAiBackend, OpenAiConfig};
use clap::{Parser, ValueEnum};

use crate::corpus::{Case, Layouts, generate};
use crate::score::{CaseResult, Report};

#[derive(Debug, Clone, Copy, ValueEnum)]
enum Engine {
    /// Answers from the corpus's ground truth (checks labels and pipeline; no model).
    Oracle,
    /// The app's built-in sample reader (classic layout only; no model).
    Sample,
    /// A model served by Ollama.
    Ollama,
    /// A local server with an OpenAI-style API.
    Openai,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum LayoutArg {
    Classic,
    Modern,
    /// Alternate layouts every round of scenarios.
    Mixed,
}

impl LayoutArg {
    fn layouts(self) -> Layouts {
        match self {
            LayoutArg::Classic => Layouts::Classic,
            LayoutArg::Modern => Layouts::Modern,
            LayoutArg::Mixed => Layouts::Mixed,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum Format {
    /// Plain text documents.
    Text,
    /// Text-layer PDFs, read back through the PDF extractor.
    Pdf,
}

#[derive(Debug, Parser)]
#[command(about = "Score a local model on synthetic bills with known errors")]
struct Args {
    #[arg(long, value_enum, default_value = "oracle")]
    engine: Engine,
    #[arg(long, value_enum, default_value = "mixed")]
    layout: LayoutArg,
    /// Server address (default: the engine's usual local address).
    #[arg(long)]
    url: Option<String>,
    #[arg(long)]
    model: Option<String>,
    #[arg(long, default_value_t = 21)]
    cases: usize,
    #[arg(long, default_value_t = 2026)]
    seed: u64,
    #[arg(long, value_enum, default_value = "text")]
    format: Format,
    /// Keep model replies here so re-runs are free.
    #[arg(long)]
    cache_dir: Option<PathBuf>,
    /// Write the full report as JSON.
    #[arg(long)]
    out: Option<PathBuf>,
    /// Exit with an error if overall precision is below this (0–1).
    #[arg(long, default_value_t = 0.0)]
    min_precision: f64,
    /// Print every extracted record of this case (e.g. case-003) and stop.
    #[arg(long)]
    dump: Option<String>,
    /// Exit with an error if overall recall is below this (0–1).
    #[arg(long, default_value_t = 0.0)]
    min_recall: f64,
}

fn backend(args: &Args, cases: &[Case]) -> Arc<dyn ModelBackend> {
    let inner: Arc<dyn ModelBackend> = match args.engine {
        Engine::Oracle => return Arc::new(oracle::Oracle::new(cases)),
        Engine::Sample => return Arc::new(SampleReader),
        Engine::Ollama => {
            let mut c = OllamaConfig::default();
            if let Some(u) = &args.url {
                c.base_url = u.clone();
            }
            if let Some(m) = &args.model {
                c.model = m.clone();
            }
            match &args.cache_dir {
                Some(d) => Arc::new(CachingBackend::new(
                    OllamaBackend::new(c),
                    d,
                    CacheMode::Record,
                )),
                None => Arc::new(OllamaBackend::new(c)),
            }
        }
        Engine::Openai => {
            let mut c = OpenAiConfig::default();
            if let Some(u) = &args.url {
                c.base_url = u.clone();
            }
            if let Some(m) = &args.model {
                c.model = m.clone();
            }
            match &args.cache_dir {
                Some(d) => Arc::new(CachingBackend::new(
                    OpenAiBackend::new(c),
                    d,
                    CacheMode::Record,
                )),
                None => Arc::new(OpenAiBackend::new(c)),
            }
        }
    };
    inner
}

fn run_case(case: &Case, backend: &dyn ModelBackend, format: Format) -> CaseResult {
    let start = Instant::now();
    let cancel = AtomicBool::new(false);
    let result = match format {
        Format::Text => {
            let docs: Result<Vec<_>, _> = case
                .files
                .iter()
                .enumerate()
                .map(|(i, (name, text))| {
                    document_from_pages(&format!("doc{}", i + 1), name.clone(), text_pages(text))
                })
                .collect();
            docs.map_err(|e| e.to_string()).and_then(|d| {
                investigate_documents(d, backend, &mut |_| {}, &cancel).map_err(|e| e.to_string())
            })
        }
        Format::Pdf => (|| {
            let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
            let mut paths = vec![];
            for (name, text) in &case.files {
                let p = dir.path().join(name.replace(".txt", ".pdf"));
                std::fs::write(&p, bi_core::pdfgen::text_pdf(&[text]))
                    .map_err(|e| e.to_string())?;
                paths.push(p);
            }
            investigate_files(&paths, backend, &mut |_| {}, &cancel).map_err(|e| e.to_string())
        })(),
    };
    let seconds = start.elapsed().as_secs_f64();
    let expected = case.expected.iter().map(|s| s.to_string()).collect();
    match result {
        Ok(inv) => {
            let found: std::collections::BTreeSet<String> =
                inv.case.findings.iter().map(|f| f.rule.clone()).collect();
            CaseResult {
                id: case.id.clone(),
                scenario: case.scenario.name().into(),
                layout: format!("{:?}", case.layout).to_lowercase(),
                expected,
                found: found.into_iter().collect(),
                records: inv.case.records.len(),
                verified: inv.case.records.len() - inv.case.unverified_count(),
                unread_pages: inv.case.unread_page_count(),
                seconds,
                error: None,
            }
        }
        Err(e) => CaseResult {
            id: case.id.clone(),
            scenario: case.scenario.name().into(),
            layout: format!("{:?}", case.layout).to_lowercase(),
            expected,
            found: vec![],
            records: 0,
            verified: 0,
            unread_pages: 0,
            seconds,
            error: Some(e),
        },
    }
}

/// Show what the model extracted for one case and whether each item verified.
fn dump(case: &Case, backend: &dyn ModelBackend) {
    let docs: Vec<_> = case
        .files
        .iter()
        .enumerate()
        .filter_map(|(i, (name, text))| {
            document_from_pages(&format!("doc{}", i + 1), name.clone(), text_pages(text)).ok()
        })
        .collect();
    match investigate_documents(docs, backend, &mut |_| {}, &AtomicBool::new(false)) {
        Err(e) => println!("error: {e}"),
        Ok(inv) => {
            for d in &inv.case.documents {
                println!("{} → {:?}", d.name, d.kind);
            }
            for r in &inv.case.records {
                println!(
                    "\n{} {:?}\n  quote: {:?}\n  data: {}",
                    r.id,
                    r.verification,
                    r.source.source_text,
                    serde_json::to_string(&r.data).unwrap_or_default()
                );
            }
            println!(
                "\nfindings: {:?}",
                inv.case
                    .findings
                    .iter()
                    .map(|f| &f.rule)
                    .collect::<Vec<_>>()
            );
        }
    }
}

fn main() -> ExitCode {
    let args = Args::parse();
    if matches!(args.engine, Engine::Sample) && !matches!(args.layout, LayoutArg::Classic) {
        eprintln!("the sample reader reads only the classic layout: add --layout classic");
        return ExitCode::FAILURE;
    }
    let cases = generate(args.cases, args.seed, args.layout.layouts());
    let backend = backend(&args, &cases);
    if let Some(id) = &args.dump {
        let Some(case) = cases.iter().find(|c| &c.id == id) else {
            eprintln!("no case {id}");
            return ExitCode::FAILURE;
        };
        dump(case, backend.as_ref());
        return ExitCode::SUCCESS;
    }
    let mut results = vec![];
    for (i, case) in cases.iter().enumerate() {
        let r = run_case(case, backend.as_ref(), args.format);
        eprintln!(
            "[{}/{}] {} {}",
            i + 1,
            cases.len(),
            case.id,
            if r.exact() { "ok" } else { "MISS" }
        );
        results.push(r);
    }
    let report = Report::new(format!("{} ({:?})", backend.name(), args.format), results);
    println!("{}", report.markdown());
    if let Some(out) = &args.out
        && let Err(e) = std::fs::write(
            out,
            serde_json::to_string_pretty(&report).expect("report serializes"),
        )
    {
        eprintln!("couldn't write {}: {e}", out.display());
        return ExitCode::FAILURE;
    }
    let gated = args.min_precision > 0.0 || args.min_recall > 0.0;
    if gated && report.errors() > 0 {
        eprintln!("{} case(s) failed to run", report.errors());
        return ExitCode::FAILURE;
    }
    if report.precision() < args.min_precision || report.recall() < args.min_recall {
        eprintln!(
            "below the bar: precision {:.2} (min {}), recall {:.2} (min {})",
            report.precision(),
            args.min_precision,
            report.recall(),
            args.min_recall
        );
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A perfect reader must get every planted error, and nothing else, in
    /// every layout and both formats: this checks the corpus labels and the
    /// whole pipeline, including PDF extraction.
    #[test]
    fn perfect_reader_scores_perfectly_on_every_layout() {
        for format in [Format::Text, Format::Pdf] {
            let cases = generate(28, 2026, Layouts::Mixed);
            let oracle = oracle::Oracle::new(&cases);
            let results: Vec<CaseResult> =
                cases.iter().map(|c| run_case(c, &oracle, format)).collect();
            let report = Report::new("oracle".into(), results);
            assert_eq!(report.errors(), 0, "{}", report.markdown());
            assert_eq!(report.precision(), 1.0, "{}", report.markdown());
            assert_eq!(report.recall(), 1.0, "{}", report.markdown());
            assert_eq!(report.verified_rate(), 1.0, "{}", report.markdown());
        }
    }

    #[test]
    fn sample_reader_scores_perfectly_on_the_classic_layout() {
        let results: Vec<CaseResult> = generate(21, 2026, Layouts::Classic)
            .iter()
            .map(|c| run_case(c, &SampleReader, Format::Text))
            .collect();
        let report = Report::new("sample".into(), results);
        assert_eq!(
            (report.precision(), report.recall()),
            (1.0, 1.0),
            "{}",
            report.markdown()
        );
    }
}
