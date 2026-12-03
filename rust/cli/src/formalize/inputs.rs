//! Freeze optional generation context against its declared corpus and pinned Lean environment.
use super::{
    Result,
    prepare::{file, integer},
};
use crate::report_flags::{Flags, required};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
    sync::LazyLock,
};
use theoremos_lean::{declarations::whitespace, image::hash};
use theoremos_library::{formalization::request, io};

fn frequencies(input: &str) -> Vec<(String, usize)> {
    static TERMS: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"\\[A-Za-z]+|[A-Za-z]{2,}|[0-9]+").unwrap());
    let mut terms = Vec::new();
    let mut positions = HashMap::new();
    for word in TERMS.find_iter(input) {
        let word = word.as_str().to_ascii_lowercase();
        let i = *positions.entry(word.clone()).or_insert_with(|| {
            terms.push((word, 0));
            terms.len() - 1
        });
        terms[i].1 += 1;
    }
    terms
}
pub(super) fn exemplars(flags: &Flags, statement: &str) -> Result<Value> {
    let raw = file(flags, "exemplar-corpus", 64_000_000)?;
    let corpus = request::exemplar_corpus(&serde_json::from_str(&raw).map_err(|e| e.to_string())?)?;
    let count = integer(flags, "exemplar-count", 8)?;
    if !(1..=32).contains(&count) {
        return Err("formalization_exemplar_count_invalid".into());
    }
    let excluded = if flags.contains_key("exemplar-exclude") {
        required(flags, "exemplar-exclude")?
            .split(',')
            .filter(|s| !s.is_empty())
            .collect()
    } else {
        Vec::new()
    };
    let rows = corpus["items"].as_array().unwrap();
    let known: HashSet<_> = rows.iter().map(|r| r["id"].as_str().unwrap()).collect();
    let unknown = excluded
        .iter()
        .filter(|id| !known.contains(**id))
        .copied()
        .collect::<Vec<_>>();
    if !unknown.is_empty() {
        return Err(format!(
            "formalization_exemplar_exclusion_unknown:{}",
            unknown.join(",")
        ));
    }
    let excluded: HashSet<_> = excluded.into_iter().collect();
    let (excluded, eligible): (Vec<_>, Vec<_>) = rows.iter().partition(|r| {
        excluded.contains(r["id"].as_str().unwrap())
            || r["statement"].as_str().unwrap().trim_matches(whitespace)
                == statement.trim_matches(whitespace)
    });
    if eligible.len() < count as usize {
        return Err("formalization_exemplar_corpus_too_small".into());
    }
    let documents: Vec<_> = eligible
        .iter()
        .map(|r| frequencies(r["statement"].as_str().unwrap()))
        .collect();
    let mut frequencies_by_document = HashMap::<&str, usize>::new();
    for doc in &documents {
        for (term, _) in doc {
            *frequencies_by_document.entry(term).or_default() += 1;
        }
    }
    let weight = |term: &str, n: usize| {
        (1.0 + (n as f64).ln())
            * (1.0
                + ((eligible.len() + 1) as f64
                    / (*frequencies_by_document.get(term).unwrap_or(&0) + 1) as f64)
                    .ln())
    };
    let query = frequencies(statement)
        .into_iter()
        .map(|(t, n)| {
            let w = weight(&t, n);
            (t, w)
        })
        .collect::<Vec<_>>();
    let query_norm = query.iter().map(|(_, w)| w * w).sum::<f64>().sqrt();
    let mut scored = Vec::new();
    for (&row, doc) in eligible.iter().zip(&documents) {
        let mut norm = 0.;
        let mut weights = HashMap::new();
        for (term, n) in doc {
            let w = weight(term, *n);
            norm += w * w;
            weights.insert(term.as_str(), w);
        }
        let norm = norm.sqrt() * query_norm;
        let score = if norm == 0. {
            0.
        } else {
            query
                .iter()
                .map(|(t, w)| w * weights.get(t.as_str()).unwrap_or(&0.))
                .sum::<f64>()
                / norm
        };
        scored.push((row, (score.clamp(0., 1.) * 1e6).round() as u64));
    }
    scored.sort_by_key(|v| std::cmp::Reverse(v.1));
    let items = scored
        .into_iter()
        .take(count as usize)
        .map(|(row, n)| {
            let mut item = row.clone();
            item["score"] = json!(n as f64 / 1e6);
            item
        })
        .collect::<Vec<_>>();
    Ok(
        json!({"schema":"theorem-os.formalization-exemplars.v1","algorithm":"tfidf-cosine-v1","corpusSha256":hash(raw),"corpusSize":rows.len(),"provenance":corpus["provenance"],"excludedIds":excluded.iter().map(|r|&r["id"]).collect::<Vec<_>>(),"items":items}),
    )
}
pub(super) fn retrieval(f: &Flags, env: &Value) -> Result<(Value, String)> {
    if env["id"] != "mathlib" {
        return Err("formalization_retrieval_requires_mathlib".into());
    }
    let workspace = io::resolve(Path::new(required(f, "retrieval-workspace")?))?;
    let raw = file(f, "retrieval-corpus", isize::MAX as usize)?;
    let corpus: Value = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
    let mut scanner = theoremos_retrieval::Scanner::open(&workspace, &raw)?;
    while scanner.next_source()?.is_some() {}
    let project = workspace.join(corpus["projectSubdirectory"].as_str().unwrap_or(""));
    let mismatch = "formalization_retrieval_environment_mismatch";
    for (name, digest) in env["files"].as_object().unwrap() {
        if hash(io::text(&project.join(name), isize::MAX as usize)?) != digest.as_str().unwrap() {
            return Err(mismatch.into());
        }
    }
    let sources = corpus["sources"].as_array().unwrap();
    if corpus["scopes"] != json!(["mathlib"])
        || sources.iter().any(|s| {
            s["packageName"] != "mathlib" || s["packageRevision"] != env["mathlibRevision"]
        })
    {
        return Err(mismatch.into());
    }
    let version = if f.contains_key("retrieval-queries") {
        3
    } else if f.contains_key("retrieval-symbols") {
        2
    } else {
        1
    };
    let mut config = json!({"schema":format!("theorem-os.formalization-retrieval-config.v{version}"),"workspace":workspace,"corpusSha256":hash(&raw),"algorithm":corpus["algorithm"],"environmentDigest":env["dependencyDigest"],"toolchain":env["toolchain"],"mathlibRevision":env["mathlibRevision"],"sourceFiles":sources.len()});
    for (flag, key) in [
        ("retrieval-queries", "queryProtocol"),
        ("retrieval-symbols", "symbolProtocol"),
    ] {
        if f.contains_key(flag) {
            config[key] = required(f, flag)?.into()
        }
    }
    Ok((config, raw))
}
