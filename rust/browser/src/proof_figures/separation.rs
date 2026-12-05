use super::FigureStage;
use crate::markup_text::text;
use std::fmt::Write;

pub(super) fn render(kind: &str, english: bool) -> Option<FigureStage> {
    let shared = match kind {
        "shared" => true,
        "distinct" => false,
        _ => return None,
    };
    let radius = 3_f64.sqrt() / 4.0;
    let (segments, limit, upper, lower): (&[f64], _, _, _) = if shared {
        (&[radius, radius], 1.2, 2.0 * radius, 1.0)
    } else {
        (
            &[radius, 1.0, radius],
            2.25,
            1.0 + 2.0 * radius,
            63_f64.sqrt() / 4.0,
        )
    };
    let x = |value: f64| 24.0 + (value * 266.0) / limit;
    let mut board = if shared {
        format!(
            "<title>{}</title><text x=\"24\" y=\"29\" class=\"proof-figure-svg-label\">{}</text>",
            text(
                english,
                "同一中心：距离上界小于一",
                "Shared center: the distance upper bound is below one"
            ),
            text(
                english,
                "两段覆盖距离给出的上界",
                "Upper bound via the covering center"
            )
        )
    } else {
        format!(
            "<title>{}</title><text x=\"24\" y=\"29\" class=\"proof-figure-svg-label\">{}</text>",
            text(
                english,
                "不同中心：中心距下界超过上界",
                "Distinct centers: the center-distance lower bound exceeds its upper bound"
            ),
            text(
                english,
                "沿 Cₓ → x → y → Cᵧ 的上界",
                "Upper bound via Cₓ → x → y → Cᵧ"
            )
        )
    };
    let mut sum = 0.0;
    for (index, length) in segments.iter().enumerate() {
        let left = x(sum);
        sum += length;
        let (segment, label) = if !shared && index == 1 {
            ("unit", "1")
        } else {
            ("cover", "≤r")
        };
        let _ = write!(
            board,
            r#"<rect x="{left}" y="61" width="{}" height="26" class="proof-distance-segment" data-segment="{segment}"></rect><text x="{}" y="78" text-anchor="middle" class="proof-figure-node-label">{label}</text>"#,
            x(sum) - left,
            (left + x(sum)) / 2.0
        );
    }
    let (upper_x, lower_x) = (x(upper), x(lower));
    let upper_expression = if shared { "2r" } else { "1 + 2r" };
    let lower_label = if shared {
        text(
            english,
            "题设要求的距离",
            "Distance required by the hypothesis",
        )
    } else {
        text(
            english,
            "同色格点分离给出的下界",
            "Lower bound for equal-color centers",
        )
    };
    let _ = write!(
        board,
        r#"<text x="24" y="108" class="proof-figure-svg-label">{upper_expression} ≈ {upper:.4}</text>
    <text x="24" y="144" class="proof-figure-svg-label">{lower_label}</text>
    <line x1="{upper_x}" x2="{upper_x}" y1="57" y2="190" class="proof-distance-guide"></line>
    <line x1="{lower_x}" x2="{lower_x}" y1="57" y2="190" class="proof-distance-guide"></line>
    <rect x="{upper_x}" y="157" width="{}" height="23" class="proof-distance-gap"></rect>
    <line x1="24" y1="169" x2="290" y2="169" class="proof-distance-axis"></line>"#,
        lower_x - upper_x
    );
    if !shared {
        let _ = write!(
            board,
            r#"<line x1="{lower_x}" y1="169" x2="290" y2="169" class="proof-distance-lower"></line>"#
        );
    }
    let lower_expression = if shared {
        "dist(x,y) = 1".to_owned()
    } else {
        format!("dist(Cₓ,Cᵧ) ≥ 3√7/4 ≈ {lower:.4}")
    };
    let _ = write!(
        board,
        r#"<circle cx="{lower_x}" cy="169" r="5" class="proof-cover-point"></circle>
    <text x="24" y="209" class="proof-figure-svg-label">{lower_expression}</text>"#
    );
    let (rationale, inequality, lower_name, conclusion, target, reference) = if shared {
        (
            text(
                english,
                "两点沿同一个中心相接，每段都不超过 r。",
                "Join the points through their shared center. Each segment is at most r.",
            ),
            "1 = dist(x,y) ≤ 2r < 1",
            text(english, "题设距离", "Required distance"),
            text(
                english,
                "上界已经小于题设的 1，同一中心的情形被排除。",
                "The upper bound is already below the required distance one, excluding a shared center.",
            ),
            "exclude-a-shared-center",
            text(
                english,
                "对照同一中心的推导 ↑",
                "Read the shared-center argument ↑",
            ),
        )
    } else {
        (
            text(
                english,
                "两点同色，所以各自中心也同色；不同同色中心满足 Q≥7。",
                "The two points have the same color, so their centers do too. Distinct equal-color centers have Q≥7.",
            ),
            "dist(Cₓ,Cᵧ) ≥ 3√7/4 > 1+2r<br>dist(Cₓ,Cᵧ) ≤ r+1+r = 1+2r",
            text(english, "距离下界", "Lower bound"),
            text(
                english,
                "同一中心距被要求同时不超过上界、又不小于更大的下界，两者无法同时成立。",
                "The same center distance would have to lie below the upper bound and above the larger lower bound. These requirements are incompatible.",
            ),
            "separate-equal-color-centers",
            text(
                english,
                "对照第 2 步的分离下界 ↑",
                "Read the separation bound in step 2 ↑",
            ),
        )
    };
    let readout = format!(
        r#"<p>{rationale}</p><p class="proof-figure-equation" data-separation-inequality>{inequality}</p>
    <dl class="proof-figure-values"><div><dt>{}</dt><dd data-separation-upper>{upper:.4}</dd></div><div><dt>{lower_name}</dt><dd data-separation-lower>{lower:.4}</dd></div><div><dt>{}</dt><dd data-separation-gap>{:.4} > 0</dd></div></dl>
    <p>{conclusion}</p><button type="button" class="proof-figure-reference" data-global-scroll="proof-derivation-{target}">{reference}</button>"#,
        text(english, "距离上界", "Upper bound"),
        text(english, "两者相差", "Gap"),
        lower - upper
    );
    Some(FigureStage::new(board, readout))
}
