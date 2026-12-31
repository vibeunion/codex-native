pub mod discovery;
pub use discovery::discover_skills;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkillCategory {
    Office,
    Scientific,
    Financial,
    General,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CliExample {
    pub title: String,
    #[serde(default)]
    pub title_en: String,
    pub command: String,
    pub description: String,
    #[serde(default)]
    pub description_en: String,
}

impl CliExample {
    pub fn localized_title(&self, chinese: bool) -> &str {
        if chinese {
            if self.title.trim().is_empty() {
                &self.title_en
            } else {
                &self.title
            }
        } else if self.title_en.trim().is_empty() {
            &self.title
        } else {
            &self.title_en
        }
    }

    pub fn localized_description(&self, chinese: bool) -> &str {
        if chinese {
            if self.description.trim().is_empty() {
                &self.description_en
            } else {
                &self.description
            }
        } else if self.description_en.trim().is_empty() {
            &self.description
        } else {
            &self.description_en
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Skill {
    pub id: String,
    pub name: String,
    pub name_en: String,
    pub category: SkillCategory,
    pub icon: String,
    pub description: String,
    pub description_en: String,
    pub system_prompt_snippet: String,
    #[serde(default)]
    pub system_prompt_snippet_en: String,
    pub cli_examples: Vec<CliExample>,
    #[serde(default)]
    pub source_path: Option<std::path::PathBuf>,
    #[serde(default)]
    pub plugin_id: Option<String>,
}

fn strip_yaml_frontmatter(raw: &str) -> String {
    let normalized = raw
        .strip_prefix('\u{feff}')
        .unwrap_or(raw)
        .replace("\r\n", "\n");
    let trimmed = normalized.trim_start();
    if let Some(after_open) = trimmed.strip_prefix("---\n") {
        let mut offset = 0usize;
        for line in after_open.split_inclusive('\n') {
            if line.trim() == "---" {
                return after_open[offset + line.len()..].trim().to_string();
            }
            offset += line.len();
        }
    }
    trimmed.trim().to_string()
}

fn first_non_empty<'a>(primary: &'a str, fallback: &'a str) -> &'a str {
    if primary.trim().is_empty() {
        fallback
    } else {
        primary
    }
}

impl Skill {
    pub fn localized_name(&self, chinese: bool) -> &str {
        if chinese {
            first_non_empty(&self.name, &self.name_en)
        } else {
            first_non_empty(&self.name_en, &self.name)
        }
    }

    pub fn localized_description(&self, chinese: bool) -> &str {
        if chinese {
            first_non_empty(&self.description, &self.description_en)
        } else {
            first_non_empty(&self.description_en, &self.description)
        }
    }

    pub fn localized_instructions(&self, chinese: bool) -> String {
        if self.source_path.is_some() {
            if let Some(full) = self.load_full_markdown() {
                let body = strip_yaml_frontmatter(&full);
                if !body.is_empty() {
                    return body;
                }
            }
        }
        if chinese {
            first_non_empty(&self.system_prompt_snippet, &self.system_prompt_snippet_en).to_string()
        } else {
            first_non_empty(&self.system_prompt_snippet_en, &self.system_prompt_snippet).to_string()
        }
    }

    pub fn is_builtin(&self) -> bool {
        self.source_path.is_none() && self.plugin_id.is_none()
    }

    pub fn needs_localization(&self) -> bool {
        !self.is_builtin()
            && self.name.trim() == self.name_en.trim()
            && self.description.trim() == self.description_en.trim()
    }

    pub fn load_full_markdown(&self) -> Option<String> {
        let path = self.source_path.as_ref()?;
        let raw = std::fs::read_to_string(path).ok()?;
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }
        const MAX_SKILL_BYTES: usize = 64 * 1024;
        if trimmed.len() <= MAX_SKILL_BYTES {
            Some(trimmed.to_string())
        } else {
            let mut end = MAX_SKILL_BYTES;
            while end > 0 && !trimmed.is_char_boundary(end) {
                end -= 1;
            }
            Some(format!("{}\n… [truncated]", trimmed[..end].trim_end()))
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct SkillRegistry {
    skills: Vec<Skill>,
}

impl SkillRegistry {
    pub fn new() -> Self {
        Self { skills: Vec::new() }
    }

    pub fn skills(&self) -> &[Skill] {
        &self.skills
    }

    pub fn skills_mut(&mut self) -> &mut [Skill] {
        &mut self.skills
    }

    pub fn with_builtin_skills() -> Self {
        let mut reg = Self::new();

        // 1. Office Table & Spreadsheet Analytics
        reg.register(Skill {
            id: "office-table-analytics".to_string(),
            name: "办公表格与 Excel 生成 (Excel & Table Analytics)".to_string(),
            name_en: "Office Excel (.xlsx) & Table Analytics".to_string(),
            category: SkillCategory::Office,
            icon: "📊".to_string(),
            description: "纯 Rust 零依赖生成多工作表 Excel (.xlsx，含冻结首行、自动筛选、自适应列宽与前导零保护)、XLSX 读取与 CSV/TSV 统计分析。".to_string(),
            description_en: "Zero-dependency native Excel (.xlsx) multi-sheet generation (frozen header, AutoFilter, auto-width, leading-zero protection), XLSX reading, and CSV/TSV analytics.".to_string(),
            system_prompt_snippet: "\
### Skill: 办公表格与 Excel 生成 (Office Excel & Table Analytics)\n\
- **默认生成 Excel (.xlsx)**：当用户要求生成 Excel 表格、导出 `.xlsx` 或保存多工作表账单/BOM 清单时，**默认直接调用 `office` 工具的 `xlsx_write` 动作**（传入 `.xlsx` 的 `file_path`，以及多表 `sheets`、Markdown 表格/CSV `content`、`source_path` 或 `report`，原生支持多 Sheet、首行冻结、自动筛选、自适应列宽及前导零/长编号防科学计数法保护）；无需安装 Python / `openpyxl` / `pandas`，严禁先在 `bash` 中盲试第三方脚本。\n\
- **读取与分析**：调用 `xlsx_read` 直接读取工作区中的 `.xlsx` 工作簿（支持按 `sheet` 名称或序号读取），调用 `csv_query`、`table_stats`、`csv_to_md`、`md_to_csv` 高效处理与统计表格数据。".to_string(),
            system_prompt_snippet_en: "\
### Skill: Office Excel (.xlsx) & Table Analytics\n\
- **Default Excel (.xlsx) generation**: Whenever the user asks to generate or export an Excel (`.xlsx`) workbook, **directly call the built-in `office` tool with `action: \"xlsx_write\"`** (`file_path` ending in `.xlsx` plus `sheets`, Markdown/CSV `content`, `source_path`, or `report`, natively supporting multi-sheet tabs, frozen headers, AutoFilter, CJK auto-width, and leading-zero/long-ID precision protection). Do NOT probe `bash` for `openpyxl` or `pandas` first.\n\
- **Reading & analytics**: Call `xlsx_read` to inspect `.xlsx` workbooks by sheet name or index, and use `csv_query`, `table_stats`, `csv_to_md`, and `md_to_csv` for fast table querying and statistics.".to_string(),
            cli_examples: vec![
                CliExample {
                    title: "生成标准多工作表 Excel (.xlsx)".to_string(),
                    title_en: "Generate Formatted Multi-Sheet Excel (.xlsx)".to_string(),
                    command: "office-cli xlsx write --file bom.csv --out bom.xlsx --sheet \"BOM清单\"".to_string(),
                    description: "零外部依赖生成带首行冻结、自动筛选、自适应列宽及长料号防吞零保护的 .xlsx 工作簿。".to_string(),
                    description_en: "Generates a .xlsx workbook with frozen headers, AutoFilter, auto-fit widths, and leading-zero protection.".to_string(),
                },
                CliExample {
                    title: "读取 Excel (.xlsx) 指定工作表".to_string(),
                    title_en: "Read Worksheet from Excel (.xlsx)".to_string(),
                    command: "office-cli xlsx read --file metrics.xlsx --sheet 1".to_string(),
                    description: "纯 Rust 解析多工作表 .xlsx 并输出对齐的 Markdown 预览表格。".to_string(),
                    description_en: "Extracts worksheet headers and rows from .xlsx into an aligned Markdown table.".to_string(),
                },
                CliExample {
                    title: "CSV 聚合与列统计".to_string(),
                    title_en: "CSV Aggregation & Column Stats".to_string(),
                    command: "office-cli table stats --file sales.csv --col revenue".to_string(),
                    description: "高速计算指定列的总和、平均值、中位数和数值极差。".to_string(),
                    description_en: "Fast computation of sum, mean, median, and min/max range for a target column.".to_string(),
                },
                CliExample {
                    title: "条件过滤与字段截取".to_string(),
                    title_en: "Conditional Filter & Column Projection".to_string(),
                    command: "office-cli table query --file users.csv --filter \"status=active\" --select \"name,email\"".to_string(),
                    description: "毫秒级筛选并输出符合条件的子表格。".to_string(),
                    description_en: "Filters rows and extracts selected columns in milliseconds.".to_string(),
                },
            ],
            source_path: None,
            plugin_id: None,
        });

        // 2. Office Document & Report Generator
        reg.register(Skill {
            id: "office-doc-report".to_string(),
            name: "公文报告与 Word 文档生成 (Word & Report)".to_string(),
            name_en: "Office Word (.docx) & Report Generator".to_string(),
            category: SkillCategory::Office,
            icon: "📑".to_string(),
            description: "纯 Rust 零依赖生成标准排版 Word (.docx) 文档（支持标题、段落、列表与带边框表格）、原生解包提取与字数统计。".to_string(),
            description_en: "Zero-dependency native Word (.docx) generation (headings, lists, bordered tables), text extraction, statistics, and formal reports.".to_string(),
            system_prompt_snippet: "\
### Skill: 公文报告与 Word 文档生成 (Office Word & Report)\n\
- **默认生成 Word (.docx)**：当用户要求生成 Word 版、导出 `.docx` 文档或将识别结果/表格/报告保存为 Word 时，**默认直接调用 `office` 工具的 `docx_write` 动作**（传入目标 `.docx` 的 `file_path`，以及 Markdown 格式的 `content`、`source_path` 或结构化 `report`，原生生成带多级标题、列表与实线边框表格的标准 `.docx`）；无需安装 Python / `python-docx` / `pandoc`，严禁先在 `bash` 中盲试第三方脚本或全盘搜索 `.docx`。\n\
- **高阶公文与模板原位填充**：若当前会话已挂载可选的 `openxml-word` MCP 插件且用户要求在复杂既有 `.docx` 模板中原位填空、保留红头签章/页眉页脚或做修订脱敏，优先调用该插件；未安装时新建文档一律用 `office` 的 `docx_write` 直接交付。\n\
- **读取与统计**：可直接调用 `office` 工具的 `docx_read` 和 `docx_stats` 读取工作区中的 Word (.docx) 文档内容并分析结构；调用 `report_gen` 时必须提供真实的 `report` 对象，不伪造未经支持的指标或结论。".to_string(),
            system_prompt_snippet_en: "\
### Skill: Office Word (.docx) & Report\n\
- **Default Word (.docx) generation**: Whenever the user asks to generate or export a Word (`.docx`) file from tables, OCR results, notes, or reports, **directly call the built-in `office` tool with `action: \"docx_write\"`** (`file_path` ending in `.docx` plus Markdown `content`, `source_path`, or `report`, natively rendering headings, lists, and bordered tables). Do NOT probe `bash` for `python-docx` / `pandoc` or search the workspace for `.docx` scripts first.\n\
- **Advanced template editing**: If the optional `openxml-word` MCP plugin is active and the user specifically requests in-place filling of an existing complex `.docx` letterhead/template, comments/redlines, or ECMA-376 sanitization, prefer `openxml-word`; otherwise produce `.docx` deliverables directly with `office` `docx_write`.\n\
- **Extraction & reports**: Use `docx_read` and `docx_stats` to inspect existing `.docx` files, and supply grounded `report` objects to `report_gen` without inventing unsupported metrics.".to_string(),
            cli_examples: vec![
                CliExample {
                    title: "Markdown 与表格直出 Word (.docx)".to_string(),
                    title_en: "Generate Formatted Word (.docx) from Markdown".to_string(),
                    command: "office-cli docx write --file result.md --out result.docx".to_string(),
                    description: "零外部运行时依赖，直接将含标题、列表和 Markdown 表格的内容编译为带边框排版的标准 .docx 文档。".to_string(),
                    description_en: "Compiles Markdown headings, lists, and tables directly into a bordered ECMA-376 Word .docx file with zero external dependencies.".to_string(),
                },
                CliExample {
                    title: "提取 Word (.docx) 纯文本".to_string(),
                    title_en: "Extract Plain Text from Word (.docx)".to_string(),
                    command: "office-cli docx read --file meeting_notes.docx".to_string(),
                    description: "零第三方重型依赖，纯 Rust 流式解压提取 docx 内所有段落和表格。".to_string(),
                    description_en: "Zero-dependency pure Rust streaming decompression to extract paragraphs and tables from .docx.".to_string(),
                },
                CliExample {
                    title: "文档篇幅与阅读时长评估".to_string(),
                    title_en: "Document Word Count & Reading Time".to_string(),
                    command: "office-cli docx stats --file annual_report.docx".to_string(),
                    description: "精准计算字数、字符数、段落数并估算标准阅读时长。".to_string(),
                    description_en: "Accurately counts words, characters, paragraphs, and estimates reading time.".to_string(),
                },
                CliExample {
                    title: "生成标准化商务分析报告".to_string(),
                    title_en: "Generate Standardized Business Report".to_string(),
                    command: "office-cli report generate --file report.json --out report.docx".to_string(),
                    description: "根据 report.json 中提供的摘要、KPI 与明细数据直接生成 Markdown 或 Word (.docx) 报告。".to_string(),
                    description_en: "Generates a structured Markdown or Word (.docx) report from the summary, KPIs, and details in report.json.".to_string(),
                },
            ],
            source_path: None,
            plugin_id: None,
        });

        // 3. Slides & Presentation Generator
        reg.register(Skill {
            id: "office-slides".to_string(),
            name: "演示文稿与 PowerPoint 生成 (PPTX & Slides)".to_string(),
            name_en: "PowerPoint (.pptx) & Slides Generator".to_string(),
            category: SkillCategory::Office,
            icon: "📽️".to_string(),
            description: "纯 Rust 零依赖生成 16:9 宽屏 PowerPoint (.pptx，含五套商务版式、自适应字号分页与演讲者备注)、PPTX 读取及 Marp 幻灯片生成。".to_string(),
            description_en: "Zero-dependency 16:9 PowerPoint (.pptx) generation (5 layouts, adaptive font scaling, auto-pagination, speaker notes), PPTX reading, and Marp decks.".to_string(),
            system_prompt_snippet: "\
### Skill: 演示文稿与 PowerPoint 生成 (PowerPoint .pptx & Slides)\n\
- **默认生成 PowerPoint (.pptx)**：当用户要求生成 PPT、导出 `.pptx` 演示文稿时，**默认直接调用 `office` 工具的 `pptx_write` 动作**（传入 `.pptx` 的 `file_path`，以及结构化 `slides_data`、Marp/Markdown `content`、`source_path`、`report` 或 `title`/`topic`，原生生成带封面、要点、双栏对比、数据表格与演讲者备注的 16:9 宽屏 `.pptx`，支持自适应字号与防溢框自动分页）；无需安装 Python / `python-pptx`，严禁先在 `bash` 中盲试脚本。\n\
- **读取 PPTX 与生成 Marp 源码**：调用 `pptx_read` 可直接提取既有 `.pptx` 每页标题、正文、表格与备注；仅当用户明确索取 Markdown / Marp 幻灯片源码时调用 `slides_gen`。".to_string(),
            system_prompt_snippet_en: "\
### Skill: PowerPoint (.pptx) & Slides Generator\n\
- **Default PowerPoint (.pptx) generation**: Whenever the user asks to create or export a PowerPoint (`.pptx`) presentation, **directly call the built-in `office` tool with `action: \"pptx_write\"`** (`file_path` ending in `.pptx` plus `slides_data`, Markdown/Marp `content`, `source_path`, `report`, or `title`/`topic`, natively rendering 16:9 widescreen cover, bullets, two-column, and table slides with adaptive font sizing, overflow pagination, and speaker notes). Do NOT probe `bash` for `python-pptx` first.\n\
- **Reading PPTX & Marp source**: Call `pptx_read` to extract slide titles, text, tables, and speaker notes from `.pptx` files; call `slides_gen` when Markdown/Marp source text is explicitly requested.".to_string(),
            cli_examples: vec![
                CliExample {
                    title: "Markdown / 大纲直出 16:9 PowerPoint (.pptx)".to_string(),
                    title_en: "Generate 16:9 Widescreen PowerPoint (.pptx)".to_string(),
                    command: "office-cli pptx write --file slides.md --out deck.pptx".to_string(),
                    description: "零外部依赖将 Markdown / Marp 幻灯片（含双栏、表格和备注）编译为标准 16:9 .pptx 文件。".to_string(),
                    description_en: "Compiles Markdown/Marp slides (including two-column layouts, tables, and notes) into a 16:9 .pptx deck.".to_string(),
                },
                CliExample {
                    title: "提取 PowerPoint (.pptx) 内容与备注".to_string(),
                    title_en: "Extract Slides, Tables & Notes from .pptx".to_string(),
                    command: "office-cli pptx read --file roadmap.pptx".to_string(),
                    description: "纯 Rust 按放映顺序提取 .pptx 各页标题、要点、表格与演讲者备注。".to_string(),
                    description_en: "Extracts slide titles, bullets, tables, and speaker notes from .pptx in presentation order.".to_string(),
                },
                CliExample {
                    title: "生成 Marp 演示文稿源码".to_string(),
                    title_en: "Generate Marp Markdown Slide Deck".to_string(),
                    command: "office-cli slides generate --title \"AI 办公智能体架构落地\" --slides 6".to_string(),
                    description: "生成包含封面、议程、方案剖析、量化成果及 Q&A 的完整 Marp 幻灯片源码。".to_string(),
                    description_en: "Creates a Marp Markdown slide deck outline covering title, agenda, architecture, and Q&A.".to_string(),
                },
            ],
            source_path: None,
            plugin_id: None,
        });

        // 4. ASCII & Unicode Visual Charting
        reg.register(Skill {
            id: "office-chart".to_string(),
            name: "轻量可视化与文本图表 (Text Charting)".to_string(),
            name_en: "Text & ASCII Charting".to_string(),
            category: SkillCategory::Office,
            icon: "📈".to_string(),
            description: "无需浏览器或图形后端，直接在终端和对话中生成 Unicode 高清水平柱状图与趋势火花线 (Sparkline)。".to_string(),
            description_en: "Renders Unicode horizontal bar charts and sparklines directly in terminal and chat streams without graphical dependencies.".to_string(),
            system_prompt_snippet: "\
### Skill: 文本图表可视化 (Text Charting)\n\
- 调用 `office` 工具的 `chart_bar` 可根据标签和数值渲染整齐的 Unicode 柱状图，直观展示业务数据对比。".to_string(),
            system_prompt_snippet_en: "\
### Skill: Text & ASCII Charting\n\
- Call the `office` tool's `chart_bar` action to render crisp Unicode horizontal bar charts and sparklines from labels and numeric values.".to_string(),
            cli_examples: vec![
                CliExample {
                    title: "绘制业务数据柱状图".to_string(),
                    title_en: "Render Business Metrics Bar Chart".to_string(),
                    command: "office-cli chart bar --labels \"Q1,Q2,Q3,Q4\" --values \"120,145,98,170\"".to_string(),
                    description: "输出等宽美观的文本柱状图与走势火花线，可直接粘贴进邮件或工单。".to_string(),
                    description_en: "Outputs a monospace bar chart and sparkline ready to paste into emails or tickets.".to_string(),
                },
            ],
            source_path: None,
            plugin_id: None,
        });

        // 5. Scientific Math & Formula Evaluator
        reg.register(Skill {
            id: "scientific-math".to_string(),
            name: "科学计算与公式求解 (Scientific Math)".to_string(),
            name_en: "Scientific Math & Expression Evaluator".to_string(),
            category: SkillCategory::Scientific,
            icon: "🔬".to_string(),
            description: "纯 Rust Shunting-yard 极速解析引擎，支持三角函数、双曲函数、对数指数、阶乘与数学常数求解。".to_string(),
            description_en: "Blazing fast pure Rust Shunting-yard engine supporting trigonometry, logarithms, factorials, and complex formulas.".to_string(),
            system_prompt_snippet: "\
### Skill: 科学计算 (Scientific Math)\n\
- 当需要进行高精度数学运算、复合函数求值或公式验证时，调用 `calc` 工具的 `eval` 动作。\n\
- 支持操作符：`+`, `-`, `*`, `/`, `%`, `^`, `!`，常数 `pi`, `e`, `tau`, `phi`，以及 `sin`, `cos`, `tan`, `sqrt`, `ln`, `log10`, `fact` 等函数。".to_string(),
            system_prompt_snippet_en: "\
### Skill: Scientific Math\n\
- Call the `calc` tool's `eval` action for high-precision arithmetic, composite function evaluation, and formula verification.\n\
- Supports operators `+`, `-`, `*`, `/`, `%`, `^`, `!`, constants `pi`, `e`, `tau`, `phi`, and functions such as `sin`, `cos`, `tan`, `sqrt`, `ln`, `log10`, and `fact`.".to_string(),
            cli_examples: vec![
                CliExample {
                    title: "科学表达式求解".to_string(),
                    title_en: "Evaluate Scientific Expression".to_string(),
                    command: "calc-cli eval \"sin(pi/4) + sqrt(16) * 2^3 + fact(5)\"".to_string(),
                    description: "微秒级求得复杂复合函数的精确浮点值。".to_string(),
                    description_en: "Computes exact floating-point results for composite mathematical expressions in microseconds.".to_string(),
                },
                CliExample {
                    title: "对数与幂次综合运算".to_string(),
                    title_en: "Logarithm & Exponential Evaluation".to_string(),
                    command: "calc-cli eval \"ln(100) / log10(100) + exp(2)\"".to_string(),
                    description: "支持自然对数、以10为底对数和欧拉数指数幂。".to_string(),
                    description_en: "Supports natural logarithm, base-10 logarithm, and Euler exponential functions.".to_string(),
                },
            ],
            source_path: None,
            plugin_id: None,
        });

        // 6. Statistical Analysis & Modeling
        reg.register(Skill {
            id: "scientific-stats".to_string(),
            name: "统计分析与线性回归 (Statistics & Regression)".to_string(),
            name_en: "Statistical Analysis & Linear Regression".to_string(),
            category: SkillCategory::Scientific,
            icon: "📉".to_string(),
            description: "全功能描述性统计 (均值/中位数/众数/方差/标准差/分位数/IQR) 与一元线性回归、皮尔逊相关系数求解。".to_string(),
            description_en: "Descriptive statistics (mean, median, variance, std dev, percentiles) and linear regression with Pearson correlation.".to_string(),
            system_prompt_snippet: "\
### Skill: 统计建模与回归分析 (Statistics & Modeling)\n\
- 调用 `calc` 的 `stat` 动作可对一维样本进行全面的描述性统计。\n\
- 调用 `calc` 的 `regression` 动作可输入 X、Y 数组拟合一元线性方程 `y = mx + b`，并输出相关系数 r 及解释方差 R²。".to_string(),
            system_prompt_snippet_en: "\
### Skill: Statistics & Modeling\n\
- Call the `calc` tool's `stat` action to compute full descriptive statistics on a 1D sample array.\n\
- Call `calc` `regression` with X and Y arrays to fit `y = mx + b` and report Pearson `r` and `R²`.".to_string(),
            cli_examples: vec![
                CliExample {
                    title: "样本描述性统计分析".to_string(),
                    title_en: "Descriptive Sample Statistics".to_string(),
                    command: "calc-cli stat \"12.5, 14.8, 19.2, 23.1, 28.4, 31.0, 35.6\"".to_string(),
                    description: "输出总和、均值、中位数、四分位距 IQR 以及 P90/P95/P99 高位分位数。".to_string(),
                    description_en: "Outputs sum, mean, median, IQR, and P90/P95/P99 percentiles.".to_string(),
                },
                CliExample {
                    title: "双变量线性回归与相关性判定".to_string(),
                    title_en: "Bivariate Linear Regression & Correlation".to_string(),
                    command: "calc-cli regress \"1,2,3,4,5\" \"2.1,3.9,6.2,7.8,10.1\"".to_string(),
                    description: "计算拟合斜率、截距、皮尔逊相关系数 r 和判定系数 R²。".to_string(),
                    description_en: "Computes fitted slope, intercept, Pearson correlation r, and coefficient of determination R².".to_string(),
                },
            ],
            source_path: None,
            plugin_id: None,
        });

        // 7. Linear Algebra & Matrix Math
        reg.register(Skill {
            id: "scientific-linear-algebra".to_string(),
            name: "线性代数与矩阵运算 (Linear Algebra)".to_string(),
            name_en: "Linear Algebra & Matrix Operations".to_string(),
            category: SkillCategory::Scientific,
            icon: "📐".to_string(),
            description: "向量点乘、叉乘、模长、余弦相似度计算，以及矩阵乘法、转置与高斯消元行列式 (Determinant) 求解。".to_string(),
            description_en: "Vector dot product, cross product, cosine similarity, and matrix multiplication, transpose, and Gaussian determinant.".to_string(),
            system_prompt_snippet: "\
### Skill: 线性代数与向量计算 (Linear Algebra)\n\
- 调用 `calc` 工具的 `matrix` 和 `vector` 动作进行空间几何、向量相似度度量与矩阵变换。".to_string(),
            system_prompt_snippet_en: "\
### Skill: Linear Algebra & Vector Operations\n\
- Call the `calc` tool's `matrix` and `vector` actions for geometry, vector similarity metrics, and matrix transformations.".to_string(),
            cli_examples: vec![
                CliExample {
                    title: "矩阵乘法计算".to_string(),
                    title_en: "Matrix Multiplication".to_string(),
                    command: "calc-cli matrix mul \"[[1,2],[3,4]]\" \"[[2,0],[1,2]]\"".to_string(),
                    description: "执行标准行向量与列向量相乘，输出结果矩阵。".to_string(),
                    description_en: "Multiplies two matrices and returns the resulting matrix.".to_string(),
                },
                CliExample {
                    title: "向量余弦相似度".to_string(),
                    title_en: "Vector Cosine Similarity".to_string(),
                    command: "calc-cli vector cosine \"[1,2,3]\" \"[2,4,6]\"".to_string(),
                    description: "常用于高维特征比对和语义嵌入向量夹角计算。".to_string(),
                    description_en: "Measures angular similarity between high-dimensional feature or embedding vectors.".to_string(),
                },
            ],
            source_path: None,
            plugin_id: None,
        });

        // 8. Financial & Office Mathematics
        reg.register(Skill {
            id: "financial-math".to_string(),
            name: "办公财务与信贷投资计算 (Financial Math)".to_string(),
            name_en: "Financial & Investment Math".to_string(),
            category: SkillCategory::Financial,
            icon: "💰".to_string(),
            description: "等额本息房贷与车贷月供 (PMT)、复利终值、复合年均增长率 (CAGR)、投资回报率 (ROI) 与净现值 (NPV)。".to_string(),
            description_en: "Mortgage/loan monthly payment (PMT), compound interest, CAGR, ROI, and Net Present Value (NPV).".to_string(),
            system_prompt_snippet: "\
### Skill: 办公财务与投资计算 (Financial Math)\n\
- 处理贷款测算、利息评估或商业计划书回报率时，调用 `calc` 的 `finance` 动作。\n\
- 涵盖：`pmt` (计算月供与总利息支出)、`compound` (复利收益测算)、`cagr` (增长率)、`roi` (投资收益比)。".to_string(),
            system_prompt_snippet_en: "\
### Skill: Financial & Investment Math\n\
- Call the `calc` tool's `finance` action for loan amortization, interest modeling, or business ROI evaluation.\n\
- Includes `pmt` (monthly payment & total interest), `compound` (compound growth), `cagr`, and `roi`.".to_string(),
            cli_examples: vec![
                CliExample {
                    title: "房贷/商业贷款月供测算".to_string(),
                    title_en: "Mortgage / Loan Monthly Payment (PMT)".to_string(),
                    command: "calc-cli finance pmt --principal 1000000 --rate 0.0385 --periods 360".to_string(),
                    description: "计算百万贷款在 30 年期等额本息下的每月还款额与总利息。".to_string(),
                    description_en: "Calculates monthly installments and total interest for a 30-year fixed-rate amortized loan.".to_string(),
                },
                CliExample {
                    title: "复利终值增长测算".to_string(),
                    title_en: "Compound Interest Growth Projection".to_string(),
                    command: "calc-cli finance compound --principal 50000 --rate 0.06 --periods 10".to_string(),
                    description: "按月复利计算 10 年后累计资产总值与利息收益。".to_string(),
                    description_en: "Projects total future value and accrued interest over 10 years of compounding.".to_string(),
                },
            ],
            source_path: None,
            plugin_id: None,
        });

        // 9. Metric, Imperial & Digital Unit Conversion
        reg.register(Skill {
            id: "unit-conversion".to_string(),
            name: "度量衡与数据存储换算 (Unit Conversion)".to_string(),
            name_en: "Physical & Digital Unit Conversion".to_string(),
            category: SkillCategory::General,
            icon: "🔄".to_string(),
            description: "长度、质量、温度、时间以及计算机存储字节 (B, KB, MB, GB, TB / KiB, MiB, GiB) 双向精确换算。".to_string(),
            description_en: "Precision metric, imperial, temperature, time, and digital storage (bytes, GiB, TiB) unit conversions.".to_string(),
            system_prompt_snippet: "\
### Skill: 度量衡换算 (Unit Conversion)\n\
- 调用 `calc` 的 `unit` 动作可实现国际公制、英制、温度与计算机二进制存储单位之间的快速换算。".to_string(),
            system_prompt_snippet_en: "\
### Skill: Unit Conversion\n\
- Call the `calc` tool's `unit` action for accurate conversions across metric, imperial, temperature, and binary/decimal digital storage units.".to_string(),
            cli_examples: vec![
                CliExample {
                    title: "数字存储单位换算".to_string(),
                    title_en: "Digital Storage Unit Conversion".to_string(),
                    command: "calc-cli convert 100 \"gib\" \"mb\"".to_string(),
                    description: "准确处理 1024 与 1000 进制的存储容量换算。".to_string(),
                    description_en: "Converts accurately between base-1024 (GiB) and base-1000 (MB) storage capacities.".to_string(),
                },
                CliExample {
                    title: "温度摄氏与华氏互转".to_string(),
                    title_en: "Celsius / Fahrenheit Conversion".to_string(),
                    command: "calc-cli convert 37.5 \"celsius\" \"fahrenheit\"".to_string(),
                    description: "工程与环境温度标准换算。".to_string(),
                    description_en: "Standard temperature conversion for engineering and environmental metrics.".to_string(),
                },
            ],
            source_path: None,
            plugin_id: None,
        });

        // 10. Date & Business Days Calculation
        reg.register(Skill {
            id: "date-calc".to_string(),
            name: "公历日历与工作日计算 (Date & Business Days)".to_string(),
            name_en: "Calendar & Business Days Calculation".to_string(),
            category: SkillCategory::General,
            icon: "📅".to_string(),
            description: "精确公历两日期间隔计算、闰年识别、自动剔除周末的工作日 (Business Days) 统计。".to_string(),
            description_en: "Exact calendar days delta, leap year verification, and business days (excluding weekends) calculation.".to_string(),
            system_prompt_snippet: "\
### Skill: 日历与工作日计算 (Date & Business Days)\n\
- 调用 `calc` 的 `date` 动作计算两日期间的自然天数与净工作日数量，便于项目排期和工期测算。".to_string(),
            system_prompt_snippet_en: "\
### Skill: Calendar & Business Days Calculation\n\
- Call the `calc` tool's `date` action to compute calendar days and net business days between two dates for project scheduling.".to_string(),
            cli_examples: vec![
                CliExample {
                    title: "项目排期净工作日计算".to_string(),
                    title_en: "Project Schedule Business Days Count".to_string(),
                    command: "calc-cli date diff \"2026-10-20\" \"2026-12-31\"".to_string(),
                    description: "自动扣除周六日，精确计算剩余交付工作日。".to_string(),
                    description_en: "Excludes weekends to compute exact remaining working days until a deadline.".to_string(),
                },
            ],
            source_path: None,
            plugin_id: None,
        });

        // 11. Generative UI & Visual Artifacts
        reg.register(Skill {
            id: "generative-ui".to_string(),
            name: "对话生成界面与交互产物 (Generative UI)".to_string(),
            name_en: "Generative UI & Visual Artifacts".to_string(),
            category: SkillCategory::General,
            icon: "🎨".to_string(),
            description: "原生 GPU 硬件加速交互界面与图表引擎，支持在会话中渲染交互卡片、表单收集、统计图表与独立 Web 视窗产物。".to_string(),
            description_en: "GPU-accelerated native Generative UI and charting engine for conversational cards, form controls, charts, and standalone web artifacts.".to_string(),
            system_prompt_snippet: if cfg!(feature = "nsh-ui") {
                "\
### Skill: 对话生成 UI 与交互产物 (Generative UI & NSH TSX)\n\
- **带本地状态/表单校验/实时计算/筛选展开/交互图表**：优先调用 `render_nsh_ui` 工具编写单模块 NSH TSX（使用 `nsh`、`nsh/base`、`nsh/base/plot` 与 `nativeModule(\"host/agent\").Agent.submit(...)`），工具会自动在进程内编译并在无头 QuickJS 中校验挂载；若校验失败请按报错修改后重试。\n\
- **轻量只读卡片与单步按钮**：可输出 ```json-ui 代码块，支持节点包括：\n\
  1. 卡片与布局: `card`, `container`, `callout`, `accordion`, `divider`\n\
  2. 单步决策动作: `button`, `choice_group` (药丸选项组)\n\
  3. 数据可视化: `metric`, `line_chart`, `bar_chart`, `pie_chart`, `sparkline`, `table`, `key_value_list`, `progress`\n\
  4. 产物与图表: `artifact` (代码/HTML/SVG), `mermaid` (流程图/时序图) 以及 `<agent-embed src=\"...\">`。"
            } else {
                "\
### Skill: 对话生成 UI 与交互产物 (Generative UI & Visual Artifacts)\n\
- 当需要向用户展示决策审批、单步选项、关键 KPI 指标、数据走势或数据分布时，可输出 ```json-ui 代码块。\n\
- 支持的核心 UI 节点包括：\n\
  1. 卡片与布局: `card` (带标题/副标题/徽章), `container` (横向/纵向弹性布局), `callout` (信息/成功/警告提示), `accordion` (折叠区)\n\
  2. 单步交互: `button`, `choice_group` (药丸选项组)\n\
  3. 数据可视化: `metric` (大字指标), `line_chart` (平滑面积趋势图), `bar_chart` (柱状图), `pie_chart` (扇形/环形图), `sparkline` (迷你走势), `table` (表格)\n\
  4. 产物与前端: `artifact` (代码/HTML/SVG), `mermaid` 以及 `<agent-embed src=\"...\">` (内嵌前端小组件，支持侧栏与独立 Web 视窗预览)。\n\
- 结构化 JSON 会被客户端直接实时渲染为原生 GPU 硬件加速组件，用户操作按钮会双向回传给智能体推进任务。"
            }
            .to_string(),
            system_prompt_snippet_en: if cfg!(feature = "nsh-ui") {
                "\
### Skill: Generative UI & Visual Artifacts (NSH TSX)\n\
- **Interactive state, form validation, live calculations, filters, or interactive charts**: prefer the `render_nsh_ui` tool with single-module NSH TSX (`nsh`, `nsh/base`, `nsh/base/plot`, and `nativeModule(\"host/agent\").Agent.submit(...)`). The tool compiles in-process and validates mounting in headless QuickJS.\n\
- **Lightweight read-only cards and single-step buttons**: output a ```json-ui code block supporting:\n\
  1. Layout & cards: `card`, `container`, `callout`, `accordion`, `divider`\n\
  2. Single-step actions: `button`, `choice_group`\n\
  3. Data visualization: `metric`, `line_chart`, `bar_chart`, `pie_chart`, `sparkline`, `table`, `key_value_list`, `progress`\n\
  4. Artifacts & diagrams: `artifact` (code/HTML/SVG), `mermaid`, and `<agent-embed src=\"...\">`."
            } else {
                "\
### Skill: Generative UI & Visual Artifacts\n\
- Output a ```json-ui code block when presenting approval cards, single-step choices, KPI metrics, trends, or distributions.\n\
- Core supported UI nodes:\n\
  1. Layout & cards: `card`, `container`, `callout`, `accordion`\n\
  2. Single-step interactions: `button`, `choice_group`\n\
  3. Data visualization: `metric`, `line_chart`, `bar_chart`, `pie_chart`, `sparkline`, `table`\n\
  4. Artifacts & embeds: `artifact` (code/HTML/SVG), `mermaid`, and `<agent-embed src=\"...\">` (inline widget with sidebar and standalone web preview).\n\
- Structured JSON renders directly as GPU-accelerated native components with two-way action callbacks."
            }
            .to_string(),
            cli_examples: vec![
                CliExample {
                    title: "生成审批确认卡片".to_string(),
                    title_en: "Generate Approval Card".to_string(),
                    command: "app-cli ui card --title \"生产部署审批\" --badge \"待确认\"".to_string(),
                    description: "生成包含目标集群、待发版本、确认/取消操作按钮的原生交互卡片。".to_string(),
                    description_en: "Creates an interactive native card showing target cluster, release version, and confirm/cancel buttons.".to_string(),
                },
                CliExample {
                    title: "渲染 QPS 趋势图".to_string(),
                    title_en: "Render QPS Area Trend Chart".to_string(),
                    command: "app-cli ui chart --type line --points \"120,150,220,310,290,450\"".to_string(),
                    description: "基于 Metal GPU 硬件加速绘制平滑面积趋势曲线与关键极值统计。".to_string(),
                    description_en: "Draws a GPU-accelerated smooth area trend curve with min/max summary stats.".to_string(),
                },
                CliExample {
                    title: "渲染业务份额环形图".to_string(),
                    title_en: "Render Traffic Share Donut Chart".to_string(),
                    command: "app-cli ui chart --type pie --donut --slices \"API:45,Web:30,Job:25\"".to_string(),
                    description: "原生绘制带图例与百分比标签的高清环形分布图。".to_string(),
                    description_en: "Natively renders a high-DPI donut breakdown chart with legend and percentage labels.".to_string(),
                },
            ],
            source_path: None,
            plugin_id: None,
        });

        // 12. Cua Driver 2.0 & Antigravity Background Computer Use
        reg.register(Skill {
            id: "computer-use-cua".to_string(),
            name: "后台电脑操控与 Cua 驱动 (Cua Computer Use)".to_string(),
            name_en: "Background Computer Use & Cua Driver 2.0".to_string(),
            category: SkillCategory::General,
            icon: "🖥️".to_string(),
            description: "融合 Google Antigravity 2.0 与 Cua Driver 架构的零抢焦点后台桌面操控：快照令牌 (element_token)、直接赋值回读 (set_value)、原生菜单栏调用 (invoke_menu) 与状态断言 (verify_state)。".to_string(),
            description_en: "Google Antigravity 2.0 & Cua Driver background Computer Use: fail-closed snapshot element_token handles, AX/UIA set_value with readback receipts, native invoke_menu, and verify_state.".to_string(),
            system_prompt_snippet: "\
### Skill: 后台电脑操控与 Cua Driver 2.0 (Background Computer Use)\n\
- **双引擎路由**：若当前会话已启用 `mcp__cua-driver__*` 工具，可直接调用宿主 `cua-driver` 的 `list_apps` / `get_window_state` / `click` / `set_value` / `invoke_menu` / `verify_state` / `run_steps`；否则直接调用内置纯 Rust `desktop` 工具（已完整内置同等 Cua 2.0 原语与 `background: true` 零抢焦点后台操控）。\n\
- **结构化快照优先（低延迟、防过期误点）**：先调用 `list_windows` 获取 `pid`，再调用 `get_window_state`（默认 `include_screenshot: false` 极速读取 AX/UIA 树并签发快照绑定的 `element_token`，如 `s00000001:3`）；仅当返回 `degraded: true`（如自绘 GPU 画布）时再传 `include_screenshot: true` 或 `ocr` 降级到视觉定位。\n\
- **零抢焦点动作与后置校验**：优先使用 `element_token` 配合 `set_value`（直接写 `AXValue` / `UIValuePattern` 并校验 `ActuatorReceipt` 回读状态）、`invoke_menu`（原生遍历菜单路径，不移动物理鼠标）、`click(background=true)` 或 `run_steps` 批量执行，完成后调用 `verify_state` 确认窗口与控件状态（旧快照的 `element_token` 会自动 Fail-Closed 拦截，刷新 `get_window_state` 后再继续）。".to_string(),
            system_prompt_snippet_en: "\
### Skill: Background Computer Use & Cua Driver 2.0\n\
- **Dual-engine routing**: When `mcp__cua-driver__*` tools are active in the session, use host `cua-driver` (`list_apps`, `get_window_state`, `click`, `set_value`, `invoke_menu`, `verify_state`, `run_steps`); otherwise use the built-in pure-Rust `desktop` tool, which natively implements Cua 2.0 primitives with `background: true` focus-safe actuation.\n\
- **Structured snapshot first**: Call `list_windows` to locate `pid`, then `get_window_state` (`include_screenshot: false` by default for low token latency, issuing snapshot-bound `element_token` handles like `s00000001:3`). Escalate to `include_screenshot: true` or `ocr` only when `degraded: true` signals a custom canvas renderer.\n\
- **Focus-safe actuation & verification**: Prefer `element_token` with `set_value` (direct `AXValue`/`UIValuePattern` write + `ActuatorReceipt` readback), `invoke_menu` (native menu traversal without moving the physical cursor), `click(background=true)`, or `run_steps`, followed by `verify_state` (stale tokens from older snapshots fail closed automatically).".to_string(),
            cli_examples: vec![
                CliExample {
                    title: "读取窗口结构化状态与快照令牌".to_string(),
                    title_en: "Inspect Window State & Snapshot Tokens".to_string(),
                    command: "cua-driver mcp # get_window_state(pid=42, include_screenshot=false)".to_string(),
                    description: "零截屏开销提取目标进程 AX/UIA 控件树并签发防过期误点的 s00000001:N 令牌。".to_string(),
                    description_en: "Extracts the target window AX/UIA tree and issues fail-closed s00000001:N element tokens without screenshot overhead.".to_string(),
                },
                CliExample {
                    title: "后台直接写入控件值并校验回读收据".to_string(),
                    title_en: "Background Set Value with Readback Receipt".to_string(),
                    command: "desktop set_value --pid 42 --token s00000001:3 --value \"Q4 Report\"".to_string(),
                    description: "不抢夺前台焦点也不移动物理鼠标，直接通过 AXValue / UIValuePattern 写入并返回 confirmed 回读状态。".to_string(),
                    description_en: "Writes directly via AXValue / UIValuePattern without stealing focus and returns a confirmed readback receipt.".to_string(),
                },
                CliExample {
                    title: "后台原生触发应用菜单栏命令".to_string(),
                    title_en: "Invoke Native Application Menu Bar Path".to_string(),
                    command: "desktop invoke_menu --app \"Notes\" --path \"File > New Note\"".to_string(),
                    description: "直接遍历 macOS AXMenuBar 或 Windows UIAutomation 菜单树触发命令，物理光标全程零位移。".to_string(),
                    description_en: "Traverses macOS AXMenuBar or Windows UIAutomation menus directly with zero physical cursor movement.".to_string(),
                },
            ],
            source_path: None,
            plugin_id: None,
        });

        reg
    }

    pub fn with_workspace_skills(workspace_dir: &std::path::Path) -> Self {
        Self::with_workspace_and_plugin_skills(workspace_dir, Vec::new())
    }

    pub fn with_workspace_and_plugin_skills(
        workspace_dir: &std::path::Path,
        plugin_skills: Vec<Skill>,
    ) -> Self {
        let mut reg = Self::with_builtin_skills();
        let home = cnx_protocol::paths::user_home_dir();
        for skill in self::discovery::discover_skills(workspace_dir, home.as_deref()) {
            if reg.get(&skill.id).is_none() {
                reg.register(skill);
            }
        }
        for skill in plugin_skills {
            if reg.get(&skill.id).is_none() {
                reg.register(skill);
            }
        }
        reg
    }

    pub fn register(&mut self, skill: Skill) {
        self.skills.push(skill);
    }

    pub fn register_replace(&mut self, skill: Skill) {
        self.skills.retain(|existing| existing.id != skill.id);
        self.skills.push(skill);
    }

    pub fn all(&self) -> &[Skill] {
        &self.skills
    }

    pub fn get(&self, id: &str) -> Option<&Skill> {
        self.skills.iter().find(|s| s.id == id)
    }

    pub fn find_by_id_or_name(&self, query: &str) -> Option<&Skill> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return None;
        }
        self.skills
            .iter()
            .find(|s| s.id.eq_ignore_ascii_case(trimmed))
            .or_else(|| {
                self.skills.iter().find(|s| {
                    s.name.eq_ignore_ascii_case(trimmed) || s.name_en.eq_ignore_ascii_case(trimmed)
                })
            })
    }

    pub fn build_system_prompt_appendix(&self) -> String {
        let mut out = String::from("\n## Built-in Native Skills & Capabilities:\n");
        for s in &self.skills {
            out.push_str(&format!("\n{}\n", s.system_prompt_snippet));
        }
        out
    }

    pub fn build_system_prompt_appendix_filtered(
        &self,
        disabled_ids: &std::collections::HashSet<String>,
    ) -> String {
        let mut out = String::from("\n## Built-in Native Skills & Capabilities:\n");
        for s in &self.skills {
            if !disabled_ids.contains(&s.id) {
                out.push_str(&format!("\n{}\n", s.system_prompt_snippet));
            }
        }
        out
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiskSkillScope {
    Global,
    Workspace,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiskSkillEntry {
    pub id: String,
    pub name: String,
    pub name_en: String,
    pub description: String,
    pub description_en: String,
    pub raw_markdown: String,
    pub file_path: std::path::PathBuf,
    pub scope: DiskSkillScope,
}

impl DiskSkillEntry {
    pub fn localized_name(&self, chinese: bool) -> &str {
        if chinese {
            first_non_empty(&self.name, &self.name_en)
        } else {
            first_non_empty(&self.name_en, &self.name)
        }
    }

    pub fn localized_description(&self, chinese: bool) -> &str {
        if chinese {
            first_non_empty(&self.description, &self.description_en)
        } else {
            first_non_empty(&self.description_en, &self.description)
        }
    }

    pub fn needs_localization(&self) -> bool {
        self.name.trim() == self.name_en.trim()
            && self.description.trim() == self.description_en.trim()
    }
}

pub fn default_managed_user_skills_dir(
    user_home: Option<&std::path::Path>,
) -> Option<std::path::PathBuf> {
    user_home.map(|h| h.join(".codex-native").join("skills"))
}

pub fn discover_disk_skill_entries(
    workspace_dir: &std::path::Path,
    user_home: Option<&std::path::Path>,
) -> Vec<DiskSkillEntry> {
    let mut entries_out: Vec<DiskSkillEntry> = Vec::new();
    let mut roots: Vec<(DiskSkillScope, std::path::PathBuf)> = Vec::new();
    if let Some(home) = user_home {
        for rel in [
            ".codex/skills",
            ".agents/skills",
            ".cnx/skills",
            ".codex-native/skills",
        ] {
            roots.push((DiskSkillScope::Global, home.join(rel)));
        }
    }
    for rel in [
        ".codex/skills",
        ".agents/skills",
        ".cnx/skills",
        ".codex-native/skills",
    ] {
        roots.push((DiskSkillScope::Workspace, workspace_dir.join(rel)));
    }
    for (scope, root) in roots {
        let Ok(rd) = std::fs::read_dir(&root) else {
            continue;
        };
        let mut subdirs: Vec<std::path::PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        subdirs.sort();
        for dir in subdirs {
            let skill_md = dir.join("SKILL.md");
            let Ok(raw) = std::fs::read_to_string(&skill_md) else {
                continue;
            };
            let folder = dir
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("skill")
                .to_string();
            let parsed = parse_skill_markdown_frontmatter(&raw, &folder);
            let id = format!("workspace-{}", slugify_skill_id(&parsed.slug_source));
            let entry = DiskSkillEntry {
                id,
                name: parsed.name_zh,
                name_en: parsed.name_en,
                description: parsed.description_zh,
                description_en: parsed.description_en,
                raw_markdown: raw,
                file_path: skill_md,
                scope: scope.clone(),
            };
            if let Some(pos) = entries_out
                .iter()
                .position(|e| e.scope == entry.scope && e.id == entry.id)
            {
                entries_out[pos] = entry;
            } else {
                entries_out.push(entry);
            }
        }
    }
    entries_out
}

fn copy_skill_dir_recursive(src: &std::path::Path, dst: &std::path::Path) -> anyhow::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        if entry.file_name() == ".git" {
            continue;
        }
        let target = dst.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_skill_dir_recursive(&entry.path(), &target)?;
        } else if entry.file_type()?.is_file() {
            std::fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}

pub fn migrate_codex_skills_to_managed(
    external_codex_home: &std::path::Path,
    managed_skills_dir: &std::path::Path,
) -> anyhow::Result<usize> {
    let src_root = external_codex_home.join("skills");
    let Ok(rd) = std::fs::read_dir(&src_root) else {
        return Ok(0);
    };
    let mut subdirs: Vec<std::path::PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    subdirs.sort();

    std::fs::create_dir_all(managed_skills_dir)?;
    let mut copied = 0usize;
    for dir in subdirs {
        if !dir.join("SKILL.md").is_file() {
            continue;
        }
        let Some(folder) = dir.file_name() else {
            continue;
        };
        let dst = managed_skills_dir.join(folder);
        copy_skill_dir_recursive(&dir, &dst)?;
        copied += 1;
    }
    Ok(copied)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedSkillFrontmatter {
    pub name_zh: String,
    pub name_en: String,
    pub description_zh: String,
    pub description_en: String,
    pub slug_source: String,
    pub body: String,
}

fn unquote_frontmatter_value(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.len() >= 2
        && ((trimmed.starts_with('"') && trimmed.ends_with('"'))
            || (trimmed.starts_with('\'') && trimmed.ends_with('\'')))
    {
        trimmed[1..trimmed.len() - 1].trim().to_string()
    } else {
        trimmed.to_string()
    }
}

pub fn parse_skill_markdown_frontmatter(raw: &str, fallback_name: &str) -> ParsedSkillFrontmatter {
    let normalized = raw
        .strip_prefix('\u{feff}')
        .unwrap_or(raw)
        .replace("\r\n", "\n");
    let mut fm_name: Option<String> = None;
    let mut fm_name_zh: Option<String> = None;
    let mut fm_name_en: Option<String> = None;
    let mut fm_desc: Option<String> = None;
    let mut fm_desc_zh: Option<String> = None;
    let mut fm_desc_en: Option<String> = None;
    let mut body = normalized.trim().to_string();

    if let Some(rest) = normalized.strip_prefix("---\n") {
        let mut offset = 0usize;
        let mut fm_end = None;
        for line in rest.split_inclusive('\n') {
            if line.trim() == "---" {
                fm_end = Some((offset, offset + line.len()));
                break;
            }
            offset += line.len();
        }
        if let Some((end_idx, body_start)) = fm_end {
            for line in rest[..end_idx].lines() {
                let Some((key, val)) = line.split_once(':') else {
                    continue;
                };
                let cleaned = unquote_frontmatter_value(val);
                if cleaned.is_empty() {
                    continue;
                }
                match key.trim() {
                    "name" => fm_name = Some(cleaned),
                    "name_zh" => fm_name_zh = Some(cleaned),
                    "name_en" => fm_name_en = Some(cleaned),
                    "description" => fm_desc = Some(cleaned),
                    "description_zh" => fm_desc_zh = Some(cleaned),
                    "description_en" => fm_desc_en = Some(cleaned),
                    _ => {}
                }
            }
            body = rest[body_start..].trim().to_string();
        }
    }

    let name_zh = fm_name_zh
        .clone()
        .or_else(|| fm_name.clone())
        .or_else(|| fm_name_en.clone())
        .unwrap_or_else(|| fallback_name.to_string());
    let name_en = fm_name_en
        .clone()
        .or_else(|| fm_name.clone())
        .or_else(|| fm_name_zh.clone())
        .unwrap_or_else(|| fallback_name.to_string());

    let slug_source = fm_name
        .as_deref()
        .filter(|s| slugify_skill_id(s) != "custom")
        .or_else(|| {
            fm_name_en
                .as_deref()
                .filter(|s| slugify_skill_id(s) != "custom")
        })
        .unwrap_or(fallback_name)
        .to_string();

    let excerpt: Option<String> = body
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty() && !line.starts_with('#'))
        .map(|line| line.chars().take(160).collect());

    let description_zh = fm_desc_zh
        .or_else(|| fm_desc.clone())
        .or_else(|| fm_desc_en.clone())
        .or_else(|| excerpt.clone())
        .unwrap_or_else(|| "自定义 SKILL.md 技能说明".into());
    let description_en = fm_desc_en
        .or(fm_desc)
        .or_else(|| excerpt.is_some().then_some(description_zh.clone()))
        .or(excerpt)
        .unwrap_or_else(|| "Custom SKILL.md instruction".into());

    ParsedSkillFrontmatter {
        name_zh,
        name_en,
        description_zh,
        description_en,
        slug_source,
        body,
    }
}

pub fn slugify_skill_id(input: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in input.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    let trimmed = out.trim_matches('-').to_string();
    if trimmed.is_empty() {
        "custom".into()
    } else {
        trimmed
    }
}

pub fn format_skill_markdown(
    name: &str,
    name_en: &str,
    description: &str,
    description_en: &str,
    body: &str,
) -> String {
    let clean_name = name.replace('"', "'").trim().to_string();
    let clean_name_en = name_en.replace('"', "'").trim().to_string();
    let clean_desc = description.replace('"', "'").trim().to_string();
    let clean_desc_en = description_en.replace('"', "'").trim().to_string();

    let mut fm = vec![format!("name: \"{clean_name}\"")];
    if !clean_name_en.is_empty() && clean_name_en != clean_name {
        fm.push(format!("name_zh: \"{clean_name}\""));
        fm.push(format!("name_en: \"{clean_name_en}\""));
    }
    fm.push(format!("description: \"{clean_desc}\""));
    if !clean_desc_en.is_empty() && clean_desc_en != clean_desc {
        fm.push(format!("description_zh: \"{clean_desc}\""));
        fm.push(format!("description_en: \"{clean_desc_en}\""));
    }

    format!("---\n{}\n---\n\n{}\n", fm.join("\n"), body.trim())
}

pub fn save_bilingual_skill_markdown(
    skills_root: &std::path::Path,
    slug: &str,
    name: &str,
    name_en: &str,
    description: &str,
    description_en: &str,
    body: &str,
) -> anyhow::Result<std::path::PathBuf> {
    let slug_seed = if !slug.trim().is_empty() {
        slug
    } else if !name_en.trim().is_empty() && slugify_skill_id(name_en) != "custom" {
        name_en
    } else {
        name
    };
    let clean_slug = slugify_skill_id(slug_seed);
    let dir = skills_root.join(&clean_slug);
    std::fs::create_dir_all(&dir)?;
    let path = dir.join("SKILL.md");
    let content = format_skill_markdown(name, name_en, description, description_en, body);
    std::fs::write(&path, content)?;
    Ok(path)
}

pub fn save_skill_markdown(
    skills_root: &std::path::Path,
    slug: &str,
    name: &str,
    description: &str,
    body: &str,
) -> anyhow::Result<std::path::PathBuf> {
    save_bilingual_skill_markdown(skills_root, slug, name, "", description, "", body)
}

pub fn delete_custom_skill(skill_md_path: &std::path::Path) -> anyhow::Result<()> {
    if skill_md_path
        .file_name()
        .and_then(|s| s.to_str())
        .is_some_and(|n| n == "SKILL.md")
    {
        if let Some(parent) = skill_md_path.parent() {
            if parent.exists() {
                std::fs::remove_dir_all(parent)?;
            }
        }
    }
    Ok(())
}

pub fn install_skills_from_github(
    repo_url_or_slug: &str,
    dest_root: &std::path::Path,
) -> anyhow::Result<Vec<std::path::PathBuf>> {
    install_skills_from_github_with_proxy(
        repo_url_or_slug,
        dest_root,
        &cnx_providers::proxy::ProxyConfig::default(),
    )
}

fn clone_github_repo_to_temp_dir(
    raw_clone_url: &str,
    tmp_dir: &std::path::Path,
    proxy: &cnx_providers::proxy::ProxyConfig,
    timeout_secs: u64,
) -> anyhow::Result<String> {
    let candidates = proxy.github_url_candidates_prioritized(raw_clone_url);
    let mut errors = Vec::new();
    for clone_url in &candidates {
        let _ = std::fs::remove_dir_all(tmp_dir);
        let mut cmd = std::process::Command::new("git");
        cnx_protocol::process::hide_std_console_window(&mut cmd);
        cmd.args(["clone", "--depth", "1", "--", clone_url])
            .arg(tmp_dir)
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_HTTP_LOW_SPEED_LIMIT", "1000")
            .env("GIT_HTTP_LOW_SPEED_TIME", "10")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped());
        proxy.apply_to_command(&mut cmd);
        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(err) => {
                cnx_providers::proxy::record_candidate_outcome(raw_clone_url, clone_url, false);
                errors.push(format!("{clone_url}: {err}"));
                continue;
            }
        };
        let stderr_pipe = child.stderr.take();
        let stderr_handle = std::thread::spawn(move || {
            use std::io::Read;
            let mut out = Vec::new();
            if let Some(mut p) = stderr_pipe {
                let mut buf = [0u8; 4096];
                while let Ok(n) = p.read(&mut buf) {
                    if n == 0 {
                        break;
                    }
                    if out.len() < 128 * 1024 {
                        let keep = n.min(128 * 1024 - out.len());
                        out.extend_from_slice(&buf[..keep]);
                    }
                }
            }
            out
        });
        let started = std::time::Instant::now();
        let mut timed_out = false;
        let status = loop {
            if let Some(st) = child.try_wait()? {
                break Some(st);
            }
            if started.elapsed() >= std::time::Duration::from_secs(timeout_secs) {
                let _ = child.kill();
                let _ = child.wait();
                timed_out = true;
                break None;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        };
        let stderr_bytes = stderr_handle.join().unwrap_or_default();
        if timed_out {
            cnx_providers::proxy::record_candidate_outcome(raw_clone_url, clone_url, false);
            errors.push(format!("{clone_url}: timed out after {timeout_secs}s"));
            continue;
        }
        if status.is_some_and(|st| st.success()) {
            cnx_providers::proxy::record_candidate_outcome(raw_clone_url, clone_url, true);
            return Ok(clone_url.clone());
        }
        cnx_providers::proxy::record_candidate_outcome(raw_clone_url, clone_url, false);
        let stderr = String::from_utf8_lossy(&stderr_bytes).trim().to_string();
        errors.push(format!("{clone_url}: {stderr}"));
    }
    let _ = std::fs::remove_dir_all(tmp_dir);
    anyhow::bail!(
        "git clone failed across {} endpoint(s): {}",
        candidates.len(),
        errors.join(" | ")
    );
}

fn install_skills_from_directory_tree(
    src_root: &std::path::Path,
    dest_root: &std::path::Path,
    fallback_name: &str,
) -> anyhow::Result<Vec<std::path::PathBuf>> {
    let mut installed = Vec::new();
    let mut stack = vec![src_root.to_path_buf()];
    let mut visited = 0usize;
    while let Some(dir) = stack.pop() {
        visited += 1;
        if visited > 4096 {
            break;
        }
        let skill_md = dir.join("SKILL.md");
        if std::fs::symlink_metadata(&skill_md)
            .map(|m| m.file_type().is_file())
            .unwrap_or(false)
        {
            let folder_name = dir
                .file_name()
                .and_then(|s| s.to_str())
                .filter(|s| !s.starts_with("codex-skill-install-"))
                .unwrap_or(fallback_name);
            let clean = slugify_skill_id(folder_name);
            let target_dir = dest_root.join(&clean);
            std::fs::create_dir_all(&target_dir)?;
            let target_file = target_dir.join("SKILL.md");
            std::fs::copy(&skill_md, &target_file)?;
            installed.push(target_file);
            continue;
        }
        if let Ok(rd) = std::fs::read_dir(&dir) {
            for entry in rd.flatten() {
                if entry.file_name() == ".git" {
                    continue;
                }
                if entry.file_type().map(|ft| ft.is_dir()).unwrap_or(false) {
                    stack.push(entry.path());
                }
            }
        }
    }
    Ok(installed)
}

/// Import one `SKILL.md` / `.md` file or scan a local folder for `SKILL.md` skills into `dest_root`.
pub fn import_skills_from_local_dir(
    src_path: &std::path::Path,
    dest_root: &std::path::Path,
) -> anyhow::Result<Vec<std::path::PathBuf>> {
    if src_path.is_file() {
        let is_md = src_path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("md"));
        anyhow::ensure!(
            is_md,
            "Selected file '{}' must be a Markdown skill file (.md / SKILL.md)",
            src_path.display()
        );
        let is_skill_md = src_path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case("SKILL.md"));
        let raw_name = if is_skill_md {
            src_path
                .parent()
                .and_then(|p| p.file_name())
                .and_then(|n| n.to_str())
                .unwrap_or("local-skill")
        } else {
            src_path
                .file_stem()
                .and_then(|n| n.to_str())
                .unwrap_or("local-skill")
        };
        let clean = slugify_skill_id(raw_name);
        let target_dir = dest_root.join(&clean);
        std::fs::create_dir_all(&target_dir)?;
        let target_file = target_dir.join("SKILL.md");
        std::fs::copy(src_path, &target_file)?;
        return Ok(vec![target_file]);
    }

    anyhow::ensure!(
        src_path.is_dir(),
        "Local skill path does not exist: {}",
        src_path.display()
    );
    let fallback_name = src_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("local-skill");
    let installed = install_skills_from_directory_tree(src_path, dest_root, fallback_name)?;
    if installed.is_empty() {
        anyhow::bail!("No SKILL.md found under '{}'", src_path.display());
    }
    Ok(installed)
}

pub fn install_skills_from_github_with_proxy(
    repo_url_or_slug: &str,
    dest_root: &std::path::Path,
    proxy: &cnx_providers::proxy::ProxyConfig,
) -> anyhow::Result<Vec<std::path::PathBuf>> {
    let trimmed = repo_url_or_slug.trim();
    anyhow::ensure!(
        !trimmed.is_empty(),
        "GitHub repository URL or owner/repo is required"
    );
    let raw_clone_url = if trimmed.starts_with("https://github.com/")
        || trimmed.starts_with("http://github.com/")
        || trimmed.starts_with("git@github.com:")
    {
        trimmed.to_string()
    } else if !trimmed.contains("://") && trimmed.split('/').count() == 2 {
        format!("https://github.com/{trimmed}.git")
    } else {
        anyhow::bail!(
            "Only GitHub URLs (https://github.com/owner/repo) or 'owner/repo' slugs are supported"
        );
    };

    struct TempDirGuard(std::path::PathBuf);
    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    let tmp_dir = std::env::temp_dir().join(format!(
        "codex-skill-install-{:x}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    let _tmp_guard = TempDirGuard(tmp_dir.clone());
    let used_url = clone_github_repo_to_temp_dir(&raw_clone_url, &tmp_dir, proxy, 60)?;

    let installed = install_skills_from_directory_tree(&tmp_dir, dest_root, "github-skill")?;
    if installed.is_empty() {
        anyhow::bail!("No SKILL.md found in repository '{used_url}'");
    }
    Ok(installed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_discovers_and_deletes_custom_skill_markdown() {
        let tmp = tempfile::tempdir().unwrap();
        let skills_root = tmp.path().join(".codex/skills");
        let saved = save_skill_markdown(
            &skills_root,
            "my-linter",
            "My Linter",
            "Run project linter cleanly",
            "Run cargo clippy --all-targets.",
        )
        .unwrap();
        assert!(saved.exists());

        let entries = discover_disk_skill_entries(tmp.path(), None);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].id, "workspace-my-linter");
        assert!(entries[0].raw_markdown.contains("Run cargo clippy"));

        delete_custom_skill(&saved).unwrap();
        assert!(!saved.exists());
        assert!(discover_disk_skill_entries(tmp.path(), None).is_empty());
    }

    #[test]
    fn discovers_and_migrates_codex_skills_to_managed() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let ws = tmp.path().join("ws");
        std::fs::create_dir_all(&ws).unwrap();

        let ext_codex = home.join(".codex");
        let ext_skill = ext_codex.join("skills/audit");
        std::fs::create_dir_all(ext_skill.join("scripts")).unwrap();
        std::fs::write(
            ext_skill.join("SKILL.md"),
            "---\nname: Audit\ndescription: Old codex audit\n---\nOld body",
        )
        .unwrap();
        std::fs::write(ext_skill.join("scripts/run.sh"), "echo ok").unwrap();

        let managed_skills = default_managed_user_skills_dir(Some(&home)).unwrap();
        let copied = migrate_codex_skills_to_managed(&ext_codex, &managed_skills).unwrap();
        assert_eq!(copied, 1);

        // Managed copy overrides external copy cleanly (no duplicates)
        std::fs::write(
            managed_skills.join("audit/SKILL.md"),
            "---\nname: Audit\ndescription: Managed audit\n---\nManaged body",
        )
        .unwrap();
        let merged = discover_disk_skill_entries(&ws, Some(&home));
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].description, "Managed audit");
        assert!(merged[0].file_path.starts_with(&managed_skills));

        // Survives deletion of ~/.codex
        std::fs::remove_dir_all(&ext_codex).unwrap();
        let after = discover_disk_skill_entries(&ws, Some(&home));
        assert_eq!(after.len(), 1);
        assert!(managed_skills.join("audit/scripts/run.sh").is_file());
    }

    #[test]
    fn builtin_skills_have_complete_bilingual_details_and_examples() {
        let registry = SkillRegistry::with_builtin_skills();
        assert_eq!(registry.all().len(), 12);
        assert!(registry.get("computer-use-cua").is_some());
        for skill in registry.all() {
            assert!(skill.is_builtin(), "expected builtin: {}", skill.id);
            assert!(
                !skill.needs_localization(),
                "builtin should not need localization: {}",
                skill.id
            );
            assert!(!skill.name.trim().is_empty(), "missing name: {}", skill.id);
            assert!(
                !skill.name_en.trim().is_empty(),
                "missing name_en: {}",
                skill.id
            );
            assert!(
                !skill.description.trim().is_empty(),
                "missing description: {}",
                skill.id
            );
            assert!(
                !skill.description_en.trim().is_empty(),
                "missing description_en: {}",
                skill.id
            );
            assert!(
                !skill.system_prompt_snippet.trim().is_empty(),
                "missing snippet: {}",
                skill.id
            );
            assert!(
                !skill.system_prompt_snippet_en.trim().is_empty(),
                "missing snippet_en: {}",
                skill.id
            );
            assert_ne!(
                skill.localized_instructions(true),
                skill.localized_instructions(false),
                "localized instructions should differ for {}",
                skill.id
            );
            for ex in &skill.cli_examples {
                assert!(
                    !ex.title.trim().is_empty(),
                    "missing ex.title: {}",
                    skill.id
                );
                assert!(
                    !ex.title_en.trim().is_empty(),
                    "missing ex.title_en: {}",
                    skill.id
                );
                assert!(
                    !ex.description.trim().is_empty(),
                    "missing ex.description: {}",
                    skill.id
                );
                assert!(
                    !ex.description_en.trim().is_empty(),
                    "missing ex.description_en: {}",
                    skill.id
                );
            }
        }
    }

    #[test]
    fn bilingual_frontmatter_roundtrips_and_detects_single_language() {
        let tmp = tempfile::tempdir().unwrap();
        let skills_root = tmp.path().join(".codex/skills");

        let bilingual = save_bilingual_skill_markdown(
            &skills_root,
            "release-check",
            "发布前检查",
            "Release Check",
            "发布版本前自动检查测试与构建状态。",
            "Run tests and build checks before cutting a release.",
            "# Instructions\nRun cargo test.",
        )
        .unwrap();
        assert!(bilingual.is_file());

        let single = save_skill_markdown(
            &skills_root,
            "english-only",
            "English Only",
            "Inspect bundle size",
            "Analyze binary size.",
        )
        .unwrap();
        assert!(single.is_file());

        let entries = discover_disk_skill_entries(tmp.path(), None);
        assert_eq!(entries.len(), 2);

        let bi = entries
            .iter()
            .find(|e| e.id == "workspace-release-check")
            .unwrap();
        assert_eq!(bi.localized_name(true), "发布前检查");
        assert_eq!(bi.localized_name(false), "Release Check");
        assert_eq!(
            bi.localized_description(true),
            "发布版本前自动检查测试与构建状态。"
        );
        assert_eq!(
            bi.localized_description(false),
            "Run tests and build checks before cutting a release."
        );
        assert!(!bi.needs_localization());

        let en = entries
            .iter()
            .find(|e| e.id == "workspace-english-only")
            .unwrap();
        assert_eq!(en.localized_name(true), "English Only");
        assert_eq!(en.localized_name(false), "English Only");
        assert!(en.needs_localization());
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitHubSkillEntry {
    pub name: String,
    pub path: String,
    pub download_url: String,
    pub repo: String,
}

pub fn parse_github_repo_slug(raw: &str) -> Option<String> {
    let clean = raw.trim().trim_end_matches('/').trim_end_matches(".git");
    if clean.is_empty() {
        return None;
    }
    let slug = if let Some(rest) = clean.strip_prefix("https://github.com/") {
        rest
    } else if let Some(rest) = clean.strip_prefix("http://github.com/") {
        rest
    } else if let Some(rest) = clean.strip_prefix("github.com/") {
        rest
    } else {
        clean
    };
    let mut parts = slug.split('/').filter(|p| !p.is_empty());
    let owner = parts.next()?;
    let repo = parts.next()?;
    if owner.contains(' ') || repo.contains(' ') {
        return None;
    }
    Some(format!("{owner}/{repo}"))
}

async fn discover_github_repo_skills_via_api(
    slug: &str,
    proxy: &cnx_providers::proxy::ProxyConfig,
) -> anyhow::Result<Vec<GitHubSkillEntry>> {
    use anyhow::Context as _;
    let client = proxy.build_reqwest_client_with_connect_timeout(12, 5)?;
    let api_base = proxy.github_api_base();
    let repo_meta_url = format!("{api_base}/repos/{slug}");
    let meta: serde_json::Value = client
        .get(&repo_meta_url)
        .header("User-Agent", "codex-native")
        .send()
        .await?
        .error_for_status()
        .context("GitHub repository lookup failed")?
        .json()
        .await?;
    let branch = meta
        .get("default_branch")
        .and_then(|v| v.as_str())
        .unwrap_or("main");
    let tree_url = format!("{api_base}/repos/{slug}/git/trees/{branch}?recursive=1");
    let tree: serde_json::Value = client
        .get(&tree_url)
        .header("User-Agent", "codex-native")
        .send()
        .await?
        .error_for_status()
        .context("GitHub tree lookup failed")?
        .json()
        .await?;

    let mut found = Vec::new();
    if let Some(items) = tree.get("tree").and_then(|v| v.as_array()) {
        for item in items {
            let Some(path) = item.get("path").and_then(|v| v.as_str()) else {
                continue;
            };
            if path == "SKILL.md" || path.ends_with("/SKILL.md") {
                let parent_name = path
                    .strip_suffix("/SKILL.md")
                    .and_then(|p| p.rsplit('/').next())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| slug.rsplit('/').next().unwrap_or("skill"));
                let download_url =
                    format!("https://raw.githubusercontent.com/{slug}/{branch}/{path}");
                found.push(GitHubSkillEntry {
                    name: parent_name.to_string(),
                    path: path.to_string(),
                    download_url,
                    repo: slug.to_string(),
                });
            }
        }
    }
    Ok(found)
}

fn discover_github_repo_skills_via_git(
    slug: &str,
    proxy: &cnx_providers::proxy::ProxyConfig,
) -> anyhow::Result<Vec<GitHubSkillEntry>> {
    struct TempDirGuard(std::path::PathBuf);
    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    let tmp_dir = std::env::temp_dir().join(format!(
        "codex-skill-scan-{:x}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    let _guard = TempDirGuard(tmp_dir.clone());
    let raw_clone_url = format!("https://github.com/{slug}.git");
    clone_github_repo_to_temp_dir(&raw_clone_url, &tmp_dir, proxy, 35)?;

    let mut branch_cmd = std::process::Command::new("git");
    cnx_protocol::process::hide_std_console_window(&mut branch_cmd);
    let branch = branch_cmd
        .current_dir(&tmp_dir)
        .args(["rev-parse", "--abbrev-ref", "HEAD"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|b| !b.is_empty() && b != "HEAD")
        .unwrap_or_else(|| "main".to_string());

    let mut found = Vec::new();
    let mut stack = vec![tmp_dir.clone()];
    let mut visited = 0usize;
    while let Some(dir) = stack.pop() {
        visited += 1;
        if visited > 4096 {
            break;
        }
        let skill_md = dir.join("SKILL.md");
        if std::fs::symlink_metadata(&skill_md)
            .map(|m| m.file_type().is_file())
            .unwrap_or(false)
        {
            if let Ok(rel) = skill_md.strip_prefix(&tmp_dir) {
                let rel_posix = rel
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
                    .join("/");
                let parent_name = rel_posix
                    .strip_suffix("/SKILL.md")
                    .and_then(|p| p.rsplit('/').next())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| slug.rsplit('/').next().unwrap_or("skill"));
                let download_url =
                    format!("https://raw.githubusercontent.com/{slug}/{branch}/{rel_posix}");
                found.push(GitHubSkillEntry {
                    name: parent_name.to_string(),
                    path: rel_posix,
                    download_url,
                    repo: slug.to_string(),
                });
            }
            continue;
        }
        if let Ok(rd) = std::fs::read_dir(&dir) {
            for entry in rd.flatten() {
                if entry.file_name() == ".git" {
                    continue;
                }
                if entry.file_type().map(|ft| ft.is_dir()).unwrap_or(false) {
                    stack.push(entry.path());
                }
            }
        }
    }
    found.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(found)
}

pub async fn discover_github_repo_skills(
    repo_or_url: &str,
    proxy: &cnx_providers::proxy::ProxyConfig,
) -> anyhow::Result<Vec<GitHubSkillEntry>> {
    let slug = parse_github_repo_slug(repo_or_url).ok_or_else(|| {
        anyhow::anyhow!(
            "Invalid GitHub repo '{repo_or_url}' (expected owner/repo or https://github.com/owner/repo)"
        )
    })?;

    match discover_github_repo_skills_via_api(&slug, proxy).await {
        Ok(found) => Ok(found),
        Err(api_err) => {
            let slug_clone = slug.clone();
            let proxy_clone = proxy.clone();
            match tokio::task::spawn_blocking(move || {
                discover_github_repo_skills_via_git(&slug_clone, &proxy_clone)
            })
            .await
            {
                Ok(Ok(found)) => Ok(found),
                Ok(Err(git_err)) => Err(anyhow::anyhow!(
                    "GitHub API failed ({api_err}) and git clone fallback failed ({git_err})"
                )),
                Err(join_err) => Err(anyhow::anyhow!(
                    "GitHub API failed ({api_err}) and git clone fallback panicked ({join_err})"
                )),
            }
        }
    }
}

pub async fn install_github_skill(
    entry: &GitHubSkillEntry,
    skills_root: &std::path::Path,
    proxy: &cnx_providers::proxy::ProxyConfig,
) -> anyhow::Result<std::path::PathBuf> {
    let client = proxy.build_reqwest_client_with_connect_timeout(15, 6)?;
    let candidates = proxy.github_url_candidates_prioritized(&entry.download_url);
    let mut errors = Vec::new();
    let mut downloaded: Option<String> = None;
    for url in &candidates {
        match client
            .get(url)
            .header("User-Agent", "codex-native")
            .send()
            .await
        {
            Ok(resp) if resp.status().is_success() => {
                let body = cnx_providers::proxy::read_response_text_bounded(resp, 1024 * 1024)
                    .await
                    .unwrap_or_default();
                if cnx_providers::proxy::looks_like_html_error_page(&body) {
                    cnx_providers::proxy::record_candidate_outcome(&entry.download_url, url, false);
                    errors.push(format!("{url}: returned HTML instead of SKILL.md"));
                    continue;
                }
                cnx_providers::proxy::record_candidate_outcome(&entry.download_url, url, true);
                downloaded = Some(body);
                break;
            }
            Ok(resp) => {
                cnx_providers::proxy::record_candidate_outcome(&entry.download_url, url, false);
                errors.push(format!("{url}: HTTP {}", resp.status()));
            }
            Err(err) => {
                cnx_providers::proxy::record_candidate_outcome(&entry.download_url, url, false);
                errors.push(format!("{url}: {err}"));
            }
        }
    }
    let raw = downloaded.ok_or_else(|| {
        anyhow::anyhow!(
            "Failed to download skill `{}` from {} endpoint(s): {}",
            entry.name,
            candidates.len(),
            errors.join(" | ")
        )
    })?;
    let slug = crate::skill_recorder::sanitize_skill_slug(&entry.name);
    let target_dir = skills_root.join(&slug);
    std::fs::create_dir_all(&target_dir)?;
    let out_file = target_dir.join("SKILL.md");
    std::fs::write(&out_file, raw)?;
    Ok(out_file)
}

#[cfg(test)]
mod github_skill_tests {
    use super::*;

    #[test]
    fn parses_github_skill_repo_slugs() {
        assert_eq!(
            parse_github_repo_slug("https://github.com/anthropics/skills.git").as_deref(),
            Some("anthropics/skills")
        );
        assert_eq!(
            parse_github_repo_slug("openai/codex-skills/").as_deref(),
            Some("openai/codex-skills")
        );
        assert!(parse_github_repo_slug("not a valid repo").is_none());
    }

    #[test]
    fn imports_skills_from_local_file_and_directory() {
        let src = tempfile::tempdir().unwrap();
        let dest = tempfile::tempdir().unwrap();

        // Single markdown file import
        let single_md = src.path().join("my-helper.md");
        std::fs::write(&single_md, "---\nname: My Helper\n---\nBody\n").unwrap();
        let imported_single = import_skills_from_local_dir(&single_md, dest.path()).unwrap();
        assert_eq!(imported_single.len(), 1);
        assert!(dest.path().join("my-helper/SKILL.md").is_file());

        // Multi-skill directory import (skipping .git)
        let bundle = src.path().join("bundle");
        std::fs::create_dir_all(bundle.join("alpha-skill")).unwrap();
        std::fs::create_dir_all(bundle.join("nested/beta-skill")).unwrap();
        std::fs::create_dir_all(bundle.join(".git/ignored")).unwrap();
        std::fs::write(bundle.join("alpha-skill/SKILL.md"), "# Alpha").unwrap();
        std::fs::write(bundle.join("nested/beta-skill/SKILL.md"), "# Beta").unwrap();
        std::fs::write(bundle.join(".git/ignored/SKILL.md"), "# Ignored").unwrap();

        let imported_dir = import_skills_from_local_dir(&bundle, dest.path()).unwrap();
        assert_eq!(imported_dir.len(), 2);
        assert!(dest.path().join("alpha-skill/SKILL.md").is_file());
        assert!(dest.path().join("beta-skill/SKILL.md").is_file());
        assert!(!dest.path().join("ignored/SKILL.md").exists());

        // Empty folder fails cleanly
        let empty = src.path().join("empty");
        std::fs::create_dir_all(&empty).unwrap();
        assert!(import_skills_from_local_dir(&empty, dest.path()).is_err());
    }
}
