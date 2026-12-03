//! Match mathematical descriptions to independent concepts in a declaration.
use super::{
    headers::re,
    syntax::{conclusion, simple, tokens, top},
};
use regex::Regex;
use serde::Deserialize;
use std::{collections::HashSet, sync::LazyLock};

#[derive(Deserialize)]
struct Words {
    prose: String,
    lean: Vec<String>,
}
struct Concept {
    prose: Regex,
    lean: Vec<String>,
}
fn pattern(source: &str) -> Regex {
    Regex::new(&format!("(?i){}", source.replace(r"\b", r"(?-u:\b)"))).unwrap()
}
static THESAURUS: LazyLock<Vec<Concept>> = LazyLock::new(|| {
    let words: Vec<Words> =
        serde_json::from_str(include_str!("../../../src/math/mathSearchConceptData.json")).unwrap();
    words
        .into_iter()
        .map(|w| Concept {
            prose: pattern(&w.prose),
            lean: w.lean,
        })
        .collect()
});

fn lean_words(s: &str) -> impl Iterator<Item = &str> {
    re!(r"ᵐ|ᵀ|[\p{L}\p{M}\p{N}]+|''|[∘∪∩⊆⊇#∫*+≤‖⟪√-]")
        .find_iter(s)
        .map(|m| m.as_str())
}

fn matches(source: &str, query: &str) -> bool {
    // Used only when building a query, before the declaration scan.
    pattern(source).is_match(query)
}

struct Projection {
    compound: usize,
    operator: &'static str,
    operand: usize,
}
impl Projection {
    fn new(query: &str) -> Option<Self> {
        let split = pattern(r"包含于|\b(?:is a subset of|(?:is )?contained in)\b");
        let sides: Vec<_> = split.split(query).collect();
        if sides.len() != 2 || matches(r"不包含|并非|不是|\b(?:not|unless|if)\b", query) {
            return None;
        }
        let op = pattern(r"并集|交集|\b(?:union|intersection)\b");
        let ordinal = pattern(r"第([一二])个(?:有限)?集|\b(first|second) (?:finite )?set\b");
        for compound in [0, 1] {
            let ordinal: Vec<_> = ordinal.captures_iter(sides[1 - compound]).collect();
            let operations: Vec<_> = op.find_iter(sides[compound]).collect();
            if ordinal.len() != 1 || operations.len() != 1 || op.is_match(sides[1 - compound]) {
                continue;
            }
            let first = ordinal[0].get(1).is_some_and(|s| s.as_str() == "一")
                || ordinal[0]
                    .get(2)
                    .is_some_and(|s| s.as_str().eq_ignore_ascii_case("first"));
            let union = matches(r"并集|union", operations[0].as_str());
            return Some(Self {
                compound,
                operator: if union { "∪" } else { "∩" },
                operand: if first { 0 } else { 2 },
            });
        }
        None
    }
    fn aligned(&self, terms: &[String]) -> bool {
        if terms.len() != 5 {
            return false;
        }
        let Some(rel) = terms.iter().position(|s| matches!(s.as_str(), "⊆" | "⊇")) else {
            return false;
        };
        let mut sides = [&terms[..rel], &terms[rel + 1..]];
        if terms[rel] == "⊇" {
            sides.reverse();
        }
        let [a, op, b] = sides[self.compound] else {
            return false;
        };
        sides[1 - self.compound].len() == 1
            && op == self.operator
            && simple(a)
            && simple(b)
            && a != b
            && sides[self.compound][self.operand] == sides[1 - self.compound][0]
    }
}

