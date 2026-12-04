//! Conservative candidate admission shared by the offline First Proof commands.
use regex::Regex;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::HashSet, sync::LazyLock};
use theoremos_lean::declarations::{self, Mode, whitespace};

static TOKENS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[\p{L}\p{M}\p{N}_']+|\?|#").unwrap());
static NAME: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[\p{L}_][\p{L}\p{M}\p{N}_'?!]*(?:\.[\p{L}_][\p{L}\p{M}\p{N}_'?!]*)*$").unwrap()
});
pub fn simple_name(name: &str) -> bool {
    NAME.is_match(name)
}
pub fn targets(source: &str) -> Result<Value, String> {
    if source.is_empty()
        || source.len() > 2 << 20
        || source.bytes().any(|b| matches!(b,0..=8|11|12|14..=31|127))
    {
        return Err("first_proof_formalization_source_invalid".into());
    }
    let cleaned = declarations::masked(source);
    let mut declarations_found = Vec::new();
    let mut holes = Vec::new();
    for token in TOKENS.find_iter(&cleaned) {
        match token.as_str() {
            "axiom" | "constant" | "sorryAx" | "unsafe" | "initialize" | "builtin_initialize"
            | "macro" | "elab" | "syntax" | "example" | "opaque" | "set_option" | "#" => {
                return Err("first_proof_formalization_unsupported_declaration".into());
            }
            "theorem" | "lemma" => declarations_found.push(token.start()),
            "sorry" | "admit" | "?" => holes.push(token.start()),
            "_" if !cleaned[..token.start()].ends_with('.')
                && !cleaned[token.end()..].starts_with('.') =>
            {
                holes.push(token.start())
            }
            _ => (),
        }
    }
    let regions = declarations::scan(source, Mode::Named);
    let scoped = declarations::qualified_names(source, &regions);
    let mut names = HashSet::new();
    let targets: Vec<_> = regions.iter().filter(|r| r.kind == "theorem").collect();
    if targets.is_empty() || regions.len() > 256 {
        return Err("first_proof_formalization_targets_missing".into());
    }
    if !scoped
        .iter()
        .all(|n| simple_name(n) && names.insert(n.rsplit('.').next().unwrap()))
    {
        return Err("first_proof_formalization_declarations_ambiguous".into());
    }
    if !declarations_found
        .into_iter()
        .eq(targets.iter().map(|r| r.start))
    {
        return Err("first_proof_formalization_unsupported_declaration".into());
    }
    for offset in holes {
        if !targets.iter().any(|r| {
            offset >= r.body
                && offset < r.end
                && cleaned[r.body..r.end]
                    .trim_start_matches(whitespace)
                    .strip_prefix("by")
                    .is_some_and(|t| {
                        t.chars()
                            .next()
                            .is_none_or(|c| !c.is_ascii_alphanumeric() && c != '_')
                    })
        }) {
            return Err("first_proof_formalization_placeholder_outside_proof".into());
        }
    }
    Ok(Value::Array(regions.iter().zip(scoped).filter(|(r,_)|r.kind=="theorem").map(|(r,name)|json!({"name":name,"declarationHash":format!("{:x}",Sha256::digest(r.declaration_type.as_bytes()))})).collect()))
}
