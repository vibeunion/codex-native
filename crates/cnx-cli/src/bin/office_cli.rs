use anyhow::{bail, Result};
use cnx_runtime::tools::calc::parse_numbers;
use cnx_runtime::tools::office::{
    AsciiChart, DocxReader, DocxWriteOptions, DocxWriter, PptxReader, PptxSlideInput,
    PptxWriteOptions, PptxWriter, ReportInput, SlidesGenerator, TableData, TableQuery, XlsxReader,
    XlsxSheetInput, XlsxWriteOptions, XlsxWriter,
};
use std::fs;
use std::path::{Path, PathBuf};

fn print_help() {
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

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() || args.contains(&"--help".to_string()) || args.contains(&"-h".to_string()) {
        print_help();
        return Ok(());
    }

    let cmd1 = args.first().map(|s| s.as_str()).unwrap_or("");
    let cmd2 = args.get(1).map(|s| s.as_str()).unwrap_or("");

    match (cmd1, cmd2) {
        ("table", "query") => {
            let file = get_arg(&args, "--file")
                .unwrap_or_else(|| get_arg(&args, "-f").unwrap_or_default());
            if file.is_empty() {
                bail!("Missing --file argument");
            }
            let content = read_bounded_text(&PathBuf::from(&file))?;
            let delim = if file.ends_with(".tsv") { '\t' } else { ',' };
            let table = TableData::parse_csv(&content, delim)?;

            let filter_str = get_arg(&args, "--filter");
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

            let select_cols: Option<Vec<String>> = get_arg(&args, "--select")
                .map(|s| s.split(',').map(|c| c.trim().to_string()).collect());
            let sort_by = get_arg(&args, "--sort");
            let limit = if args.iter().any(|arg| arg == "--limit") {
                Some(
                    get_arg(&args, "--limit")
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
            let file = get_arg(&args, "--file")
                .unwrap_or_else(|| get_arg(&args, "-f").unwrap_or_default());
            if file.is_empty() {
                bail!("Missing --file argument");
            }
            let content = read_bounded_text(&PathBuf::from(&file))?;
            let delim = if file.ends_with(".tsv") { '\t' } else { ',' };
            let table = TableData::parse_csv(&content, delim)?;
            println!("{}", table.to_markdown());
        }
        ("table", "to-csv") => {
            let file = get_arg(&args, "--file")
                .unwrap_or_else(|| get_arg(&args, "-f").unwrap_or_default());
            if file.is_empty() {
                bail!("Missing --file argument");
            }
            let content = read_bounded_text(&PathBuf::from(&file))?;
            let table = TableData::parse_markdown(&content)?;
            print!("{}", table.to_csv(','));
        }
        ("table", "stats") => {
            let file = get_arg(&args, "--file")
                .unwrap_or_else(|| get_arg(&args, "-f").unwrap_or_default());
            let col = get_arg(&args, "--col").unwrap_or_default();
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
            let out = get_arg(&args, "--out")
                .or_else(|| get_arg(&args, "-o"))
                .unwrap_or_default();
            if out.trim().is_empty() {
                bail!("Missing --out <OUTPUT.xlsx> argument");
            }
            let sheet_name = get_arg(&args, "--sheet").filter(|s| !s.trim().is_empty());
            let inline_content = get_arg(&args, "--content");
            let input_file = get_arg(&args, "--file").or_else(|| get_arg(&args, "-f"));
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
                title: get_arg(&args, "--title").filter(|s| !s.trim().is_empty()),
                author: get_arg(&args, "--author")
                    .filter(|s| !s.trim().is_empty())
                    .or_else(|| {
                        Some(format!(
                            "{} Office",
                            cnx_runtime::AppIdentity::from_environment().brand_name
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
            let file = get_arg(&args, "--file")
                .unwrap_or_else(|| get_arg(&args, "-f").unwrap_or_default());
            if file.is_empty() {
                bail!("Missing --file argument");
            }
            let sheet = get_arg(&args, "--sheet");
            let limit = if args.iter().any(|a| a == "--limit") {
                get_arg(&args, "--limit")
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
            let out = get_arg(&args, "--out")
                .or_else(|| get_arg(&args, "-o"))
                .unwrap_or_default();
            if out.trim().is_empty() {
                bail!("Missing --out <OUTPUT.docx> argument");
            }
            let inline_content = get_arg(&args, "--content");
            let input_file = get_arg(&args, "--file").or_else(|| get_arg(&args, "-f"));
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
                title: get_arg(&args, "--title").filter(|s| !s.trim().is_empty()),
                author: get_arg(&args, "--author")
                    .filter(|s| !s.trim().is_empty())
                    .or_else(|| {
                        Some(format!(
                            "{} Office",
                            cnx_runtime::AppIdentity::from_environment().brand_name
                        ))
                    }),
            };
            let bytes = DocxWriter::write_markdown_to_file(Path::new(&out), &markdown, &opts)?;
            println!("✅ Word document saved to: {} ({} bytes)", out, bytes);
        }
        ("docx", "read") => {
            let file = get_arg(&args, "--file")
                .unwrap_or_else(|| get_arg(&args, "-f").unwrap_or_default());
            if file.is_empty() {
                bail!("Missing --file argument");
            }
            let text = DocxReader::extract_text_from_file(&PathBuf::from(file))?;
            println!("{}", text);
        }
        ("docx", "stats") => {
            let file = get_arg(&args, "--file")
                .unwrap_or_else(|| get_arg(&args, "-f").unwrap_or_default());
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
            let out = get_arg(&args, "--out")
                .or_else(|| get_arg(&args, "-o"))
                .unwrap_or_default();
            if out.trim().is_empty() {
                bail!("Missing --out <OUTPUT.pptx> argument");
            }
            let default_author = format!(
                "{} Office",
                cnx_runtime::AppIdentity::from_environment().brand_name
            );
            let author = get_arg(&args, "--author")
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(default_author);
            let title = get_arg(&args, "--title").filter(|s| !s.trim().is_empty());
            let inline_content = get_arg(&args, "--content");
            let input_file = get_arg(&args, "--file").or_else(|| get_arg(&args, "-f"));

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
                || get_arg(&args, "--topic").is_some()
                || args.iter().any(|a| a == "--slides")
            {
                let eff_title = title.as_deref().unwrap_or("年度战略与业务规划汇报");
                let topic =
                    get_arg(&args, "--topic").unwrap_or_else(|| "面向高绩效交付的工程赋能".into());
                let slides_count = if args.iter().any(|arg| arg == "--slides") {
                    get_arg(&args, "--slides")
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
            let file = get_arg(&args, "--file")
                .unwrap_or_else(|| get_arg(&args, "-f").unwrap_or_default());
            if file.is_empty() {
                bail!("Missing --file argument");
            }
            let preview = PptxReader::extract_preview_from_file(Path::new(&file))?;
            print!("{}", preview.to_markdown_summary());
        }
        ("slides", "gen") | ("slides", "generate") => {
            let title =
                get_arg(&args, "--title").unwrap_or_else(|| "年度战略与业务规划汇报".to_string());
            let topic =
                get_arg(&args, "--topic").unwrap_or_else(|| "面向高绩效交付的工程赋能".to_string());
            let slides_count = if args.iter().any(|arg| arg == "--slides") {
                get_arg(&args, "--slides")
                    .ok_or_else(|| anyhow::anyhow!("Missing --slides value"))?
                    .parse::<usize>()
                    .map_err(|_| anyhow::anyhow!("Invalid --slides value"))?
            } else {
                5
            };
            let author = format!(
                "{} Office",
                cnx_runtime::AppIdentity::from_environment().brand_name
            );
            let md = SlidesGenerator::generate_markdown_slides(
                &title,
                &topic,
                slides_count,
                Some(&author),
            )?;

            if let Some(out_path) = get_arg(&args, "--out") {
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
                get_arg(&args, "--labels").ok_or_else(|| anyhow::anyhow!("Missing --labels"))?;
            let values_str =
                get_arg(&args, "--values").ok_or_else(|| anyhow::anyhow!("Missing --values"))?;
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
            let file = get_arg(&args, "--file")
                .ok_or_else(|| anyhow::anyhow!("Missing --file report JSON"))?;
            let raw_json = read_bounded_text(&PathBuf::from(file))?;
            let input: ReportInput = serde_json::from_str(&raw_json)?;
            let report_title = input.title.clone();
            let report_author = input.author.clone();
            let report = input.render()?;
            if let Some(out_path) = get_arg(&args, "--out") {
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
