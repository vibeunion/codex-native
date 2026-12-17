use cnx_runtime::tools::office::{DocxReader, PptxReader, TableData, XlsxReader};
use cnx_runtime::tools::standard_tools;
use serde_json::{json, Value};
use std::process::Command;
use tempfile::tempdir;

#[test]
fn malformed_markdown_returns_errors_without_panicking() {
    // Boundaries: missing cells, bad separator, short/long rows, incomplete border.
    for markdown in [
        "|\n|",
        "| a |\n| not a separator |",
        "| a | b |\n| --- |",
        "| a | b |\n| --- | --- |\n| one |",
        "| a |\n| --- |\n| one | two |",
        "| a |\n| --- |\n| missing border",
    ] {
        assert!(
            TableData::parse_markdown(markdown).is_err(),
            "accepted {markdown:?}"
        );
    }
    let aligned = TableData::parse_markdown("| a | b |\n| :--- | ---: |\n| 1 | 2 |");
    assert_eq!(aligned.unwrap().rows, vec![vec!["1", "2"]]);
}

#[test]
fn csv_preserves_whitespace_and_empty_records() {
    // Boundaries: empty/header-only, quoted empty EOF, empty records, CR/LF/CRLF.
    assert!(TableData::parse_csv("", ',').is_err());
    let quoted_header = TableData::parse_csv("\"\"", ',').unwrap();
    assert_eq!(quoted_header.headers, vec![""]);
    assert!(quoted_header.rows.is_empty());
    for newline in ["\n", "\r", "\r\n"] {
        let csv = format!("name,value{newline}\" Alice \",  spaced  {newline},{newline}");
        let table = TableData::parse_csv(&csv, ',').unwrap();
        assert_eq!(
            table.rows,
            vec![vec![" Alice ", "  spaced  "], vec!["", ""]]
        );
        let roundtrip = TableData::parse_csv(&table.to_csv(','), ',').unwrap();
        assert_eq!(roundtrip.headers, table.headers);
        assert_eq!(roundtrip.rows, table.rows);
    }
    let empty_rows = TableData::parse_csv("header\n\n\"\"", ',').unwrap();
    assert_eq!(empty_rows.rows, vec![vec![""], vec![""]]);
}

#[test]
fn malformed_csv_quotes_are_rejected_without_removing_characters() {
    for csv in [
        "name\nab\"cd\"\n",
        "name\n\"ab\"cd\n",
        "name\n \"ab\"\n",
        "name\n\"ab\" \n",
    ] {
        assert!(TableData::parse_csv(csv, ',').is_err(), "accepted {csv:?}");
    }
    let table = TableData::parse_csv("name,note\n\"a\"\"b\",\"first\nsecond\"\n", ',').unwrap();
    assert_eq!(table.rows, vec![vec!["a\"b", "first\nsecond"]]);
}

#[test]
fn office_cli_csv_output_does_not_add_a_record() {
    let workspace = tempdir().unwrap();
    let table = TableData::new(
        vec!["name".into(), "note".into()],
        vec![
            vec!["Alice".into(), "first\nsecond".into()],
            vec!["".into(), "".into()],
        ],
    );
    let markdown = workspace.path().join("table.md");
    std::fs::write(&markdown, table.to_markdown()).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_office-cli"))
        .args(["table", "to-csv", "--file"])
        .arg(&markdown)
        .output()
        .unwrap();
    assert!(output.status.success());
    let csv = String::from_utf8(output.stdout).unwrap();
    assert_eq!(csv, table.to_csv(','));
    assert_eq!(TableData::parse_csv(&csv, ',').unwrap().rows, table.rows);
}

#[test]
fn markdown_requires_an_unescaped_closing_border() {
    for row in [r"| left\|", r"| left\\\|"] {
        assert!(TableData::parse_markdown(&format!("| a |\n| --- |\n{row}")).is_err());
    }
    let table = TableData::parse_markdown("| a |\n| --- |\n| left\\\\|").unwrap();
    assert_eq!(table.rows, vec![vec!["left\\"]]);
}

