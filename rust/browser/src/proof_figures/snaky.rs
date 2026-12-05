use super::FigureStage;
use crate::markup_text::{escape_html, text};
use std::{collections::BTreeSet, fmt::Write};

mod readout;

type Cell = (i32, i32);
const ORIGIN: Cell = (0, 0);
const SHAPE: [Cell; 6] = [(0, 0), (1, 0), (2, 0), (3, 0), (3, 1), (4, 1)];

fn label((x, y): Cell) -> String {
    format!("({x},{y})")
}

fn set(cells: &[Cell]) -> String {
    format!(
        "{{{}}}",
        cells
            .iter()
            .copied()
            .map(label)
            .collect::<Vec<_>>()
            .join(", ")
    )
}

fn remaining(cells: &[Cell], required: &[Cell]) -> Vec<Cell> {
    cells
        .iter()
        .copied()
        .filter(|cell| !required.contains(cell))
        .collect()
}

fn translated(cells: &[Cell], (dx, dy): Cell) -> Vec<Cell> {
    cells.iter().map(|&(x, y)| (x + dx, y + dy)).collect()
}

fn union(sides: &[&[Cell]]) -> Vec<Cell> {
    sides
        .iter()
        .flat_map(|side| side.iter().copied())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

struct Row {
    required: Vec<Cell>,
    envelope: Vec<Cell>,
    height: u8,
}

impl Row {
    fn from_shape(shift: Cell, gap: Cell, height: u8) -> Self {
        let envelope = translated(&SHAPE, shift);
        let required = remaining(&envelope, &[gap]);
        Self {
            required,
            envelope,
            height,
        }
    }
}

const GREEN: &str = "var(--green)";
const TERRACOTTA: &str = "#a36545";

fn point((x, y): Cell) -> (i32, i32) {
    (150 + x * 24, 112 - y * 24)
}

fn board_header(title: &str, label: &str, description: &str, value: &str, fork: bool) -> String {
    let value_size = if fork { 11 } else { 12 };
    let mut board = format!(
        r#"<title>{}</title><desc>{}</desc>
    <text x="18" y="25" fill="var(--ink)" font-size="13">{}</text><text x="282" y="25" text-anchor="end" fill="var(--muted)" font-size="{value_size}">{value}</text>
    <g stroke="var(--line)" stroke-width=".7">"#,
        escape_html(title),
        escape_html(description),
        escape_html(label)
    );
    for i in 0..12 {
        let _ = write!(board, r#"<path d="M{} 52V172"/>"#, 18 + i * 24);
    }
    for i in 0..6 {
        let _ = write!(board, r#"<path d="M18 {}H282"/>"#, 52 + i * 24);
    }
    board.push_str(r#"</g><g stroke="var(--muted)" stroke-width=".8" opacity=".6"><path d="M18 112H282"/><path d="M150 52V172"/></g>"#);
    for x in [-4, -2, 0, 2, 4] {
        let _ = write!(
            board,
            r#"<text x="{}" y="188" text-anchor="middle" fill="var(--muted)" font-size="10">{x}</text>"#,
            point((x, 0)).0
        );
    }
    for y in -2..=2 {
        let _ = write!(
            board,
            r#"<text x="13" y="{}.5" text-anchor="end" fill="var(--muted)" font-size="10">{y}</text>"#,
            point((0, y)).1 + 3
        );
    }
    board.push_str(r#"<text x="289" y="116" fill="var(--muted)" font-size="11">x</text><text x="147" y="45" fill="var(--muted)" font-size="11">y</text>"#);
    board
}

fn cell_shape(board: &mut String, (x, y): (i32, i32), required: bool) {
    let (fill, stroke, width, dash) = if required {
        (GREEN, GREEN, "1.3", "")
    } else {
        ("none", TERRACOTTA, "1.8", r#" stroke-dasharray="3 2""#)
    };
    let _ = write!(
        board,
        r#"<rect x="{}" y="{}" width="20" height="20" rx="3" fill="{fill}" fill-opacity=".16" stroke="{stroke}" stroke-width="{width}"{dash}/>"#,
        x - 10,
        y - 10
    );
}

fn origin(board: &mut String, attribute: &str, title: &str) {
    let _ = write!(
        board,
        r##"<g {attribute}><title>{}</title><circle cx="150" cy="112" r="5" fill="#a36545"/><circle cx="150" cy="112" r="8" fill="none" stroke="#a36545" stroke-width="1"/></g>"##,
        escape_html(title)
    );
}

pub(super) fn single(stage: &str, english: bool) -> Option<FigureStage> {
    let (shift, gap, height, name) = match stage {
        "base" => (ORIGIN, ORIGIN, 1, text(english, "基础行 0", "Base row 0")),
        "placed" => (
            (-4, -1),
            (-4, -1),
            1,
            text(english, "平移后的子行", "Placed child"),
        ),
        "fork" => ((-4, -1), ORIGIN, 2, text(english, "父行 6", "Parent row 6")),
        _ => return None,
    };
    let row = Row::from_shape(shift, gap, height);
    let required = set(&row.required);
    let envelope = set(&row.envelope);
    let gap_label = label(gap);
    let description = if english {
        format!(
            "Required cells: {required}. Envelope: {envelope}. Gap: {gap_label}. Parent move: (0,0). Height: {height}."
        )
    } else {
        format!(
            "所需格为 {required}；包络为 {envelope}；缺口为 {gap_label}，父行落点为 (0,0)，高度为 {height}。"
        )
    };
    let title = if english {
        format!("Snaky certificate: {name}")
    } else {
        format!("Snaky 证书：{name}")
    };
    let mut board = board_header(
        &title,
        name,
        &description,
        &format!("h = {}", row.height),
        false,
    );
    for &cell @ (cx, cy) in &row.envelope {
        let (x, y) = point(cell);
        let required = row.required.contains(&cell);
        let (role, name) = if required {
            ("required", text(english, "所需格", "Required cell"))
        } else {
            ("gap", text(english, "缺口", "Gap"))
        };
        let parent = if cell == ORIGIN {
            text(english, " · 父行落点 o", " · Parent move o")
        } else {
            ""
        };
        let name = format!("{} · {name}{parent}", label(cell));
        let _ = write!(
            board,
            r#"<g data-snaky-cell="{cx},{cy}" data-snaky-cell-role="{role}"><title>{}</title>"#,
            escape_html(&name)
        );
        cell_shape(&mut board, (x, y), required);
        if required && cell != ORIGIN {
            let _ = write!(
                board,
                r#"<text x="{x}" y="{}.5" text-anchor="middle" fill="{GREEN}" font-size="10">A</text>"#,
                y + 3
            );
        }
        board.push_str("</g>");
    }
    origin(
        &mut board,
        r#"data-snaky-parent-move="0,0""#,
        text(english, "父行落点 o=(0,0)", "Parent move o=(0,0)"),
    );
    let _ = write!(
        board,
        r##"<rect x="20" y="204" width="10" height="10" rx="2" fill="var(--green)" fill-opacity=".16" stroke="var(--green)"/><text x="36" y="213" fill="var(--muted)" font-size="11">{}</text>
    <rect x="112" y="204" width="10" height="10" rx="2" fill="none" stroke="#a36545" stroke-dasharray="3 2"/><text x="128" y="213" fill="var(--muted)" font-size="11">{}</text>
    <circle cx="213" cy="209" r="4" fill="#a36545"/><text x="225" y="213" fill="var(--muted)" font-size="11">{}</text>"##,
        text(english, "所需格", "Required"),
        text(english, "缺口", "Gap"),
        text(english, "落点 o", "Move o")
    );
    Some(FigureStage {
        board,
        readout: readout::single(stage, &row, gap, english),
        state: None,
        controls: Vec::new(),
    })
}

pub(super) struct Child {
    source: Row,
    placed: Row,
}

impl Child {
    fn new(source: Row, shift: Cell) -> Self {
        let placed = Row {
            required: translated(&source.required, shift),
            envelope: translated(&source.envelope, shift),
            height: source.height,
        };
        Self { source, placed }
    }
}

pub(super) struct Fork {
    child4: Child,
    child6: Child,
    union_required: Vec<Cell>,
    union_envelope: Vec<Cell>,
    common_envelope: Vec<Cell>,
    parent: Row,
}

impl Fork {
    fn new() -> Self {
        // The digits in entry₇ encode the two translations (−1,0) and (1,0).
        let child4 = Child::new(Row::from_shape((-3, -1), ORIGIN, 1), (-1, 0));
        let child6 = Child::new(Row::from_shape((-4, -1), ORIGIN, 2), (1, 0));
        let first = &child4.placed;
        let second = &child6.placed;
        let union_required = union(&[&first.required, &second.required]);
        let union_envelope = union(&[&first.envelope, &second.envelope]);
        let common_envelope: Vec<_> = first
            .envelope
            .iter()
            .copied()
            .filter(|cell| second.envelope.contains(cell))
            .collect();
        let parent = Row {
            required: remaining(&union(&[&union_required, &common_envelope]), &[ORIGIN]),
            envelope: union(&[&[ORIGIN], &union_envelope]),
            height: 1 + first.height.max(second.height),
        };
        Self {
            child4,
            child6,
            union_required,
            union_envelope,
            common_envelope,
            parent,
        }
    }
}

pub(super) fn fork(stage: &str, english: bool) -> Option<FigureStage> {
    let fork = Fork::new();
    let (title, name_a, name_h, row) = match stage {
        "child4" => (
            text(english, "放置第 4 行", "Place row 4"),
            "A₄′",
            "H₄′",
            &fork.child4.placed,
        ),
        "child6" => (
            text(english, "放置第 6 行", "Place row 6"),
            "A₆′",
            "H₆′",
            &fork.child6.placed,
        ),
        "combine" => (
            text(english, "合并 A，对照 H", "Combine A, compare H"),
            "U",
            "H₄′∪H₆′",
            &fork.parent,
        ),
        "fork" => (
            text(english, "算出第 7 行", "Compute row 7"),
            "A₇",
            "H₇",
            &fork.parent,
        ),
        _ => return None,
    };
    let combine = stage == "combine";
    let required = if combine {
        &fork.union_required
    } else {
        &row.required
    };
    let comparison = if combine {
        format!("; C={}", set(&fork.common_envelope))
    } else {
        String::new()
    };
    let description = format!(
        "{name_a}={}; {name_h}={}{comparison}.",
        set(required),
        set(&row.envelope)
    );
    let value = if combine {
        format!(
            "|U| = {}, |C| = {}",
            required.len(),
            fork.common_envelope.len()
        )
    } else {
        format!("h = {}", row.height)
    };
    let caption = if english {
        format!("Snaky certificate entry₇: {title}")
    } else {
        format!("Snaky 证书 entry₇：{title}")
    };
    let mut board = board_header(&caption, title, &description, &value, true);
    for &cell @ (cx, cy) in &row.envelope {
        let (x, y) = point(cell);
        let in_a = required.contains(&cell);
        let common = combine && fork.common_envelope.contains(&cell);
        let removed = stage == "fork" && fork.union_required.contains(&cell) && !in_a;
        let cell_label = if combine {
            match (
                fork.child4.placed.required.contains(&cell),
                fork.child6.placed.required.contains(&cell),
            ) {
                (true, true) => "4+6",
                (true, false) => "4",
                (false, true) => "6",
                (false, false) => "H",
            }
        } else if in_a {
            "A"
        } else {
            "H"
        };
        let set_name = if in_a {
            name_a.to_owned()
        } else {
            format!("{name_h}∖{name_a}")
        };
        let common_note = if common { " · C" } else { "" };
        let removed_note = if removed {
            text(
                english,
                " · 从所需集中删去 o",
                " · o removed from the required set",
            )
        } else {
            ""
        };
        let description = format!("{} · {set_name}{common_note}{removed_note}", label(cell));
        let _ = write!(
            board,
            r#"<g data-snaky-fork-cell="{cx},{cy}" data-snaky-fork-required="{in_a}" data-snaky-fork-common="{common}" data-snaky-fork-removed="{removed}"><title>{}</title>"#,
            escape_html(&description)
        );
        cell_shape(&mut board, (x, y), in_a);
        if common {
            let _ = write!(
                board,
                r#"<rect x="{}" y="{}" width="14" height="14" rx="2" fill="none" stroke="{GREEN}" stroke-width=".8"/>"#,
                x - 7,
                y - 7
            );
        }
        if cell != ORIGIN {
            let fill = if in_a { GREEN } else { TERRACOTTA };
            let _ = write!(
                board,
                r#"<text x="{x}" y="{}.5" text-anchor="middle" fill="{fill}" font-size="9">{cell_label}</text>"#,
                y + 3
            );
        }
        board.push_str("</g>");
    }
    origin(
        &mut board,
        "data-snaky-fork-origin",
        text(
            english,
            "原点 o：fork 从 A 中删去它，H 仍保留它",
            "Origin o: fork removes it from A and retains it in H",
        ),
    );
    let _ = write!(
        board,
        r#"<rect x="20" y="204" width="10" height="10" rx="2" fill="var(--green)" fill-opacity=".16" stroke="var(--green)"/><text x="36" y="213" fill="var(--muted)" font-size="11">{name_a}</text>"#
    );
    if combine {
        board.push_str(r#"<rect x="84" y="204" width="10" height="10" rx="2" fill="none" stroke="var(--green)"/><rect x="86" y="206" width="6" height="6" rx="1" fill="none" stroke="var(--green)"/><text x="100" y="213" fill="var(--muted)" font-size="11">C</text>"#);
    }
    let _ = write!(
        board,
        r##"<rect x="128" y="204" width="10" height="10" rx="2" fill="none" stroke="#a36545" stroke-dasharray="3 2"/><text x="144" y="213" fill="var(--muted)" font-size="11">{}</text>
    <circle cx="259" cy="209" r="4" fill="#a36545"/><text x="271" y="213" fill="var(--muted)" font-size="11">o</text>"##,
        text(english, "H 中其余格", "Other H cells")
    );
    Some(FigureStage {
        board,
        readout: readout::fork(stage, &fork, english),
        state: None,
        controls: Vec::new(),
    })
}
