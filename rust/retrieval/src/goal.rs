//! Rank a declaration by its conclusion, visible premises, and possible application direction.
use super::{
    headers::re,
    notation::ABS,
    premises,
    shape::{LocalType, RELATIONS, Shape, shape},
    specialization::Specialization,
    syntax::reversed,
};
use regex::Regex;
use serde::Serialize;
use std::{collections::HashSet, sync::LazyLock};

struct Form {
    shape: Shape,
    specialize: Specialization,
    premises: HashSet<String>,
    symmetry: bool,
}
impl Form {
    fn new(shape: Shape, symmetry: bool) -> Self {
        let specialize = Specialization::new(
            shape.pattern.clone(),
            shape.can_reverse && shape.head.as_deref() == Some("Eq"),
        );
        let premises = premises::keys(&shape.local_context, &shape.locals);
        Self {
            shape,
            specialize,
            premises,
            symmetry,
        }
    }
    fn align(&self, candidate: &Shape, header: &str, allow_substitution: bool) -> Alignment {
        let exact_pattern = self.shape.pattern == candidate.pattern;
        let substitution = if allow_substitution && !exact_pattern {
            self.specialize.match_theorem(&candidate.pattern)
        } else {
            None
        };
        let strength = if exact_pattern {
            2
        } else if substitution.is_some() {
            1
        } else {
            0
        };
        let mut score = if self.symmetry { -8 } else { 0 };
        if strength > 0 {
            let mut consistent = true;
            for (i, other) in candidate.types.iter().enumerate() {
                let index = if exact_pattern {
                    Some(i)
                } else {
                    substitution
                        .as_ref()
                        .and_then(|s| s.get(&format!("${i}")))
                        .filter(|t| t.len() == 1)
                        .and_then(|t| t[0].strip_prefix('$'))
                        .and_then(|v| v.parse::<usize>().ok())
                };
                let ty = index
                    .and_then(|p| self.shape.types.get(p))
                    .and_then(Option::as_ref);
                let strength = match (ty, other) {
                    (Some(LocalType::Parameter), Some(LocalType::Parameter)) => 2,
                    (Some(LocalType::Parameter), Some(_)) => -4,
                    (Some(LocalType::Named(a)), Some(LocalType::Named(b))) => {
                        if a == b {
                            2
                        } else {
                            -4
                        }
                    }
                    _ => 0,
                };
                consistent &= strength >= 0;
                score += strength;
            }
            if consistent && !self.premises.is_empty() {
                score += 12
                    * premises::matched(
                        header,
                        &candidate.locals,
                        &self.premises,
                        substitution.as_ref(),
                    )
                    .min(2) as i32;
            }
        }
        Alignment {
            strength,
            exact_pattern,
            specialization: substitution.is_some(),
            symmetry: self.symmetry,
            score,
        }
    }
}
struct Alignment {
    strength: i32,
    exact_pattern: bool,
    specialization: bool,
    symmetry: bool,
    score: i32,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Match {
    pub score: i32,
    pub recalls: bool,
    pub anchors: i32,
    pub exact_pattern: bool,
    pub specialization: bool,
    pub symmetry: bool,
}

pub struct Goal {
    direct: Form,
    reversed: Option<Form>,
    anchors: Vec<String>,
    symbols: Vec<String>,
    notations: HashSet<String>,
    needed: usize,
}
impl Goal {
    pub fn new(goal: &str) -> Self {
        let target = shape(goal, "", false, false, false);
        let mut anchors = target.anchors.clone();
        anchors.sort_by_key(|s| std::cmp::Reverse(s.encode_utf16().count()));
        anchors.truncate(8);
        let needed = anchors.len().min(2);
        let mut symbols = vec![];
        for (symbol, name) in RELATIONS {
            if target.head.as_deref() == Some(name)
                || reversed(symbol)
                    .and_then(super::shape::relation)
                    .is_some_and(|r| Some(r) == target.head.as_deref())
            {
                symbols.push(symbol.to_string());
            }
        }
        if target.head.as_deref() == Some("Exists") {
            symbols.push("∃".into());
        }
        let mut notations = HashSet::new();
        for (i, t) in target.tokens.iter().enumerate() {
            if t == "⁻" && target.tokens.get(i + 1).is_some_and(|s| s == "¹") {
                notations.insert("⁻¹".to_owned());
            } else if matches!(
                t.as_str(),
                ABS | "''"
                    | "⁻¹'"
                    | "∪"
                    | "∩"
                    | "⊆"
                    | "⊂"
                    | "\\"
                    | "ᶜ"
                    | "∫"
                    | "⟪"
                    | "∣"
                    | "‖"
                    | "•"
                    | "∑"
                    | "∏"
            ) {
                notations.insert(t.clone());
            }
        }
        let backwards = (target.can_reverse && (needed > 0 || !notations.is_empty()))
            .then(|| Form::new(shape(goal, "", false, true, false), true));
        Self {
            direct: Form::new(target, false),
            reversed: backwards,
            anchors,
            symbols,
            notations,
            needed,
        }
    }
    fn notation_match(&self, source: &str, raw: bool) -> bool {
        !self.notations.is_empty()
            && self.notations.iter().all(|s| {
                source.contains(s)
                    || match s.as_str() {
                        ABS if raw => source.contains('|') || source.contains("abs"),
                        "''" => source.contains("set.image"),
                        "⁻¹'" => source.contains("set.preimage"),
                        "⊆" => source.contains('⊇'),
                        "⊂" => source.contains('⊃'),
                        _ => false,
                    }
            })
    }
    pub fn may_match(&self, source: &str) -> bool {
        let Some(head) = self.direct.shape.head.as_ref() else {
            return false;
        };
        if self.needed == 0 && self.notations.is_empty() {
            return false;
        }
        if !self.symbols.is_empty()
            && !self.symbols.iter().any(|s| source.contains(s))
            && !source.contains(&head.to_lowercase())
        {
            return false;
        }
        self.notation_match(source, true)
            || (self.needed > 0
                && self
                    .anchors
                    .iter()
                    .filter(|anchor| {
                        source.contains(&anchor.to_lowercase())
                            || match anchor.as_str() {
                                "sqrt" => source.contains('√'),
                                "card" => re!(r"#[\p{L}_(]").is_match(source),
                                _ => false,
                            }
                    })
                    .take(self.needed)
                    .count()
                    == self.needed)
    }
    pub fn assess(&self, header: &str, context: &str, shadowed_abs: bool) -> Match {
        // A split high surrogate has no lexical meaning. Decode it as an unmatched punctuation token.
        let bounded =
            String::from_utf16_lossy(&header.encode_utf16().take(4000).collect::<Vec<_>>());
        let candidate = shape(&bounded, context, true, false, shadowed_abs);
        let target = &self.direct.shape;
        let head = target.head.is_some() && target.head == candidate.head;
        let anchors = self
            .anchors
            .iter()
            .filter(|s| candidate.anchors.contains(s))
            .count();
        let anchored = self.needed > 0 && anchors >= self.needed;
        let allow_sub =
            head && (anchored || self.notation_match(&candidate.tokens.join(""), false));
        let mut best = self.direct.align(&candidate, &bounded, allow_sub);
        if head
            && let Some(reversed) = &self.reversed
            && (reversed.shape.pattern == candidate.pattern || (!best.exact_pattern && allow_sub))
        {
            let alt = reversed.align(&candidate, &bounded, allow_sub);
            if alt.strength > 0 && (alt.strength, alt.score) > (best.strength, best.score) {
                best = alt;
            }
        }
        let score = if head { 8 } else { 0 }
            + best.score
            + target.terms.intersection(&candidate.terms).take(8).count() as i32;
        Match {
            score,
            recalls: head
                && (anchored
                    || (!self.notations.is_empty() && best.exact_pattern)
                    || best.specialization),
            anchors: anchors as i32,
            exact_pattern: best.exact_pattern,
            specialization: best.specialization,
            symmetry: best.symmetry,
        }
    }
}