pub struct Concepts {
    groups: Vec<Vec<&'static str>>,
    projection: Option<Projection>,
    iff: bool,
    order: bool,
    equality: bool,
    integral: bool,
    ae: bool,
    ae_eq: bool,
    ae_order: bool,
    subset: bool,
    inner: bool,
    finset: bool,
    sum_mentions: Vec<(usize, &'static [String])>,
}
impl Concepts {
    pub fn new(query: &str) -> Option<Self> {
        let matched: Vec<_> = THESAURUS
            .iter()
            .filter(|c| c.prose.is_match(query))
            .collect();
        if matched.len() < 2 {
            return None;
        }
        if !re!(r"\p{Han}").is_match(query) {
            let mut text = query.to_owned();
            for concept in &matched {
                text = concept.prose.replace_all(&text, " ").into_owned();
            }
            let generic = pattern(
                r"\b(?:a|an|the|of|to|in|on|is|are|at|for|by|or|and|its|their|every|any|under|two|equal|equals|one|sets?|subsets?|maps?|functions?|inequality|if|only|be|show|that|can|written|as|express|which|with|taking|produces|results)\b",
            );
            if re!(r"(?i-u)[a-z]{3,}")
                .find_iter(&generic.replace_all(&text, ""))
                .count()
                >= matched.len()
            {
                return None;
            }
        }
        let projection = Projection::new(query);
        let mut groups = vec![];
        for concept in &matched {
            let mut words: Vec<_> = concept.lean.iter().map(String::as_str).collect();
            if projection.is_some() && words.contains(&"⊆") {
                words.push("⊇");
            }
            if !groups.contains(&words) {
                groups.push(words);
            }
        }
        let contains = |s: &str| groups.iter().any(|g| g.contains(&s));
        let iff = matches(r"当且仅当|充要条件|\bif and only if\b", query);
        let equality = matches(
            r"等于|相等|线性组合|\b(?:equals?|equal to|linear combination)\b",
            query,
        );
        let order = matches(
            r"至多|不超过|小于等于|有序|柯西[–— -]?施瓦茨|\b(?:at most|no greater than|does not exceed|less than or equal|ordered|cauchy[–— -]+schwarz)\b",
            query,
        );
        let ae_eq = matches(
            r"几乎处处\s*相等|\b(?:equal almost everywhere|almost everywhere equal)\b",
            query,
        );
        let ae_order = matches(
            r"几乎处处\s*(?:有序|不超过|小于等于)|\b(?:ordered almost everywhere|almost everywhere ordered)\b",
            query,
        );
        let inner = contains("‖") && matches(r"内积|\binner products?\b", query);
        let mut sum_mentions = vec![];
        if let Some(eq) = pattern(r"等于|相等|\bequals?\b").find(query) {
            let lhs = &query[..eq.start()];
            if matches(r"相加|之和|\b(?:plus|sum)\b", lhs) {
                for concept in &matched {
                    let positions: Vec<_> = concept.prose.find_iter(lhs).collect();
                    if let [pos] = positions[..] {
                        sum_mentions.push((pos.start(), concept.lean.as_slice()));
                    }
                }
            }
        }
        Some(Self {
            projection,
            iff,
            order,
            equality,
            ae_eq,
            ae_order,
            inner,
            integral: contains("∫"),
            ae: contains("ᵐ"),
            subset: contains("⊆"),
            finset: contains("finset"),
            sum_mentions,
            groups,
        })
    }

