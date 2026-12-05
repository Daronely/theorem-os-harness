//! Search display for catalogs that do not have the built-in interface index.
use regex::Regex;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::HashMap, sync::LazyLock};
use theoremos_library::author::Entry;

type Bilingual<'a> = (&'a str, &'a str);

#[derive(Deserialize)]
struct Text {
    zh: String,
    en: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Mathematics {
    explanations: HashMap<String, Text>,
    definition_bodies: HashMap<String, String>,
}

static MATHEMATICS: LazyLock<Mathematics> = LazyLock::new(|| {
    serde_json::from_str(include_str!(
        "../../../../../../resources/theorem-os-library/interface-mathematics.json"
    ))
    .expect("built-in installed library mathematics")
});

static IS_HYPOTHESIS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"^(?:∀|∃|¬|0\s*[<≤]|[A-Za-z0-9_]+\s*[<≤=≠])",
        r"|^(?:ConvexOn|ConcaveOn|StrictConvexOn|StrictConcaveOn|",
        r"Function\.Injective|Function\.Surjective)(?-u:\b)"
    ))
    .unwrap()
});

static WHERE_SUFFIX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\s+where\s[^\r\n\u{2028}\u{2029}]+$").unwrap());

fn closing(character: char) -> Option<char> {
    Some(match character {
        '(' => ')',
        '[' => ']',
        '{' => '}',
        '⦃' => '⦄',
        _ => return None,
    })
}

fn top_level(value: &str) -> impl Iterator<Item = (usize, char)> {
    let mut stack = Vec::new();
    value.char_indices().filter(move |&(_, character)| {
        if let Some(end) = closing(character) {
            stack.push(end);
        } else if stack.last() == Some(&character) {
            stack.pop();
        } else if stack.is_empty() {
            return true;
        }
        false
    })
}

fn split_type(value: &str) -> Option<(&str, &str)> {
    top_level(value)
        .find(|&(index, character)| character == ':' && !value[index + 1..].starts_with('='))
        .map(|(index, _)| (&value[..index], value[index + 1..].trim()))
}

fn groups(header: &str) -> impl Iterator<Item = &str> {
    let mut stack = Vec::new();
    let mut start = 0;
    header.char_indices().filter_map(move |(index, character)| {
        if let Some(end) = closing(character) {
            if stack.is_empty() {
                start = index;
            }
            stack.push(end);
        } else if stack.last() == Some(&character) {
            stack.pop();
            if stack.is_empty() {
                return Some(&header[start..index + character.len_utf8()]);
            }
        }
        None
    })
}

fn type_meaning(value: &str) -> Bilingual<'static> {
    match value {
        "ℕ" | "Nat" => return ("自然数", "natural number"),
        "ℤ" => return ("整数", "integer"),
        "ℚ" => return ("有理数", "rational number"),
        "ℝ" => return ("实数", "real number"),
        "ℂ" => return ("复数", "complex number"),
        "Prop" => return ("命题", "proposition"),
        _ => {}
    }
    for (prefix, meaning) in [
        ("Finset", ("有限集合", "finite set")),
        ("Set", ("集合", "set")),
        ("Matrix", ("矩阵", "matrix")),
        ("Submodule", ("线性子空间", "linear subspace")),
        ("Seminorm", ("半范数", "seminorm")),
        ("List", ("列表", "list")),
        ("Multiset", ("多重集合", "multiset")),
        ("Fin", ("有限下标", "finite index")),
    ] {
        if value
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.starts_with(char::is_whitespace))
        {
            return meaning;
        }
    }
    let word_end = |rest: &str| {
        !rest.starts_with(|character: char| character.is_ascii_alphanumeric() || character == '_')
    };
    if value.strip_prefix("Type").is_some_and(word_end) {
        return ("类型", "type");
    }
    if value
        .strip_prefix("Polynomial")
        .is_some_and(|rest| rest.starts_with(char::is_whitespace))
    {
        return ("多项式", "polynomial");
    }
    if value.starts_with('∀') {
        return (
            "依赖所列指标的函数",
            "dependent function over the indicated indices",
        );
    }
    if value.contains('≃') {
        return (
            "所示类型间的等价",
            "equivalence between the displayed types",
        );
    }
    for (name, meaning) in [
        (
            "Subrepresentation",
            ("表示的不变子空间", "invariant subspace of a representation"),
        ),
        ("SimpleGraph", ("简单图", "simple graph")),
        (
            "LooplessMultigraph",
            ("无自环多重图", "loopless multigraph"),
        ),
        ("Measure", ("测度", "measure")),
        ("PMF", ("概率质量函数", "probability mass function")),
    ] {
        if value
            .match_indices(name)
            .any(|(index, _)| word_end(&value[index + name.len()..]))
        {
            return meaning;
        }
    }
    if value.contains('→') {
        return (
            "具有所示定义域和值域的函数",
            "function with the displayed domain and codomain",
        );
    }
    (
        "具有所示类型的数学对象",
        "mathematical object of the displayed type",
    )
}