#[test]
fn markdown_roundtrip_preserves_cell_boundaries_and_text() {
    let cells = [
        "left|right",
        "first\nsecond",
        "first\r\nsecond",
        r"back\slash\|pipe",
        " literal <br> &amp; &#10; ",
        "\t tabs \t",
        "   ",
        "",
        "中文🙂",
    ];
    let table = TableData::new(
        vec!["header|with\nbreak".into(), " note ".into()],
        cells
            .iter()
            .map(|cell| vec![cell.to_string(), "other".into()])
            .collect(),
    );
    let markdown = table.to_markdown();
    assert_eq!(markdown.lines().count(), cells.len() + 2);
    let restored = TableData::parse_markdown(&markdown).unwrap();
    assert_eq!(restored.headers, table.headers);
    assert_eq!(restored.rows, table.rows);
    let escaped = TableData::parse_markdown("| a |\n| --- |\n| left\\|right |").unwrap();
    assert_eq!(escaped.rows, vec![vec!["left|right"]]);
}

#[test]
fn markdown_roundtrip_preserves_unicode_boundary_whitespace() {
    let table = TableData::new(
        vec!["\u{2003}name\u{a0}".into()],
        [
            "\u{2003}Alice\u{a0}",
            "\u{b}Bob\u{c}",
            "\u{3000}",
            "\t\n\r ",
        ]
        .iter()
        .map(|cell| vec![cell.to_string()])
        .collect(),
    );
    let restored = TableData::parse_markdown(&table.to_markdown()).unwrap();
    assert_eq!(restored.headers, table.headers);
    assert_eq!(restored.rows, table.rows);
}

#[tokio::test]
async fn explicit_search_read_errors_are_not_negative_results() {
    let workspace = tempdir().unwrap();
    std::fs::write(workspace.path().join("binary.dat"), [0xff, 0xfe]).unwrap();
    std::fs::write(workspace.path().join("text.txt"), "needle").unwrap();
    let grep = standard_tools(workspace.path()).get("grep").unwrap();
    let error = grep
        .execute(json!({"pattern":"needle", "path":"binary.dat"}))
        .await
        .unwrap_err();
    assert!(format!("{error:#}").contains("binary.dat"));
    let nested = grep.execute(json!({"pattern":"needle"})).await.unwrap();
    assert_eq!(nested, "text.txt:1: needle");
}

#[tokio::test]
async fn invalid_search_paths_do_not_expand_to_the_workspace() {
    let workspace = tempdir().unwrap();
    std::fs::write(workspace.path().join("private.txt"), "needle").unwrap();
    let grep = standard_tools(workspace.path()).get("grep").unwrap();
    for invalid in [json!(12), json!([]), json!({}), json!(false), Value::Null] {
        assert!(grep
            .execute(json!({"pattern":"needle", "path":invalid}))
            .await
            .is_err());
    }
    assert!(grep
        .execute(json!({"pattern":"needle"}))
        .await
        .unwrap()
        .contains("private.txt"));
}

#[tokio::test]
async fn tsv_default_delimiter_and_explicit_override_are_honored() {
    let workspace = tempdir().unwrap();
    let office = standard_tools(workspace.path()).get("office").unwrap();
    for name in ["input.tsv", "input.TSV"] {
        std::fs::write(workspace.path().join(name), "name\tcount\nAlice\t7\n").unwrap();
        let markdown = office
            .execute(json!({"action":"csv_to_md", "file_path":name}))
            .await
            .unwrap();
        let table = TableData::parse_markdown(&markdown).unwrap();
        assert_eq!(table.headers, vec!["name", "count"]);
        assert_eq!(table.rows, vec![vec!["Alice", "7"]]);
        let stats = office
            .execute(json!({"action":"table_stats", "file_path":name, "target_col":"count"}))
            .await
            .unwrap();
        assert_eq!(serde_json::from_str::<Value>(&stats).unwrap()["sum"], 7.0);
    }
    std::fs::write(
        workspace.path().join("override.tsv"),
        "name;count\nAlice;7\n",
    )
    .unwrap();
    let markdown = office
        .execute(json!({"action":"csv_to_md", "file_path":"override.tsv", "delimiter":";"}))
        .await
        .unwrap();
    assert_eq!(
        TableData::parse_markdown(&markdown).unwrap().headers,
        vec!["name", "count"]
    );
}

#[tokio::test]
async fn invalid_delimiters_are_rejected_instead_of_truncated() {
    let workspace = tempdir().unwrap();
    let office = standard_tools(workspace.path()).get("office").unwrap();
    for invalid in [
        json!(""),
        json!(",,"),
        json!("\""),
        json!("\n"),
        json!("\r"),
        json!(2),
        Value::Null,
    ] {
        assert!(office
            .execute(json!({"action":"csv_to_md", "content":"a,b\n1,2", "delimiter":invalid}))
            .await
            .is_err());
    }
}

