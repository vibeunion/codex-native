//! Multicall single-binary CLI dispatcher for `office-cli` and `calc-cli`.
//!
//! Enables a single packaged executable (via `argv[0]` symlink/hardlink basename
//! or `--multicall <office-cli|calc-cli>`) to serve all Office productivity and
//! scientific calculator commands directly from `cnx-tools` without shipping
//! duplicate multi-megabyte standalone binaries.

use crate::tools::calc::{
    parse_numbers, DateCalculator, FinanceEngine, LinearAlgebra, MathEvaluator, StatEngine,
    UnitConverter,
};
use crate::tools::office::{
    AsciiChart, DocxReader, DocxWriteOptions, DocxWriter, PptxReader, PptxSlideInput,
    PptxWriteOptions, PptxWriter, ReportInput, SlidesGenerator, TableData, TableQuery, XlsxReader,
    XlsxSheetInput, XlsxWriteOptions, XlsxWriter,
};
use anyhow::{bail, Result};
use cnx_protocol::AppIdentity;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MulticallTool {
    OfficeCli,
    CalcCli,
}

pub fn detect_multicall_tool_name(argv0: &OsStr) -> Option<MulticallTool> {
    let raw = argv0.to_string_lossy();
    let basename = raw
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(raw.as_ref())
        .trim();
    let stem = basename
        .strip_suffix(".exe")
        .or_else(|| basename.strip_suffix(".EXE"))
        .unwrap_or(basename);
    if stem.eq_ignore_ascii_case("office-cli") || stem.eq_ignore_ascii_case("office_cli") {
        Some(MulticallTool::OfficeCli)
    } else if stem.eq_ignore_ascii_case("calc-cli") || stem.eq_ignore_ascii_case("calc_cli") {
        Some(MulticallTool::CalcCli)
    } else {
        None
    }
}

fn parse_tool_token(raw: &str) -> Option<MulticallTool> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "office-cli" | "office_cli" | "office" => Some(MulticallTool::OfficeCli),
        "calc-cli" | "calc_cli" | "calc" => Some(MulticallTool::CalcCli),
        _ => None,
    }
}

/// Inspects an `argv` iterator (`argv[0]` followed by arguments). If `argv[0]`
/// resolves to `office-cli` or `calc-cli` (symlink/hardlink invocation), or if
/// `argv[1]` is `--multicall <tool>`, executes the tool and returns its exit code.
pub fn maybe_run_multicall_from_args<I>(args: I) -> Option<i32>
where
    I: IntoIterator<Item = OsString>,
{
    let collected: Vec<OsString> = args.into_iter().collect();
    let argv0 = collected.first()?;

    let (tool, forwarded): (MulticallTool, Vec<String>) =
        if let Some(detected) = detect_multicall_tool_name(argv0) {
            let tail = collected[1..]
                .iter()
                .map(|s| s.to_string_lossy().into_owned())
                .collect();
            (detected, tail)
        } else if collected
            .get(1)
            .and_then(|s| s.to_str())
            .is_some_and(|flag| flag == "--multicall")
        {
            let Some(tool_name) = collected.get(2).and_then(|s| s.to_str()) else {
                eprintln!("Missing tool name after --multicall (expected office-cli or calc-cli)");
                return Some(2);
            };
            let Some(detected) = parse_tool_token(tool_name) else {
                eprintln!("Unknown multicall tool '{tool_name}' (expected office-cli or calc-cli)");
                return Some(2);
            };
            let tail = collected[3..]
                .iter()
                .map(|s| s.to_string_lossy().into_owned())
                .collect();
            (detected, tail)
        } else {
            return None;
        };

    let outcome = match tool {
        MulticallTool::OfficeCli => run_office_cli_args(&forwarded),
        MulticallTool::CalcCli => run_calc_cli_args(&forwarded),
    };
    match outcome {
        Ok(()) => Some(0),
        Err(err) => {
            eprintln!("Error: {err:#}");
            Some(1)
        }
    }
}

pub fn maybe_run_multicall_from_env() -> Option<i32> {
    maybe_run_multicall_from_args(std::env::args_os())
}

