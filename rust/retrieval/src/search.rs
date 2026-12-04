//! Read every pinned source once and retain at most twice the requested hit count per query.
use super::{
    Result, Scanner, Source,
    additive::{self, Translation},
    aliases,
    cache::Cache,
    concepts::Concepts,
    declarations::{Declaration, searchable},
    goal::{Goal, Match},
    headers::whitespace,
    packet::{Generation, Hit, Preview, Results},
    query::{Query, Surface},
};
use serde::Serialize;
use std::{collections::HashMap, path::Path};

struct Search {
    query: Query,
    aliases: HashMap<&'static str, HashMap<&'static str, i32>>,
    concepts: Option<Concepts>,
    results: Results,
}
struct Candidate {
    index: usize,
    lexical: bool,
    docs: bool,
    aliases: bool,
    concepts: bool,
}

impl Search {
    fn new(query: &str, goal: bool) -> Result<Self> {
        let parsed = Query::new(query, goal)?;
        let mut aliases: HashMap<&str, HashMap<&str, i32>> = HashMap::new();
        for (rank, alias) in aliases::find(query).into_iter().enumerate() {
            aliases
                .entry(&alias.module)
                .or_default()
                .entry(&alias.name)
                .or_insert(rank as i32);
        }
        Ok(Self {
            query: parsed,
            aliases,
            concepts: Concepts::new(query),
            results: Results::new(query),
        })
    }
    fn candidate(
        &self,
        index: usize,
        source: &Source,
        text: &str,
        module: &str,
        generated: &[(String, String)],
        goal: bool,
    ) -> Option<Candidate> {
        let terms = &self.query.terms;
        let lexical = !terms.is_empty()
            && (terms.iter().all(|t| text.contains(t) || module.contains(t))
                || generated.iter().any(|(name, ty)| {
                    terms
                        .iter()
                        .all(|t| name.contains(t) || ty.contains(t) || module.contains(t))
                }));
        let docs = self.query.doc_terms.len() >= 2
            && text.contains("/--")
            && self
                .query
                .doc_terms
                .iter()
                .all(|t| text.contains(t) || module.contains(t));
        let aliases = source.package_name == "mathlib"
            && self.aliases.contains_key(source.source_module.as_str());
        let concepts = self.concepts.as_ref().is_some_and(|c| {
            c.may_match(text)
                || generated
                    .iter()
                    .any(|(n, t)| c.may_match(&format!("{n} {t}")))
        });
        (lexical || docs || aliases || concepts || goal).then_some(Candidate {
            index,
            lexical,
            docs,
            aliases,
            concepts,
        })
    }
}

struct SourceSearch<'a> {
    source: &'a Source,
    module: String,
    goal: Option<&'a Goal>,
    goal_file: bool,
    generated_goal: bool,
    candidates: Vec<Candidate>,
    limit: usize,
}
impl SourceSearch<'_> {
    fn rank(&self, queries: &mut [Search], decl: &Declaration, translation: Option<&Translation>) {
        let full_name = translation.map_or(&decl.qualified_name, |t| &t.name);
        let display = translation.map_or(decl.name.as_str(), |_| {
            full_name.rsplit('.').next().unwrap_or(full_name)
        });
        let name = full_name.to_lowercase();
        let local = display.to_lowercase();
        let header = translation
            .map_or(decl.declaration_type.as_str(), |t| t.ty.as_str())
            .to_lowercase();
        let context = if translation.is_some() {
            ""
        } else {
            &decl.source_context
        };
        let lower_context = context.to_lowercase();
        let goal_header = (if translation.is_some() {
            self.generated_goal
        } else {
            self.goal_file
        }) && decl.kind == "theorem"
            && self.goal.is_some_and(|g| g.may_match(&header));
        let mut alignment: Option<Match> = None;
        let mut concept_text = None;
        for candidate in &self.candidates {
            let q = &mut queries[candidate.index];
            let alias = if candidate.aliases {
                q.aliases[self.source.source_module.as_str()]
                    .get(full_name.as_str())
                    .copied()
            } else {
                None
            };
            let doc = if candidate.docs && translation.is_none() {
                decl.doc_comment.as_deref()
            } else {
                None
            };
            let hit = q.query.assess(
                Surface {
                    name: &name,
                    local: &local,
                    header: &header,
                    context: &lower_context,
                    module: &self.module,
                    doc,
                },
                candidate.lexical,
            );
            let concept = if candidate.concepts {
                q.concepts
                    .as_ref()
                    .filter(|c| {
                        c.may_match(
                            concept_text
                                .get_or_insert_with(|| format!("{name} {header} {lower_context}")),
                        )
                    })
                    .map_or(0, |c| c.score(&name, &header, &lower_context))
            } else {
                0
            };
            let matched = hit.lexical_match
                || hit.docs_match
                || concept > 0
                || hit.exact_name
                || alias.is_some();
            if !matched && !goal_header {
                continue;
            }
            if let Some(goal) = self.goal
                && alignment.is_none()
            {
                let written = translation.map_or_else(
                    || decl.declaration_type[decl.name.len()..].to_owned(),
                    |t| format!(": {}", t.ty),
                );
                alignment = Some(goal.assess(
                    &written,
                    context,
                    translation.is_none() && decl.shadowed_abs,
                ));
            }
            let goal = alignment.as_ref();
            let recall = goal_header && goal.is_some_and(|g| g.recalls);
            if !matched && !recall {
                continue;
            }
            let goal_score = goal.map_or(0, |g| g.score);
            let lexical = hit.lexical_score;
            let score = if hit.exact_name {
                (if name == q.query.exact { 11000 } else { 10000 }) + lexical + goal_score
            } else if let Some(rank) = alias {
                5000 - rank
            } else if recall && goal.is_some_and(|g| g.exact_pattern) {
                2000 + lexical + goal_score
            } else if recall && goal.is_some_and(|g| g.specialization) {
                1500 + lexical + goal_score
            } else if concept > 0 {
                120 + concept + lexical.min(4) + goal_score + if hit.docs_match { 5 } else { 0 }
            } else if hit.docs_match || hit.lexical_match {
                100 + lexical + goal_score + if hit.docs_match { 14 } else { 0 }
            } else {
                goal_score + goal.map_or(0, |g| g.anchors * 4)
            };
            q.results.push(
                Hit {
                    name: display.into(),
                    qualified_name: full_name.clone(),
                    source_line: decl.source_line,
                    kind: decl.kind.clone(),
                    source_header: Preview::new(&decl.declaration_type, 800),
                    header_truncated: decl.declaration_type.encode_utf16().count() > 800,
                    source_context: Preview::new(&decl.source_context, 2000),
                    context_truncated: decl.context_truncated,
                    source_module: self.source.source_module.clone(),
                    source_file: self.source.source_file.clone(),
                    package_name: self.source.package_name.clone(),
                    score,
                    application: goal.filter(|g| g.symmetry).map(|_| "symm"),
                    generation: translation.map(|t| Generation {
                        from: t.from.clone(),
                        r#type: Preview::new(&t.ty, 800),
                        type_truncated: t.ty.encode_utf16().count() > 800,
                    }),
                },
                self.limit,
            );
        }
    }
}

