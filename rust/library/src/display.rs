//! Search text generated for the built-in pinned catalog. Other releases use their own metadata.
use super::terms::{re, reference};
use icu_segmenter::WordSegmenter;
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, sync::LazyLock};
use unicode_normalization::UnicodeNormalization;
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Display {
    catalog_digest: String,
    modules: HashMap<String, DisplayModule>,
}
#[derive(Deserialize)]
struct DisplayModule {
    sha256: String,
    entries: HashMap<String, DisplayEntry>,
}
#[derive(Deserialize)]
pub struct DisplayEntry {
    pub text: String,
    pub summary: DisplaySummary,
}
#[derive(Deserialize, Serialize)]
pub struct DisplaySummary {
    pub zh: String,
    pub en: String,
}
static INDEX: LazyLock<Display> = LazyLock::new(|| {
    serde_json::from_str(include_str!(
        "../../../resources/theorem-os-library/search-data.json"
    ))
    .unwrap()
});

impl Display {
    fn entry(&self, file: &str, digest: &str, name: &str) -> Option<&DisplayEntry> {
        self.modules
            .get(file)
            .filter(|module| module.sha256 == digest)?
            .entries
            .get(name)
    }
}

/// Read generated display metadata only when both the catalog and module match.
pub fn index_entry(
    catalog_digest: &str,
    file: &str,
    digest: &str,
    name: &str,
) -> Option<&'static DisplayEntry> {
    (catalog_digest == INDEX.catalog_digest)
        .then(|| INDEX.entry(file, digest, name))
        .flatten()
}

fn tokenize(text: &str) -> Vec<String> {
    let s: String = text.nfc().collect();
    let s = re!(r"([a-z0-9])([A-Z])").replace_all(&s, "$1 $2");
    let s = re!(r"([A-Z]+)([A-Z][a-z])")
        .replace_all(&s, "$1 $2")
        .to_lowercase()
        .replace('’', "'");
    let s = re!(r"(?-u:\b)([a-z]+)'s(?-u:\b)").replace_all(&s, "$1");
    let s = re!(r"帕[塞斯]瓦尔").replace_all(&s, " parseval ");
    let s = re!(r"傅[里立]叶").replace_all(&s, " fourier ");
    let s = s.replace("平方和", " square sum ");
    let s = re!(r"平方|(?-u:\b)(?:squares?|squared)(?-u:\b)").replace_all(&s, " square ");
    let s = re!(r"平均值|(?-u:\b)(?:mean|average)s?(?-u:\b)").replace_all(&s, " average ");
    let s = re!(r"等于|(?-u:\b)(?:equals?|equalled)(?-u:\b)|=").replace_all(&s, " equal ");
    let s = re!(r"系数|(?-u:\b)coefficients?(?-u:\b)").replace_all(&s, " coeff ");
    let s = re!(r"(?-u:\b)sums(?-u:\b)").replace_all(&s, " sum ");
    let s = re!(r"(?-u:\b)functions?(?-u:\b)").replace_all(&s, " 函数 ");
    re!(r"[a-z0-9]+|\p{Script=Han}+")
        .find_iter(&s)
        .map(|v| v.as_str().to_string())
        .collect()
}

pub struct InterfaceQuery {
    literal: Vec<String>,
    natural: Vec<String>,
    reference: Option<(String, bool)>,
}

impl InterfaceQuery {
    pub fn new(query: &str) -> Self {
        let literal = query
            .trim()
            .to_lowercase()
            .split_whitespace()
            .map(str::to_owned)
            .collect::<Vec<_>>();
        let mut natural = Vec::new();
        let segment = WordSegmenter::new_dictionary(Default::default());
        for token in tokenize(query) {
            let pieces = if re!(r"\p{Script=Han}").is_match(&token) {
                let offsets = segment.segment_str(&token).collect::<Vec<_>>();
                offsets
                    .windows(2)
                    .map(|window| &token[window[0]..window[1]])
                    .collect()
            } else {
                vec![token.as_str()]
            };
            for part in pieces {
                if !matches!(
                    part,
                    "a" | "an"
                        | "the"
                        | "of"
                        | "to"
                        | "for"
                        | "with"
                        | "in"
                        | "on"
                        | "by"
                        | "and"
                        | "or"
                        | "is"
                        | "are"
                        | "its"
                        | "their"
                        | "find"
                        | "show"
                        | "prove"
                        | "how"
                        | "please"
                        | "does"
                        | "gives"
                        | "give"
                        | "theorem"
                        | "lemma"
                        | "identity"
                        | "的"
                        | "了"
                        | "请"
                        | "求"
                        | "怎样"
                        | "如何"
                        | "怎么"
                        | "定理"
                        | "恒等式"
                ) && !natural.iter().any(|s| s == part)
                {
                    natural.push(part.to_owned())
                }
            }
        }
        let han = re!(r"\p{Script=Han}").is_match(query);
        if natural.len() > 24
            || !(natural.len() >= 2 && (han || literal.len() >= 2)
                || natural.len() == 1 && han && !re!(r"\p{Script=Han}").is_match(&natural[0]))
        {
            natural.clear()
        }
        Self {
            literal,
            natural,
            reference: reference(query).map(|(s, r)| (s.to_lowercase(), r)),
        }
    }

    /// Rank exact Lean references above literal text matches and then natural language matches.
    pub fn score(&self, text: &str, name: &str) -> u8 {
        let name = name.to_lowercase();
        let short = name.rsplit('.').next().unwrap();
        if self
            .reference
            .as_ref()
            .is_some_and(|(r, root)| r == &name || !*root && r == short)
            || self.natural.len() == 1 && self.natural[0] == short
        {
            return 3;
        }
        let lower = text.to_lowercase();
        if self.literal.iter().all(|s| lower.contains(s)) {
            return 2;
        }
        if self.natural.is_empty() {
            return 0;
        }
        let words = tokenize(text);
        u8::from(self.natural.iter().all(|s| {
            if re!(r"\p{Script=Han}").is_match(s) {
                words.iter().any(|word| word.contains(s))
            } else {
                words.contains(s)
            }
        }))
    }
}

pub(super) struct Query<'a> {
    interface: InterfaceQuery,
    index: &'a Display,
}

impl Query<'_> {
    pub fn new(query: &str, digest: &str) -> Option<Self> {
        if digest != INDEX.catalog_digest || query.trim().is_empty() {
            return None;
        }
        Some(Self {
            interface: InterfaceQuery::new(query),
            index: &INDEX,
        })
    }

    pub fn score(&self, file: &str, digest: &str, name: &str) -> u32 {
        self.index
            .entry(file, digest, name)
            .map_or(0, |entry| self.interface.score(&entry.text, name).into())
    }
}
