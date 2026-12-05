use super::{ControlValue, FigureStage};
use crate::markup_text::text;
use std::fmt::Write;

pub(super) fn render(input: &str, english: bool) -> Option<FigureStage> {
    let mu: f64 = input.parse().ok()?;
    if !(0.0..=1.0).contains(&mu) {
        return None;
    }
    let one = 1.0 - mu;
    let excess = 2.0 * mu;
    let mass = 1.0 + excess;
    let mass_x = 24.0 + 272.0 * mu;
    let on_section = mu == 0.0;
    let point_color = if on_section { "#4b5c2f" } else { "#a36545" };
    let title = if english {
        format!(
            "Mass-one weight {one:.2}, mass-three weight {mu:.2}; cut mass {mass:.2}, excess {excess:.2}"
        )
    } else {
        format!(
            "质量一组权重 {one:.2}，质量三组权重 {mu:.2}；割质量 {mass:.2}，超出下界 {excess:.2}"
        )
    };
    let mut board = format!(
        r##"<title>{title}</title>
    <text x="24" y="19" class="proof-figure-svg-label">{}</text>
    <g data-convex-group="one">
      <text x="24" y="47" class="proof-figure-node-label">L(sⱼ) = 1</text>
      <text x="296" y="47" text-anchor="end" class="proof-figure-svg-label">1 − μ = {one:.2}</text>
      <rect x="24" y="58" width="272" height="15" rx="2" fill="#eeeee5"></rect>
      <rect x="24" y="58" width="{}" height="15" rx="2" fill="#4b5c2f" data-convex-weight="one"></rect>
    </g>
    <g data-convex-group="three">
      <text x="24" y="102" class="proof-figure-node-label">L(sⱼ) = 3</text>
      <text x="296" y="102" text-anchor="end" class="proof-figure-svg-label">μ = {mu:.2}</text>
      <rect x="24" y="113" width="272" height="15" rx="2" fill="#eeeee5"></rect>
      <rect x="24" y="113" width="{}" height="15" rx="2" fill="#a36545" data-convex-weight="three"></rect>
    </g>
    <text x="24" y="160" class="proof-figure-svg-label">{}</text>
    <line x1="24" y1="217" x2="296" y2="217" stroke="#c8cbbc" stroke-width="2"></line>
    <line x1="24" y1="175" x2="24" y2="230" stroke="#4b5c2f" stroke-width="1.5" stroke-dasharray="4 4" data-convex-lower-bound></line>
    <line x1="24" y1="198" x2="{mass_x}" y2="198" stroke="#a36545" stroke-width="3" stroke-linecap="round" data-convex-excess-segment></line>"##,
        text(
            english,
            "按生成元的割质量分组",
            "Weights grouped by generator mass"
        ),
        272.0 * one,
        272.0 * mu,
        text(english, "割质量轴", "Cut-mass axis")
    );
    for tick in 1..=3 {
        let x = 24 + 136 * (tick - 1);
        let _ = write!(
            board,
            r##"<line x1="{x}" y1="212" x2="{x}" y2="223" stroke="#c8cbbc" stroke-width="1.5"></line><text x="{x}" y="245" text-anchor="middle" class="proof-figure-svg-label">{tick}</text>"##
        );
    }
    let anchor = if mu < 0.2 {
        "start"
    } else if mu > 0.8 {
        "end"
    } else {
        "middle"
    };
    let _ = write!(
        board,
        r##"<circle cx="{mass_x}" cy="217" r="6" fill="{point_color}" stroke="#fffefa" stroke-width="2" data-convex-mass-point></circle>
    <text x="{mass_x}" y="185" text-anchor="{anchor}" class="proof-figure-node-label">L(y) = {mass:.2}</text>
    <text x="24" y="275" class="proof-figure-svg-label">{}</text>
    <text x="296" y="275" text-anchor="end" class="proof-figure-svg-label">2μ = {excess:.2}</text>"##,
        text(english, "下界 1", "Lower bound 1")
    );
    let (conclusion, bridge) = if on_section {
        let conclusion = text(
            english,
            "μ=0，质量三组的权重和为零。各项权重均非负，所以这一组的每个权重都是零；剩余正权项全是质量一的生成元。",
            "At μ=0 the mass-three weights sum to zero. Each weight is nonnegative, so every weight in that group is zero. Every remaining positive-weight term has mass one.",
        );
        let explanation = text(
            english,
            "前一步已把质量一生成元识别为原图完美匹配的展开 f(1ₙ)。它们的凸组合组成 Q；线性性使 f 与凸组合交换，因此得到 f(P)。",
            "The preceding step identifies mass-one generators with f(1ₙ), the expansions of old perfect matchings. Their convex combinations form Q. Linearity commutes f with these combinations, giving f(P).",
        );
        (
            conclusion,
            format!(
                r#"<p class="proof-figure-equation" data-convex-bridge>Q = R ∩ {{L = 1}}<br>= conv{{f(1ₙ)}} = f(P)</p><p>{explanation}</p>"#
            ),
        )
    } else {
        let conclusion = text(
            english,
            "当前代入结果大于一。要满足截面条件 L(y)=1，必须有 2μ=0，因此 μ=0。",
            "The current value exceeds one. The section condition L(y)=1 requires 2μ=0, hence μ=0.",
        );
        let explanation = text(
            english,
            "将 μ 归零，查看剩余生成元怎样组成 f(P)。",
            "Set μ to zero to see how the remaining generators form f(P).",
        );
        (
            conclusion,
            format!("<p data-convex-bridge>{explanation}</p>"),
        )
    };
    let readout = format!(
        r#"<p class="proof-figure-formula">y = Σⱼ wⱼsⱼ, wⱼ ≥ 0, Σⱼwⱼ = 1<br>μ = Σ<sub>L(sⱼ)=3</sub> wⱼ ∈ [0, 1]</p>
    <dl class="proof-figure-values"><div><dt>{}</dt><dd data-convex-one-weight>1 − μ = {one:.2}</dd></div><div><dt>{}</dt><dd data-convex-three-weight>μ = {mu:.2}</dd></div></dl>
    <p class="proof-figure-equation" data-convex-equation>L(y) = (1 − μ) + 3μ<br>= {one:.2} + 3 × {mu:.2}<br>= {mass:.2}</p>
    <p>{}<br><span class="proof-figure-formula" data-convex-excess>L(y) − 1 = 2μ = {excess:.2} ≥ 0</span></p>
    <p data-convex-conclusion>{conclusion}</p>{bridge}"#,
        text(english, "质量一组的总权重", "Total mass-one weight"),
        text(english, "质量三组的总权重", "Total mass-three weight"),
        text(english, "超出下界的质量", "Excess above the lower bound")
    );
    let label = format!("{mu:.2}");
    let aria_label = text(english, "质量三组总权重", "Total mass-three weight");
    Some(FigureStage {
        board,
        readout,
        state: Some(if on_section { "true" } else { "false" }),
        controls: vec![ControlValue {
            value: mu,
            aria_text: Some(format!("{aria_label} {label}")),
            label,
        }],
    })
}
