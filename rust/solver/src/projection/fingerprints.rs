//! Bind Lean's elaborated references to immutable committed source and its surrounding context.
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use theoremos_lean::{
    configuration::canonical_json,
    declarations::{self, Mode, whitespace},
};

fn digest(text: &str) -> String {
    format!("{:x}", Sha256::digest(text.as_bytes()))
}
struct Declaration {
    name: String,
    range: std::ops::Range<usize>,
    header: String,
    theorem: bool,
}
struct File {
    text: String,
    declarations: Vec<Declaration>,
}
#[derive(Deserialize)]
pub struct Reference {
    file: String,
    name: String,
}
pub struct Snapshot {
    files: HashMap<String, File>,
    pub context_digest: String,
    pub bytes: usize,
}
impl Snapshot {
    pub fn new(sources: Vec<(String, String)>) -> Self {
        let mut contexts = Vec::new();
        let mut files = HashMap::new();
        let mut bytes = 0;
        for (file, raw) in sources {
            let text = declarations::without_comments(&raw);
            bytes += text.len();
            let regions = declarations::scan(&text, Mode::Named);
            let mut context = text.clone();
            for r in regions.iter().rev() {
                let line = text[..r.start].rfind('\n').map_or(0, |i| i + 1);
                let keyword = text[r.start..r.body].split(whitespace).next().unwrap_or("");
                if text[line..r.start].trim_matches(whitespace).is_empty()
                    && matches!(keyword, "theorem" | "lemma" | "def" | "abbrev" | "opaque")
                {
                    context.replace_range(r.start..r.end, "");
                }
            }
            contexts.push(json!([file, context]));
            let declarations = regions
                .into_iter()
                .map(|r| Declaration {
                    name: r.name.to_owned(),
                    range: r.start..r.end,
                    header: r.declaration_type,
                    theorem: matches!(
                        text[r.start..r.body].split(whitespace).next(),
                        Some("theorem" | "lemma")
                    ),
                })
                .collect();
            files.insert(file, File { text, declarations });
        }
        Self {
            files,
            context_digest: digest(&canonical_json(&json!(contexts))),
            bytes,
        }
    }
    /// An absent generated declaration or an ambiguous suffix binds the entire file.
    pub fn inputs(
        &self,
        root: &Reference,
        refs: &[Reference],
        statement_only: bool,
        typed_root: bool,
    ) -> Option<Vec<Value>> {
        let mut out = serde_json::Map::new();
        if !self.files.contains_key(&root.file) {
            return None;
        }
        for item in (!typed_root).then_some(root).into_iter().chain(refs) {
            let file = self.files.get(&item.file)?;
            let mut matches = file.declarations.iter().filter(|d| {
                item.name == d.name
                    || item
                        .name
                        .strip_suffix(&d.name)
                        .is_some_and(|prefix| prefix.ends_with('.'))
            });
            let region = matches.next().filter(|_| matches.next().is_none());
            let mut input = json!({"file":item.file});
            let mut name = "";
            let text = if let Some(region) = region {
                name = &region.name;
                input["name"] = json!(name);
                let root_match = item.file == root.file && item.name == root.name;
                if statement_only && (region.theorem || root_match) {
                    &region.header
                } else {
                    &file.text[region.range.clone()]
                }
            } else {
                &file.text
            };
            input["digest"] = json!(digest(text));
            out.insert(format!("{}\0{name}", item.file), input);
        }
        Some(out.into_values().collect())
    }
}
