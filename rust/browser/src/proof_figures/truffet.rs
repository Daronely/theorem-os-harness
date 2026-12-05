use super::FigureStage;
use crate::markup_text::{escape_html, text};
use std::fmt::Write;

mod readout;

// Fix w₂=0. The two original rows give w₀ ≥ max(0, 1+w₁).
fn plot(w0: f64, w1: f64) -> (f64, f64) {
    (180.0 + 64.0 * w1, 214.0 - 64.0 * w0)
}

fn marker(board: &mut String, name: &str, w0: i32, w1: i32, color: &str, description: &str) {
    let (x, y) = plot(w0.into(), w1.into());
    let _ = write!(
        board,
        r##"<circle cx="{x}" cy="{y}" r="6" fill="{color}" stroke="#fffefa" stroke-width="2" data-truffet-point="{name}" data-w0="{w0}" data-w1="{w1}" data-cost="{w0}"><title>{}</title></circle>"##,
        escape_html(description)
    );
}

pub(super) fn render(stage: &str, english: bool) -> Option<FigureStage> {
    let (title, state, remaining, source, reference) = match stage {
        "initial" => (
            text(english, "原可行域", "Original feasible region"),
            "initial",
            "{0, 1}",
            "write-the-concrete-system",
            text(
                english,
                "对照原约束的推导 ↑",
                "Read the original constraints ↑",
            ),
        ),
        "first" => (
            text(english, "第一次：固定 w₁", "First: fix w₁"),
            "middle",
            "{0}",
            "force-the-first-elimination",
            text(english, "对照第一次代换 ↑", "Read the first substitution ↑"),
        ),
        "second" => (
            text(english, "第二次：固定 w₀", "Second: fix w₀"),
            "finalState",
            "∅",
            "force-the-second-elimination",
            text(
                english,
                "对照第二次代换 ↑",
                "Read the second substitution ↑",
            ),
        ),
        "compare" => (
            text(english, "比较两个可行点", "Compare feasible points"),
            "finalState",
            "∅",
            "exhibit-the-better-point",
            text(
                english,
                "对照更优点的核验 ↑",
                "Read the better-point check ↑",
            ),
        ),
        _ => return None,
    };
    let after_first = stage != "initial";
    let after_second = state == "finalState";
    let compare = stage == "compare";
    let output = (1, 0);
    let better = (0, -1);
    let mut description = text(
        english,
        "固定 w₂=0；横轴 w₁，纵轴 w₀。绿色区域为 w₀≥max(0,1+w₁)。",
        "Fix w₂=0. Horizontal axis: w₁; vertical axis: w₀. The green region is w₀≥max(0,1+w₁). ",
    )
    .to_owned();
    if after_first {
        description.push_str(text(
            english,
            "第一次代换固定 w₁=0，沿此线只剩 w₀≥1。",
            "The first substitution fixes w₁=0, leaving w₀≥1 on that line. ",
        ));
    }
    if after_second {
        description.push_str(text(
            english,
            "输出点为 (w₀,w₁)=(1,0)，成本为 1。",
            "The output has (w₀,w₁)=(1,0) and cost 1. ",
        ));
    }
    if compare {
        description.push_str(text(
            english,
            "另一原可行点 (0,−1) 的成本为 0。",
            "Another originally feasible point (0,−1) has cost 0.",
        ));
    }
    let mut board = format!(
        r#"<title>{}</title><desc>{}</desc>
    <text x="20" y="20" class="proof-figure-svg-label">w₂ = 0 · {}</text><g stroke="var(--line)" stroke-width=".8">"#,
        escape_html(title),
        escape_html(&description),
        text(english, "原可行域", "original feasible region")
    );
    for w1 in -2..=1 {
        let (x, _) = plot(0.0, f64::from(w1));
        let _ = write!(board, r#"<line x1="{x}" x2="{x}" y1="54" y2="246"/>"#);
    }
    for w0 in 0..=2 {
        let (_, y) = plot(f64::from(w0), 0.0);
        let _ = write!(board, r#"<line x1="52" x2="276" y1="{y}" y2="{y}"/>"#);
    }
    // Clip the piecewise-linear boundary to the displayed plot rectangle.
    let boundary = [plot(0.0, -2.0), plot(0.0, -1.0), plot(2.5, 1.5)];
    let boundary = boundary
        .iter()
        .map(|(x, y)| format!("{x},{y}"))
        .collect::<Vec<_>>()
        .join(" ");
    let _ = write!(
        board,
        r##"</g>
    <polygon points="{boundary} 52,54" fill="#dce5cd" fill-opacity=".7" data-truffet-region><title>w₀ ≥ max(0, 1+w₁)</title></polygon>
    <polyline points="{boundary}" fill="none" stroke="var(--green)" stroke-width="2" data-truffet-boundary/>
    <g stroke="var(--muted)" stroke-width="1"><path d="M44 214H288M180 246V37"/><path d="M284 211L288 214 284 217M177 41L180 37 183 41" fill="none"/></g>"##
    );
    for w1 in -2..=1 {
        let (x, _) = plot(0.0, f64::from(w1));
        let _ = write!(
            board,
            r#"<text x="{x}" y="233" text-anchor="middle" class="proof-figure-svg-label">{w1}</text>"#
        );
    }
    for w0 in 0..=2 {
        let (_, y) = plot(f64::from(w0), 0.0);
        let _ = write!(
            board,
            r#"<text x="170" y="{}" text-anchor="end" class="proof-figure-svg-label">{w0}</text>"#,
            y + 4.0
        );
    }
    board.push_str(r#"<text x="296" y="218" class="proof-figure-node-label">w₁</text><text x="184" y="38" class="proof-figure-node-label">w₀</text>
    <text x="69" y="79" fill="var(--green)" font-size="12">w₀≥0</text><text x="69" y="95" fill="var(--green)" font-size="12">w₀≥1+w₁</text>"#);
    if after_first {
        let (x, y) = plot(1.0, 0.0);
        let _ = write!(
            board,
            r##"<line x1="{x}" x2="{x}" y1="54" y2="246" stroke="#a36545" stroke-width="1.5" stroke-dasharray="4 4" data-truffet-first-line/>
      <line x1="{x}" x2="{x}" y1="54" y2="{y}" stroke="#a36545" stroke-width="3" data-truffet-first-feasible/>
      <text x="191" y="110" fill="#a36545" font-size="12">w₁=0</text><text x="191" y="126" fill="#a36545" font-size="11">w₀≥1</text>"##
        );
    }
    if after_second {
        marker(
            &mut board,
            "output",
            output.0,
            output.1,
            "#a36545",
            text(
                english,
                "输出 (1,0,0)，原目标为 1",
                "Output (1,0,0), original objective 1",
            ),
        );
        let _ = write!(
            board,
            r##"<text x="194" y="154" fill="#a36545" font-size="12">{}</text>"##,
            text(english, "输出 · 成本 1", "output · cost 1")
        );
    }
    if compare {
        marker(
            &mut board,
            "better",
            better.0,
            better.1,
            "var(--green)",
            text(
                english,
                "另一原可行点 (0,−1,0)，原目标为 0",
                "Another originally feasible point (0,−1,0), original objective 0",
            ),
        );
        let _ = write!(
            board,
            r#"<text x="107" y="193" text-anchor="end" fill="var(--green)" font-size="12">{}</text><text x="107" y="208" text-anchor="end" fill="var(--green)" font-size="11">{}</text>"#,
            text(english, "更优点", "better"),
            text(english, "成本 0", "cost 0")
        );
    }
    let _ = write!(
        board,
        r##"<rect x="20" y="262" width="10" height="10" rx="2" fill="#dce5cd" stroke="var(--green)"/><text x="36" y="271" class="proof-figure-svg-label">{}</text>"##,
        text(english, "原可行域", "feasible")
    );
    if after_first {
        let _ = write!(
            board,
            r##"<line x1="151" x2="169" y1="267" y2="267" stroke="#a36545" stroke-width="3"/><text x="176" y="271" class="proof-figure-svg-label">{}</text>"##,
            text(english, "保存的 w₁=0", "saved w₁=0")
        );
    }
    let mut readout = readout::explanation(stage, english, output.0, better.0);
    let objective = if after_second { "1+w₂=1" } else { "w₀" };
    let _ = write!(
        readout,
        r#"<dl class="proof-figure-values">
    <div><dt>{}</dt><dd data-truffet-remaining>{remaining}</dd></div>
    <div><dt>{}</dt><dd data-truffet-objective>c(w)={objective}</dd></div>"#,
        text(english, "剩余变量", "Remaining variables"),
        text(english, "当前目标", "Current objective")
    );
    if compare {
        let _ = write!(
            readout,
            r#"<div><dt>{}</dt><dd data-truffet-cost-gap>{}</dd></div>"#,
            text(english, "原目标成本差", "Original cost gap"),
            output.0 - better.0
        );
    }
    let _ = write!(
        readout,
        r#"</dl><button type="button" class="proof-figure-reference" data-global-scroll="proof-derivation-{source}">{reference}</button>"#
    );
    Some(FigureStage {
        board,
        readout,
        state: Some(state),
        controls: Vec::new(),
    })
}