pub fn run(
    root: &Path,
    manifest: &str,
    queries: &[String],
    goal: Option<&str>,
    limit: f64,
    cache: Option<&Cache>,
    batch: bool,
) -> Result<String> {
    if !(1..=8).contains(&queries.len()) {
        return Err("math_search_invalid_queries".into());
    }
    if goal.is_some_and(|g| {
        g.trim_matches(whitespace).is_empty() || g.contains('\0') || g.len() > 16000
    }) {
        return Err("math_search_invalid_goal".into());
    }
    let mut searches: Vec<_> = queries
        .iter()
        .map(|q| Search::new(q, goal.is_some()))
        .collect::<Result<_>>()?;
    if !(1.0..=64.0).contains(&limit) || limit.fract() != 0.0 {
        return Err("math_search_invalid_limit".into());
    }
    let limit = limit as usize;
    let goal = goal.map(Goal::new);
    let mut scanner = Scanner::open(root, manifest)?;
    while let Some(source) = scanner.next_source()? {
        let text = source.source.to_lowercase();
        let module = source.source_module.to_lowercase();
        let generated = if source.package_name == "mathlib" {
            additive::lookup(
                source.package_revision.as_deref(),
                &source.source_module,
                &source.sha256,
            )
        } else {
            &[]
        };
        let lowered: Vec<_> = generated
            .iter()
            .map(|t| (t.name.to_lowercase(), t.ty.to_lowercase()))
            .collect();
        let goal_file = goal.as_ref().is_some_and(|g| g.may_match(&text));
        let generated_goal = goal
            .as_ref()
            .is_some_and(|g| lowered.iter().any(|(_, t)| g.may_match(t)));
        let candidates: Vec<_> = searches
            .iter()
            .enumerate()
            .filter_map(|(i, q)| {
                q.candidate(
                    i,
                    &source,
                    &text,
                    &module,
                    &lowered,
                    goal_file || generated_goal,
                )
            })
            .collect();
        if candidates.is_empty() {
            continue;
        }
        let search = SourceSearch {
            source: &source,
            module,
            goal: goal.as_ref(),
            goal_file,
            generated_goal,
            candidates,
            limit,
        };
        let declarations = cache.map_or_else(
            || searchable(&source.source),
            |cache| cache.declarations(&source),
        );
        for d in &declarations {
            search.rank(&mut searches, d, None);
        }
        if !generated.is_empty() {
            let original: HashMap<_, _> = declarations
                .iter()
                .map(|d| (&d.qualified_name, d))
                .collect();
            for t in generated {
                if let Some(d) = original.get(&t.from)
                    && d.kind == "theorem"
                    && !original.contains_key(&t.name)
                {
                    search.rank(&mut searches, d, Some(t));
                }
            }
        }
    }
    let budget = (24000 - 64) / searches.len();
    let mut results: Vec<_> = searches
        .into_iter()
        .map(|q| q.results.finish(limit, budget))
        .collect();
    #[derive(Serialize)]
    struct Batch {
        queries: Vec<Results>,
    }
    if !batch && results.len() == 1 {
        serde_json::to_string(&results.pop().unwrap()).map_err(super::error)
    } else {
        serde_json::to_string(&Batch { queries: results }).map_err(super::error)
    }
}
