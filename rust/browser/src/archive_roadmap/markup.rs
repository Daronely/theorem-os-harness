use super::{Edge, EdgeKind, Model, Node, NodeKind, Run, layout::Layout};
use crate::archive_markup::{escape_html, icon, text};
use std::collections::{HashMap, HashSet};
use std::fmt::Write;

impl NodeKind {
    fn label(self, english: bool) -> &'static str {
        match self {
            Self::Problem => text(english, "起点", "Starting point"),
            Self::Plan => text(english, "研究计划", "Research plan"),
            Self::Task => text(english, "引理 / 任务", "Lemma / task"),
            Self::Check => text(english, "整题验证", "Whole-problem check"),
            Self::Review => text(english, "审阅", "Review"),
            Self::Acceptance => text(english, "最终验收", "Final acceptance"),
            Self::End => text(english, "运行终点", "Run outcome"),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Problem => "problem",
            Self::Plan => "plan",
            Self::Task => "task",
            Self::Check => "check",
            Self::Review => "review",
            Self::Acceptance => "acceptance",
            Self::End => "end",
        }
    }

    fn icon(self) -> String {
        icon(match self {
            Self::Problem => "book-open",
            Self::Plan => "git-branch",
            Self::Task => "file-code-2",
            Self::Check => "file-check-2",
            Self::Review => "message-circle",
            Self::Acceptance => "shield-check",
            Self::End => "clock",
        })
    }
}

fn tone(status: &str) -> &'static str {
    match status {
        "integrated" | "completed" | "verified" | "accepted" | "passed" | "kernel_verified"
        | "evaluated_passed" => "passed",
        "blocked" | "failed" | "changes_requested" | "limit_reached" | "evaluated_failed"
        | "runtime_error" => "attention",
        _ => "neutral",
    }
}

fn status_label(status: &str, english: bool) -> &'static str {
    match status {
        "integrated" => text(english, "已集成", "Integrated"),
        "blocked" => text(english, "受阻", "Blocked"),
        "pending" => text(english, "待完成", "Pending"),
        _ => match tone(status) {
            "passed" => text(english, "已通过", "Passed"),
            "attention" => text(english, "未通过", "Not passed"),
            _ => text(english, "研究中", "In progress"),
        },
    }
}

fn edge_tone(edge: &Edge, nodes: &HashMap<&str, &Node>) -> &'static str {
    let Some(target) = nodes.get(edge.to.as_str()) else {
        return "neutral";
    };
    let source = nodes.get(edge.from.as_str());
    if tone(&target.status) == "attention" {
        return "attention";
    }
    if target.kind == NodeKind::Acceptance
        || (tone(&target.status) == "passed"
            && source.is_none_or(|node| {
                matches!(node.kind, NodeKind::Problem | NodeKind::Plan)
                    || tone(&node.status) == "passed"
            }))
    {
        return "passed";
    }
    "neutral"
}

fn relate<'a>(selected: &'a str, edges: &'a [Edge]) -> HashSet<&'a str> {
    if selected.is_empty() || selected == "problem" {
        return HashSet::new();
    }
    let mut related = HashSet::from([selected]);
    for forward in [false, true] {
        let mut next = vec![selected];
        while let Some(id) = next.pop() {
            for edge in edges {
                let (a, b) = if forward {
                    (&edge.from, &edge.to)
                } else {
                    (&edge.to, &edge.from)
                };
                if a == id && related.insert(b.as_str()) {
                    next.push(b);
                }
            }
        }
    }
    related
}