    pub fn may_match(&self, text: &str) -> bool {
        self.groups
            .iter()
            .all(|g| g.iter().any(|t| text.contains(t)))
    }
    fn relation_score(&self, terms: &[String]) -> i32 {
        let outer = top(terms);
        let has = |t: &str| outer.iter().any(|i| terms[*i] == t);
        let iff = has("↔") || has("<->");
        let equality = has("=") && !has("ᵐ");
        let order = ["≤", "≥", "<=", ">="].iter().any(|t| has(t)) && !has("ᵐ");
        if self.iff {
            if iff {
                16 + if self.equality && equality { 6 } else { 0 }
            } else {
                -12
            }
        } else if self.order {
            if order && !iff { 16 } else { -12 }
        } else if self.equality {
            if equality && !iff { 16 } else { -12 }
        } else {
            0
        }
    }
    fn summands_aligned(&self, terms: &[String]) -> bool {
        if self.sum_mentions.len() < 2 {
            return false;
        }
        let outer = top(terms);
        let Some(eq) = outer.iter().copied().find(|i| terms[*i] == "=") else {
            return false;
        };
        let plus: Vec<_> = outer
            .iter()
            .copied()
            .filter(|i| *i < eq && terms[*i] == "+")
            .collect();
        let [plus] = plus[..] else { return false };
        if outer
            .iter()
            .any(|i| matches!(terms[*i].as_str(), "↔" | "<->"))
        {
            return false;
        }
        let left_text = terms[..plus].join(" ");
        let left: HashSet<_> = lean_words(&left_text).collect();
        let right_text = terms[plus + 1..eq].join(" ");
        let right: HashSet<_> = lean_words(&right_text).collect();
        let offsets = |a: &HashSet<&str>, b: &HashSet<&str>| {
            self.sum_mentions
                .iter()
                .filter(|(_, g)| {
                    g.iter().any(|s| a.contains(s.as_str()))
                        && !g.iter().any(|s| b.contains(s.as_str()))
                })
                .map(|(pos, _)| *pos)
                .collect::<Vec<_>>()
        };
        let first = offsets(&left, &right);
        let second = offsets(&right, &left);
        first
            .iter()
            .max()
            .zip(second.iter().min())
            .is_some_and(|(a, b)| a < b)
    }
    pub fn score(&self, name: &str, header: &str, context: &str) -> i32 {
        let parts: Vec<_> = name.split('.').collect();
        let local: Vec<_> = lean_words(parts.last().unwrap()).collect();
        let name_words: HashSet<_> = lean_words(name).collect();
        let header_words: HashSet<_> = lean_words(header).collect();
        let context_words: HashSet<_> = lean_words(context).collect();
        let mut primary = HashSet::new();
        let mut named = HashSet::new();
        let mut score = 0;
        for group in &self.groups {
            let n = group.iter().copied().find(|s| name_words.contains(s));
            let h = group.iter().copied().find(|s| header_words.contains(s));
            if let Some(word) = n.or(h) {
                primary.insert(word);
                let l = group.iter().copied().find(|s| local.contains(s));
                if let Some(word) = l {
                    named.insert(word);
                }
                score += if l.is_some() || (n.is_some() && h.is_some()) {
                    10
                } else if h.is_some() {
                    7
                } else {
                    3
                };
            } else if !group.iter().any(|s| context_words.contains(s)) {
                return 0;
            }
        }
        if primary.len() < 2.max(self.groups.len() - 1) {
            return 0;
        }
        if self.iff
            || self.order
            || self.equality
            || self.integral
            || self.ae
            || self.subset
            || self.inner
        {
            let terms = tokens(header);
            if let Some(colon) = top(&terms).into_iter().find(|i| terms[*i] == ":") {
                let (ending, start) = conclusion(&terms[colon + 1..], |_, _| {});
                let premises = &terms[..colon + 1 + start];
                score += self.relation_score(ending);
                if self.projection.as_ref().is_some_and(|p| p.aligned(ending)) {
                    score += 24;
                    let family = if self.finset { "finset" } else { "set" };
                    if parts[0] == family || header_words.contains(family) {
                        score += 6;
                    }
                }
                if self.summands_aligned(ending) {
                    score += 1;
                }
                if self.integral && ending.iter().any(|t| t == "∫") {
                    score += 9;
                }
                if self.ae && premises.iter().any(|t| t == "ᵐ") {
                    score += 8;
                    if premises.windows(2).any(|w| {
                        w[1] == "ᵐ"
                            && ((self.ae_eq && w[0] == "=") || (self.ae_order && w[0] == "≤"))
                    }) {
                        score += 12;
                    }
                }
                if self.subset
                    && premises
                        .windows(3)
                        .any(|w| w[1] == "⊆" && ending.contains(&w[0]) && ending.contains(&w[2]))
                {
                    score += 9;
                }
                if self.inner && context_words.contains("innerproductspace") {
                    score += 6;
                }
                if self.inner && re!(r"^‖\s*⟪[^⟫]*⟫\s*‖\s*≤").is_match(&ending.join(" "))
                {
                    score += 8;
                }
            }
        }
        1.max(
            score + 5 * self.groups.len() as i32
                - 5 * (local.len() - named.len()) as i32
                - 5 * (parts.len() - 1) as i32,
        )
    }
}