fn print_office_help() {
    println!(
        r#"⚡ office-cli: Native Rust High-Performance Office Productivity Tool
======================================================================
Usage: office-cli <COMMAND> [OPTIONS]

COMMANDS:
  table query   --file <PATH> [--filter <COL=VAL>] [--select <COLS>] [--sort <COL>] [--limit <N>]
                Query, filter, slice, and sort CSV/TSV table datasets
  table to-md   --file <PATH>
                Convert CSV/TSV file to GitHub-formatted Markdown table
  table to-csv  --file <PATH>
                Convert Markdown table file to clean CSV
  table stats   --file <PATH> --col <COL_NAME>
                Calculate summary statistics (sum, mean, median, min, max) for a column
  xlsx write    --out <OUTPUT.xlsx> [--file <INPUT.csv|.tsv|.md|.json>] [--content <TEXT>] [--sheet <NAME>]
                Generate multi-sheet Excel .xlsx with frozen header, AutoFilter & leading-zero guard
  xlsx read     --file <PATH> [--sheet <NAME|INDEX>] [--limit <N>]
                Read worksheet tables from Excel .xlsx workbook
  docx write    --out <OUTPUT.docx> [--file <INPUT.md|.csv|.tsv>] [--content <MARKDOWN>] [--title <TITLE>]
                Generate formatted Word .docx file (headings, lists, bordered tables) in pure Rust
  docx read     --file <PATH>
                Extract all plain text, paragraphs, and tables from Word .docx file
  docx stats    --file <PATH>
                Calculate word count, character count, and estimated reading time
  pptx write    --out <OUTPUT.pptx> [--file <INPUT.md|.json>] [--content <MARKDOWN>] [--title <TITLE>] [--slides <N>]
                Generate 16:9 PowerPoint .pptx presentation (5 layouts, auto-fit & speaker notes)
  pptx read     --file <PATH>
                Extract slides, tables, and speaker notes from PowerPoint .pptx file
  slides gen    --title <TITLE> [--topic <TOPIC>] [--slides <N>] [--out <FILE.md|FILE.pptx>]
                Generate Marp Markdown or PowerPoint (.pptx) presentation deck
  chart bar     --labels <L1,L2,...> --values <V1,V2,...>
                Render Unicode/ASCII horizontal bar chart and sparkline
  report gen    --file <REPORT_JSON> [--out <FILE.md|FILE.docx|FILE.xlsx|FILE.pptx>]
                Generate formal Markdown, Word (.docx), Excel (.xlsx), or PowerPoint (.pptx) report

FLAGS:
  --help, -h    Show this help message
"#
    );
}

fn get_arg(args: &[String], flag: &str) -> Option<String> {
    let prefix = format!("{flag}=");
    for i in 0..args.len() {
        if args[i] == flag && i + 1 < args.len() {
            return Some(args[i + 1].clone());
        }
        if let Some(val) = args[i].strip_prefix(&prefix) {
            return Some(val.to_string());
        }
    }
    None
}

fn read_bounded_text(path: &Path) -> Result<String> {
    const MAX_OFFICE_INPUT_BYTES: u64 = 50 * 1024 * 1024;
    let meta = fs::metadata(path)?;
    if meta.len() > MAX_OFFICE_INPUT_BYTES {
        bail!(
            "File {} is {} bytes (exceeds 50 MiB CLI limit)",
            path.display(),
            meta.len()
        );
    }
    Ok(fs::read_to_string(path)?)
}

