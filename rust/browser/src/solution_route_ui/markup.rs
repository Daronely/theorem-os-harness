use super::{
    Memory,
    model::{Layout, Model, Node, Section},
};
use crate::archive_markup::{escape_html as html, text};
use std::{collections::HashSet, fmt::Write};

const EDGES: [&str; 6] = [
    "dependency",
    "sequence",
    "integration",
    "decision",
    "evidence",
    "reference",
];
const ORIGINS: [&str; 6] = [
    "target",
    "lemma",
    "definition",
    "computation",
    "given",
    "library",
];

fn edge_label(kind: &str, en: bool) -> &str {
    let (zh, english) = match kind {
        "dependency" => ("依赖", "Dependency"),
        "reference" => ("源码引用", "Source reference"),
        "sequence" => ("记录顺序", "Recorded order"),
        "decision" => ("决策", "Decision"),
        "integration" => ("接入结果", "Contributes to result"),
        _ => ("依据记录", "Recorded evidence"),
    };
    text(en, zh, english)
}

fn kind_label(kind: &str, en: bool) -> &str {
    let (zh, english) = match kind {
        "problem" => ("原题", "Problem"),
        "plan" => ("研究计划", "Plan"),
        "task" => ("数学任务", "Mathematical task"),
        "finding" => ("研究推导", "Research"),
        "attempt" => ("证明尝试", "Proof attempt"),
        "check" => ("检查", "Check"),
        "decision" => ("人类决策", "Human decision"),
        "proof" => ("完整证明", "Complete proof"),
        "review" => ("审阅", "Review"),
        "acceptance" => ("独立验收", "Independent acceptance"),
        "outcome" => ("运行结果", "Run outcome"),
        "declaration" => ("证明声明", "Declaration"),
        "derivation" => ("推导步骤", "Derivation step"),
        "group" => ("源码分组", "Source group"),
        _ => return kind,
    };
    text(en, zh, english)
}

fn origin_label(origin: &str, en: bool) -> &str {
    let (zh, english) = match origin {
        "target" => ("主定理", "Main theorem"),
        "lemma" => ("本证明的引理", "Lemma of this proof"),
        "definition" => ("本证明的定义", "Definition of this proof"),
        "computation" => ("由计算判定", "Decided by computation"),
        "given" => ("题目给定", "Given by the problem"),
        "library" => ("库里的结论", "Library result"),
        _ => return origin,
    };
    text(en, zh, english)
}

fn status_label(status: &str, en: bool) -> &str {
    let (zh, english) = match status {
        "passed" => ("已通过", "Passed"),
        "failed" => ("未通过", "Failed"),
        "running" => ("进行中", "In progress"),
        "pending" => ("待完成", "Pending"),
        "conditional" => ("有条件通过", "Conditional"),
        "human" => ("人类决策", "Human decision"),
        _ => ("已记录", "Recorded"),
    };
    text(en, zh, english)
}

fn node_label(node: &Node, en: bool) -> &str {
    node.origin.as_deref().map_or_else(
        || kind_label(&node.kind, en),
        |origin| origin_label(origin, en),
    )
}

fn content(out: &mut String, section: &Section) {
    if section.code {
        let _ = write!(
            out,
            r#"<pre tabindex="0"><code>{}</code></pre>"#,
            html(&section.text)
        );
    } else {
        let _ = write!(
            out,
            r#"<div data-solution-prose="block">{}</div>"#,
            html(&section.text)
        );
    }
}

fn section(out: &mut String, value: &Section, index: usize) {
    let _ = write!(
        out,
        r#"<section class="solution-route-section"><h5 tabindex="-1" data-solution-section-heading="{index}"><span class="solution-route-section-number">{:02}</span>{}</h5>"#,
        index + 1,
        html(&value.title)
    );
    content(out, value);
    if let Some(reason) = value.reason.as_deref().filter(|r| !r.is_empty()) {
        let _ = write!(
            out,
            r#"<div class="solution-route-reason" data-solution-prose="block">{}</div>"#,
            html(reason)
        );
    }
    out.push_str("</section>");
}

