//! Exact source-byte and revision bindings for Lean's generated additive theorems.
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Deserialize;
use std::{collections::HashMap, sync::LazyLock};

#[derive(Deserialize)]
struct Snapshot<'a> {
    revision: &'a str,
    brotli: &'a str,
}
static SNAPSHOT: LazyLock<Snapshot<'static>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../../src/math/mathlibAdditiveData.json")).unwrap()
});
pub struct Translation {
    pub from: String,
    pub name: String,
    pub ty: String,
}

type Module = (String, String, Vec<(String, String, String)>);
static MODULES: LazyLock<HashMap<String, (String, Vec<Translation>)>> = LazyLock::new(|| {
    let compressed = STANDARD.decode(SNAPSHOT.brotli).unwrap();
    let decoder = brotli::Decompressor::new(compressed.as_slice(), 16 * 1024);
    let modules: Vec<Module> = serde_json::from_reader(decoder).unwrap();
    modules
        .into_iter()
        .map(|(module, hash, entries)| {
            (
                module,
                (
                    hash,
                    entries
                        .into_iter()
                        .map(|(from, name, ty)| Translation { from, name, ty })
                        .collect(),
                ),
            )
        })
        .collect()
});
pub fn lookup(revision: Option<&str>, module: &str, sha256: &str) -> &'static [Translation] {
    if revision != Some(SNAPSHOT.revision) {
        return &[];
    }
    MODULES
        .get(module)
        .filter(|(hash, _)| hash == sha256)
        .map_or(&[], |(_, entries)| entries.as_slice())
}

#[cfg(test)]
mod tests {
    use super::lookup;

    #[test]
    fn additive_declaration_requires_the_pinned_revision_module_and_source() {
        // A real declaration from the checked-in Mathlib environment snapshot.
        let revision = Some("fc4f59e577feb1a4956671bc04ac18aaaf8cd842");
        let module = "Mathlib.Algebra.Group.Basic";
        let hash = "48a12b3df43fb8b5ea5b75677ae93a5f16f9ad9c74dba0befc2ef45b85b1eabe";
        let translation = lookup(revision, module, hash)
            .iter()
            .find(|t| t.name == "AddSemigroup.to_isAssociative")
            .unwrap();
        assert_eq!(translation.from, "Semigroup.to_isAssociative");
        assert!(translation.ty.contains("Std.Associative"));
        assert!(lookup(None, module, hash).is_empty());
        assert!(lookup(Some("different"), module, hash).is_empty());
        assert!(lookup(revision, "Other.Algebra.Group.Basic", hash).is_empty());
        assert!(lookup(revision, module, "different").is_empty());
    }
}