fn note(
    node: &Node,
    run: &Run,
    english: bool,
    dependencies: Option<&Vec<&str>>,
    failed_checks: &HashSet<&str>,
    returned_deliveries: &HashSet<&str>,
) -> String {
    let checks = node.check_ids.len();
    let deliveries = node.delivery_ids.len();
    let failed = node
        .check_ids
        .iter()
        .filter(|id| failed_checks.contains(id.as_str()))
        .count();
    let returned = node
        .delivery_ids
        .iter()
        .filter(|id| returned_deliveries.contains(id.as_str()))
        .count();
    let t = |zh, en| text(english, zh, en);
    let mut note = String::new();
    if let Some(needs) = dependencies {
        let label = t("依赖 ", "after ");
        let needs = escape_html(&needs.join(" · "));
        let _ = write!(
            note,
            r#"<span class="process-map-node-deps">{label}{needs}</span>"#
        );
    }
    if failed != 0 {
        let _ = write!(
            note,
            "<b>{failed} {}</b>",
            t("次检查未通过", "failed checks")
        );
        return note;
    }
    if returned != 0 {
        let _ = write!(
            note,
            "<b>{returned} {}</b>",
            t("次退回修改", "changes requested")
        );
        return note;
    }
    match node.kind {
        NodeKind::Task => {
            let _ = write!(
                note,
                "{checks} {} · {deliveries} {}",
                t("检查", "checks"),
                t("交付", "deliveries")
            );
        }
        NodeKind::Problem => note.push_str(t("固定原题与目标声明", "Fixed statement and targets")),
        NodeKind::Plan => {
            let tasks = run.tasks.len();
            let revisions = run
                .events
                .iter()
                .filter(|event| event.kind == "plan-edit")
                .count();
            let _ = write!(
                note,
                "{tasks} {} · {revisions} {}",
                t("项任务", "tasks"),
                t("次调整", "revisions")
            );
        }
        NodeKind::Check => {
            let _ = write!(note, "{checks} {}", t("次原题检查", "original checks"));
        }
        NodeKind::Review => {
            let _ = write!(note, "{deliveries} {}", t("条审阅记录", "saved reviews"));
        }
        NodeKind::Acceptance => note.push_str(t(
            "完整证明与验收回执",
            "Final proof and acceptance receipt",
        )),
        NodeKind::End => note.push_str(t("查看本轮结果", "Inspect this run’s outcome")),
    }
    note
}

fn controls(english: bool, mode: &str, transitive_count: usize) -> String {
    let t = |zh, en| text(english, zh, en);
    let all_edges = if transitive_count == 0 {
        String::new()
    } else {
        let title = if english {
            format!(
                "{transitive_count} transitive skip-layer edges hidden by default for clarity; click to show all"
            )
        } else {
            format!("默认隐藏 {transitive_count} 条跨层传递边以减少连线杂乱；点击可展开全部依赖")
        };
        format!(
            r#"<button type="button" data-map-all-edges aria-pressed="false" title="{title}">{}</button>"#,
            t("全部边", "All edges"),
        )
    };
    format!(
        r#"<div class="process-map-legend"><span><b class="map-line"></b>{direct}</span><span><b class="map-line attention"></b>{detour}</span><span><b class="map-line flow"></b>{flow}</span><span><b class="map-dot passed"></b>{passed}</span><span><b class="map-dot attention"></b>{failed}</span><span class="process-map-tip">{tip}</span></div>
    <div class="process-map-bar">
      <div class="process-map-modes" role="group" aria-label="{layout}"><button data-map-mode="graph" aria-pressed="{graph_pressed}">{graph_icon}{graph_label}</button><button data-map-mode="list" aria-pressed="{list_pressed}">{list_icon}{list_label}</button></div>
      <div class="process-map-controls" role="group" aria-label="{zoom}">
        <button type="button" data-map-focus aria-pressed="false" title="{focus_title}">{focus_icon}{focus_label}</button>
        {all_edges}
        <span></span>
        <button type="button" data-map-zoom="out" aria-label="{zoom_out}">−</button>
        <output class="process-map-scale">100%</output>
        <button type="button" data-map-zoom="in" aria-label="{zoom_in}">+</button>
        <span></span>
        <button type="button" data-map-zoom="actual">100%</button>
        <button type="button" data-map-overview title="{overview_title}">{overview_label}</button>
        <button type="button" data-map-zoom="fit">{fit}</button>
        <span></span>
        <button type="button" class="process-map-expand" data-map-expand aria-expanded="false">{expand_icon}<span>{expand_label}</span></button>
      </div>
    </div>"#,
        direct = t("直接依赖主干", "Direct lemma path"),
        detour = t("受阻 / 绕行分支", "Explored / blocked detour"),
        flow = t("研究流程", "Research flow"),
        passed = t("已集成 / 通过", "Integrated / passed"),
        failed = t("受阻 / 未通过", "Blocked / failed"),
        tip = t(
            "Ctrl+滚轮 / 双击缩放 · 悬停显示完整因果链",
            "Ctrl+scroll / double-click to zoom · hover for full dependencies"
        ),
        layout = t("路线图排布", "Roadmap layout"),
        graph_pressed = mode == "graph",
        list_pressed = mode == "list",
        graph_icon = icon("git-branch"),
        graph_label = t("图示", "Graph"),
        list_icon = icon("list-start"),
        list_label = t("列表", "List"),
        zoom = t("路线图缩放", "Roadmap zoom"),
        focus_title = t(
            "突出已集成主干与受阻分支，柔化未完成辅助节点",
            "Highlight the integrated proof spine and blocked detours"
        ),
        focus_icon = icon("sparkles"),
        focus_label = t("聚焦主干", "Key path"),
        zoom_out = t("缩小路线图", "Zoom out"),
        zoom_in = t("放大路线图", "Zoom in"),
        overview_title = t("在画布内缩放到完整全览", "Zoom out to view the whole graph"),
        overview_label = t("全景", "Overview"),
        fit = t("全图", "Fit"),
        expand_icon = icon("maximize-2"),
        expand_label = t("全屏放大", "Expand"),
    )
}