fn relations(out: &mut String, model: &Model, node: &Node, incoming: bool) {
    let en = model.english();
    let items: Vec<_> = model
        .related(&node.id, incoming)
        .filter(|(edge, other)| edge.kind != "evidence" || other.parent_id.is_none())
        .collect();
    let mut write_group = |title: &str, kind: fn(&str) -> bool| {
        let mut opened = false;
        for (edge, other) in items.iter().filter(|(edge, _)| kind(&edge.kind)) {
            if !opened {
                let _ = write!(
                    out,
                    r#"<section class="solution-route-relations"><h5>{title}</h5>"#
                );
                opened = true;
            }
            let _ = write!(
                out,
                r#"<button type="button" data-solution-select="{}"><span>{}</span><strong data-solution-prose>{}</strong>"#,
                html(&other.id),
                edge_label(&edge.kind, en),
                html(&other.title)
            );
            if let Some(summary) = other
                .summary
                .as_deref()
                .filter(|summary| !summary.is_empty() && *summary != other.title)
            {
                let _ = write!(
                    out,
                    r#"<span class="solution-route-relation-preview" data-solution-prose>{}</span>"#,
                    html(summary)
                );
            }
            let _ = write!(out, " {}</button>", if incoming { "↑" } else { "→" });
        }
        if opened {
            out.push_str("</section>");
        }
    };
    if model.basis == "explanation" {
        let title = if incoming {
            text(en, "用到的结论", "Results used here")
        } else {
            text(en, "本步结论用于", "Where this result is used")
        };
        write_group(title, |kind| matches!(kind, "dependency" | "reference"));
        write_group(text(en, "阅读顺序", "Reading order"), |kind| {
            kind == "sequence"
        });
    } else {
        let title = if incoming {
            text(en, "这一步从哪里来", "What this step uses")
        } else {
            text(en, "接下来到哪里", "What follows")
        };
        write_group(title, |_| true);
    }
}