fn hypothesis_meaning(value: &str) -> Bilingual<'static> {
    if value.starts_with('∀') {
        return ("对所列全部指标均成立", "holds for every indicated index");
    }
    if value.starts_with('∃') {
        return (
            "存在满足此条件的对象",
            "an object satisfying this condition exists",
        );
    }
    for (needle, meaning) in [
        ("≠", ("两者不相等", "the two expressions differ")),
        (
            "≤",
            (
                "满足所示非严格界",
                "satisfies the displayed non-strict bound",
            ),
        ),
        (
            "<",
            ("满足所示严格界", "satisfies the displayed strict bound"),
        ),
        ("∈", ("属于所示集合", "belongs to the displayed set")),
        (
            "ConvexOn",
            (
                "函数在所示集合上凸",
                "the function is convex on the displayed set",
            ),
        ),
        (
            "ConcaveOn",
            (
                "函数在所示集合上凹",
                "the function is concave on the displayed set",
            ),
        ),
    ] {
        if value.contains(needle) {
            return meaning;
        }
    }
    ("要求此命题成立", "this proposition is assumed")
}

fn condition(group: &str) -> String {
    let interior = &group[group.chars().next().unwrap().len_utf8()
        ..group.len() - group.chars().next_back().unwrap().len_utf8()];
    let body = interior.trim();
    let (names, expression) = split_type(body).unwrap_or(("", body));
    if group.starts_with('[') {
        let (zh, en) = match expression.split_whitespace().next().unwrap_or("") {
            "AddCommGroup" => ("加法交换群结构", "additive commutative group structure"),
            "CommRing" => ("交换环结构", "commutative ring structure"),
            "Field" => ("域结构", "field structure"),
            "Fintype" => ("有限类型及其枚举", "finite type with an enumeration"),
            "DecidableEq" => ("可判定的相等关系", "decidable equality"),
            "NormedAddCommGroup" => ("带范数的加法交换群", "normed additive commutative group"),
            "NormedSpace" => ("赋范向量空间结构", "normed vector space structure"),
            "InnerProductSpace" => ("内积空间结构", "inner product space structure"),
            "FiniteDimensional" => ("有限维向量空间", "finite-dimensional vector space"),
            "Nonempty" => ("类型非空", "nonempty type"),
            "Finite" => ("有限类型", "finite type"),
            "Group" => ("群结构", "group structure"),
            "Semiring" => ("半环结构", "semiring structure"),
            _ => ("所示类型类条件", "the displayed typeclass condition"),
        };
        return format!("结构条件\nStructure\n{zh}\n{en}\n{expression}");
    }
    let names = names.trim();
    let (label, meaning) = if (names.starts_with('h') && !names.contains(char::is_whitespace))
        || IS_HYPOTHESIS.is_match(expression)
    {
        (("假设", "Assumption"), hypothesis_meaning(expression))
    } else {
        (("参数", "Input"), type_meaning(expression))
    };
    let separator = if names.is_empty() { "" } else { " " };
    let (zh_label, en_label) = label;
    let (zh, en) = meaning;
    format!("{zh_label}{separator}{names}\n{en_label}{separator}{names}\n{zh}\n{en}\n{expression}")
}

