//! Literal name, header and documentation matching for one independent query.
use super::headers::{re, whitespace};
use regex::Regex;
use serde::Serialize;
use std::{collections::HashSet, sync::LazyLock};

fn words(text: &str) -> impl Iterator<Item = &str> {
    re!(r"[\p{L}\p{M}\p{N}]+")
        .find_iter(text)
        .map(|m| m.as_str())
}
fn stopword(word: &str) -> bool {
    matches!(
        word,
        "a" | "an"
            | "are"
            | "as"
            | "by"
            | "for"
            | "from"
            | "in"
            | "is"
            | "it"
            | "of"
            | "on"
            | "that"
            | "the"
            | "their"
            | "this"
            | "to"
            | "with"
    )
}

pub struct Query {
    pub terms: Vec<String>,
    pub doc_terms: Vec<String>,
    pub exact: String,
    pub rooted: bool,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LexicalMatch {
    pub exact_name: bool,
    pub lexical_match: bool,
    pub docs_match: bool,
    pub lexical_score: i32,
}
pub struct Surface<'a> {
    pub name: &'a str,
    pub local: &'a str,
    pub header: &'a str,
    pub context: &'a str,
    pub module: &'a str,
    pub doc: Option<&'a str>,
}
impl Query {
    pub fn new(query: &str, goal: bool) -> Result<Self, String> {
        let trimmed = query.trim_matches(whitespace);
        let name = trimmed
            .strip_prefix("#check")
            .filter(|r| r.starts_with(whitespace))
            .map_or(trimmed, |r| r.trim_start_matches(whitespace));
        let name = name.strip_prefix('@').unwrap_or(name);
        let reference = super::syntax::simple(name);
        let rooted = reference && name.starts_with("_root_.");
        let normalized = if rooted {
            &name[7..]
        } else if reference {
            name
        } else {
            query
        };
        let normalized = normalized.to_lowercase();
        let mut seen = HashSet::new();
        let terms: Vec<_> = words(&normalized)
            .filter(|term| seen.insert(*term))
            .map(str::to_owned)
            .collect();
        if (terms.is_empty() && !(goal && query.is_empty())) || query.len() > 256 {
            return Err("math_search_invalid_query".into());
        }
        let doc_terms = terms.iter().filter(|s| !stopword(s)).cloned().collect();
        Ok(Self {
            terms,
            doc_terms,
            exact: normalized.trim_matches(whitespace).to_owned(),
            rooted,
        })
    }
    /// Inputs use the lowercased search surfaces shared by every query on this declaration.
    pub fn assess(&self, surface: Surface<'_>, lexical: bool) -> LexicalMatch {
        let Surface {
            name,
            local,
            header,
            context,
            module,
            doc,
        } = surface;
        let exact_name = self.exact == name || (!self.rooted && self.exact == local);
        let mut lexical_match = lexical;
        let mut lexical_score = 0;
        for term in &self.terms {
            let weight = if name.contains(term) {
                4
            } else if header.contains(term) {
                2
            } else if context.contains(term) || module.contains(term) {
                1
            } else {
                lexical_match = false;
                0
            };
            lexical_score += weight;
        }
        let docs_match = doc.filter(|doc| !doc.is_empty()).is_some_and(|doc| {
            let lowered = doc.to_lowercase();
            let words: HashSet<_> = words(&lowered).collect();
            self.doc_terms.iter().all(|term| {
                words.contains(term.as_str())
                    || name.contains(term)
                    || header.contains(term)
                    || module.contains(term)
            }) && self
                .doc_terms
                .iter()
                .any(|term| words.contains(term.as_str()))
        });
        LexicalMatch {
            exact_name,
            lexical_match,
            docs_match,
            lexical_score,
        }
    }
}
