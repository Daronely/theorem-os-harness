use crate::markup_text::text;

pub(super) fn explanation(stage: &str, english: bool, output: i32, better: i32) -> String {
    match stage {
        "initial" => concat_stage(
            r#"<p class="proof-figure-equation" data-truffet-row="0">0 ≤ max(w₀,w₁)</p><p class="proof-figure-equation" data-truffet-row="1">max(1+w₁,−2) ≤ w₀</p>"#,
            text(
                english,
                "第二条给出 w₀≥1+w₁。若 w₀<0，第一条迫使 w₁≥0，与第二条冲突。因此两条约束等价于绿色区域 w₀≥max(0,1+w₁)，原目标为 w₀。",
                "The second row gives w₀≥1+w₁. If w₀<0, the first row forces w₁≥0, contradicting the second. Thus the original constraints describe the green region w₀≥max(0,1+w₁), with objective w₀.",
            ),
        ),
        "first" => concat_stage(
            r#"<p class="proof-figure-equation" data-truffet-substitution>w₁=w₂=0</p><p data-truffet-row="0">0 ≤ max(w₀,0)</p><p data-truffet-row="1">max(1+0,−2)=1 ≤ w₀</p>"#,
            text(
                english,
                "唯一允许的 (行,变量)=(0,1) 用 lowerForm=w₂ 消去变量 1。第一条自动成立并被清理，middle 只剩 w₀≥1，目标仍为 w₀。将 middle 与这次选择保存的代回式 w₁=0 一起放回原坐标，得到陶土色半直线。",
                "The unique eligible (row,variable)=(0,1) eliminates variable 1 using lowerForm=w₂. The first row is removed as automatic; middle retains only w₀≥1, with objective w₀. Lifting middle back to the original coordinates with the saved reconstruction choice w₁=0 gives the terracotta ray.",
            ),
        ),
        "second" => concat_stage(
            r#"<p class="proof-figure-equation" data-truffet-substitution>w₀=1+w₂=1</p><p data-truffet-row="0">0 ≤ max(1,0)=1</p><p data-truffet-row="1">max(1+0,−2)=1 ≤ 1</p>"#,
            text(
                english,
                "现在唯一允许的 (行,变量)=(1,0) 用 lowerForm=1+w₂ 消去变量 0。剩余约束化为 1≤1 而被清理，目标变为 1+w₂=1。两行都已清空，参考列均满足 ⊥≤⊥，所以 stop 成立。按两次代换重建得到输出 (1,0,0)，它也满足这两条原约束。",
                "The sole eligible (row,variable)=(1,0) eliminates variable 0 using lowerForm=1+w₂. The remaining row becomes 1≤1 and is removed; the objective becomes 1+w₂=1. Both rows are now null, so their reference columns satisfy ⊥≤⊥, establishing stop. Reconstructing the substitutions gives output (1,0,0), which also satisfies the two original constraints.",
            ),
        ),
        "compare" => format!(
            r#"<p><strong>{} <span data-truffet-output>(1,0,0)</span></strong></p>
      <p data-truffet-output-row="0">0 ≤ max(1,0)=1</p><p data-truffet-output-row="1">max(1+0,−2)=1 ≤ 1</p>
      <p class="proof-figure-equation">c_initial(output)=<span data-truffet-output-cost>{output}</span><br>c_final(output)={output}</p>
      <p><strong>{} <span data-truffet-better>(0,−1,0)</span></strong></p>
      <p data-truffet-better-row="0">0 ≤ max(0,−1)=0</p><p data-truffet-better-row="1">max(1−1,−2)=0 ≤ 0</p>
      <p class="proof-figure-equation">c_initial(better)=<span data-truffet-better-cost>{better}</span> &lt; {output}</p><p>{}</p>"#,
            text(english, "执行输出", "Execution output"),
            text(
                english,
                "另一个原可行点",
                "Another originally feasible point"
            ),
            text(
                english,
                "两点都满足同一个原系统。原目标只读取 w₀，因此成本 0<1，差值为 1。这就证明这次合法、有限且终止的执行给出了非最优输出。",
                "Both points satisfy the same original system. Its objective reads w₀, so their costs satisfy 0<1 with a gap of one. This legal finite execution terminates with a nonoptimal output."
            )
        ),
        _ => unreachable!("checked stage"),
    }
}

fn concat_stage(calculation: &str, explanation: &str) -> String {
    format!("{calculation}<p>{explanation}</p>")
}