pub(super) fn render(
    model: &Model,
    run: &Run,
    layout: &Layout,
    selected: &str,
    english: bool,
    inspector_id: Option<&str>,
    mode: &str,
) -> String {
    let mode = if mode == "list" { "list" } else { "graph" };
    let related = relate(selected, &model.edges);
    let ordinals: HashMap<_, _> = model
        .nodes
        .iter()
        .enumerate()
        .map(|(i, node)| (node.id.as_str(), format!("{:02}", i + 1)))
        .collect();
    let nodes: HashMap<_, _> = model
        .nodes
        .iter()
        .map(|node| (node.id.as_str(), node))
        .collect();
    let tasks: HashMap<_, _> = run
        .tasks
        .iter()
        .map(|task| (task.id.as_str(), task))
        .collect();
    let mut dependencies: HashMap<_, Vec<_>> = HashMap::new();
    for edge in &model.edges {
        if edge.kind == EdgeKind::Dependency {
            let ordinal = ordinals.get(edge.from.as_str()).unwrap_or(&edge.from);
            dependencies
                .entry(edge.to.as_str())
                .or_default()
                .push(ordinal.as_str());
        }
    }
    let failed_checks: HashSet<_> = run
        .checks
        .iter()
        .filter(|check| check.status == "failed")
        .map(|check| check.id.as_str())
        .collect();
    let returned_deliveries: HashSet<_> = run
        .deliveries
        .iter()
        .filter(|delivery| delivery.status == "changes_requested")
        .map(|delivery| delivery.id.as_str())
        .collect();

    let mut out = format!(
        r#"<section class="process-roadmap" aria-label="{roadmap}" data-map-mode="{mode}" data-map-expanded="false" data-map-focus="all" data-map-edges="direct">
    {controls}
    <div class="process-map-shell"><div class="process-map-viewport" tabindex="0" role="region" aria-label="{viewport}" data-map-key="{key}" data-map-width="{width}" data-map-height="{height}" data-map-selected="{selected}">
      <div class="process-map-space"><div class="process-map-canvas" data-has-selection="{has_selection}">
        <svg class="process-map-edges" width="{width}" height="{height}" aria-hidden="true"><defs><marker id="map-arrow" viewBox="0 0 8 8" refX="7" refY="4" markerWidth="6" markerHeight="6" orient="auto"><path d="M1 1 L7 4 L1 7" fill="none" stroke="currentColor" stroke-width="1.35" stroke-linecap="round" stroke-linejoin="round"/></marker></defs>"#,
        roadmap = text(english, "解题路线图", "Proof roadmap"),
        controls = controls(english, mode, layout.transitive_count),
        viewport = text(
            english,
            "可缩放、拖动的解题路线图",
            "Zoomable, pannable proof roadmap"
        ),
        key = escape_html(&run.run_id),
        width = layout.width,
        height = layout.height,
        selected = escape_html(selected),
        has_selection = !related.is_empty(),
    );
    for path in &layout.paths {
        let edge = path.edge;
        let muted = if related.is_empty()
            || (related.contains(edge.from.as_str()) && related.contains(edge.to.as_str()))
        {
            ""
        } else {
            "is-muted"
        };
        let _ = write!(
            out,
            r#"<path data-map-edge data-from="{from}" data-to="{to}" data-kind="{kind}" data-edge-layer="{layer}" data-edge-tone="{tone}" class="{muted}" d="{d}" transform="translate({shift_x} {shift_y})" marker-end="url(#map-arrow)"/>"#,
            from = escape_html(&edge.from),
            to = escape_html(&edge.to),
            kind = if edge.kind == EdgeKind::Dependency {
                "dependency"
            } else {
                "flow"
            },
            layer = path.layer,
            tone = edge_tone(edge, &nodes),
            d = path.d,
            shift_x = path.shift_x,
            shift_y = path.shift_y,
        );
    }
    out.push_str("</svg>");
    let aria_controls = inspector_id
        .filter(|id| !id.is_empty())
        .map_or_else(String::new, |id| {
            format!(r#" aria-controls="{}""#, escape_html(id))
        });
    for node in &model.nodes {
        let id = node.id.as_str();
        let point = &layout.positions[id];
        let theorem = node
            .task_id
            .as_deref()
            .and_then(|id| tasks.get(id))
            .and_then(|task| task.theorem.as_deref());
        let code_hint = if let Some(theorem) = theorem.filter(|theorem| !theorem.is_empty()) {
            theorem
                .rsplit('.')
                .find(|part| !part.is_empty())
                .unwrap_or(theorem)
        } else if node.kind == NodeKind::Acceptance {
            text(
                english,
                "0 sorry · Lean 内核核验",
                "0 sorry · kernel verified",
            )
        } else {
            ""
        };
        let code_hint = if code_hint.is_empty() {
            String::new()
        } else {
            format!(
                r#"<code class="process-map-node-code">{}</code>"#,
                escape_html(code_hint)
            )
        };
        let muted = if related.is_empty() || related.contains(id) {
            ""
        } else {
            "is-muted"
        };
        let status = if node.status.is_empty() {
            String::new()
        } else {
            format!("<em>{}</em>", status_label(&node.status, english))
        };
        let _ = write!(
            out,
            r#"<button type="button" class="process-map-node {muted}" data-process-node="{id}" data-node-kind="{kind}" data-tone="{tone}" data-map-x="{x}" data-map-y="{y}" title="{title}" aria-pressed="{pressed}"{aria_controls}><span class="process-map-node-kind">{icon}<i class="process-map-node-ordinal">{ordinal}</i>{kind_label}{status}</span><strong>{title}</strong>{code_hint}<span class="process-map-node-note">{note}</span></button>"#,
            id = escape_html(id),
            kind = node.kind.name(),
            tone = tone(&node.status),
            x = point.x,
            y = point.y,
            title = escape_html(&node.title),
            pressed = id == selected,
            icon = node.kind.icon(),
            ordinal = ordinals[id],
            kind_label = node.kind.label(english),
            note = note(
                node,
                run,
                english,
                dependencies.get(id),
                &failed_checks,
                &returned_deliveries
            ),
        );
    }
    out.push_str("</div></div></div></div></section>");
    out
}
