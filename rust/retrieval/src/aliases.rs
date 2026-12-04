//! Resolve bilingual theorem aliases against the declared name in its pinned module.
use super::headers::re;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, sync::LazyLock};
use unicode_normalization::UnicodeNormalization;

#[derive(Deserialize, Serialize)]
pub struct Alias {
    pub name: String,
    pub module: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Entry {
    names: Vec<String>,
    declarations: Vec<Alias>,
    #[serde(default)]
    chinese_description: Vec<Vec<String>>,
}

fn normalize(query: &str) -> String {
    let normalized = query.nfkd().collect::<String>().to_lowercase();
    let plain = re!(r"[\p{M}'’]").replace_all(&normalized, "");
    let collapsed = re!(r"[^\p{L}\p{N}]+").replace_all(&plain, " ");
    let trimmed = collapsed.trim();
    let name = re!(r" (?:theorem|principle|lemma)$").replace(trimmed, "");
    let mut previous_han = false;
    let mut result = String::with_capacity(name.len());
    let mut chars = name.chars().peekable();
    let han = |c: char| re!(r"^\p{Han}$").is_match(c.encode_utf8(&mut [0; 4]));
    while let Some(c) = chars.next() {
        if c == ' ' && previous_han && chars.peek().is_some_and(|c| han(*c)) {
            continue;
        }
        previous_han = han(c);
        result.push(c);
    }
    result
}

static ENTRIES: LazyLock<Vec<Entry>> = LazyLock::new(|| {
    serde_json::from_str(include_str!(
        "../../../src/math/mathlibTheoremAliasData.json"
    ))
    .unwrap()
});
static NAMES: LazyLock<HashMap<String, usize>> = LazyLock::new(|| {
    ENTRIES
        .iter()
        .enumerate()
        .flat_map(|(i, e)| e.names.iter().map(move |name| (normalize(name), i)))
        .collect()
});

pub fn find(query: &str) -> Vec<&'static Alias> {
    let name = normalize(query);
    if let Some(index) = NAMES.get(&name) {
        return ENTRIES[*index].declarations.iter().collect();
    }
    if !re!(r"\p{Han}").is_match(&name) {
        return vec![];
    }
    ENTRIES
        .iter()
        .filter(|entry| {
            !entry.chinese_description.is_empty()
                && entry
                    .chinese_description
                    .iter()
                    .all(|g| g.iter().any(|phrase| name.contains(phrase)))
        })
        .flat_map(|e| &e.declarations)
        .collect()
}
