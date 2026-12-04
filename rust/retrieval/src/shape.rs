//! Align bound names in a goal's conclusion and in a source declaration.
use super::{
    headers::{Text, re},
    notation,
    premises::Locals,
    syntax::*,
};
use regex::Regex;
use std::{
    collections::{HashMap, HashSet},
    sync::LazyLock,
};

pub(super) const RELATIONS: &[(&str, &str)] = &[
    ("=", "Eq"),
    ("≠", "Ne"),
    ("<", "LT.lt"),
    (">", "GT.gt"),
    ("≤", "LE.le"),
    ("≥", "GE.ge"),
    ("<=", "LE.le"),
    (">=", "GE.ge"),
    ("∈", "Membership.mem"),
    ("⊆", "Subset"),
    ("⊇", "Superset"),
    ("⊂", "SSubset"),
    ("⊃", "SSuperset"),
    ("∣", "Dvd.dvd"),
    ("∧", "And"),
    ("∨", "Or"),
    ("↔", "Iff"),
    ("<->", "Iff"),
    ("¬", "Not"),
];
pub(super) fn relation(s: &str) -> Option<&'static str> {
    RELATIONS
        .iter()
        .find_map(|(op, name)| (*op == s).then_some(*name))
}
fn alias(s: &str) -> Option<&'static str> {
    match s {
        "ℕ" => Some("Nat"),
        "ℤ" => Some("Int"),
        "ℚ" => Some("Rat"),
        "ℝ" => Some("Real"),
        "ℂ" => Some("Complex"),
        _ => None,
    }
}
fn wide(s: &str) -> bool {
    matches!(
        s,
        "→" | "->"
            | "∃"
            | "exists"
            | "∀"
            | "forall"
            | "if"
            | "match"
            | "fun"
            | "let"
            | "show"
            | "by"
            | "do"
    )
}
fn identifier(s: &str) -> bool {
    re!(r"^[\p{L}_]").is_match(s)
}
fn identifiers(s: &str) -> impl Iterator<Item = &str> {
    re!(r"[\p{L}_][\p{L}\p{M}\p{N}_'.]*")
        .find_iter(s)
        .map(|m| m.as_str())
}
#[derive(PartialEq, Eq)]
pub(super) enum LocalType {
    Parameter,
    Compound,
    Named(String),
}
pub(super) struct Shape {
    pub head: Option<String>,
    pub terms: HashSet<String>,
    pub anchors: Vec<String>,
    pub pattern: Vec<String>,
    pub types: Vec<Option<LocalType>>,
    pub tokens: Vec<String>,
    pub locals: Locals,
    pub local_context: String,
    pub can_reverse: bool,
}
fn bindings(scope: &str) -> (HashSet<String>, HashMap<String, (String, bool)>) {
    let mut bound = HashSet::new();
    let mut types = HashMap::new();
    for m in
        re!(r"(?:^|[\n({⦃∀∃])\s*([\p{L}\p{M}\p{N}_'\s]+?)\s*:\s*([\p{L}_][\p{L}\p{M}\p{N}_'.]*)?")
            .captures_iter(scope)
    {
        let bare = re!(r"^[ \t]*(?:[)\]}⦄,\r\n]|$)").is_match(&scope[m.get(0).unwrap().end()..]);
        for name in identifiers(&m[1]) {
            bound.insert(name.into());
            if let Some(head) = m.get(2) {
                types.insert(name.into(), (head.as_str().into(), bare));
            }
        }
    }
    for m in re!(r"(?:[∀∃]|(?-u:\b)forall)\s+([\p{L}\p{M}\p{N}_'\s]+?)\s*,").captures_iter(scope)
    {
        bound.extend(identifiers(&m[1]).map(str::to_owned));
    }
    (bound, types)
}
fn bound_header(terms: Vec<String>, bound: &mut HashSet<String>) -> Vec<String> {
    let Some(colon) = top(&terms).into_iter().find(|i| terms[*i] == ":") else {
        return vec![];
    };
    let prefix = &terms[..colon];
    let indexes = top(prefix);
    for pair in indexes.windows(2) {
        let (start, end) = (pair[0], pair[1]);
        if prefix[start] == "("
            && prefix[end] == ")"
            && prefix[start + 1..end]
                .iter()
                .all(|s| simple(s) && !s.contains('.'))
        {
            bound.extend(prefix[start + 1..end].iter().cloned());
        }
    }
    terms[colon + 1..].to_vec()
}
fn reverse_at(terms: &[String], i: usize, operator: &str) -> Vec<String> {
    [&terms[i + 1..], &[operator.into()], &terms[..i]].concat()
}
pub(super) fn shape(
    source: &str,
    context: &str,
    declaration: bool,
    reverse: bool,
    shadowed_abs: bool,
) -> Shape {
    let text = Text::new(source);
    let clean = text.context(0..source.len());
    let scope = if context.is_empty() {
        clean.clone()
    } else {
        format!(
            "{}\n{clean}",
            re!(r"(?m)^open\s.*$").replace_all(context, "")
        )
    };
    let (mut bound, local_types) = bindings(&scope);
    let marker = clean
        .rfind('⊢')
        .map(|i| (i, 3))
        .into_iter()
        .chain(clean.rfind("|-").map(|i| (i, 2)))
        .max();
    let target = marker.map_or(clean.as_str(), |(i, n)| &clean[i + n..]);
    let mut terms = tokens(target);
    if declaration {
        terms = bound_header(terms, &mut bound);
    }
    let mut terms = notation::normalize(
        conclusion(&terms, |_, _| {}).0.to_vec(),
        bound.contains("Set"),
        bound.contains("abs") || shadowed_abs,
    );
    let (mut binders, mut memberships) = notation::binders(&terms);
    let outer = |terms: &[String], members: &HashSet<usize>| {
        top(terms)
            .into_iter()
            .filter(|i| !members.contains(i))
            .collect::<Vec<_>>()
    };
    let mut indexes = outer(&terms, &memberships);
    let relations: Vec<_> = indexes
        .iter()
        .copied()
        .filter(|i| relation(&terms[*i]).is_some())
        .collect();
    let equivalences: Vec<_> = relations
        .iter()
        .copied()
        .filter(|i| relation(&terms[*i]) == Some("Iff"))
        .collect();
    let symmetry = match (&equivalences[..], &relations[..]) {
        ([index], _) => Some(*index),
        (_, [index]) if terms[*index] == "=" => Some(*index),
        _ => None,
    };
    let can_reverse = symmetry.is_some_and(|i| i > 0 && i + 1 < terms.len())
        && !indexes.iter().any(|i| wide(&terms[*i]));
    if reverse && can_reverse {
        let i = symmetry.unwrap();
        terms = reverse_at(&terms, i, &terms[i]);
        (binders, memberships) = notation::binders(&terms);
        indexes = outer(&terms, &memberships);
    }
    if let [i] = relations[..]
        && !matches!(terms.first().map(String::as_str), Some("∃" | "exists"))
        && i > 0
        && i + 1 < terms.len()
    {
        if terms[i] == "<=" {
            terms[i] = "≤".into();
        } else if let Some(forward) = reversed(&terms[i]) {
            terms = reverse_at(&terms, i, forward);
            (binders, memberships) = notation::binders(&terms);
            indexes = outer(&terms, &memberships);
        }
    }
    let strongest = ["↔", "<->", "∨", "∧", "¬"]
        .into_iter()
        .find(|op| indexes.iter().any(|i| terms[*i] == *op));
    let head = if matches!(terms.first().map(String::as_str), Some("∃" | "exists")) {
        Some("Exists".into())
    } else if let Some(op) = strongest {
        relation(op).map(str::to_owned)
    } else {
        indexes
            .iter()
            .find_map(|i| relation(&terms[*i]).map(str::to_owned))
            .or_else(|| {
                indexes
                    .iter()
                    .map(|i| &terms[*i])
                    .find(|t| identifier(t) && !bound.contains(*t))
                    .cloned()
            })
    };
    let all_terms = identifiers(&scope)
        .filter(|s| {
            !bound.contains(*s)
                && !matches!(
                    *s,
                    "variable" | "open" | "scoped" | "Type" | "Prop" | "Sort" | "forall"
                )
        })
        .flat_map(|s| alias(s).unwrap_or(s).split('.'))
        .filter(|s| !bound.contains(*s))
        .map(str::to_owned)
        .collect();
    let beginnings: HashMap<_, _> = binders.values().map(|b| (b.body_start, b)).collect();
    let mut active: Vec<(&notation::Binder, i32)> = vec![];
    let mut depth = 0;
    let mut locals = HashMap::new();
    let mut types = vec![];
    let mut pattern = vec![];
    let mut leaves = HashSet::new();
    for (i, t) in terms.iter().enumerate() {
        if let Some(b) = beginnings.get(&i) {
            active.push((b, depth));
        }
        if opening(t) {
            depth += 1;
        } else if closing(t) {
            depth -= 1;
        }
        while active.last().is_some_and(|(_, d)| {
            *d > depth
                || (*d == depth
                    && (t == "∂" || (!memberships.contains(&i) && relation(t).is_some())))
        }) {
            active.pop();
        }
        if let Some(b) = binders.get(&i) {
            pattern.push(b.local.clone());
            continue;
        }
        if let Some(word) = match t.as_str() {
            "√" => Some("sqrt"),
            "#" => Some("card"),
            _ => None,
        } {
            pattern.push(word.into());
            continue;
        }
        let mut parts = t.split('.');
        let first = parts.next().unwrap_or("");
        let fields: Vec<_> = parts.collect();
        if !declaration && !fields.is_empty() && !bound.contains(first) && simple(t) {
            leaves.insert(*fields.last().unwrap());
        }
        if let Some((b, _)) = active.iter().rev().find(|(b, _)| b.name == first) {
            pattern.push(b.local.clone());
            pattern.extend(fields.iter().map(|s| s.to_string()));
        } else if bound.contains(first) {
            let next = locals.len();
            let local = locals.entry(first.to_owned()).or_insert_with(|| {
                let ty = local_types.get(first).and_then(|(head, bare)| {
                    if matches!(head.as_str(), "Type" | "Prop" | "Sort") {
                        None
                    } else if bound.contains(head) {
                        Some(if *bare {
                            LocalType::Parameter
                        } else {
                            LocalType::Compound
                        })
                    } else {
                        Some(LocalType::Named(
                            alias(head)
                                .unwrap_or_else(|| head.rsplit('.').next().unwrap())
                                .into(),
                        ))
                    }
                });
                types.push(ty);
                format!("${next}")
            });
            if let [field @ ("sqrt" | "card")] = fields[..] {
                pattern.push(field.into());
                pattern.push(local.clone());
            } else {
                pattern.push(local.clone());
                pattern.extend(fields.iter().map(|s| s.to_string()));
            }
        } else {
            pattern.push(
                alias(first)
                    .unwrap_or_else(|| fields.last().copied().unwrap_or(first))
                    .to_owned(),
            );
        }
    }
    let mut anchors = vec![];
    for t in &pattern {
        let len = t.encode_utf16().count();
        if identifier(t)
            && !bound.contains(t)
            && (len >= 4 || (len == 3 && (declaration || leaves.contains(t.as_str()))))
            && !matches!(
                t.as_str(),
                "True"
                    | "False"
                    | "Type"
                    | "Prop"
                    | "Sort"
                    | "forall"
                    | "Exists"
                    | "Iff"
                    | "Membership"
                    | "And"
                    | "Not"
            )
            && !anchors.contains(t)
        {
            anchors.push(t.clone());
        }
    }
    Shape {
        head,
        terms: all_terms,
        anchors,
        pattern: notation::normalize_union(pattern),
        types,
        tokens: terms,
        locals,
        local_context: marker.map(|(i, _)| clean[..i].into()).unwrap_or_default(),
        can_reverse,
    }
}