pub fn run_office_cli_args(args: &[String]) -> Result<()> {
    if args.is_empty()
        || args.iter().any(|a| a == "--help" || a == "-h")
    {
        print_office_help();
        return Ok(());
    }

    let cmd1 = args.first().map(|s| s.as_str()).unwrap_or("");
    let cmd2 = args.get(1).map(|s| s.as_str()).unwrap_or("");

    match (cmd1, cmd2) {
        ("table", "query") => {
            let file = get_arg(args, "--file")
                .unwrap_or_else(|| get_arg(args, "-f").unwrap_or_default());
            if file.is_empty() {
                bail!("Missing --file argument");
            }
            let content = read_bounded_text(&PathBuf::from(&file))?;
            let delim = if file.ends_with(".tsv") { '\t' } else { ',' };
            let table = TableData::parse_csv(&content, delim)?;

            let filter_str = get_arg(args, "--filter");
            let (filter_col, filter_op, filter_val) = if let Some(ref f) = filter_str {
                if let Some(pos) = f.find("!=") {
                    (Some(&f[..pos]), Some("!="), Some(&f[pos + 2..]))
                } else if let Some(pos) = f.find(">=") {
                    (Some(&f[..pos]), Some(">="), Some(&f[pos + 2..]))
                } else if let Some(pos) = f.find("<=") {
                    (Some(&f[..pos]), Some("<="), Some(&f[pos + 2..]))
                } else if let Some(pos) = f.find('=') {
                    (Some(&f[..pos]), Some("="), Some(&f[pos + 1..]))
                } else if let Some(pos) = f.find('>') {
                    (Some(&f[..pos]), Some(">"), Some(&f[pos + 1..]))
                } else if let Some(pos) = f.find('<') {
                    (Some(&f[..pos]), Some("<"), Some(&f[pos + 1..]))
                } else {
                    bail!("Invalid filter expression: {}", f)
                }
            } else {
                (None, None, None)
            };

            let select_cols: Option<Vec<String>> = get_arg(args, "--select")
                .map(|s| s.split(',').map(|c| c.trim().to_string()).collect());
            let sort_by = get_arg(args, "--sort");
            let limit = if args.iter().any(|arg| arg == "--limit") {
                Some(
                    get_arg(args, "--limit")
                        .ok_or_else(|| anyhow::anyhow!("Missing --limit value"))?
                        .parse::<usize>()
                        .map_err(|_| anyhow::anyhow!("Invalid --limit value"))?,
                )
            } else {
                None
            };

            let res = table.query(TableQuery {
                filter_col: filter_col.map(str::trim),
                filter_op,
                filter_val: filter_val.map(str::trim),
                select_cols: select_cols.as_deref(),
                sort_by: sort_by.as_deref(),
                ascending: true,
                limit,
            })?;

            println!("{}", res.to_markdown());
        }
        ("table", "to-md") => {
            let file = get_arg(args, "--file")
                .unwrap_or_else(|| get_arg(args, "-f").unwrap_or_default());
            if file.is_empty() {
                bail!("Missing --file argument");
            }
            let content = read_bounded_text(&PathBuf::from(&file))?;
            let delim = if file.ends_with(".tsv") { '\t' } else { ',' };
            let table = TableData::parse_csv(&content, delim)?;
            println!("{}", table.to_markdown());
        }
        ("table", "to-csv") => {
            let file = get_arg(args, "--file")
                .unwrap_or_else(|| get_arg(args, "-f").unwrap_or_default());
            if file.is_empty() {
                bail!("Missing --file argument");
            }
            let content = read_bounded_text(&PathBuf::from(&file))?;
            let table = TableData::parse_markdown(&content)?;
            print!("{}", table.to_csv(','));
        }
        ("table", "stats") => {
            let file = get_arg(args, "--file")
                .unwrap_or_else(|| get_arg(args, "-f").unwrap_or_default());
            let col = get_arg(args, "--col").unwrap_or_default();
            if file.is_empty() || col.is_empty() {
                bail!("Both --file and --col arguments are required");
            }
            let content = read_bounded_text(&PathBuf::from(&file))?;
            let delim = if file.ends_with(".tsv") { '\t' } else { ',' };
            let table = TableData::parse_csv(&content, delim)?;
            let stats = table.column_stats(&col)?;
            println!("{}", serde_json::to_string_pretty(&stats)?);
        }
        ("xlsx", "write") | ("xlsx", "gen") | ("xlsx", "generate") => {
            let out = get_arg(args, "--out")
                .or_else(|| get_arg(args, "-o"))
                .unwrap_or_default();
            if out.trim().is_empty() {
                bail!("Missing --out <OUTPUT.xlsx> argument");
            }
            let sheet_name = get_arg(args, "--sheet").filter(|s| !s.trim().is_empty());
            let inline_content = get_arg(args, "--content");
            let input_file = get_arg(args, "--file").or_else(|| get_arg(args, "-f"));
            let sheets = if let Some(c) = inline_content {
                XlsxWriter::parse_sheets_from_text(&c, ',', sheet_name.as_deref())?
            } else if let Some(f) = input_file {
                let p = PathBuf::from(&f);
                let raw = read_bounded_text(&p)?;
                let ext = p
                    .extension()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                if ext == "json" {
                    if let Ok(s) = serde_json::from_str::<Vec<XlsxSheetInput>>(&raw) {
                        s
                    } else {
                        let rep: ReportInput = serde_json::from_str(&raw)?;
                        XlsxWriter::sheets_from_report(&rep)?
                    }
                } else {
                    let delim = if ext == "tsv" { '\t' } else { ',' };
                    XlsxWriter::parse_sheets_from_text(&raw, delim, sheet_name.as_deref())?
                }
            } else {
                bail!("Either --file <INPUT> or --content <TEXT> is required for 'xlsx write'");
            };
            let opts = XlsxWriteOptions {
                title: get_arg(args, "--title").filter(|s| !s.trim().is_empty()),
                author: get_arg(args, "--author")
                    .filter(|s| !s.trim().is_empty())
                    .or_else(|| {
                        Some(format!(
                            "{} Office",
                            AppIdentity::from_environment().brand_name
                        ))
                    }),
                default_sheet_name: sheet_name,
                freeze_header: true,
            };
            let bytes = XlsxWriter::write_sheets_to_file(Path::new(&out), &sheets, &opts)?;
            println!(
                "✅ Excel workbook saved to: {} ({} sheet(s), {} bytes)",
                out,
                sheets.len(),
                bytes
            );
        }
        ("xlsx", "read") => {
            let file = get_arg(args, "--file")
                .unwrap_or_else(|| get_arg(args, "-f").unwrap_or_default());
            if file.is_empty() {
                bail!("Missing --file argument");
            }
            let sheet = get_arg(args, "--sheet");
            let limit = if args.iter().any(|a| a == "--limit") {
                get_arg(args, "--limit")
                    .ok_or_else(|| anyhow::anyhow!("Missing --limit value"))?
                    .parse::<usize>()
                    .map_err(|_| anyhow::anyhow!("Invalid --limit value"))?
            } else {
                200
            };
            let preview =
                XlsxReader::extract_preview_from_file(Path::new(&file), sheet.as_deref(), limit)?;
            print!("{}", preview.to_markdown_summary());
        }
        ("docx", "write") | ("docx", "gen") | ("docx", "generate") => {
            let out = get_arg(args, "--out")
                .or_else(|| get_arg(args, "-o"))
                .unwrap_or_default();
            if out.trim().is_empty() {
                bail!("Missing --out <OUTPUT.docx> argument");
            }
            let inline_content = get_arg(args, "--content");
            let input_file = get_arg(args, "--file").or_else(|| get_arg(args, "-f"));
            let markdown = if let Some(c) = inline_content {
                c
            } else if let Some(f) = input_file {
                let p = PathBuf::from(&f);
                let raw = read_bounded_text(&p)?;
                let ext = p
                    .extension()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                if ext == "csv" || ext == "tsv" {
                    let delim = if ext == "tsv" { '\t' } else { ',' };
                    TableData::parse_csv(&raw, delim)?.to_markdown()
                } else {
                    raw
                }
            } else {
                bail!("Either --file <INPUT> or --content <MARKDOWN> is required for 'docx write'");
            };
            if markdown.trim().is_empty() {
                bail!("Input content for 'docx write' cannot be empty");
            }
            let opts = DocxWriteOptions {
                title: get_arg(args, "--title").filter(|s| !s.trim().is_empty()),
                author: get_arg(args, "--author")
                    .filter(|s| !s.trim().is_empty())
                    .or_else(|| {
                        Some(format!(
                            "{} Office",
                            AppIdentity::from_environment().brand_name
                        ))
                    }),
            };
            let bytes = DocxWriter::write_markdown_to_file(Path::new(&out), &markdown, &opts)?;
            println!("✅ Word document saved to: {} ({} bytes)", out, bytes);
        }
        ("docx", "read") => {
            let file = get_arg(args, "--file")
                .unwrap_or_else(|| get_arg(args, "-f").unwrap_or_default());
            if file.is_empty() {
                bail!("Missing --file argument");
            }
            let text = DocxReader::extract_text_from_file(&PathBuf::from(file))?;
            println!("{}", text);
        }
        ("docx", "stats") => {
            let file = get_arg(args, "--file")
                .unwrap_or_else(|| get_arg(args, "-f").unwrap_or_default());
            if file.is_empty() {
                bail!("Missing --file argument");
            }
            let p = PathBuf::from(&file);
            let text = if p.extension().and_then(|s| s.to_str()) == Some("docx") {
                DocxReader::extract_text_from_file(&p)?
            } else {
                read_bounded_text(&p)?
            };
            let stats = DocxReader::compute_doc_stats(&text);
            println!("{}", serde_json::to_string_pretty(&stats)?);
        }
        ("pptx", "write") | ("pptx", "gen") | ("pptx", "generate") => {
            let out = get_arg(args, "--out")
                .or_else(|| get_arg(args, "-o"))
                .unwrap_or_default();
            if out.trim().is_empty() {
                bail!("Missing --out <OUTPUT.pptx> argument");
            }
            let default_author = format!(
                "{} Office",
                AppIdentity::from_environment().brand_name
            );
            let author = get_arg(args, "--author")
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(default_author);
            let title = get_arg(args, "--title").filter(|s| !s.trim().is_empty());
            let inline_content = get_arg(args, "--content");
            let input_file = get_arg(args, "--file").or_else(|| get_arg(args, "-f"));

            let slides = if let Some(c) = inline_content {
                PptxWriter::parse_slides_from_markdown(&c)?
            } else if let Some(f) = input_file {
                let p = PathBuf::from(&f);
                let raw = read_bounded_text(&p)?;
                if p.extension()
                    .and_then(|s| s.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("json"))
                {
                    if let Ok(s) = serde_json::from_str::<Vec<PptxSlideInput>>(&raw) {
                        s
                    } else {
                        let rep: ReportInput = serde_json::from_str(&raw)?;
                        PptxWriter::slides_from_report(&rep)?
                    }
                } else {
                    PptxWriter::parse_slides_from_markdown(&raw)?
                }
            } else if title.is_some()
                || get_arg(args, "--topic").is_some()
                || args.iter().any(|a| a == "--slides")
            {
                let eff_title = title.as_deref().unwrap_or("年度战略与业务规划汇报");
                let topic =
                    get_arg(args, "--topic").unwrap_or_else(|| "面向高绩效交付的工程赋能".into());
                let slides_count = if args.iter().any(|arg| arg == "--slides") {
                    get_arg(args, "--slides")
                        .ok_or_else(|| anyhow::anyhow!("Missing --slides value"))?
                        .parse::<usize>()
                        .map_err(|_| anyhow::anyhow!("Invalid --slides value"))?
                } else {
                    5
                };
                let md = SlidesGenerator::generate_markdown_slides(
                    eff_title,
                    &topic,
                    slides_count,
                    Some(&author),
                )?;
                PptxWriter::parse_slides_from_markdown(&md)?
            } else {
                bail!("Provide --file <INPUT>, --content <MARKDOWN>, or --title <TITLE> for 'pptx write'");
            };

            let opts = PptxWriteOptions {
                title,
                author: Some(author),
            };
            let bytes = PptxWriter::write_slides_to_file(Path::new(&out), &slides, &opts)?;
            println!("✅ PowerPoint deck saved to: {} ({} bytes)", out, bytes);
        }
        ("pptx", "read") => {
            let file = get_arg(args, "--file")
                .unwrap_or_else(|| get_arg(args, "-f").unwrap_or_default());
            if file.is_empty() {
                bail!("Missing --file argument");
            }
            let preview = PptxReader::extract_preview_from_file(Path::new(&file))?;
            print!("{}", preview.to_markdown_summary());
        }
        ("slides", "gen") | ("slides", "generate") => {
            let title =
                get_arg(args, "--title").unwrap_or_else(|| "年度战略与业务规划汇报".to_string());
            let topic =
                get_arg(args, "--topic").unwrap_or_else(|| "面向高绩效交付的工程赋能".to_string());
            let slides_count = if args.iter().any(|arg| arg == "--slides") {
                get_arg(args, "--slides")
                    .ok_or_else(|| anyhow::anyhow!("Missing --slides value"))?
                    .parse::<usize>()
                    .map_err(|_| anyhow::anyhow!("Invalid --slides value"))?
            } else {
                5
            };
            let author = format!("{} Office", AppIdentity::from_environment().brand_name);
            let md = SlidesGenerator::generate_markdown_slides(
                &title,
                &topic,
                slides_count,
                Some(&author),
            )?;

            if let Some(out_path) = get_arg(args, "--out") {
                let p = Path::new(&out_path);
                if p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("pptx"))
                {
                    let slides = PptxWriter::parse_slides_from_markdown(&md)?;
                    let opts = PptxWriteOptions {
                        title: Some(title),
                        author: Some(author),
                    };
                    let bytes = PptxWriter::write_slides_to_file(p, &slides, &opts)?;
                    println!(
                        "✅ PowerPoint deck saved to: {} ({} bytes)",
                        out_path, bytes
                    );
                } else {
                    fs::write(&out_path, &md)?;
                    println!("✅ Presentation deck saved to: {}", out_path);
                }
            } else {
                println!("{}", md);
            }
        }
        ("chart", "bar") => {
            let labels_str =
                get_arg(args, "--labels").ok_or_else(|| anyhow::anyhow!("Missing --labels"))?;
            let values_str =
                get_arg(args, "--values").ok_or_else(|| anyhow::anyhow!("Missing --values"))?;
            let labels: Vec<String> = labels_str
                .split(',')
                .map(|s| s.trim().to_string())
                .collect();
            let values: Vec<f64> = parse_numbers(&values_str)?;
            let chart = AsciiChart::bar_chart(&labels, &values, 30)?;
            let spark = AsciiChart::sparkline(&values);
            println!(
                "📊 ASCII Bar Chart:\n\n{}\nTrend Sparkline: {}\n",
                chart, spark
            );
        }
        ("report", "gen") | ("report", "generate") => {
            let file = get_arg(args, "--file")
                .ok_or_else(|| anyhow::anyhow!("Missing --file report JSON"))?;
            let raw_json = read_bounded_text(&PathBuf::from(file))?;
            let input: ReportInput = serde_json::from_str(&raw_json)?;
            let report_title = input.title.clone();
            let report_author = input.author.clone();
            let report = input.render()?;
            if let Some(out_path) = get_arg(args, "--out") {
                let p = Path::new(&out_path);
                let ext = p
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                match ext.as_str() {
                    "docx" => {
                        let opts = DocxWriteOptions {
                            title: Some(report_title),
                            author: Some(report_author),
                        };
                        let bytes = DocxWriter::write_markdown_to_file(p, &report, &opts)?;
                        println!(
                            "✅ Office Word report saved to: {} ({} bytes)",
                            out_path, bytes
                        );
                    }
                    "xlsx" => {
                        let sheets = XlsxWriter::sheets_from_report(&input)?;
                        let opts = XlsxWriteOptions {
                            title: Some(report_title),
                            author: Some(report_author),
                            ..Default::default()
                        };
                        let bytes = XlsxWriter::write_sheets_to_file(p, &sheets, &opts)?;
                        println!(
                            "✅ Office Excel report saved to: {} ({} bytes)",
                            out_path, bytes
                        );
                    }
                    "pptx" => {
                        let slides = PptxWriter::slides_from_report(&input)?;
                        let opts = PptxWriteOptions {
                            title: Some(report_title),
                            author: Some(report_author),
                        };
                        let bytes = PptxWriter::write_slides_to_file(p, &slides, &opts)?;
                        println!(
                            "✅ Office PowerPoint report saved to: {} ({} bytes)",
                            out_path, bytes
                        );
                    }
                    _ => {
                        fs::write(&out_path, &report)?;
                        println!("✅ Office report saved to: {}", out_path);
                    }
                }
            } else {
                println!("{}", report);
            }
        }
        _ => {
            bail!(
                "Unknown command: '{} {}'. Run with --help for usage.",
                cmd1,
                cmd2
            );
        }
    }
    Ok(())
}

