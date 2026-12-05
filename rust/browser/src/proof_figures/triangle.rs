use super::FigureStage;
use crate::markup_text::text;
use std::fmt::Write;

pub(super) fn render(choice: &str, english: bool) -> Option<FigureStage> {
    const TIPS: [(i32, i32); 3] = [(150, 50), (55, 155), (245, 155)];
    const OUTSIDE: [(i32, i32); 3] = [(150, 12), (15, 177), (285, 177)];
    const SUBSCRIPTS: [&str; 3] = ["₀", "₁", "₂"];
    let chosen = match choice {
        "0" => Some(0),
        "1" => Some(1),
        "2" => Some(2),
        "all" => None,
        _ => return None,
    };
    let (k, t) = if chosen.is_some() { (1, 1) } else { (3, 0) };
    let description = if english {
        format!("{k} crossing edges and {t} internal edges cover each tip once")
    } else {
        format!("跨割边 {k} 条，内部边 {t} 条，三个顶点各覆盖一次")
    };
    let mut board = format!(
        r#"<svg class="proof-figure-svg" viewBox="0 0 300 210" role="img" aria-label="{}">
    <title>{description}</title><polygon points="150,25 25,175 275,175" class="proof-triangle-cut"></polygon>"#,
        text(
            english,
            "三角形三个顶点的局部匹配",
            "A local matching covering the three triangle tips"
        )
    );
    let mut line = |(x1, y1), (x2, y2), selected, kind| {
        let _ = write!(
            board,
            r#"<line x1="{x1}" y1="{y1}" x2="{x2}" y2="{y2}" class="proof-figure-edge" data-selected="{selected}" data-edge-kind="{kind}"></line>"#
        );
    };
    for (i, (left, right)) in [(1, 2), (0, 2), (0, 1)].into_iter().enumerate() {
        line(TIPS[left], TIPS[right], chosen == Some(i), "new");
    }
    for i in 0..TIPS.len() {
        line(
            TIPS[i],
            OUTSIDE[i],
            chosen.is_none() || chosen == Some(i),
            "old",
        );
    }
    for (i, (x, y)) in TIPS.into_iter().enumerate() {
        let _ = write!(
            board,
            r#"<circle cx="{x}" cy="{y}" r="11" class="proof-figure-tip"></circle><text x="{x}" y="{}" text-anchor="middle" class="proof-figure-node-label">{i}</text>"#,
            y + 4
        );
    }
    let label = text(english, "新边", "new");
    let _ = write!(
        board,
        r#"<g class="proof-figure-svg-label"><text x="164" y="22">e₀</text><text x="12" y="200">e₁</text><text x="269" y="200">e₂</text><text x="150" y="177" text-anchor="middle">{label} 0</text><text x="226" y="96" text-anchor="middle">{label} 1</text><text x="74" y="96" text-anchor="middle">{label} 2</text></g></svg>"#
    );
    let rationale = if let Some(i) = chosen {
        let sub = SUBSCRIPTS[i];
        if english {
            format!("Old edge e{sub} covers tip {i}; new edge {i} covers the other two tips.")
        } else {
            format!("旧边 e{sub} 覆盖顶点 {i}，新边 {i} 覆盖另外两个顶点。")
        }
    } else {
        text(english, "三条跨割旧边分别覆盖三个顶点，内部不再选边。", "Three crossing old edges cover the three tips separately; no internal edge is selected.").to_owned()
    };
    let mass = if english {
        format!("The cut mass is L(1ₘ)=k={k}.")
    } else {
        format!("割质量 L(1ₘ)=k={k}。")
    };
    let readout = format!(
        r#"<p>{rationale}</p><dl class="proof-figure-values"><div><dt>{}</dt><dd>{k}</dd></div><div><dt>{}</dt><dd>{t}</dd></div></dl><p class="proof-figure-equation" data-triangle-equation>{k} + 2 × {t} = 3</p><p>{mass}</p>"#,
        text(english, "跨割旧边 k", "Crossing old edges k"),
        text(english, "内部边 t", "Internal edges t")
    );
    Some(FigureStage::new(board, readout))
}
