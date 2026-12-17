---
name: 元器件手册核对与测试指导书
name_en: Component Datasheet Verification & Test SOP
description: 解析电子元器件厂家 PDF/DOCX 手册，按物理页核对跨列粘连电气参数，经人工确认后固化抽取 Schema 与复核案例，并生成标准测试作业指导书 (.docx)。
description_en: Verify electronic component PDF/DOCX datasheet tables page-by-page, flag glued electrical columns for human review, persist verified cases/schemas via kb_flywheel, and generate Word (.docx) test SOPs.
---

# 元器件手册解析与测试作业指导书工作流（行业扩展包）

本技能构建在 Codex Native 通用底座工具（`doc_inspect_pages`、`kb_flywheel`、`office`、`memory`）之上，不在宿主内核硬编码行业逻辑：

1. **优先检索已签核真值与抽取模板**
   - 先调用 `kb_flywheel(action="lookup", query="<料号或厂家系列>")`（或 `kb_search`）。
   - 若命中 `VERIFIED RECORD`，直接采用已人工复核参数，无需重复扫描整本 PDF。
   - 若命中该厂家的 `EXTRACTION SCHEMA`，提取其 `COL01..COLnn` 表头语义与料号编码语法（`key_syntax`）。

2. **低 Token 物理页定位与单页多模态核对**
   - 调用 `doc_inspect_pages(action="locate", path="<本地或挂载手册路径>", query="<型号>")` 获取 1-indexed 物理页码。
   - 调用 `doc_inspect_pages(action="inspect", path="...", start_page=P, end_page=P, render_images=true, ocr_table_columns=true)`。
   - **严格对照原页渲染图核对表头与列边界**：重点排查额定电流与外形尺寸等相邻数字列粘连（如 `3000 mA` 与 `1.2 mm` 粘连为 `30001.2`），以及系列公共测试条件（测试频率、电平、工作温度范围、订货合同质量等级）。

3. **人工复核门禁（严禁未确认直标 verified）**
   - 首次抽取或存在粘连修正时，调用 `kb_flywheel(action="upsert_case", key="<料号>", issuer="<厂家>", doc_type="<器件类别>", review_status="pending", ...)` 暂存，并向用户清晰列出 `COL01..COLnn` 原始值、表头对位值及粘连拆解说明。
   - 待用户明确回复确认后，调用：
     - `kb_flywheel(action="verify_case", key="<料号>", user_confirmed=true)` 将案例升级为 `verified`；
     - 如用户同意固化同系列模板，调用 `kb_flywheel(action="upsert_schema", issuer="<厂家>", doc_type="<器件类别>", key_prefix="<系列前缀>", key_syntax="<命名规则>", columns=[...])`。

4. **生成测试作业指导书（Word `.docx`）**
   - 使用已确认参数调用 `office(action="docx_write", file_path="<输出路径.docx>", ...)` 生成排版规范的测试作业指导书。