fn print_calc_help() {
    println!(
        r#"🔬 calc-cli: Native Rust High-Performance Scientific & Math Calculator
======================================================================
Usage: calc-cli <COMMAND> [OPTIONS]

COMMANDS:
  eval     "<EXPRESSION>"
           Evaluate mathematical and scientific expressions
  stat     "<N1,N2,N3,...>"
           Compute comprehensive descriptive statistics (mean, median, std_dev, IQR, percentiles)
  regress  "<X1,X2,...>" "<Y1,Y2,...>"
           Linear regression line (y = mx + b), Pearson correlation r, and R²
  matrix   mul "<MAT_A>" "<MAT_B>" | det "<MAT>" | transpose "<MAT>"
           Matrix multiplication, determinant, or transposition
  vector   dot "<V1>" "<V2>" | cosine "<V1>" "<V2>" | norm "<V>"
           Vector dot product, cosine similarity, or Euclidean norm
  finance  pmt --principal <P> --rate <R> --periods <N>
           finance compound --principal <P> --rate <R> --periods <N>
           finance cagr --principal <P> --value <V> --periods <N>
  convert  <VAL> <FROM_UNIT> <TO_UNIT>
           Physical, temperature, and digital storage unit conversions
  date     diff <YYYY-MM-DD> <YYYY-MM-DD>
           Calculate calendar days and business days (excluding weekends)

FLAGS:
  --help, -h    Show this help message
"#
    );
}

