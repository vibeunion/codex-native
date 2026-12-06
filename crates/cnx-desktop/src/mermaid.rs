//! Pure-Rust native Mermaid diagram parser, GPUI card renderer, and SVG exporter.

use crate::theme::ThemeColors;
use crate::ui_action::UiAction;
use gpui_kit::assets::IconName as Glyph;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::{Icon, Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::collections::{BTreeMap, BTreeSet, HashMap};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MermaidKind {
    Flowchart,
    Sequence,
    State,
    Raw,
}

impl MermaidKind {
    pub const fn badge_label(self) -> &'static str {
        match self {
            Self::Flowchart => "Mermaid · Flowchart",
            Self::Sequence => "Mermaid · Sequence",
            Self::State => "Mermaid · State",
            Self::Raw => "Mermaid · Diagram",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlowShape {
    Rect,
    Rounded,
    Diamond,
    Circle,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlowNode {
    pub id: String,
    pub label: String,
    pub shape: FlowShape,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlowEdge {
    pub from: String,
    pub to: String,
    pub label: Option<String>,
    pub dashed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeqMessage {
    pub from: String,
    pub to: String,
    pub label: String,
    pub dashed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MermaidDiagram {
    pub kind: MermaidKind,
    pub direction: String,
    pub subgraphs: Vec<String>,
    pub nodes: Vec<FlowNode>,
    pub edges: Vec<FlowEdge>,
    pub participants: Vec<String>,
    pub messages: Vec<SeqMessage>,
    pub flow_layers: Vec<Vec<FlowNode>>,
    pub raw_source: String,
}

fn clean_node_token(raw: &str) -> (String, Option<String>, FlowShape) {
    let trimmed = raw.trim();
    if trimmed == "[*]" {
        return ("__start__".into(), Some("●".into()), FlowShape::Circle);
    }
    let brackets: [(&str, &str, FlowShape); 5] = [
        ("((", "))", FlowShape::Circle),
        ("([", "])", FlowShape::Rounded),
        ("[", "]", FlowShape::Rect),
        ("(", ")", FlowShape::Rounded),
        ("{", "}", FlowShape::Diamond),
    ];
    for (open, close, shape) in brackets {
        if let Some(open_idx) = trimmed.find(open) {
            let id = trimmed[..open_idx].trim();
            if let Some(rest) = trimmed.get(open_idx + open.len()..) {
                if let Some(close_idx) = rest.rfind(close) {
                    let label = rest[..close_idx].trim().trim_matches('"').to_string();
                    let safe_id = if id.is_empty() {
                        label.clone()
                    } else {
                        id.to_string()
                    };
                    return (safe_id, Some(label), shape);
                }
            }
        }
    }
    (trimmed.to_string(), None, FlowShape::Rect)
}

fn upsert_node(
    order: &mut Vec<String>,
    map: &mut HashMap<String, FlowNode>,
    raw_token: &str,
) -> String {
    let (id, label_opt, shape) = clean_node_token(raw_token);
    if id.is_empty() {
        return id;
    }
    if let Some(existing) = map.get_mut(&id) {
        if let Some(label) = label_opt.filter(|l| !l.is_empty()) {
            existing.label = label;
            existing.shape = shape;
        }
    } else {
        order.push(id.clone());
        map.insert(
            id.clone(),
            FlowNode {
                id: id.clone(),
                label: label_opt
                    .filter(|l| !l.is_empty())
                    .unwrap_or_else(|| id.clone()),
                shape,
            },
        );
    }
    id
}

fn parse_flow_edge_line(line: &str) -> Option<(String, String, Option<String>, bool)> {
    // Support `-- label -->`, `-. label .->`, `-->|label|`, `-->`, `-.->`, `==>`
    for (arrow, dashed) in [
        ("-.->", true),
        ("==>", false),
        ("-->", false),
        ("---", false),
    ] {
        if let Some(pos) = line.find(arrow) {
            let left = line[..pos].trim();
            let mut right = line[pos + arrow.len()..].trim();
            let mut label = None;
            if let Some(after_pipe) = right.strip_prefix('|') {
                if let Some(end_pipe) = after_pipe.find('|') {
                    let l = after_pipe[..end_pipe].trim();
                    if !l.is_empty() {
                        label = Some(l.to_string());
                    }
                    right = after_pipe[end_pipe + 1..].trim();
                }
            }
            if !left.is_empty() && !right.is_empty() {
                return Some((left.to_string(), right.to_string(), label, dashed));
            }
        }
    }
    if let Some(left_pos) = line.find("-- ") {
        if let Some(rel_arrow) = line[left_pos + 3..].find(" -->") {
            let left = line[..left_pos].trim();
            let label = line[left_pos + 3..left_pos + 3 + rel_arrow].trim();
            let right = line[left_pos + 3 + rel_arrow + 4..].trim();
            if !left.is_empty() && !right.is_empty() {
                return Some((
                    left.to_string(),
                    right.to_string(),
                    (!label.is_empty()).then(|| label.to_string()),
                    false,
                ));
            }
        }
    }
    None
}

pub fn parse_mermaid(source: &str) -> MermaidDiagram {
    let trimmed = source.trim();
    let lines: Vec<&str> = trimmed
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with("%%"))
        .collect();
    let header = lines.first().copied().unwrap_or("");
    let header_lower = header.to_ascii_lowercase();

    let kind = if header_lower.starts_with("sequencediagram") {
        MermaidKind::Sequence
    } else if header_lower.starts_with("statediagram") {
        MermaidKind::State
    } else if header_lower.starts_with("flowchart") || header_lower.starts_with("graph") {
        MermaidKind::Flowchart
    } else {
        MermaidKind::Raw
    };

    let direction = header
        .split_whitespace()
        .nth(1)
        .unwrap_or("TD")
        .to_ascii_uppercase();

    let mut diagram = MermaidDiagram {
        kind,
        direction,
        subgraphs: Vec::new(),
        nodes: Vec::new(),
        edges: Vec::new(),
        participants: Vec::new(),
        messages: Vec::new(),
        flow_layers: Vec::new(),
        raw_source: source.to_string(),
    };

    match kind {
        MermaidKind::Sequence => {
            let mut participant_set = BTreeSet::new();
            let mut add_part = |name: String, out: &mut Vec<String>| {
                if !name.is_empty() && participant_set.insert(name.clone()) {
                    out.push(name);
                }
            };
            for line in lines.iter().skip(1) {
                if let Some(rest) = line
                    .strip_prefix("participant ")
                    .or_else(|| line.strip_prefix("actor "))
                {
                    let name = rest.split(" as ").next().unwrap_or(rest).trim().to_string();
                    add_part(name, &mut diagram.participants);
                    continue;
                }
                for (op, dashed) in [("-->>", true), ("->>", false), ("-->", true), ("->", false)] {
                    if let Some(pos) = line.find(op) {
                        let from = line[..pos].trim().to_string();
                        let rhs = line[pos + op.len()..].trim();
                        let (to, label) = rhs
                            .split_once(':')
                            .map(|(t, m)| (t.trim().to_string(), m.trim().to_string()))
                            .unwrap_or_else(|| (rhs.to_string(), String::new()));
                        add_part(from.clone(), &mut diagram.participants);
                        add_part(to.clone(), &mut diagram.participants);
                        diagram.messages.push(SeqMessage {
                            from,
                            to,
                            label,
                            dashed,
                        });
                        break;
                    }
                }
            }
        }
        MermaidKind::Flowchart | MermaidKind::State => {
            let mut order = Vec::new();
            let mut map = HashMap::new();
            for line in lines.iter().skip(1) {
                if *line == "end" || line.starts_with("classDef ") || line.starts_with("style ") {
                    continue;
                }
                if let Some(sg) = line.strip_prefix("subgraph ") {
                    diagram.subgraphs.push(sg.trim().to_string());
                    continue;
                }
                if kind == MermaidKind::State {
                    if let Some(pos) = line.find("-->") {
                        let left = line[..pos].trim();
                        let rhs = line[pos + 3..].trim();
                        let (right, label) = rhs
                            .split_once(':')
                            .map(|(r, l)| (r.trim(), Some(l.trim().to_string())))
                            .unwrap_or((rhs, None));
                        let from = upsert_node(&mut order, &mut map, left);
                        let to = upsert_node(&mut order, &mut map, right);
                        if !from.is_empty() && !to.is_empty() {
                            diagram.edges.push(FlowEdge {
                                from,
                                to,
                                label: label.filter(|s| !s.is_empty()),
                                dashed: false,
                            });
                        }
                        continue;
                    }
                }
                if let Some((left, right, label, dashed)) = parse_flow_edge_line(line) {
                    let from = upsert_node(&mut order, &mut map, &left);
                    let to = upsert_node(&mut order, &mut map, &right);
                    if !from.is_empty() && !to.is_empty() {
                        diagram.edges.push(FlowEdge {
                            from,
                            to,
                            label,
                            dashed,
                        });
                    }
                } else {
                    let _ = upsert_node(&mut order, &mut map, line);
                }
            }
            for id in order {
                if let Some(node) = map.remove(&id) {
                    diagram.nodes.push(node);
                }
            }
        }
        MermaidKind::Raw => {}
    }

    if matches!(diagram.kind, MermaidKind::Flowchart | MermaidKind::State)
        && !diagram.nodes.is_empty()
    {
        diagram.flow_layers = compute_flow_layers(&diagram.nodes, &diagram.edges);
    }

    diagram
}

fn xml_escape(raw: &str) -> String {
    raw.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Generates a clean standalone SVG representation of the parsed Mermaid diagram for local export.
pub fn render_mermaid_svg(diagram: &MermaidDiagram, dark: bool) -> String {
    let bg = if dark { "#161922" } else { "#ffffff" };
    let box_fill = if dark { "#212634" } else { "#f4f6fb" };
    let border = if dark { "#3b4256" } else { "#cbd5e1" };
    let text = if dark { "#e5e9f0" } else { "#1e293b" };
    let accent = if dark { "#60a5fa" } else { "#2563eb" };

    match diagram.kind {
        MermaidKind::Sequence if !diagram.participants.is_empty() => {
            let col_w = 170usize;
            let width = (diagram.participants.len() * col_w).max(320);
            let height = 100 + diagram.messages.len() * 44;
            let mut svg = format!(
                "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width}\" height=\"{height}\" viewBox=\"0 0 {width} {height}\">\n<rect width=\"100%\" height=\"100%\" fill=\"{bg}\"/>\n"
            );
            let mut col_x = HashMap::new();
            for (idx, p) in diagram.participants.iter().enumerate() {
                let cx = idx * col_w + col_w / 2;
                col_x.insert(p.as_str(), cx);
                let x = cx.saturating_sub(60);
                svg.push_str(&format!(
                    "<rect x=\"{x}\" y=\"16\" width=\"120\" height=\"32\" rx=\"6\" fill=\"{box_fill}\" stroke=\"{border}\"/>\n\
                     <text x=\"{cx}\" y=\"36\" fill=\"{text}\" font-family=\"sans-serif\" font-size=\"12\" text-anchor=\"middle\">{}</text>\n\
                     <line x1=\"{cx}\" y1=\"48\" x2=\"{cx}\" y2=\"{}\" stroke=\"{border}\" stroke-dasharray=\"4 4\"/>\n",
                    xml_escape(p),
                    height.saturating_sub(16)
                ));
            }
            for (idx, m) in diagram.messages.iter().enumerate() {
                let y = 78 + idx * 44;
                let x1 = col_x.get(m.from.as_str()).copied().unwrap_or(60);
                let x2 = col_x.get(m.to.as_str()).copied().unwrap_or(180);
                let mid = (x1 + x2) / 2;
                let dash = if m.dashed {
                    " stroke-dasharray=\"5 3\""
                } else {
                    ""
                };
                svg.push_str(&format!(
                    "<line x1=\"{x1}\" y1=\"{y}\" x2=\"{x2}\" y2=\"{y}\" stroke=\"{accent}\" stroke-width=\"1.5\"{dash}/>\n\
                     <text x=\"{mid}\" y=\"{}\" fill=\"{text}\" font-family=\"sans-serif\" font-size=\"11\" text-anchor=\"middle\">{}</text>\n",
                    y.saturating_sub(6),
                    xml_escape(&m.label)
                ));
            }
            svg.push_str("</svg>\n");
            svg
        }
        MermaidKind::Flowchart | MermaidKind::State if !diagram.nodes.is_empty() => {
            let layers = &diagram.flow_layers;
            let max_cols = layers.iter().map(Vec::len).max().unwrap_or(1);
            let width = (max_cols * 200).max(320);
            let height = (layers.len() * 96 + 40).max(140);
            let mut svg = format!(
                "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width}\" height=\"{height}\" viewBox=\"0 0 {width} {height}\">\n<rect width=\"100%\" height=\"100%\" fill=\"{bg}\"/>\n"
            );
            let mut coords: HashMap<String, (usize, usize)> = HashMap::new();
            for (r, layer) in layers.iter().enumerate() {
                let step = width / (layer.len() + 1);
                for (c, node) in layer.iter().enumerate() {
                    coords.insert(node.id.clone(), (step * (c + 1), 44 + r * 92));
                }
            }
            for edge in &diagram.edges {
                if let (Some(&(x1, y1)), Some(&(x2, y2))) =
                    (coords.get(&edge.from), coords.get(&edge.to))
                {
                    let dash = if edge.dashed {
                        " stroke-dasharray=\"5 3\""
                    } else {
                        ""
                    };
                    svg.push_str(&format!(
                        "<line x1=\"{x1}\" y1=\"{}\" x2=\"{x2}\" y2=\"{}\" stroke=\"{accent}\" stroke-width=\"1.5\"{dash}/>\n",
                        y1 + 18,
                        y2.saturating_sub(18)
                    ));
                }
            }
            for node in &diagram.nodes {
                if let Some(&(cx, cy)) = coords.get(&node.id) {
                    let x = cx.saturating_sub(76);
                    let y = cy.saturating_sub(18);
                    let rx = if matches!(node.shape, FlowShape::Rounded | FlowShape::Circle) {
                        16
                    } else {
                        6
                    };
                    svg.push_str(&format!(
                        "<rect x=\"{x}\" y=\"{y}\" width=\"152\" height=\"36\" rx=\"{rx}\" fill=\"{box_fill}\" stroke=\"{border}\"/>\n\
                         <text x=\"{cx}\" y=\"{}\" fill=\"{text}\" font-family=\"sans-serif\" font-size=\"12\" text-anchor=\"middle\">{}</text>\n",
                        cy + 4,
                        xml_escape(&node.label)
                    ));
                }
            }
            svg.push_str("</svg>\n");
            svg
        }
        _ => {
            let line_count = diagram.raw_source.lines().count().max(1);
            let height = 40 + line_count * 18;
            let mut svg = format!(
                "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"640\" height=\"{height}\" viewBox=\"0 0 640 {height}\">\n<rect width=\"100%\" height=\"100%\" fill=\"{bg}\"/>\n"
            );
            for (idx, line) in diagram.raw_source.lines().enumerate() {
                svg.push_str(&format!(
                    "<text x=\"16\" y=\"{}\" fill=\"{text}\" font-family=\"monospace\" font-size=\"12\">{}</text>\n",
                    28 + idx * 18,
                    xml_escape(line)
                ));
            }
            svg.push_str("</svg>\n");
            svg
        }
    }
}

fn compute_flow_layers(nodes: &[FlowNode], edges: &[FlowEdge]) -> Vec<Vec<FlowNode>> {
    let mut depth: BTreeMap<String, usize> = BTreeMap::new();
    for node in nodes {
        depth.insert(node.id.clone(), 0);
    }
    for _ in 0..nodes.len().min(16) {
        let mut changed = false;
        for edge in edges {
            let d_from = depth.get(&edge.from).copied().unwrap_or(0);
            let next = (d_from + 1).min(nodes.len());
            if let Some(cur) = depth.get_mut(&edge.to) {
                if next > *cur {
                    *cur = next;
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
    let max_d = depth.values().copied().max().unwrap_or(0);
    let mut layers = vec![Vec::new(); max_d + 1];
    for node in nodes {
        let d = depth.get(&node.id).copied().unwrap_or(0).min(max_d);
        layers[d].push(node.clone());
    }
    layers.retain(|l| !l.is_empty());
    layers
}

const MAX_MERMAID_PARSE_CACHE: usize = 64;

pub fn parse_mermaid_cached(source: &str) -> std::sync::Arc<MermaidDiagram> {
    use std::hash::{Hash, Hasher};
    use std::sync::{Arc, Mutex, OnceLock};

    type MermaidCache = Mutex<HashMap<u64, (String, Arc<MermaidDiagram>)>>;
    static CACHE: OnceLock<MermaidCache> = OnceLock::new();
    let mut h = std::collections::hash_map::DefaultHasher::new();
    source.hash(&mut h);
    let key = h.finish();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = cache.lock() {
        if let Some((cached_src, cached_diag)) = guard.get(&key) {
            if cached_src == source {
                return Arc::clone(cached_diag);
            }
        }
    }
    let parsed = Arc::new(parse_mermaid(source));
    if let Ok(mut guard) = cache.lock() {
        if guard.len() >= MAX_MERMAID_PARSE_CACHE {
            guard.clear();
        }
        guard.insert(key, (source.to_string(), Arc::clone(&parsed)));
    }
    parsed
}

pub fn render_mermaid_card<T: 'static>(
    id: &str,
    source: &str,
    c: &ThemeColors,
    font_size: f32,
    is_dark: bool,
    on_action: impl Fn(&UiAction, &mut T, &mut Window, &mut Context<T>) + 'static + Clone,
    cx: &mut Context<T>,
) -> AnyElement {
    let diagram = parse_mermaid_cached(source);
    let copy_act = UiAction {
        id: format!("mermaid_copy:{id}"),
        label: "Copy".into(),
        prompt: None,
        url: None,
        copy_text: Some(source.to_string()),
        payload: None,
    };
    let export_diagram = std::sync::Arc::clone(&diagram);
    let export_id = id.to_string();

    let on_copy = on_action.clone();
    let on_export = on_action;

    let body =
        match diagram.kind {
            MermaidKind::Sequence if !diagram.participants.is_empty() => div()
                .v_flex()
                .gap(px(8.))
                .child(div().h_flex().flex_wrap().gap(px(6.)).children(
                    diagram.participants.iter().map(|p| {
                        div()
                            .px(px(10.))
                            .py(px(4.))
                            .rounded(px(6.))
                            .bg(rgba(c.card_user_bg))
                            .border_1()
                            .border_color(rgba(c.card_border))
                            .text_size(px((font_size - 1.).max(11.)))
                            .font_semibold()
                            .text_color(rgb(c.text_primary))
                            .child(p.clone())
                    }),
                ))
                .child(div().v_flex().gap(px(4.)).children(
                    diagram.messages.iter().enumerate().map(|(i, m)| {
                        let arrow = if m.dashed { "⇢" } else { "→" };
                        div()
                            .h_flex()
                            .items_center()
                            .gap(px(6.))
                            .px(px(8.))
                            .py(px(4.))
                            .rounded(px(6.))
                            .bg(rgb(c.root_bg))
                            .text_size(px((font_size - 1.).max(11.)))
                            .child(
                                div()
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(format!("{}.", i + 1)),
                            )
                            .child(
                                div()
                                    .font_semibold()
                                    .text_color(rgb(c.text_primary))
                                    .child(m.from.clone()),
                            )
                            .child(div().text_color(rgb(c.link)).child(arrow))
                            .child(
                                div()
                                    .font_semibold()
                                    .text_color(rgb(c.text_primary))
                                    .child(m.to.clone()),
                            )
                            .when(!m.label.is_empty(), |row| {
                                row.child(
                                    div()
                                        .text_color(rgba(c.foreground_subtle))
                                        .child(format!(": {}", m.label)),
                                )
                            })
                    }),
                ))
                .into_any_element(),
            MermaidKind::Flowchart | MermaidKind::State if !diagram.nodes.is_empty() => {
                let layers = &diagram.flow_layers;
                let horizontal = diagram.direction == "LR" || diagram.direction == "RL";
                let layer_list = if horizontal {
                    div().h_flex().flex_wrap().items_start().gap(px(10.))
                } else {
                    div().v_flex().gap(px(8.))
                };
                div()
                    .v_flex()
                    .gap(px(8.))
                    .when(!diagram.subgraphs.is_empty(), |el| {
                        el.child(div().h_flex().flex_wrap().gap(px(4.)).children(
                            diagram.subgraphs.iter().map(|s| {
                                div()
                                    .px(px(6.))
                                    .py(px(2.))
                                    .rounded(px(4.))
                                    .bg(rgba(c.card_user_bg))
                                    .text_size(px(11.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(format!("Group: {s}"))
                            }),
                        ))
                    })
                    .child(layer_list.children(layers.iter().map(|layer| {
                        div()
                            .h_flex()
                            .flex_wrap()
                            .gap(px(8.))
                            .children(layer.iter().map(|node| {
                                let radius = match node.shape {
                                    FlowShape::Circle => px(999.),
                                    FlowShape::Rounded => px(12.),
                                    FlowShape::Diamond => px(2.),
                                    FlowShape::Rect => px(6.),
                                };
                                div()
                                    .px(px(10.))
                                    .py(px(6.))
                                    .rounded(radius)
                                    .bg(rgba(c.card_user_bg))
                                    .border_1()
                                    .border_color(rgba(c.card_border))
                                    .text_size(px((font_size - 1.).max(11.)))
                                    .text_color(rgb(c.text_primary))
                                    .child(if matches!(node.shape, FlowShape::Diamond) {
                                        format!("◆ {}", node.label)
                                    } else {
                                        node.label.clone()
                                    })
                            }))
                    })))
                    .when(!diagram.edges.is_empty(), |el| {
                        el.child(div().h_flex().flex_wrap().gap(px(6.)).children(
                            diagram.edges.iter().map(|e| {
                                let arrow = if e.dashed { "⇢" } else { "→" };
                                let label = e
                                    .label
                                    .as_deref()
                                    .map(|l| format!(" ({l})"))
                                    .unwrap_or_default();
                                div()
                                    .px(px(6.))
                                    .py(px(2.))
                                    .rounded(px(4.))
                                    .bg(rgb(c.root_bg))
                                    .text_size(px(11.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(format!("{} {arrow} {}{label}", e.from, e.to))
                            }),
                        ))
                    })
                    .into_any_element()
            }
            _ => div()
                .p(px(8.))
                .rounded(px(6.))
                .bg(rgb(c.root_bg))
                .font_family("monospace")
                .text_size(px((font_size - 2.).max(11.)))
                .text_color(rgba(c.foreground_subtle))
                .child(source.to_string())
                .into_any_element(),
        };

    div()
        .w_full()
        .p(px(12.))
        .rounded(px(10.))
        .bg(rgb(c.card_bg))
        .border_1()
        .border_color(rgba(c.card_border))
        .v_flex()
        .gap(px(10.))
        .child(
            div()
                .h_flex()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            Icon::new(Glyph::GitBranch)
                                .size(px(13.))
                                .text_color(rgb(c.link)),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .font_semibold()
                                .text_color(rgb(c.text_primary))
                                .child(diagram.kind.badge_label()),
                        ),
                )
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap(px(4.))
                        .child(
                            Button::new(format!("mermaid-copy-{id}"))
                                .ghost()
                                .small()
                                .child("Copy")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    on_copy(&copy_act, this, window, cx);
                                })),
                        )
                        .child(
                            Button::new(format!("mermaid-export-{id}"))
                                .ghost()
                                .small()
                                .child("Export SVG")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    let svg_source = render_mermaid_svg(&export_diagram, is_dark);
                                    let export_act = UiAction {
                                        id: format!("mermaid_export_svg:{export_id}"),
                                        label: "Export SVG".into(),
                                        prompt: None,
                                        url: None,
                                        copy_text: None,
                                        payload: Some(serde_json::json!({
                                            "action": "mermaid_export_svg",
                                            "id": export_id,
                                            "svg": svg_source,
                                        })),
                                    };
                                    on_export(&export_act, this, window, cx);
                                })),
                        ),
                ),
        )
        .child(body)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{parse_mermaid, render_mermaid_svg, MermaidKind};

    #[test]
    fn parses_flowchart_sequence_and_state_diagrams_and_renders_svg() {
        let flow = parse_mermaid("flowchart LR\n  A[Client] -->|HTTP| B(API)\n  B --> C{Auth}");
        assert_eq!(flow.kind, MermaidKind::Flowchart);
        assert_eq!(flow.direction, "LR");
        assert_eq!(flow.nodes.len(), 3);
        assert_eq!(flow.edges.len(), 2);
        assert_eq!(flow.edges[0].label.as_deref(), Some("HTTP"));
        let svg = render_mermaid_svg(&flow, true);
        assert!(svg.contains("<svg") && svg.contains("Client") && svg.contains("Auth"));

        let seq = parse_mermaid("sequenceDiagram\n  User->>App: Prompt\n  App-->>User: Reply");
        assert_eq!(seq.kind, MermaidKind::Sequence);
        assert_eq!(seq.participants, vec!["User", "App"]);
        assert_eq!(seq.messages.len(), 2);
        assert!(seq.messages[1].dashed);
        let seq_svg = render_mermaid_svg(&seq, false);
        assert!(seq_svg.contains("Prompt") && seq_svg.contains("User"));

        let st = parse_mermaid("stateDiagram-v2\n  [*] --> Idle\n  Idle --> Running : start");
        assert_eq!(st.kind, MermaidKind::State);
        assert_eq!(st.edges.len(), 2);
        assert_eq!(st.edges[1].label.as_deref(), Some("start"));
    }

    #[test]
    fn parse_mermaid_cached_reuses_arc_on_identical_source() {
        let src = "flowchart TD\n  Start --> Check\n  Check --> Done";
        let a = super::parse_mermaid_cached(src);
        let b = super::parse_mermaid_cached(src);
        assert!(std::sync::Arc::ptr_eq(&a, &b));
        assert_eq!(a.flow_layers.len(), 3);
    }
}
