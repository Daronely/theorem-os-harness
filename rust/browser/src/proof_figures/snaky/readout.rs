use super::{Cell, Fork, Row, label, remaining, set, text};

fn set_line(name: &str, cells: &[Cell], attribute: &str) -> String {
    let cells = if cells.is_empty() {
        "∅".to_owned()
    } else {
        set(cells)
    };
    format!(r#"<div><dt>{name}</dt><dd {attribute}>{cells}</dd></div>"#)
}

pub(super) fn single(stage: &str, row: &Row, gap: Cell, english: bool) -> String {
    let (a, h, formula, explanation) = match stage {
        "base" => (
            "A₀",
            "H₀",
            "H₀=S, A₀=S∖{o}, h₀=1",
            text(
                english,
                "从原六格 S 去掉 o，得到基础行 0 的五个所需格。缺口与父行落点此时都在 (0,0)。",
                "Remove o from the six-cell shape S to obtain the five required cells of base row 0. Its gap and the parent move both lie at (0,0).",
            ),
        ),
        "placed" => (
            "A′",
            "H′",
            "P(x,y)=(x−4,y−1), A′=P(A₀), H′=P(H₀)",
            text(
                english,
                "entry₆ 的字段为 child=0、方向=0、数字=(0,3)，因此平移为 (−4,−1)。子行缺口移到 (−4,−1)；原点 o 此时属于 A′。",
                "The fields of entry₆ are child=0, orientation=0 and digits=(0,3), giving translation (−4,−1). The child gap moves to (−4,−1); the origin o now belongs to A′.",
            ),
        ),
        _ => (
            "A₆",
            "H₆",
            "A₆=(A′∪H′)∖{o}=H′∖{o}, H₆=H′, h₆=1+1=2",
            text(
                english,
                "只有一个 child，共同包络就是 H′。分叉先把子行缺口 (−4,−1) 加入所需集，再删去父行落点 o；高度从 1 变成 2。",
                "With one child, the common envelope is H′. Forking adds the child gap (−4,−1) to the required set, then removes the parent move o. Height increases from 1 to 2.",
            ),
        ),
    };
    format!(
        r#"<p><strong>{formula}</strong></p><p>{explanation}</p>
    <dl class="proof-figure-coordinates">{}{}</dl>"#,
        set_line(a, &row.required, "data-snaky-required")
            + &set_line(h, &row.envelope, "data-snaky-envelope"),
        format_args!(
            r#"<div><dt>{}</dt><dd data-snaky-gap>{}</dd></div><div><dt>{}</dt><dd data-snaky-height>{}</dd></div>"#,
            text(english, "缺口", "Gap"),
            label(gap),
            text(english, "高度", "Height"),
            row.height
        )
    )
}

pub(super) fn fork(stage: &str, model: &Fork, english: bool) -> String {
    if stage == "child4" || stage == "child6" {
        let (child, number, sub, shift, explanation) = if stage == "child4" {
            (
                &model.child4,
                4,
                "₄",
                "−1",
                text(
                    english,
                    "第一项为 (4,0,3,4)：方向 0 不旋转，数字减 4 得到平移 (−1,0)。第 4 行的五个所需格一起左移，包络中的原缺口也从 o 移到 (−1,0)。",
                    "The first term is (4,0,3,4). Orientation 0 preserves direction; subtracting 4 from the digits gives translation (−1,0). The five required cells of row 4 move left together, and its envelope-only origin moves to (−1,0).",
                ),
            )
        } else {
            (
                &model.child6,
                6,
                "₆",
                "+1",
                text(
                    english,
                    "第二项为 (6,0,5,4)：方向 0 不旋转，平移为 (1,0)。沿用上一步算出的第 6 行，五个所需格一起右移，原缺口从 o 移到 (1,0)，高度仍为 2。",
                    "The second term is (6,0,5,4): orientation 0 and translation (1,0). Use row 6 from the preceding step, moving its five required cells right together. Its envelope-only origin moves to (1,0), and height stays 2.",
                ),
            )
        };
        let summary = if english {
            format!("Row {number} before placement")
        } else {
            format!("放置前的第 {number} 行")
        };
        let Row {
            required,
            envelope,
            height,
        } = &child.placed;
        return format!(
            r#"<p><strong>P{sub}(x,y)=(x{shift},y), h{sub}′=h{sub}={height}</strong></p><p>{explanation}</p><dl class="proof-figure-coordinates">
      {}{}{}<div><dt>{}</dt><dd data-snaky-fork-height>{height}</dd></div></dl>
      <details><summary>{summary}</summary><dl class="proof-figure-coordinates">{}{}</dl></details>"#,
            set_line(&format!("A{sub}′"), required, "data-snaky-fork-a"),
            set_line(&format!("H{sub}′"), envelope, "data-snaky-fork-h"),
            set_line(
                &format!("H{sub}′∖A{sub}′"),
                &remaining(envelope, required),
                "data-snaky-fork-envelope-only"
            ),
            text(english, "高度", "Height"),
            set_line(
                &format!("A{sub}"),
                &child.source.required,
                "data-snaky-fork-source-a"
            ),
            set_line(
                &format!("H{sub}"),
                &child.source.envelope,
                "data-snaky-fork-source-h"
            )
        );
    }
    if stage == "combine" {
        return format!(
            r#"<p><strong>U=A₄′∪A₆′, C=H₄′∩H₆′</strong></p>
    <p>{}</p><dl class="proof-figure-coordinates">{}{}{}</dl>
    <p><strong>C⊆U ⇒ U∪C=U</strong><br>h₄′=1, h₆′=2</p><p>{}</p>"#,
            text(
                english,
                "绿色格组成 U，格内的 4、6 标出它来自哪个子行；双边框圈出共同包络 C。C 的四格已经全部在 U 中，因此加上 C 不会新增所需格。",
                "Green cells form U; labels 4 and 6 identify the contributing child. Double outlines mark the common envelope C. All four cells of C already belong to U, so adjoining C adds no required cells."
            ),
            set_line(
                &format!("U · |U|={}", model.union_required.len()),
                &model.union_required,
                "data-snaky-fork-union-a"
            ),
            set_line(
                &format!("C · |C|={}", model.common_envelope.len()),
                &model.common_envelope,
                "data-snaky-fork-common-h"
            ),
            set_line(
                &format!("H₄′∪H₆′ · {}", model.union_envelope.len()),
                &model.union_envelope,
                "data-snaky-fork-union-h"
            ),
            text(
                english,
                "接下来按 forkRow 删去 U 中的原点 o，并用子行的最大高度加 1。",
                "Next, forkRow removes the origin o from U and adds 1 to the maximum child height."
            )
        );
    }
    let Row {
        required,
        envelope,
        height,
    } = &model.parent;
    format!(
        r#"<p><strong>A₇=(U∪C)∖{{o}}=U∖{{o}}<br>H₇={{o}}∪H₄′∪H₆′<br>h₇=1+max(1,2)={height}</strong></p>
    <p>{}</p><dl class="proof-figure-coordinates">{}{}{}{}{}<div><dt>{}</dt><dd data-snaky-fork-height>{height}</dd></div></dl>
    <p>{}</p>"#,
        text(
            english,
            "所需集只删去 o：从并集的 6 格变成下方一排 5 格，没有新增格。o 已在两个包络中，所以 H 的并集仍为 8 格；它不随 A 一起删去 o。",
            "The required set loses only o: the six-cell union becomes a five-cell bottom row, with no new cells. Both envelopes already contain o, so their union remains eight cells; removing o from A does not remove it from H."
        ),
        set_line(
            &format!("A₇ · |A₇|={}", required.len()),
            required,
            "data-snaky-fork-a"
        ),
        set_line(
            &format!("H₇ · |H₇|={}", envelope.len()),
            envelope,
            "data-snaky-fork-h"
        ),
        set_line(
            text(english, "从 U 新增", "Added to U"),
            &remaining(required, &model.union_required),
            "data-snaky-fork-added"
        ),
        set_line(
            text(english, "从 U 删去", "Removed from U"),
            &remaining(&model.union_required, required),
            "data-snaky-fork-removed-a"
        ),
        set_line(
            "H₇∖A₇",
            &remaining(envelope, required),
            "data-snaky-fork-envelope-only"
        ),
        text(english, "高度", "Height"),
        text(
            english,
            "虚线框现在有 3 个，表示 H₇ 中不属于 A₇ 的格，不能再理解成单个缺口。",
            "The three dashed cells belong to H₇ but not A₇; the envelope no longer has a single missing required cell."
        )
    )
}
