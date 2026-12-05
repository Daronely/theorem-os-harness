use super::FigureStage;
use crate::markup_text::text;
use std::fmt::Write;

pub(super) fn render(input: &str, english: bool) -> Option<FigureStage> {
    let (stage, branch) = input.split_once(',')?;
    if !matches!(branch, "a" | "b") {
        return None;
    }
    let readout = match stage {
        "unit" => unit_readout(branch, english),
        "select" => select_readout(branch, english),
        "sum" => return Some(FigureStage::new(sum_board(english), sum_readout(english))),
        _ => return None,
    };
    let title = if english {
        format!("Pointwise substitution when v³={branch}")
    } else {
        format!("v³={branch} 时的逐点代入")
    };
    let mut board = format!(
        r#"<title>{title}</title>
    <text x="160" y="23" text-anchor="middle" class="proof-figure-node-label">v·conj(v) = 1</text>
    <path d="M160 32V49" class="proof-fiber-connector"/>
    <text x="160" y="69" text-anchor="middle" class="proof-figure-node-label">v³·conj(v)² = v</text>
    <g class="proof-fiber-connector"><path d="M160 80V94H82V109M160 94H238V109"/><path d="M82 174V192M238 174V192"/></g>"#
    );
    let selected = stage == "select";
    for (item, x) in [("a", 16), ("b", 172)] {
        let center = x + 66;
        let active = item == branch;
        let label = if selected {
            fiber_term(item)
        } else {
            text(english, "代入筛选式 ↓", "Substitute ↓")
        };
        let _ = write!(
            board,
            r#"<g data-fiber-lane="{item}" data-active="{active}">
        <rect class="proof-fiber-box" x="{x}" y="109" width="132" height="65" rx="3" data-selected="{active}"/>
        <text x="{center}" y="133" text-anchor="middle" class="proof-figure-node-label">v³ = {item}</text>
        <text x="{center}" y="157" text-anchor="middle" class="proof-figure-svg-label">{item}·conj(v)² = v</text>
        <rect class="proof-fiber-box" x="{x}" y="192" width="132" height="38" rx="3" data-selected="{}"/>
        <text x="{center}" y="216" text-anchor="middle" class="proof-figure-node-label">{label}</text></g>"#,
            selected && active
        );
    }
    Some(FigureStage::new(board, readout))
}

fn fiber_term(branch: &str) -> &'static str {
    if branch == "a" { "(a−b)v" } else { "0" }
}

fn unit_readout(branch: &str, english: bool) -> String {
    format!(
        r#"<p>{}</p>
    <ol class="proof-algebra-lines"><li>|v|=1 ⇒ v·conj(v)=1</li><li>v³·conj(v)²<br>= v(v·conj(v))²<br>= v</li><li data-fiber-local>v³={branch} ⇒ {branch}·conj(v)² = v</li></ol>
    <p>{}</p>"#,
        text(
            english,
            "先固定一个指标 k，暂写 v=vₖ。模长一的作用，是把共轭变成乘法中的逆元。",
            "Fix one index k and write v=vₖ. Unit modulus makes the conjugate a multiplicative inverse."
        ),
        text(
            english,
            "下一层只需把这个等式代入同一个表达式。",
            "The next stage substitutes this identity into one common expression."
        )
    )
}