#[tokio::test]
async fn invalid_slide_counts_are_rejected_by_tool_and_cli() {
    let workspace = tempdir().unwrap();
    let office = standard_tools(workspace.path()).get("office").unwrap();
    // Boundaries: wrong types, below minimum, above maximum, omitted default.
    for invalid in [
        json!("4"),
        json!(-1),
        json!(3.5),
        json!(false),
        Value::Null,
        json!(0),
        json!(2),
        json!(101),
        json!(u64::MAX),
    ] {
        assert!(office
            .execute(json!({"action":"slides_gen", "num_slides":invalid}))
            .await
            .is_err());
    }
    for count in ["bad", "-1", "3.5", "0", "2", "101", "18446744073709551615"] {
        let output = Command::new(env!("CARGO_BIN_EXE_office-cli"))
            .args(["slides", "gen", "--slides", count])
            .output()
            .unwrap();
        assert!(!output.status.success(), "accepted {count}");
        assert!(output.stdout.is_empty(), "printed a default deck");
    }
    let missing = Command::new(env!("CARGO_BIN_EXE_office-cli"))
        .args(["slides", "gen", "--slides"])
        .output()
        .unwrap();
    assert!(!missing.status.success());
}

fn slide_count(markdown: &str) -> usize {
    markdown.lines().filter(|line| *line == "---").count() - 1
}

#[tokio::test]
async fn slide_counts_include_all_fixed_slides() {
    let workspace = tempdir().unwrap();
    let office = standard_tools(workspace.path()).get("office").unwrap();
    for count in [3, 4, 5, 100] {
        let slides = office
            .execute(json!({"action":"slides_gen", "num_slides":count}))
            .await
            .unwrap();
        assert_eq!(slide_count(&slides), count);
        assert!(slides.contains("# 谢谢倾听 / Q&A"));
    }
    let default_slides = office
        .execute(json!({"action":"slides_gen"}))
        .await
        .unwrap();
    assert_eq!(slide_count(&default_slides), 5);
    let output = Command::new(env!("CARGO_BIN_EXE_office-cli"))
        .args(["slides", "gen", "--slides", "4"])
        .output()
        .unwrap();
    assert!(output.status.success());
    assert_eq!(slide_count(&String::from_utf8(output.stdout).unwrap()), 4);
}

#[test]
fn docx_entities_decode_once_and_stats_use_document_text() {
    let bytes = include_bytes!("../fixtures/xml-entities.docx");
    let text = DocxReader::extract_text_from_bytes(bytes).unwrap();
    assert_eq!(text, "R&D <demo> \"quoted\" 'apostrophe' A 中 🙂 &amp;\n\n");
    let stats = DocxReader::compute_doc_stats(&text);
    assert_eq!(stats["characters_no_whitespace"], 37);
    assert_eq!(stats["words"], 8);
}