fn number_option(args: &[String], flag: &str, default: f64) -> Result<f64> {
    let Some(index) = args.iter().position(|arg| arg == flag) else {
        return Ok(default);
    };
    let raw = args
        .get(index + 1)
        .ok_or_else(|| anyhow::anyhow!("Missing value for {flag}"))?;
    let number: f64 = raw
        .parse()
        .map_err(|_| anyhow::anyhow!("Invalid number for {flag}: {raw}"))?;
    if !number.is_finite() {
        bail!("{flag} must be finite");
    }
    Ok(number)
}

pub fn run_calc_cli_args(args: &[String]) -> Result<()> {
    if args.is_empty() || args.iter().any(|a| a == "--help" || a == "-h") {
        print_calc_help();
        return Ok(());
    }

    let cmd1 = args.first().map(|s| s.as_str()).unwrap_or("");
    match cmd1 {
        "eval" => {
            let expr = args
                .get(1)
                .ok_or_else(|| anyhow::anyhow!("Missing expression to evaluate"))?;
            let val = MathEvaluator::eval(expr)?;
            println!("Expression: {}", expr);
            println!("Result:     {}", val);
            println!("Precise:    {:.10}", val);
        }
        "stat" => {
            let nums_str = args
                .get(1)
                .ok_or_else(|| anyhow::anyhow!("Missing numbers string"))?;
            let data: Vec<f64> = parse_numbers(nums_str)?;
            let summary = StatEngine::compute(&data)?;
            println!("📊 Descriptive Statistics (N = {}):", summary.count);
            println!("  • Sum:       {:.4}", summary.sum);
            println!("  • Mean:      {:.4}", summary.mean);
            println!("  • Median:    {:.4}", summary.median);
            if let Some(m) = summary.mode {
                println!("  • Mode:      {:.4}", m);
            }
            println!(
                "  • Std Dev:   {:.4} (Variance: {:.4})",
                summary.std_dev, summary.variance
            );
            println!(
                "  • Min / Max: {:.4} / {:.4} (Range: {:.4})",
                summary.min, summary.max, summary.range
            );
            println!(
                "  • IQR:       {:.4} [Q1: {:.4}, Q3: {:.4}]",
                summary.iqr, summary.q1, summary.q3
            );
            println!(
                "  • P90 / P95: {:.4} / {:.4} (P99: {:.4})",
                summary.p90, summary.p95, summary.p99
            );
        }
        "regress" => {
            let x_str = args
                .get(1)
                .ok_or_else(|| anyhow::anyhow!("Missing X vector"))?;
            let y_str = args
                .get(2)
                .ok_or_else(|| anyhow::anyhow!("Missing Y vector"))?;
            let x: Vec<f64> = parse_numbers(x_str)?;
            let y: Vec<f64> = parse_numbers(y_str)?;
            let (slope, intercept, r, r_sq) = StatEngine::linear_regression(&x, &y)?;
            let sign = if intercept >= 0.0 { "+" } else { "-" };
            println!("📈 Linear Regression Analysis (N = {}):", x.len());
            println!(
                "  • Model Equation:      y = {:.6} * x {} {:.6}",
                slope,
                sign,
                intercept.abs()
            );
            println!("  • Slope (m):           {:.6}", slope);
            println!("  • Intercept (b):       {:.6}", intercept);
            println!("  • Pearson r:           {:.6}", r);
            println!(
                "  • R² Determination:    {:.6} ({:.2}% variance explained)",
                r_sq,
                r_sq * 100.0
            );
        }
        "matrix" => {
            let sub = args.get(1).map(|s| s.as_str()).unwrap_or("mul");
            match sub {
                "mul" => {
                    let a_str = args
                        .get(2)
                        .ok_or_else(|| anyhow::anyhow!("Missing Matrix A"))?;
                    let b_str = args
                        .get(3)
                        .ok_or_else(|| anyhow::anyhow!("Missing Matrix B"))?;
                    let a: Vec<Vec<f64>> = serde_json::from_str(a_str)?;
                    let b: Vec<Vec<f64>> = serde_json::from_str(b_str)?;
                    let res = LinearAlgebra::matrix_multiply(&a, &b)?;
                    println!(
                        "Result Matrix ({}x{}):",
                        res.len(),
                        res.first().map_or(0, Vec::len)
                    );
                    println!("{}", serde_json::to_string_pretty(&res)?);
                }
                "det" => {
                    let a_str = args
                        .get(2)
                        .ok_or_else(|| anyhow::anyhow!("Missing Matrix"))?;
                    let a: Vec<Vec<f64>> = serde_json::from_str(a_str)?;
                    let det = LinearAlgebra::matrix_determinant(&a)?;
                    println!("Matrix Determinant: {:.8}", det);
                }
                "transpose" => {
                    let a_str = args
                        .get(2)
                        .ok_or_else(|| anyhow::anyhow!("Missing Matrix"))?;
                    let a: Vec<Vec<f64>> = serde_json::from_str(a_str)?;
                    let res = LinearAlgebra::matrix_transpose(&a)?;
                    println!("{}", serde_json::to_string_pretty(&res)?);
                }
                _ => bail!("Unknown matrix command: {}", sub),
            }
        }
        "vector" => {
            let sub = args.get(1).map(|s| s.as_str()).unwrap_or("dot");
            let v1_str = args
                .get(2)
                .ok_or_else(|| anyhow::anyhow!("Missing Vector 1"))?;
            let v1: Vec<f64> = serde_json::from_str(v1_str)?;
            match sub {
                "dot" => {
                    let v2_str = args
                        .get(3)
                        .ok_or_else(|| anyhow::anyhow!("Missing Vector 2"))?;
                    let v2: Vec<f64> = serde_json::from_str(v2_str)?;
                    let dot = LinearAlgebra::vector_dot(&v1, &v2)?;
                    println!("Vector Dot Product: {:.8}", dot);
                }
                "cosine" => {
                    let v2_str = args
                        .get(3)
                        .ok_or_else(|| anyhow::anyhow!("Missing Vector 2"))?;
                    let v2: Vec<f64> = serde_json::from_str(v2_str)?;
                    let sim = LinearAlgebra::vector_cosine_similarity(&v1, &v2)?;
                    println!(
                        "Cosine Similarity: {:.8} (Angle: {:.2}°)",
                        sim,
                        sim.clamp(-1.0, 1.0).acos().to_degrees()
                    );
                }
                "norm" => {
                    let norm = LinearAlgebra::vector_norm(&v1);
                    println!("Euclidean Norm (L2): {:.8}", norm);
                }
                _ => bail!("Unknown vector command: {}", sub),
            }
        }
        "finance" => {
            let sub = args.get(1).map(|s| s.as_str()).unwrap_or("pmt");
            match sub {
                "pmt" => {
                    let pv = number_option(args, "--principal", 1_000_000.0)?;
                    let rate = number_option(args, "--rate", 0.0385)?;
                    let periods = number_option(args, "--periods", 360.0)?;
                    let (monthly, total, interest) = FinanceEngine::pmt(rate / 12.0, periods, pv)?;
                    println!("💰 Loan PMT Analysis:");
                    println!("  • Principal:       {:.2}", pv);
                    println!("  • Annual Rate:     {:.2}%", rate * 100.0);
                    println!(
                        "  • Periods:         {} months ({:.1} years)",
                        periods,
                        periods / 12.0
                    );
                    println!("  • Monthly Payment: {:.2}", monthly);
                    println!("  • Total Payment:   {:.2}", total);
                    println!("  • Total Interest:  {:.2}", interest);
                }
                "compound" => {
                    let p = number_option(args, "--principal", 10_000.0)?;
                    let r = number_option(args, "--rate", 0.06)?;
                    let periods = number_option(args, "--periods", 10.0)?;
                    let (amount, interest) = FinanceEngine::compound_interest(p, r, 12.0, periods)?;
                    println!("📈 Compound Interest:");
                    println!("  • Future Value:    {:.2}", amount);
                    println!("  • Total Interest:  {:.2}", interest);
                    if p.abs() > f64::EPSILON {
                        println!("  • Growth Factor:   {:.2}x", amount / p);
                    } else {
                        println!("  • Growth Factor:   N/A");
                    }
                }
                "cagr" => {
                    let begin = number_option(args, "--principal", 100.0)?;
                    let end = number_option(args, "--value", 250.0)?;
                    let years = number_option(args, "--periods", 5.0)?;
                    let cagr = FinanceEngine::cagr(begin, end, years)?;
                    println!("📊 CAGR: {:.4} ({:.2}%)", cagr, cagr * 100.0);
                }
                _ => bail!("Unknown finance command: {}", sub),
            }
        }
        "convert" => {
            let val: f64 = args
                .get(1)
                .and_then(|s| s.parse().ok())
                .ok_or_else(|| anyhow::anyhow!("Missing numeric value"))?;
            let from = args
                .get(2)
                .ok_or_else(|| anyhow::anyhow!("Missing from unit"))?;
            let to = args
                .get(3)
                .ok_or_else(|| anyhow::anyhow!("Missing to unit"))?;
            let converted = UnitConverter::convert(val, from, to)?;
            println!("🔄 Conversion: {} {} = {} {}", val, from, converted, to);
        }
        "date" => {
            let d1 = args
                .get(2)
                .ok_or_else(|| anyhow::anyhow!("Missing start date (YYYY-MM-DD)"))?;
            let d2 = args
                .get(3)
                .ok_or_else(|| anyhow::anyhow!("Missing end date (YYYY-MM-DD)"))?;
            let days = DateCalculator::days_between(d1, d2)?;
            let b_days = DateCalculator::business_days_between(d1, d2)?;
            println!("📅 Date Calculation ({} -> {}):", d1, d2);
            println!("  • Calendar Days:  {} days", days);
            println!("  • Business Days:  {} days (excluding weekends)", b_days);
            println!("  • Full Weeks:     {:.1} weeks", (days as f64) / 7.0);
        }
        _ => {
            bail!("Unknown command: '{}'. Run with --help for usage.", cmd1);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detect_multicall_tool_name_handles_unix_and_windows_paths() {
        assert_eq!(
            detect_multicall_tool_name(OsStr::new("office-cli")),
            Some(MulticallTool::OfficeCli)
        );
        assert_eq!(
            detect_multicall_tool_name(OsStr::new("/Applications/Codex Native.app/Contents/MacOS/calc-cli")),
            Some(MulticallTool::CalcCli)
        );
        assert_eq!(
            detect_multicall_tool_name(OsStr::new(r"C:\Program Files\Codex Native\OFFICE-CLI.EXE")),
            Some(MulticallTool::OfficeCli)
        );
        assert_eq!(
            detect_multicall_tool_name(OsStr::new("/usr/local/bin/codex-native")),
            None
        );
    }

    #[test]
    fn maybe_run_multicall_dispatches_symlink_and_explicit_flag() {
        assert_eq!(
            maybe_run_multicall_from_args([
                OsString::from("codex-native"),
                OsString::from("--version"),
            ]),
            None
        );
        assert_eq!(
            maybe_run_multicall_from_args([
                OsString::from("/opt/app/calc-cli"),
                OsString::from("eval"),
                OsString::from("2 + 3 * 4"),
            ]),
            Some(0)
        );
        assert_eq!(
            maybe_run_multicall_from_args([
                OsString::from("codex-native"),
                OsString::from("--multicall"),
                OsString::from("calc-cli"),
                OsString::from("stat"),
                OsString::from("10, 20, 30, 40"),
            ]),
            Some(0)
        );
    }
}
