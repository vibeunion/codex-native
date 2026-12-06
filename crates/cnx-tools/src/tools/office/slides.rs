use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};

use super::table::{unicode_width, TableData};

pub struct SlidesGenerator;

impl SlidesGenerator {
    pub fn generate_markdown_slides(
        title: &str,
        topic: &str,
        num_slides: usize,
        author: Option<&str>,
    ) -> Result<String> {
        if !(3..=100).contains(&num_slides) {
            bail!("Number of slides must be between 3 and 100");
        }
        let mut out = String::new();

        // Frontmatter
        out.push_str("---\n");
        out.push_str("marp: true\n");
        out.push_str("theme: default\n");
        out.push_str("paginate: true\n");
        out.push_str("backgroundColor: #121217\n");
        out.push_str("color: #e4e4e7\n");
        out.push_str("---\n\n");

        // Slide 1: Title Slide
        out.push_str(&format!("# {}\n\n", title));
        out.push_str(&format!("### {}\n\n", topic));
        if let Some(auth) = author {
            out.push_str(&format!("*汇报人: {}*\n", auth));
        }
        out.push_str(
            "\n<!-- note: 演讲开场：欢迎各位并介绍本次分享的主题背景与核心目标。 -->\n\n---\n\n",
        );

        // Slide 2: Agenda
        out.push_str("## 目录与议程\n\n");
        out.push_str("1. **背景与战略定位**：行业痛点与核心机遇\n");
        out.push_str("2. **核心方案架构**：极速高性能原生能力设计\n");
        out.push_str("3. **实测数据与成果**：关键指标与基准对比\n");
        out.push_str("4. **未来演进规划**：阶段目标与落地路线\n\n");
        out.push_str(
            "<!-- note: 简明扼要概述本次分享的四个主要篇章，让听众建立全局视野。 -->\n\n---\n\n",
        );

        // Remaining slides
        let topics: &[(&str, &str, &[&str])] = &[
            (
                "背景与目标",
                "请填写业务背景",
                &["填写目标与范围", "说明数据来源与统计周期"],
            ),
            (
                "方案与执行",
                "请填写实际方案",
                &["记录已实施工作", "说明未完成事项"],
            ),
            (
                "数据与结论",
                "请填写实测数据",
                &["附上测量环境、方法与样本", "仅给出数据支持的结论"],
            ),
            (
                "后续行动",
                "请填写负责人及时间",
                &["列出待解决问题", "明确验收标准"],
            ),
        ];

        for i in 0..(num_slides - 3) {
            let (sec_title, subtitle, bullets) = topics[i % topics.len()];
            out.push_str(&format!("## {}\n\n", sec_title));
            out.push_str(&format!("*{}: 关键要点解析*\n\n", subtitle));
            for b in bullets {
                out.push_str(&format!("* {}\n", b));
            }
            out.push_str("\n> 请结合输入数据补充有依据的结论。\n\n");
            out.push_str(&format!(
                "<!-- note: 深入阐述第 {} 部分的落地细节与实施保障。 -->\n\n---\n\n",
                i + 1
            ));
        }

        // Final Slide: Q&A
        out.push_str("# 谢谢倾听 / Q&A\n\n");
        out.push_str("欢迎提问与深入探讨！\n\n");
        let identity = cnx_protocol::identity::AppIdentity::from_environment();
        out.push_str(&format!(
            "*Powered by {} - {}*\n",
            identity.brand_name, identity.description
        ));

        Ok(out)
    }
}

// ============================================================================
// 4. ASCII / UNICODE VISUALIZATION CHART GENERATOR
// ============================================================================

pub struct AsciiChart;

impl AsciiChart {
    pub fn bar_chart(labels: &[String], values: &[f64], max_bar_width: usize) -> Result<String> {
        if labels.len() != values.len() || labels.is_empty() {
            bail!("Labels and values must be non-empty and have matching lengths");
        }

        let max_val = values.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
        let min_val = values
            .iter()
            .cloned()
            .fold(f64::INFINITY, f64::min)
            .min(0.0);
        let max_label_len = labels.iter().map(|l| unicode_width(l)).max().unwrap_or(10);

        let range = (max_val - min_val).max(1e-9);
        let mut out = String::new();

        for (label, &val) in labels.iter().zip(values.iter()) {
            let bar_len = (((val - min_val) / range) * (max_bar_width as f64)).round() as usize;
            let bar = "█".repeat(bar_len);
            let padding = " ".repeat(max_label_len.saturating_sub(unicode_width(label)));
            out.push_str(&format!("{} {} | {} {:.2}\n", label, padding, bar, val));
        }

        Ok(out)
    }

    pub fn sparkline(values: &[f64]) -> String {
        if values.is_empty() {
            return String::new();
        }
        let ticks = [' ', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
        let min = values.iter().cloned().fold(f64::INFINITY, f64::min);
        let max = values.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
        let range = (max - min).max(1e-9);

        values
            .iter()
            .map(|&v| {
                let idx = (((v - min) / range) * ((ticks.len() - 1) as f64)).round() as usize;
                ticks[idx.min(ticks.len() - 1)]
            })
            .collect()
    }
}

// ============================================================================
// 5. OFFICE REPORT GENERATOR
// ============================================================================

#[derive(Debug, Serialize, Deserialize)]
pub struct ReportInput {
    pub title: String,
    pub author: String,
    pub date: String,
    pub summary: String,
    pub kpis: Vec<(String, String)>,
    pub table: TableData,
}

impl ReportInput {
    pub fn render(&self) -> Result<String> {
        if [&self.title, &self.author, &self.date, &self.summary]
            .iter()
            .any(|s| s.trim().is_empty())
        {
            bail!("Report title, author, date and summary must not be empty");
        }
        if self.kpis.is_empty()
            || self
                .kpis
                .iter()
                .any(|(name, value)| name.trim().is_empty() || value.trim().is_empty())
        {
            bail!("Report requires nonempty KPI names and values");
        }
        if self.table.headers.is_empty()
            || self.table.rows.is_empty()
            || self
                .table
                .rows
                .iter()
                .any(|row| row.len() != self.table.headers.len())
        {
            bail!("Report requires a nonempty rectangular detail table");
        }
        let mut out = format!("# {}\n\n**编制人**: {} | **编制日期**: {}\n\n## 执行摘要 (Executive Summary)\n\n{}\n\n## 核心指标 (KPI Scorecard)\n\n", self.title, self.author, self.date, self.summary);
        let kpis = TableData::new(
            vec!["指标".into(), "数值".into()],
            self.kpis
                .iter()
                .map(|(name, value)| vec![name.clone(), value.clone()])
                .collect(),
        );
        out.push_str(&kpis.to_markdown());
        out.push_str("\n## 明细数据 (Detailed Dataset)\n\n");
        out.push_str(&self.table.to_markdown());
        Ok(out)
    }
}
