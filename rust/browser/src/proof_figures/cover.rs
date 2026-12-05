use super::{ControlValue, FigureStage};
use crate::markup_text::text;
use std::fmt::Write;

type Point = (f64, f64);
const CORNERS: [(&str, Point); 4] = [
    ("10", (1.0, 0.0)),
    ("11", (1.0, 1.0)),
    ("00", (0.0, 0.0)),
    ("01", (0.0, 1.0)),
];
const LOWER: [Point; 4] = [(0.0, 0.0), (0.5, 0.0), (1.0 / 3.0, 1.0 / 3.0), (0.0, 0.5)];
const RIGHT: [Point; 5] = [
    (0.5, 0.0),
    (1.0, 0.0),
    (1.0, 0.5),
    (2.0 / 3.0, 2.0 / 3.0),
    (1.0 / 3.0, 1.0 / 3.0),
];

// An affine map of the oblique lattice cell that preserves Euclidean lengths up to scale.
fn plot((p, q): Point) -> Point {
    (34.0 + 148.0 * p + 74.0 * q, 196.0 - 74.0 * 3_f64.sqrt() * q)
}

fn input_point(input: &str) -> Option<Point> {
    let position = input.strip_prefix("pointer:");
    let (first, second) = position.unwrap_or(input).split_once(',')?;
    let first: f64 = first.parse().ok()?;
    let second: f64 = second.parse().ok()?;
    if !first.is_finite() || !second.is_finite() {
        return None;
    }
    if position.is_some() {
        let q = (196.0 - second) / (74.0 * 3_f64.sqrt());
        let p = (first - 34.0 - 74.0 * q) / 148.0;
        let snap = |value: f64| (value.clamp(0.0, 1.0) * 100.0).round() / 100.0;
        Some((snap(p), snap(q)))
    } else if (0.0..=1.0).contains(&first) && (0.0..=1.0).contains(&second) {
        Some((first, second))
    } else {
        None
    }
}

fn fixed(value: f64, places: usize) -> String {
    let value = if value.abs() < 0.000001 { 0.0 } else { value };
    format!("{value:.places$}").replace('-', "−")
}

pub(super) fn render(input: &str, english: bool) -> Option<FigureStage> {
    let (p, q) = input_point(input)?;
    // These are the four cases in planeEis_corners, including the shared boundaries.
    let (corner, (a, b)) = if 2.0 * p + q <= 1.0 && p + 2.0 * q <= 1.0 {
        ("00", (0.0, 0.0))
    } else if 2.0 * p + q >= 2.0 && p + 2.0 * q >= 2.0 {
        ("11", (1.0, 1.0))
    } else if q <= p {
        ("10", (1.0, 0.0))
    } else {
        ("01", (0.0, 1.0))
    };
    let (u, v) = (p - a, q - b);
    let quadratic = u * u + u * v + v * v;
    let squared_distance = 9.0 * quadratic / 16.0;
    let distance = 3.0 * quadratic.sqrt() / 4.0;
    let radius = 3_f64.sqrt() / 4.0;
    let (x, y) = plot((p, q));
    let (cx, cy) = plot((a, b));
    let p_label = fixed(p, 2);
    let q_label = fixed(q, 2);
    let title = if english {
        format!("Point ({p_label},{q_label}) is covered by corner ({a},{b})")
    } else {
        format!("点 ({p_label},{q_label}) 由整数角 ({a},{b}) 覆盖")
    };
    let mut board = format!("<title>{title}</title>");
    // Numeric keys 10 and 11 precede the zero-padded keys in the original SVG's paint order.
    let opposite = LOWER.map(|(p, q)| (1.0 - p, 1.0 - q));
    let mirrored = RIGHT.map(|(p, q)| (q, p));
    let regions: [(&str, &[Point]); 4] = [
        ("10", &RIGHT),
        ("11", &opposite),
        ("00", &LOWER),
        ("01", &mirrored),
    ];
    for (region, vertices) in regions {
        let points = vertices
            .iter()
            .map(|point| {
                let (x, y) = plot(*point);
                format!("{x},{y}")
            })
            .collect::<Vec<_>>()
            .join(" ");
        let _ = write!(
            board,
            r#"<polygon points="{points}" class="proof-cover-region" data-cover-region="{region}" data-selected="{}"></polygon>"#,
            region == corner
        );
    }
    let _ = write!(
        board,
        r#"<line x1="{cx}" y1="{cy}" x2="{x}" y2="{y}" class="proof-cover-distance"></line>"#
    );
    for (tag, (p, q)) in CORNERS {
        let (px, py) = plot((p, q));
        let selected = tag == corner;
        let radius = if selected { 7 } else { 4 };
        let (label_x, anchor) = if p == 1.0 {
            (px + 7.0, "start")
        } else {
            (px - 7.0, "end")
        };
        let label_y = if q == 1.0 { py - 11.0 } else { py + 19.0 };
        let _ = write!(
            board,
            r#"<circle cx="{px}" cy="{py}" r="{radius}" class="proof-cover-corner" data-selected="{selected}"></circle><text x="{label_x}" y="{label_y}" text-anchor="{anchor}" class="proof-figure-svg-label">{tag}</text>"#
        );
    }
    let (label_x, anchor) = if p > 0.85 {
        (x - 10.0, "end")
    } else {
        (x + 10.0, "start")
    };
    let _ = write!(
        board,
        r#"<circle cx="{x}" cy="{y}" r="6" class="proof-cover-point" data-cover-point></circle><text x="{label_x}" y="{}" text-anchor="{anchor}" class="proof-figure-node-label">x</text>"#,
        y - 10.0
    );
    let condition = match corner {
        "00" => "2p + q ≤ 1, p + 2q ≤ 1",
        "11" => "2p + q ≥ 2, p + 2q ≥ 2",
        "10" => text(english, "排除 00、11，且 q ≤ p", "Outside 00 and 11, q ≤ p"),
        _ => text(english, "排除 00、11，且 p < q", "Outside 00 and 11, p < q"),
    };
    let readout = format!(
        r#"<p>{} <span class="proof-figure-formula">{condition}</span></p>
    <dl class="proof-figure-values"><div><dt>{}</dt><dd data-cover-corner>({a}, {b})</dd></div><div><dt>{}</dt><dd>({}, {})</dd></div></dl>
    <p class="proof-figure-equation">Q = u² + uv + v²<br><span data-cover-quadratic>≈ {} ≤ 1/3</span></p>
    <p>{}<br><span class="proof-figure-formula">dist² = (9/16)Q ≈ {}</span></p>
    <p class="proof-figure-equation" data-cover-distance>dist ≈ {} ≤ r ≈ {}</p>"#,
        text(english, "选角条件", "Corner case"),
        text(english, "选取整数角", "Chosen corner"),
        text(english, "误差 (u, v)", "Error (u, v)"),
        fixed(u, 2),
        fixed(v, 2),
        fixed(quadratic, 5),
        text(
            english,
            "代回距离公式",
            "Substitute into the distance formula"
        ),
        fixed(squared_distance, 5),
        fixed(distance, 4),
        fixed(radius, 4)
    );
    Some(FigureStage {
        board,
        readout,
        state: Some(corner),
        controls: [(p, p_label), (q, q_label)]
            .into_iter()
            .map(|(value, label)| ControlValue {
                value,
                label,
                aria_text: None,
            })
            .collect(),
    })
}