fn lemma_conclusion(expression: &str) -> Bilingual<'static> {
    if expression.starts_with('∃') {
        return (
            "存在满足所示性质的对象。",
            "An object with the displayed properties exists.",
        );
    }
    if expression.starts_with('∀') {
        return (
            "所示结论对给定范围内的全部对象成立。",
            "The displayed conclusion holds for every object in the indicated range.",
        );
    }
    let relations: String = top_level(expression)
        .map(|(_, character)| character)
        .filter(|&character| "↔→∧∨≤<≠=∈⊆".contains(character))
        .collect();
    for (operator, meaning) in [
        (
            '↔',
            (
                "所示两个命题等价。",
                "The two displayed propositions are equivalent.",
            ),
        ),
        (
            '→',
            (
                "由箭头左侧的条件可推出右侧命题。",
                "The condition to the left of the arrow implies the proposition to its right.",
            ),
        ),
        (
            '∧',
            (
                "所列数学性质同时成立。",
                "The displayed mathematical properties hold together.",
            ),
        ),
        (
            '∨',
            (
                "所列数学性质至少有一个成立。",
                "At least one of the displayed mathematical properties holds.",
            ),
        ),
        (
            '≤',
            (
                "在给定条件下，得到以下非严格界。",
                "Under the stated conditions, the following non-strict bound holds.",
            ),
        ),
    ] {
        if relations.contains(operator) {
            return meaning;
        }
    }
    if expression.contains(['↪', '≃']) {
        return (
            "给出所示数学对象之间的映射或等价。",
            "Gives the displayed map or equivalence between mathematical objects.",
        );
    }
    if relations.contains('≠') {
        return (
            "在给定条件下，所示两个对象不相等。",
            "Under the stated conditions, the two displayed objects differ.",
        );
    }
    if relations.contains('=') {
        return if expression.contains('∑') {
            (
                "在给定条件下，所示有限和满足此恒等式。",
                "Under the stated conditions, the displayed finite sums satisfy this identity.",
            )
        } else {
            (
                "在给定条件下，所示两个表达式相等。",
                "Under the stated conditions, the two displayed expressions are equal.",
            )
        };
    }
    for (operator, meaning) in [
        (
            '<',
            (
                "在给定条件下，得到以下严格界。",
                "Under the stated conditions, the following strict bound holds.",
            ),
        ),
        (
            '∈',
            (
                "所示对象属于给定集合。",
                "The displayed object belongs to the indicated set.",
            ),
        ),
        (
            '⊆',
            (
                "所示集合之间具有此包含关系。",
                "The displayed sets satisfy this inclusion.",
            ),
        ),
    ] {
        if relations.contains(operator) {
            return meaning;
        }
    }
    (
        "在给定条件下，以下数学命题成立。",
        "Under the stated conditions, the following mathematical proposition holds.",
    )
}

pub(super) fn interface(entry: &Entry) -> (String, Value) {
    let (header, expression) = split_type(&entry.ty).unwrap_or((&entry.ty, &entry.ty));
    let expression = MATHEMATICS
        .definition_bodies
        .get(&entry.name)
        .map(String::as_str)
        .unwrap_or_else(|| {
            WHERE_SUFFIX
                .find(expression)
                .map_or(expression, |suffix| &expression[..suffix.start()])
        });
    let conclusion_zh;
    let conclusion_en;
    let conclusion = if entry.kind == "definition" {
        let (zh, en) = type_meaning(expression);
        conclusion_zh = format!("定义一个{zh}。");
        conclusion_en = format!("Defines a {en}.");
        (conclusion_zh.as_str(), conclusion_en.as_str())
    } else {
        lemma_conclusion(expression)
    };
    let (zh, en) = MATHEMATICS
        .explanations
        .get(&entry.name)
        .map_or(conclusion, |summary| {
            (summary.zh.as_str(), summary.en.as_str())
        });
    let mut text = [
        &entry.name,
        &entry.ty,
        &entry.description,
        zh,
        en,
        conclusion.0,
        conclusion.1,
        expression,
        "",
        "",
    ]
    .join("\n");
    if entry.name == "TheoremOS.Combinatorics.LooplessMultigraph.Matching" {
        text.push_str(concat!(
            "\n参数 G\nInput G\n顶点类型 V、边类型 E 上的无自环多重图",
            "\na loopless multigraph on vertex type V and edge type E\nG : LooplessMultigraph V E"
        ));
    } else {
        for group in groups(header) {
            text.push('\n');
            text.push_str(&condition(group));
        }
    }
    (text.to_lowercase(), json!({"zh":zh,"en":en}))
}
