use serde::Deserialize;
use std::{cmp::Reverse, collections::HashMap, sync::LazyLock};

pub(super) use theoremos_library::display::{InterfaceQuery as Query, index_entry};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Topics {
    aliases: HashMap<String, Vec<String>>,
    concepts: HashMap<String, Vec<String>>,
    module_concepts: HashMap<String, Vec<String>>,
    filler: Vec<String>,
}

static TOPICS: LazyLock<Topics> = LazyLock::new(|| {
    serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../resources/theorem-os-library/search-topics.json"
    )))
    .expect("valid installed library search topics")
});

static WORDS: LazyLock<Vec<(&str, Option<&str>)>> = LazyLock::new(|| {
    let mut words = TOPICS
        .concepts
        .iter()
        .flat_map(|(concept, phrases)| {
            phrases
                .iter()
                .map(|phrase| (phrase.as_str(), Some(concept.as_str())))
        })
        .chain(TOPICS.filler.iter().map(|phrase| (phrase.as_str(), None)))
        .collect::<Vec<_>>();
    words.sort_by_key(|(phrase, _)| Reverse(phrase.len()));
    words
});

fn is_word_part(byte: u8) -> bool {
    byte.is_ascii_lowercase() || byte.is_ascii_digit()
}

/// Match the curated bilingual module topics, requiring every query term to be recognized.
pub(super) fn module_alias(name: &str, query: &str) -> bool {
    let query = query
        .to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if TOPICS
        .aliases
        .get(name)
        .is_some_and(|aliases| aliases.contains(&query))
    {
        return true;
    }
    let Some(allowed) = TOPICS.module_concepts.get(name) else {
        return false;
    };
    let mut remaining = query.as_str();
    let mut found = false;
    loop {
        remaining = remaining
            .trim_start_matches(|ch: char| ch.is_whitespace() || ",，。?？、".contains(ch));
        if remaining.is_empty() {
            return found;
        }
        let Some((tail, concept)) = WORDS.iter().find_map(|(phrase, concept)| {
            let tail = remaining.strip_prefix(phrase)?;
            let needs_boundary = phrase.bytes().next_back().is_some_and(is_word_part);
            let continues_word = tail
                .bytes()
                .next()
                .is_some_and(|byte| byte == b'_' || is_word_part(byte));
            (!needs_boundary || !continues_word).then_some((tail, *concept))
        }) else {
            return false;
        };
        if let Some(concept) = concept {
            if !allowed.iter().any(|keyword| keyword == concept) {
                return false;
            }
            found = true;
        }
        remaining = tail;
    }
}