fn details_attr(state: &Memory, kind: &str, id: &str) -> String {
    let key = format!("{kind}:{id}");
    let open = if state.details.get(&key) == Some(&true) {
        " open"
    } else {
        ""
    };
    format!(r#"data-solution-details="{}"{open}"#, html(&key))
}

fn inspector(out: &mut String, model: &Model, state: &Memory, compact: bool) {
    let Some(node) = model.node(&state.selected).or_else(|| model.nodes.first()) else {
        return;
    };
    let en = model.english();
    let word = |zh, english| text(en, zh, english);
    let sections: Vec<_> = node
        .sections
        .iter()
        .filter(|section| !section.text.trim().is_empty())
        .collect();
    let supporting =
        |section: &Section| section.detail || (model.basis == "explanation" && section.code);
    out.push_str(r#"<header class="solution-route-detail-heading">"#);
    if compact && !state.reading {
        let _ = write!(
            out,
            r#"<button type="button" class="solution-route-detail-close" data-solution-detail-close aria-label="{}">×</button>"#,
            word("收起步骤详情", "Close step details")
        );
    }
    let _ = write!(
        out,
        r#"<p>{}<span data-status="{}">{}</span></p><h4 tabindex="-1" data-solution-heading="{}" data-solution-prose>{}</h4>"#,
        html(node_label(node, en)),
        html(&node.status),
        status_label(&node.status, en),
        html(&node.id),
        html(&node.title)
    );
    if !state.reading {
        let _ = write!(
            out,
            r#"<button type="button" class="solution-route-read" data-solution-view="read">{} ↗</button>"#,
            word("展开阅读", "Read in full")
        );
    }
    out.push_str("</header>");
    if let Some(summary) = node.summary.as_deref().filter(|summary| {
        !summary.is_empty()
            && !sections
                .iter()
                .any(|section| !section.code && section.text.trim() == summary.trim())
    }) {
        let _ = write!(
            out,
            r#"<div class="solution-route-summary" data-solution-prose="block">{}</div>"#,
            html(summary)
        );
    }
    if let Some(at) = node.at.as_deref().filter(|at| !at.is_empty()) {
        let _ = write!(out, "<time>{}</time>", html(at));
    }
    if state.reading
        && sections
            .iter()
            .filter(|section| !supporting(section))
            .count()
            > 2
    {
        let _ = write!(
            out,
            r#"<nav class="solution-route-contents" aria-label="{}">"#,
            word("这一步的内容", "Contents of this step")
        );
        for (index, section) in sections
            .iter()
            .enumerate()
            .filter(|(_, section)| !supporting(section))
        {
            let _ = write!(
                out,
                r#"<button type="button" data-solution-section="{index}"><span>{:02}</span>{}</button>"#,
                index + 1,
                html(&section.title)
            );
        }
        out.push_str("</nav>");
    }
    relations(out, model, node, true);
    for (index, value) in sections
        .iter()
        .enumerate()
        .filter(|(_, section)| !supporting(section))
    {
        section(out, value, index);
    }
    if sections.iter().any(|section| supporting(section)) {
        let _ = write!(
            out,
            r#"<details class="solution-route-evidence" {}><summary>{}</summary>"#,
            details_attr(state, "evidence", &node.id),
            word("证明依据与补充", "Proof evidence and details")
        );
        for (index, value) in sections
            .iter()
            .enumerate()
            .filter(|(_, section)| supporting(section))
        {
            section(out, value, index);
        }
        out.push_str("</details>");
    }
    if let Some(source) = &node.source {
        let _ = write!(
            out,
            r#"<details class="solution-route-source" {}><summary>{}"#,
            details_attr(state, "source", &node.id),
            html(&source.name)
        );
        if let Some(line) = source.line.filter(|&line| line != 0) {
            let _ = write!(out, ":{line}");
            if let Some(end) = source.end_line.filter(|&end| end != 0 && end != line) {
                let _ = write!(out, "–{end}");
            }
        }
        out.push_str("</summary>");
        if let Some(digest) = source.sha256.as_deref().filter(|s| !s.is_empty()) {
            let _ = write!(out, "<p>SHA-256 <code>{}</code></p>", html(digest));
        }
        if let Some(commit) = source.commit.as_deref().filter(|s| !s.is_empty()) {
            let _ = write!(out, "<p>commit <code>{}</code></p>", html(commit));
        }
        out.push_str("</details>");
    }
    let children: Vec<_> = model
        .nodes
        .iter()
        .filter(|other| other.parent_id.as_deref() == Some(node.id.as_str()))
        .collect();
    if !children.is_empty() {
        let open = state.all || state.opened.contains(&node.id);
        let title = if open {
            word("收起这些步骤", "Collapse these steps")
        } else {
            word("在图中展开这些步骤", "Expand these steps in the graph")
        };
        let _ = write!(
            out,
            r#"<section class="solution-route-records"><h5>{} <span>{}</span></h5><button type="button" class="solution-route-children" data-solution-children="{}" aria-expanded="{open}">{title}</button><ol>"#,
            word("这一步的完整记录", "Every record for this step"),
            children.len(),
            html(&node.id)
        );
        for child in children {
            let _ = write!(
                out,
                r#"<li><button type="button" data-solution-select="{}" data-status="{}"><span>{} · {}</span><strong data-solution-prose>{}</strong>"#,
                html(&child.id),
                html(&child.status),
                html(kind_label(&child.kind, en)),
                status_label(&child.status, en),
                html(&child.title)
            );
            if let Some(summary) = child.summary.as_deref().filter(|s| !s.is_empty()) {
                let _ = write!(
                    out,
                    r#"<span class="solution-route-record-preview" data-solution-prose>{}</span>"#,
                    html(summary)
                );
            }
            out.push_str("</button></li>");
        }
        out.push_str("</ol></section>");
    }
    relations(out, model, node, false);
    if let Some(action) = &node.action {
        let _ = write!(
            out,
            r#"<button type="button" class="solution-route-open" data-solution-open="{}">{} ↗</button>"#,
            html(&node.id),
            html(&action.label)
        );
    }
}

fn toolbar(out: &mut String, model: &Model, state: &Memory, compact: bool, expanded: bool) {
    let en = model.english();
    let w = |zh, english| text(en, zh, english);
    out.push_str(r#"<div class="solution-route-tools">"#);
    if compact {
        let label = if state.more {
            w("收起选项", "Fewer options")
        } else {
            w("更多选项", "More options")
        };
        let _ = write!(
            out,
            r#"<button type="button" class="solution-route-more" data-solution-more aria-pressed="{more}" aria-expanded="{more}">{label}</button>"#,
            more = state.more
        );
    }
    let _ = write!(
        out,
        r#"<label class="solution-route-search"><span class="sr-only">{}</span><input type="search" data-solution-search placeholder="{}" value="{}"></label>"#,
        w("查找路线中的步骤", "Find a route step"),
        w("查找目标、引理或推导", "Find a goal, lemma or derivation"),
        html(&state.query)
    );
    if model
        .nodes
        .iter()
        .any(|node| node.parent_id.as_deref().is_some_and(|id| !id.is_empty()))
    {
        let open = state.all || !state.opened.is_empty();
        let label = if open {
            w("收起步骤", "Collapse steps")
        } else {
            w("展开全部步骤", "Expand every step")
        };
        let _ = write!(
            out,
            r#"<button type="button" data-solution-all aria-pressed="{open}">{label}</button>"#
        );
    }
    let library = model
        .nodes
        .iter()
        .filter(|node| node.origin.as_deref() == Some("library"))
        .count();
    if library > 0 {
        let _ = write!(
            out,
            r#"<button type="button" data-solution-library aria-pressed="{}">{} {library}</button>"#,
            state.library,
            w("库里的结论", "Library results")
        );
    }
    let _ = write!(
        out,
        r#"<div class="solution-route-view-controls" role="group" aria-label="{}"><button type="button" data-solution-view="map" aria-pressed="{}">{}</button><button type="button" data-solution-view="read" aria-pressed="{}">{}</button></div>"#,
        w("阅读方式", "Reading view"),
        !state.reading,
        w("步骤图", "Step graph"),
        state.reading,
        w("阅读推导", "Read reasoning")
    );
    if state.reading {
        let _ = write!(
            out,
            r#"<label class="solution-route-step-picker"><span>{}</span><select data-solution-reader-select aria-label="{}">"#,
            w("当前步骤", "Current step"),
            w("跳转到路线中的步骤", "Jump to a route step")
        );
        let mut selected = 0;
        for (index, node) in model.nodes.iter().enumerate() {
            let mark = if node.id == state.selected {
                selected = index + 1;
                " selected"
            } else {
                ""
            };
            let _ = write!(
                out,
                r#"<option value="{}"{mark}>{:02} · {}</option>"#,
                html(&node.id),
                index + 1,
                html(&node.title)
            );
        }
        let _ = write!(
            out,
            "</select><span>{selected} / {}</span></label>",
            model.nodes.len()
        );
    }
    let _ = write!(
        out,
        r#"<div class="solution-route-zoom-controls" role="group" aria-label="{}"><button type="button" data-solution-zoom="out" aria-label="{}">−</button><button type="button" data-solution-zoom="reset" aria-label="{}"><output>{}%</output></button><button type="button" data-solution-zoom="in" aria-label="{}">＋</button><button type="button" data-solution-zoom="fit">{}</button>"#,
        w("路线图缩放", "Route zoom"),
        w("缩小", "Zoom out"),
        w("恢复原始大小", "Reset zoom"),
        (state.zoom * 100.0).round(),
        w("放大", "Zoom in"),
        w("查看全图", "Fit route")
    );
    if compact && !state.reading {
        let label = if state.detail {
            w("只看路线图", "Map only")
        } else {
            w("打开步骤详情", "Step details")
        };
        let _ = write!(
            out,
            r#"<button type="button" data-solution-detail-toggle aria-pressed="{}">{label}</button>"#,
            state.detail
        );
    }
    let label = if expanded {
        w("收起画布", "Close canvas")
    } else {
        w("展开画布", "Expand canvas")
    };
    let _ = write!(
        out,
        r#"<button type="button" class="solution-route-expand-btn" data-solution-expand aria-expanded="{expanded}">{label}</button></div></div>"#
    );
}

pub(super) fn render(
    model: &Model,
    state: &Memory,
    compact: bool,
    expanded: bool,
    visible: &[&Node],
    layout: &Layout,
) -> String {
    let en = model.english();
    let w = |zh, english| text(en, zh, english);
    let mut out = String::new();
    let subtitle = match model.basis.as_str() {
        "source" => w(
            "证明声明与源码引用",
            "Proof declarations and source references",
        ),
        "explanation" => w(
            "推导步骤与所用结论",
            "Derivation steps and the results they use",
        ),
        _ => w(
            "任务依赖、推导、尝试与验收",
            "Tasks, reasoning, attempts and acceptance",
        ),
    };
    let count = if state.reading {
        format!("{} {}", model.nodes.len(), w("步骤", "steps"))
    } else {
        format!(
            "{} / {} {}",
            visible.len(),
            model.nodes.len(),
            w("节点", "nodes")
        )
    };
    let _ = write!(
        out,
        r#"<header class="solution-route-heading"><div><h3 data-solution-prose="inline">{}</h3><p>{subtitle}</p></div><span data-solution-count>{count}</span></header>"#,
        html(&model.title)
    );
    if !model.overview.is_empty() {
        out.push_str(r#"<div class="solution-route-overview">"#);
        for section in model
            .overview
            .iter()
            .filter(|section| !section.text.trim().is_empty())
        {
            let _ = write!(out, "<section><h4>{}</h4>", html(&section.title));
            content(&mut out, section);
            out.push_str("</section>");
        }
        out.push_str("</div>");
    }
    if !model.stages.is_empty() {
        let _ = write!(
            out,
            r#"<nav class="solution-route-stages" aria-label="{}">"#,
            w("证明主线", "Proof outline")
        );
        for (index, stage) in model.stages.iter().enumerate() {
            let current = if stage.node_ids.contains(&state.selected) {
                r#" aria-current="step""#
            } else {
                ""
            };
            let _ = write!(
                out,
                r#"<button type="button" data-solution-select="{}"{current}><span>{:02}</span><strong data-solution-prose>{}</strong><span data-solution-prose>{}</span></button>"#,
                html(stage.node_ids.first().map_or("", String::as_str)),
                index + 1,
                html(&stage.title),
                html(&stage.summary)
            );
        }
        out.push_str("</nav>");
    }
    toolbar(&mut out, model, state, compact, expanded);
    let marker: String = model
        .id
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect();
    let _ = write!(
        out,
        r#"<div class="solution-route-workspace"><div class="solution-route-viewport" tabindex="0" aria-label="{}"><div class="solution-route-scaled"><div class="solution-route-canvas"><svg class="solution-route-lines" width="{}" height="{}" aria-hidden="true"><defs><marker id="solution-arrow-{marker}" markerWidth="7" markerHeight="7" refX="6" refY="3.5" orient="auto"><path d="M1,1 L6.5,3.5 L1,6" fill="none" stroke="currentColor" stroke-width="1.35" stroke-linecap="round" stroke-linejoin="round"/></marker></defs>"#,
        w(
            "交互路线图，可拖动平移并选择步骤",
            "Interactive route: drag to pan and select a step"
        ),
        layout.width,
        layout.height
    );
    let mut lines = HashSet::new();
    let mut adjacent = HashSet::from([state.selected.as_str()]);
    for edge in &model.edges {
        let connected = edge.from == state.selected || edge.to == state.selected;
        if connected {
            adjacent.extend([edge.from.as_str(), edge.to.as_str()]);
        }
        let (Some(a), Some(b)) = (
            layout.boxes.get(edge.from.as_str()),
            layout.boxes.get(edge.to.as_str()),
        ) else {
            continue;
        };
        lines.insert(edge.kind.as_str());
        let tone = if edge.kind == "decision" {
            "human"
        } else {
            match model.node(&edge.to) {
                Some(node) if node.status == "failed" => "failed",
                Some(node) if node.status == "passed" || node.kind == "acceptance" => "passed",
                _ => "neutral",
            }
        };
        let (ax, ay, aw, ah) = (a.x as f64, a.y as f64, a.width as f64, a.height as f64);
        let (bx, by, bw, bh) = (b.x as f64, b.y as f64, b.width as f64, b.height as f64);
        let d = if (ax - bx).abs() < 30.0 {
            let (x1, y1, x2, y2) = (ax + aw / 2.0, ay + ah, bx + bw / 2.0, by);
            format!(
                "M{x1} {y1} C{x1} {},{x2} {},{x2} {y2}",
                y1 + 22.0,
                y2 - 22.0
            )
        } else {
            let (x1, y1, x2, y2) = (ax + aw, ay + ah / 2.0, bx, by + bh / 2.0);
            let bend = (0.52 * (x2 - x1).abs()).max(28.0);
            format!(
                "M{x1} {y1} C{} {y1},{} {y2},{x2} {y2}",
                x1 + bend,
                x2 - bend
            )
        };
        let _ = write!(
            out,
            r#"<path d="{d}" data-solution-edge="{}" data-edge-tone="{tone}" data-from="{}" data-to="{}" data-connected="{connected}" marker-end="url(#solution-arrow-{marker})"/>"#,
            html(&edge.kind),
            html(&edge.from),
            html(&edge.to)
        );
    }
    out.push_str("</svg>");
    for (index, node) in visible.iter().enumerate() {
        let id = html(&node.id);
        let origin = node.origin.as_deref().map_or_else(String::new, |origin| {
            format!(r#" data-origin="{}""#, html(origin))
        });
        let _ = write!(
            out,
            r#"<button type="button" class="solution-route-node" data-solution-node="{id}" data-roadmap-node="{id}" data-node-kind="{}" data-status="{}"{origin} data-connected="{}" aria-pressed="{}"><span class="solution-route-node-meta"><span>{:02} · {}</span><span class="solution-route-node-status">{}</span></span><strong data-solution-prose>{}</strong>"#,
            html(&node.kind),
            html(&node.status),
            adjacent.contains(node.id.as_str()),
            node.id == state.selected,
            index + 1,
            html(node_label(node, en)),
            status_label(&node.status, en),
            html(&node.title)
        );
        if let Some(summary) = node.summary.as_deref().filter(|s| !s.is_empty()) {
            let _ = write!(
                out,
                r#"<span class="solution-route-node-summary" data-solution-prose>{}</span>"#,
                html(summary)
            );
        }
        out.push_str("</button>");
    }
    out.push_str("</div></div>");
    if visible.is_empty() {
        let _ = write!(
            out,
            r#"<p class="solution-route-empty">{}</p>"#,
            w(
                "没有匹配的步骤。换一个关键词，或清空搜索。",
                "No matching steps. Try another term or clear the search."
            )
        );
    }
    let _ = write!(
        out,
        r#"</div><aside class="solution-route-detail" data-solution-inspector aria-label="{}" aria-live="polite">"#,
        w("路线步骤详情", "Route step details")
    );
    inspector(&mut out, model, state, compact);
    out.push_str(r#"</aside></div><footer class="solution-route-footer"><span class="solution-route-legend">"#);
    for kind in EDGES.into_iter().filter(|kind| lines.contains(kind)) {
        let _ = write!(
            out,
            r#"<span><i data-edge="{kind}"></i>{}</span>"#,
            edge_label(kind, en)
        );
    }
    out.push_str("</span>");
    let mut legend = false;
    for origin in ORIGINS.into_iter().filter(|origin| {
        visible
            .iter()
            .any(|node| node.origin.as_deref() == Some(origin))
    }) {
        if !legend {
            out.push_str(r#"<span class="solution-route-legend">"#);
            legend = true;
        }
        let _ = write!(
            out,
            r#"<span><i data-origin="{origin}"></i>{}</span>"#,
            origin_label(origin, en)
        );
    }
    if legend {
        out.push_str("</span>");
    }
    if model.partial {
        let _ = write!(
            out,
            "<span>{}</span>",
            w("当前记录尚未全部读取", "Some records have not been loaded")
        );
    }
    let _ = write!(
        out,
        r#"<div><button type="button" data-solution-step="previous">← {}</button><button type="button" data-solution-step="next">{} →</button></div></footer>"#,
        w("上一步", "Previous"),
        w("下一步", "Next")
    );
    out
}