#[tokio::test]
async fn office_tool_and_cli_docx_write_generate_valid_docx_from_markdown_csv_and_report() {
    let workspace = tempdir().unwrap();
    let office = standard_tools(workspace.path()).get("office").unwrap();

    // 1. Direct Markdown -> .docx via OfficeTool
    let md = "\
# 电子元器件委托单识别结果

委托方：**芯谷检测实验室**

- 样品状态：封签完整
- 检验标准：`GJB-548B_2026`

| 序号 | 料号 | 封装 | 数量 | 备注 |
| :---: | :--- | :--- | ---: | :--- |
| 1 | LM358DR | SOIC-8 | 500 | 编带 & 防潮 |
| 2 | NE555P | DIP-8 | 120 | <5% 抽检 |
";
    let res = office
        .execute(json!({
            "action": "docx_write",
            "file_path": "exports/电子元器件委托单识别结果.docx",
            "content": md
        }))
        .await
        .unwrap();
    assert!(res.contains("电子元器件委托单识别结果.docx"));

    let generated_docx = workspace
        .path()
        .join("exports/电子元器件委托单识别结果.docx");
    assert!(generated_docx.is_file());

    let read_back = office
        .execute(json!({
            "action": "docx_read",
            "file_path": "exports/电子元器件委托单识别结果.docx"
        }))
        .await
        .unwrap();
    assert!(read_back.contains("电子元器件委托单识别结果"));
    assert!(read_back.contains("芯谷检测实验室"));
    assert!(read_back.contains("GJB-548B_2026"));
    assert!(read_back.contains("| 1 | LM358DR | SOIC-8 | 500 | 编带 & 防潮 |"));
    assert!(read_back.contains("| 2 | NE555P | DIP-8 | 120 | <5% 抽检 |"));

    // 2. CSV source_path -> .docx via OfficeTool
    std::fs::write(
        workspace.path().join("bom.csv"),
        "part,qty,status\nSTM32H743,24,OK\nADS1256,12,Hold\n",
    )
    .unwrap();
    office
        .execute(json!({
            "action": "docx_write",
            "file_path": "bom_export.docx",
            "source_path": "bom.csv",
            "title": "BOM 核验清单"
        }))
        .await
        .unwrap();
    let bom_text =
        DocxReader::extract_text_from_file(&workspace.path().join("bom_export.docx")).unwrap();
    assert!(bom_text.contains("BOM 核验清单"));
    assert!(bom_text.contains("| STM32H743 | 24 | OK |"));

    // 3. Reject non-.docx target path and empty content
    std::fs::write(workspace.path().join("keep.md"), "# Original").unwrap();
    assert!(office
        .execute(json!({
            "action": "docx_write",
            "file_path": "keep.md",
            "content": "# Overwrite attempt"
        }))
        .await
        .is_err());
    assert_eq!(
        std::fs::read_to_string(workspace.path().join("keep.md")).unwrap(),
        "# Original"
    );
    assert!(office
        .execute(json!({
            "action": "docx_write",
            "file_path": "empty.docx",
            "content": "   \n  "
        }))
        .await
        .is_err());

    // 4. office-cli docx write & report gen --out *.docx
    let md_in = workspace.path().join("notes.md");
    let cli_docx = workspace.path().join("cli_out.docx");
    std::fs::write(&md_in, "# CLI 导出测试\n\n1. 第一项\n2. 第二项\n").unwrap();
    let cli_out = Command::new(env!("CARGO_BIN_EXE_office-cli"))
        .args(["docx", "write", "--file"])
        .arg(&md_in)
        .arg("--out")
        .arg(&cli_docx)
        .output()
        .unwrap();
    assert!(
        cli_out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&cli_out.stderr)
    );
    let cli_read = Command::new(env!("CARGO_BIN_EXE_office-cli"))
        .args(["docx", "read", "--file"])
        .arg(&cli_docx)
        .output()
        .unwrap();
    assert!(cli_read.status.success());
    let cli_read_str = String::from_utf8(cli_read.stdout).unwrap();
    assert!(cli_read_str.contains("CLI 导出测试"));
    assert!(cli_read_str.contains("1. 第一项"));

    let report_json = workspace.path().join("report.json");
    let report_docx = workspace.path().join("report.docx");
    std::fs::write(
        &report_json,
        serde_json::to_string(&json!({
            "title": "月度良率报告",
            "author": "QA 团队",
            "date": "2026-12-15",
            "summary": "整体批次一次通过率稳定。",
            "kpis": [["一次通过率", "99.4%"], ["复检批次", "2"]],
            "table": {
                "headers": ["产线", "良率"],
                "rows": [["SMT-A", "99.6%"], ["SMT-B", "99.2%"]]
            }
        }))
        .unwrap(),
    )
    .unwrap();
    let rep_out = Command::new(env!("CARGO_BIN_EXE_office-cli"))
        .args(["report", "gen", "--file"])
        .arg(&report_json)
        .arg("--out")
        .arg(&report_docx)
        .output()
        .unwrap();
    assert!(rep_out.status.success());
    let rep_text = DocxReader::extract_text_from_file(&report_docx).unwrap();
    assert!(rep_text.contains("月度良率报告"));
    assert!(rep_text.contains("| SMT-A | 99.6% |"));
}