fn select_readout(branch: &str, english: bool) -> String {
    let (calculation, rationale) = if branch == "a" {
        (
            "<li>a·conj(v)²=v</li><li>F(v)=av−ab·conj(v)²<br>= av−b(a·conj(v)²)<br>= av−bv<br>= (a−b)v</li>",
            text(
                english,
                "这一项位于 a 纤维，留下系数 (a−b)。",
                "This term belongs to the a-fiber and retains the factor (a−b).",
            ),
        )
    } else {
        (
            "<li>b·conj(v)²=v</li><li>F(v)=a(v−v)<br>= 0</li>",
            text(
                english,
                "这一项位于 b 纤维；a≠b 保证它不属于 a 纤维，因而被消去。",
                "This term belongs to the b-fiber. Since a≠b, it lies outside the a-fiber and is eliminated.",
            ),
        )
    };
    format!(
        r#"<p>{}</p><ol class="proof-algebra-lines" data-fiber-local>{calculation}</ol>
    <p>{rationale}</p><p class="proof-figure-equation" data-fiber-selected>F(v) = {}</p>
    <p>{}</p>"#,
        text(
            english,
            "对每个 v 都计算 F(v)=a(v−b·conj(v)²)。",
            "For every v compute F(v)=a(v−b·conj(v)²)."
        ),
        fiber_term(branch),
        text(
            english,
            "合看两种情形，F(vₖ) 就是：在 a 纤维中取 (a−b)vₖ，在其余项取零。",
            "Together the cases say that F(vₖ) equals (a−b)vₖ on the a-fiber and zero elsewhere."
        )
    )
}

fn sum_board(english: bool) -> String {
    format!(
        r#"<title>{}</title>
    <g class="proof-fiber-connector"><path d="M82 75V96H160V116M238 75V96H160"/><path d="M160 160V186"/></g>
    <rect class="proof-fiber-box" x="16" y="20" width="132" height="55" rx="3"/>
    <text x="82" y="43" text-anchor="middle" class="proof-figure-node-label">aΣvₖ</text><text x="82" y="63" text-anchor="middle" class="proof-figure-svg-label">= a · 0</text>
    <rect class="proof-fiber-box" x="172" y="20" width="132" height="55" rx="3"/>
    <text x="238" y="43" text-anchor="middle" class="proof-figure-node-label">−abΣconj(vₖ)²</text><text x="238" y="63" text-anchor="middle" class="proof-figure-svg-label">= −ab · 0</text>
    <rect class="proof-fiber-box" x="46" y="116" width="228" height="44" rx="3" data-selected="true"/>
    <text x="160" y="143" text-anchor="middle" class="proof-figure-node-label">(a−b) Sₐ = 0</text>
    <rect class="proof-fiber-box" x="46" y="186" width="228" height="44" rx="3" data-selected="true"/>
    <text x="160" y="213" text-anchor="middle" class="proof-figure-node-label">a≠b ⇒ Sₐ = 0</text>"#,
        text(
            english,
            "两个消失矩汇合为纤维和",
            "Two vanishing moments yield the fiber sum"
        )
    )
}

fn sum_readout(english: bool) -> String {
    format!(
        r#"<p>{}</p>
    <ol class="proof-algebra-lines" data-fiber-total><li>(a−b)Sₐ = Σₖ F(vₖ)</li><li>= aΣₖvₖ − abΣₖconj(vₖ)²</li><li>= a·0 − ab·0 = 0</li><li>a−b≠0 ⇒ Sₐ=0</li></ol>
    <p>{}</p>
    <div class="proof-fiber-references"><button type="button" class="proof-figure-reference" data-global-scroll="proof-derivation-derive-the-first-moment">{}</button><button type="button" class="proof-figure-reference" data-global-scroll="proof-derivation-derive-the-second-moment">{}</button><button type="button" class="proof-figure-reference" data-global-scroll="proof-derivation-sum-and-cancel">{}</button></div>"#,
        text(
            english,
            "记 Sₐ=Σ_{vₖ³=a}vₖ。逐项筛选后，对全部 k 求和：",
            "Write Sₐ=Σ_{vₖ³=a}vₖ. Sum the pointwise selection over every k:"
        ),
        text(
            english,
            "第一项用第 1 步的行正交；第二项用第 2 步平方矩的共轭。两个矩各自为零，才使筛选后的纤维和为零。",
            "The first term uses row orthogonality from step 1. The second uses the conjugated square moment from step 2. Each vanishes separately, forcing the selected fiber sum to vanish."
        ),
        text(english, "第一矩从哪里来 ↑", "Source of the first moment ↑"),
        text(
            english,
            "共轭平方矩从哪里来 ↑",
            "Source of the conjugate-square moment ↑"
        ),
        text(
            english,
            "接到第 5 步的完整求和 →",
            "Continue to the full sum in step 5 →"
        )
    )
}