#[tokio::test]
async fn office_tool_and_cli_xlsx_write_and_pptx_read_write_roundtrip_cleanly() {
    let workspace = tempdir().unwrap();
    let office = standard_tools(workspace.path()).get("office").unwrap();

    // 1. Multi-sheet Markdown -> .xlsx via OfficeTool (preserving leading zeros & >11-digit codes)
    let md_tables = "\
## 检验主表

| 委托单号 | 抽检编码 | 数量 | 合格 |
| :--- | :--- | ---: | :--- |
| 20261215000991 | 00412 | 500 | true |
| 20261215000992 | 00087 | 120.5 | false |

## 复检明细

| 料号 | 缺陷说明 |
| :--- | :--- |
| TPS5430 | 管脚共面度 <0.08mm |
";
    office
        .execute(json!({
            "action": "xlsx_write",
            "file_path": "exports/委托单台账.xlsx",
            "content": md_tables
        }))
        .await
        .unwrap();

    let xlsx_path = workspace.path().join("exports/委托单台账.xlsx");
    assert!(xlsx_path.is_file());
    let sheet1 = XlsxReader::extract_preview_from_file(&xlsx_path, Some("检验主表"), 50).unwrap();
    assert_eq!(sheet1.sheet_names, vec!["检验主表", "复检明细"]);
    assert_eq!(
        sheet1.rows[0],
        vec!["20261215000991", "00412", "500", "TRUE"]
    );
    let sheet2_md = office
        .execute(json!({
            "action": "xlsx_read",
            "file_path": "exports/委托单台账.xlsx",
            "sheet": "复检明细"
        }))
        .await
        .unwrap();
    assert!(sheet2_md.contains("TPS5430"));

    // Reject non-.xlsx target path
    std::fs::write(workspace.path().join("raw.csv"), "a,b\n1,2\n").unwrap();
    assert!(office
        .execute(json!({
            "action": "xlsx_write",
            "file_path": "raw.csv",
            "content": "a,b\n3,4\n"
        }))
        .await
        .is_err());

    // 2. PowerPoint .pptx write & read via OfficeTool
    let marp_deck = "\
---
marp: true
---

# 芯谷检测自动化汇报

### 办公三件套零依赖闭环

<!-- note: 开场强调零外部依赖架构优势。 -->

---

## 关键交付对比

### 改造前
- 依赖外部 Python / 插件

### 改造后
- 纯 Rust 原生直出 docx/xlsx/pptx

---

## 产线良率对比

| 产线 | 批次 | 良率 |
| :--- | ---: | ---: |
| Line-1 | 320 | 99.7% |
";
    office
        .execute(json!({
            "action": "pptx_write",
            "file_path": "decks/年度汇报.pptx",
            "content": marp_deck
        }))
        .await
        .unwrap();

    let pptx_path = workspace.path().join("decks/年度汇报.pptx");
    assert!(pptx_path.is_file());
    let pptx_summary = office
        .execute(json!({
            "action": "pptx_read",
            "file_path": "decks/年度汇报.pptx"
        }))
        .await
        .unwrap();
    assert!(pptx_summary.contains("芯谷检测自动化汇报"));
    assert!(pptx_summary.contains("开场强调零外部依赖架构优势"));
    assert!(pptx_summary.contains("Line-1"));

    // Reject non-.pptx target path
    assert!(office
        .execute(json!({
            "action": "pptx_write",
            "file_path": "raw.csv",
            "title": "Bad Ext"
        }))
        .await
        .is_err());

    // 3. office-cli xlsx write/read & pptx write/read & slides gen --out *.pptx
    let cli_csv = workspace.path().join("items.csv");
    let cli_xlsx = workspace.path().join("items.xlsx");
    std::fs::write(&cli_csv, "code,qty\n00981,42\n").unwrap();
    let out_xlsx = Command::new(env!("CARGO_BIN_EXE_office-cli"))
        .args(["xlsx", "write", "--file"])
        .arg(&cli_csv)
        .args(["--sheet", "库存", "--out"])
        .arg(&cli_xlsx)
        .output()
        .unwrap();
    assert!(
        out_xlsx.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out_xlsx.stderr)
    );
    let read_xlsx = Command::new(env!("CARGO_BIN_EXE_office-cli"))
        .args(["xlsx", "read", "--file"])
        .arg(&cli_xlsx)
        .output()
        .unwrap();
    assert!(read_xlsx.status.success());
    assert!(String::from_utf8(read_xlsx.stdout)
        .unwrap()
        .contains("00981"));

    let cli_pptx = workspace.path().join("roadmap.pptx");
    let out_pptx = Command::new(env!("CARGO_BIN_EXE_office-cli"))
        .args([
            "slides",
            "gen",
            "--title",
            "工程路线图",
            "--slides",
            "4",
            "--out",
        ])
        .arg(&cli_pptx)
        .output()
        .unwrap();
    assert!(
        out_pptx.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out_pptx.stderr)
    );
    let parsed_pptx = PptxReader::extract_preview_from_file(&cli_pptx).unwrap();
    assert_eq!(parsed_pptx.slide_count, 4);
    assert_eq!(parsed_pptx.slides[0].title, "工程路线图");
}
