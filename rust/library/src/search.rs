//! Rank the interfaces in a frozen release using the same name, term and goal evidence as the knowledge index.
pub(crate) mod history;
use super::terms::re;
use super::{
    catalog::{self, Catalog, Entry, Module},
    display, goal, terms, trim,
};
use serde::{Serialize, Serializer, ser::SerializeMap};
use serde_json::{Value, json, value::RawValue};
use std::collections::{HashMap, HashSet};

type Tokens = HashSet<String>;
fn tokens(text: &str, bind: bool) -> Tokens {
    terms::terms(text, bind).into_iter().collect()
}
struct Document<'a> {
    name: &'a str,
    release: Option<(&'a Module, &'a Entry)>,
    id: String,
    group: String,
    fields: [Tokens; 5],
    name_terms: Tokens,
    interface: Tokens,
    conclusion_terms: Tokens,
    conclusion: goal::Conclusion,
    normalized: String,
    shape: Option<Vec<String>>,
    reflexive: bool,
    text_match: u32,
}
impl<'a> Document<'a> {
    fn new(
        name: &'a str,
        ty: &str,
        id: String,
        group: String,
        fields: [Tokens; 5],
        goal_shape: bool,
    ) -> Self {
        let conclusion = goal::Conclusion::from(ty);
        Self {
            name,
            release: None,
            id,
            group,
            fields,
            name_terms: tokens(name.rsplit('.').next().unwrap(), false),
            interface: tokens(&terms::interface(ty), true),
            conclusion_terms: tokens(&terms::interface(&conclusion.text), true),
            normalized: terms::canonical(ty),
            shape: goal_shape.then(|| goal::surface(ty)).flatten(),
            reflexive: sides(&conclusion.text)
                .is_some_and(|(l, r)| terms::canonical(l) == terms::canonical(r)),
            conclusion,
            text_match: 0,
        }
    }
}
fn sides(s: &str) -> Option<(&str, &str)> {
    let c = re!(r"^([^=<>:!]+?)\s*=\s*([^=<>]+)$").captures(s)?;
    Some((c.get(1)?.as_str(), c.get(2)?.as_str()))
}
struct Corpus<'a> {
    docs: Vec<Document<'a>>,
    groups: usize,
    frequencies: HashMap<String, usize>,
}
impl<'a> Corpus<'a> {
    fn new(
        c: &'a Catalog,
        display: Option<&display::Query<'_>>,
        goal_shape: bool,
        excluded: &HashSet<usize>,
    ) -> Self {
        let digest = &c.identity["catalogDigest"];
        let docs=c.manifest.modules.iter().enumerate().filter(|(i,_)|!excluded.contains(i)).flat_map(|(_,m)|m.entries.iter().map(move |e|{
            let ty=terms::expression(&e.ty);
            let group=catalog::canonical(json!({"name":e.name,"type":e.ty,"declaration":e.ty,"typeKind":"source-header"}));
            let id=catalog::hash(&catalog::canonical(json!([digest,m.file,e])));
            let fields=[tokens(&e.name,false),tokens(&ty,true),HashSet::new(),tokens(&e.description,false),tokens(&c.manifest.id,false)];
            let mut document=Document::new(&e.name,&ty,id,group,fields,goal_shape);
            document.release=Some((m,e));document.text_match=display.map_or(0,|q|q.score(&m.file,&m.sha256,&e.name));document
        })).collect();
        Self::from_docs(docs)
    }
    fn from_docs(docs: Vec<Document<'a>>) -> Self {
        let mut frequencies = HashMap::<String, HashSet<&str>>::new();
        let mut distinct = HashSet::new();
        for doc in &docs {
            distinct.insert(doc.group.as_str());
            for term in doc.fields.iter().flatten() {
                frequencies
                    .entry(term.clone())
                    .or_default()
                    .insert(&doc.group);
            }
        }
        let groups = distinct.len();
        let frequencies = frequencies
            .into_iter()
            .map(|(k, gs)| (k, gs.len()))
            .collect();
        Self {
            docs,
            groups,
            frequencies,
        }
    }
}
struct Row<'a> {
    eligible: bool,
    doc: &'a Document<'a>,
    score: f64,
    tier: u8,
    matched: Vec<String>,
    low: bool,
    exact: Option<&'static str>,
    fit: bool,
}
fn group_interfaces<'a, 'b>(rows: &'a [Row<'b>]) -> Vec<Vec<&'a Row<'b>>> {
    let mut group_indices = HashMap::new();
    let mut groups = Vec::<Vec<&Row>>::new();
    for row in rows {
        let pos = *group_indices.entry(&row.doc.group).or_insert_with(|| {
            groups.push(vec![]);
            groups.len() - 1
        });
        groups[pos].push(row);
    }
    groups
}

// The first matching interface controls group relevance; the concrete version
// that a reader sees or selects is chosen independently within that group.
fn version_order(a: &Row, b: &Row) -> std::cmp::Ordering {
    b.tier
        .cmp(&a.tier)
        .then(b.score.total_cmp(&a.score))
        .then(b.fit.cmp(&a.fit))
        .then(a.doc.id.cmp(&b.doc.id))
}
struct Search<'a> {
    query: &'a str,
    goal_terms: Vec<String>,
    only: bool,
    target: String,
    normalized: String,
    conclusion: goal::Conclusion,
    shape: Option<Vec<String>>,
}
impl<'a> Search<'a> {
    fn new(query: &'a str, goal: &str) -> Self {
        let (target, display) = goal::residual(goal);
        let shape = display.and_then(|d| goal::surface(&d));
        Self {
            query,
            goal_terms: terms::terms(goal, true),
            only: trim(query).is_empty(),
            normalized: terms::canonical(&target),
            conclusion: goal::Conclusion::from(&target),
            target,
            shape,
        }
    }
    fn assess<'b>(&self, corpus: &'b Corpus<'a>, focus: bool, namespace: bool) -> Vec<Row<'b>> {
        self.assess_all(corpus, focus, namespace, false)
    }
    fn assess_all<'b>(
        &self,
        corpus: &'b Corpus<'a>,
        focus: bool,
        namespace: bool,
        all: bool,
    ) -> Vec<Row<'b>> {
        let focused = self.only
            && focus
            && terms::terms(&terms::interface(&self.conclusion.text), true)
                .iter()
                .any(|s| terms::informative(s));
        let reference = terms::reference(self.query);
        let identifier = reference.map(|(s, _)| s.to_lowercase());
        let text = if self.only {
            terms::interface(if focused {
                &self.conclusion.text
            } else {
                &self.target
            })
        } else {
            reference.map_or(self.query, |(s, _)| s).to_string()
        };
        let primary = terms::terms(&text, self.only);
        let groups = terms::groups(&text, self.only);
        let generic = self.only && groups.is_empty() && sides(&self.conclusion.text).is_some();
        let mut idfs = HashMap::new();
        for s in primary.iter().chain(&self.goal_terms) {
            idfs.entry(s).or_insert_with(|| {
                1. + ((corpus.groups + 1) as f64
                    / (1 + corpus.frequencies.get(s).copied().unwrap_or(0)) as f64)
                    .ln()
            });
        }
        let weight: f64 = primary.iter().map(|s| idfs[s]).sum();
        let denominator: f64 = self.goal_terms.iter().map(|s| idfs[s]).sum();
        let mut rows = vec![];
        for doc in &corpus.docs {
            let [names, types, dependencies, description, origin] = &doc.fields;
            let score_name = identifier.as_ref().map_or(0, |id| {
                let name = doc
                    .name
                    .strip_prefix("_root_.")
                    .unwrap_or(doc.name)
                    .to_lowercase();
                if name == *id {
                    5000
                } else if reference.unwrap().1 {
                    0
                } else if name.rsplit('.').next() == Some(id.as_str()) {
                    4500
                } else if name.ends_with(&format!(".{id}")) {
                    4700
                } else {
                    0
                }
            });
            let matched: Vec<_> = primary
                .iter()
                .filter(|s| doc.fields.iter().any(|f| f.contains(*s)))
                .cloned()
                .collect();
            let type_terms = if !self.only {
                types
            } else if focused {
                &doc.conclusion_terms
            } else {
                &doc.interface
            };
            let main = |t: &String| names.contains(t) || type_terms.contains(t);
            let main_match = primary.iter().any(main);
            let dependency_match = primary.iter().any(|t| dependencies.contains(t));
            let exact = !self.normalized.is_empty() && self.normalized == doc.normalized;
            let trailing = self.normalized.encode_utf16().count() >= 8
                && doc.normalized.ends_with(&self.normalized);
            let shape = self.shape.is_some() && self.shape == doc.shape;
            let eligible = !(if self.only {
                !main_match
                    && !primary.iter().any(|s| types.contains(s))
                    && !exact
                    && !trailing
                    && !shape
            } else {
                score_name == 0 && doc.text_match == 0 && matched.is_empty()
            });
            if !all && !eligible {
                continue;
            }
            let specific = if self.only {
                type_terms
            } else {
                &doc.interface
            };
            let specific_matches = groups
                .iter()
                .filter(|g| {
                    g.iter()
                        .all(|s| doc.name_terms.contains(s) || specific.contains(s))
                })
                .count();
            let minimum = groups
                .len()
                .min(if self.only || groups.len() < 4 { 1 } else { 2 });
            let conclusion_match = self.only
                && self.conclusion.key.is_some()
                && self.conclusion.key == doc.conclusion.key;
            let hint = namespace && groups.iter().any(|g| g.iter().all(|s| names.contains(s)));
            let low = score_name == 0
                && doc.text_match == 0
                && !exact
                && !trailing
                && !shape
                && !conclusion_match
                && !(generic && doc.reflexive)
                && !hint
                && (groups.is_empty() || specific_matches < minimum);
            let coverage = if weight > 0. {
                primary
                    .iter()
                    .filter(|s| main(s))
                    .map(|s| idfs[s])
                    .sum::<f64>()
                    / weight
            } else {
                0.
            };
            let mut score = (score_name + doc.text_match * 100) as f64;
            for s in &primary {
                let idf = idfs[s];
                let name = if names.contains(s) {
                    if focused { 1 } else { 8 }
                } else {
                    0
                };
                score += idf
                    * (name + if type_terms.contains(s) { 5 } else { 0 }) as f64
                    * (0.1 + coverage * coverage);
                score += idf
                    * ((if dependencies.contains(s) { 1. } else { 0. })
                        + (if description.contains(s) { 0.15 } else { 0. })
                        + (if origin.contains(s) { 0.05 } else { 0. }));
            }
            score += 100. * coverage * coverage;
            if !self.normalized.is_empty() {
                let mut goal_score = if exact {
                    3000.
                } else if shape {
                    2000.
                } else if trailing {
                    1000.
                } else {
                    0.
                };
                if denominator != 0. {
                    let covered = self
                        .goal_terms
                        .iter()
                        .filter(|s| types.contains(*s))
                        .map(|s| idfs[s])
                        .sum::<f64>();
                    goal_score += 80. * (covered / denominator).powi(2)
                }
                score += goal_score
                    * if self.only || main_match || score_name > 0 {
                        1.
                    } else if dependency_match {
                        0.1
                    } else {
                        0.01
                    };
            }
            if all || score > 0. {
                rows.push(Row {
                    doc,
                    eligible: eligible && score > 0.,
                    score,
                    tier: if self.only {
                        1
                    } else if score_name != 0 {
                        5
                    } else if doc.text_match != 0 {
                        4
                    } else if main_match {
                        3
                    } else if dependency_match {
                        2
                    } else if matched.is_empty() {
                        0
                    } else {
                        1
                    },
                    matched,
                    low,
                    exact: if score_name != 0 {
                        Some("name")
                    } else if exact {
                        Some("type")
                    } else {
                        None
                    },
                    fit: self.only
                        && self
                            .conclusion
                            .fits
                            .first()
                            .is_some_and(|s| doc.conclusion.fits.contains(s)),
                });
            }
        }
        if !rows.iter().any(|r| r.eligible && !r.low) {
            if focused {
                return self.assess_all(corpus, false, false, all);
            }
            if self.only && !namespace && !groups.is_empty() {
                return self.assess_all(corpus, false, true, all);
            }
        }
        rows.sort_by(|a, b| {
            a.low
                .cmp(&b.low)
                .then(b.tier.cmp(&a.tier))
                .then(b.score.total_cmp(&a.score))
                .then(b.fit.cmp(&a.fit))
                .then(a.doc.id.cmp(&b.doc.id))
        });
        rows
    }
}
// JSON.stringify escapes an unpaired high surrogate when a UTF-16 preview ends
// halfway through a code point. Full source pages avoid that boundary.
fn json_preview(text: &str, limit: usize) -> String {
    let mut units: Vec<_> = text.encode_utf16().take(limit).collect();
    if let Some(&last) = units.last()
        && (0xd800..=0xdbff).contains(&last)
    {
        units.pop();
        let mut quoted = json!(String::from_utf16(&units).unwrap()).to_string();
        quoted.pop();
        quoted.push_str(&format!("\\u{last:04x}\""));
        return quoted;
    }
    json!(String::from_utf16(&units).unwrap()).to_string()
}

// Keep manually encoded JS numbers and UTF-16 preview strings intact through both
// the compact worker protocol and the indented catalog CLI.
struct OutputObject<T, const N: usize> {
    object: Value,
    overrides: [(&'static str, T); N],
}
impl<T: Serialize, const N: usize> Serialize for OutputObject<T, N> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let fields = self.object.as_object().unwrap();
        let mut map = serializer.serialize_map(Some(fields.len()))?;
        for (key, value) in fields {
            if let Some((_, encoded)) = self.overrides.iter().find(|(k, _)| *k == key) {
                map.serialize_entry(key, encoded)?;
            } else {
                map.serialize_entry(key, value)?;
            }
        }
        map.end()
    }
}

pub fn run(c: &Catalog, query: &str, goal: &str, limit: f64) -> Result<String, String> {
    let worker = c.context.is_some();
    if !worker && trim(query).is_empty() && trim(goal).is_empty() {
        return Err("math_knowledge_invalid_query".into());
    }
    if trim(query).is_empty() && trim(goal).is_empty() {
        return Err("library_search_requires_query_or_goal".into());
    }
    if !(1.0..=32.).contains(&limit) || limit.fract() != 0. {
        return Err("library_search_limit".into());
    }
    if query.len() > 4000 || goal.len() > 16000 {
        return Err("math_knowledge_invalid_query".into());
    }
    let search = Search::new(query, goal);
    let digest = c.identity["catalogDigest"].as_str().unwrap();
    let display = display::Query::new(query, digest);
    let corpus = Corpus::new(c, display.as_ref(), search.shape.is_some(), &HashSet::new());
    let rows = search.assess(&corpus, true, false);
    let groups = group_interfaces(&rows);
    let unique_ids: HashSet<_> = rows.iter().map(|row| &row.doc.id).collect();
    let mut hits = Vec::new();
    let mut seeds = Vec::new();
    let mut unresolved = Vec::new();
    let version = |doc: &Document<'_>| {
        json!({
        "id": doc.id,
        "contextDigest": digest,
        "environmentDigest": c.manifest.environment_digest,
        "problemIds": [c.manifest.id],
        "sourceKinds": ["frozen-library-pack"],
        "problemReceiptDigests": [],
        "premisesCount": 0,
        "premisesDigest": catalog::hash("[]"),
        "dependenciesDigest": catalog::hash(&catalog::canonical(json!({"coverage":"unavailable","proof":[],"statement":[],"tasks":[]}))),
        "dependencyCoverage": "unavailable",
        "environmentMatch": "match",
        "problemReceiptMatch": "not-requested"})
    };
    for group in groups.iter().take(limit as usize) {
        let mut versions = group.to_vec();
        versions.sort_by(|a, b| version_order(a, b));
        let row = versions[0];
        let d = row.doc;
        let (m, e) = d.release.unwrap();
        if !row.low && seeds.len() < 3 {
            seeds.push(&d.id);
            let name = e.name.strip_prefix("_root_.").unwrap_or(&e.name);
            let duplicates = m
                .entries
                .iter()
                .filter(|v| v.name.strip_prefix("_root_.").unwrap_or(&v.name) == name)
                .take(2)
                .count();
            if duplicates > 1 {
                unresolved.push(
                    json!({"seedId":d.id,"file":m.file,"name":e.name,"resolution":"ambiguous"}),
                );
            }
        }
        let mut hit = json!({
            "id": d.id,
            "name": e.name,
            "kind": e.kind,
            "typeKind": "source-header",
            "typePreview": Value::Null,
            "typeTruncated": e.ty.encode_utf16().count()>800,
            "description": Value::Null,
            "problemIds": [c.manifest.id],
            "sourceKinds": ["frozen-library-pack"],
            "dependencyCoverage": "unavailable",
            "score": group[0].score,
            "matched": row.matched,
            "lowInformationMatch": row.low});
        if let Some(exact) = row.exact {
            hit["exactMatch"] = json!(exact)
        }
        for (k, v) in json!({
            "environmentMatch": "match",
            "problemReceiptMatch": "not-requested",
            "versionCount": versions.len(),
            "versions": versions.iter().take(8).map(|r|version(r.doc)).collect::<Vec<_>>(),
            "versionsTruncated": versions.len()>8,
            "file": m.file,
            "import": catalog::import(&m.file),
            "sourceDigest": m.sha256,
            "installation": c.installed(m)
        })
        .as_object()
        .unwrap()
        {
            hit[k] = v.clone();
        }
        if !worker {
            hit.as_object_mut().unwrap().shift_remove("installation");
        }
        let raw = |text| RawValue::from_string(text).map_err(|e| e.to_string());
        hits.push(OutputObject {
            object: hit,
            overrides: [
                ("typePreview", raw(json_preview(&e.ty, 800))?),
                ("description", raw(json_preview(&e.description, 500))?),
                (
                    "score",
                    raw(ryu_js::Buffer::new()
                        .format_finite(group[0].score)
                        .to_owned())?,
                ),
            ],
        });
    }
    let name_text = format!("{query}\n{goal}");
    let references = terms::named(&name_text)
        .into_iter()
        .filter_map(|name| {
            c.declarations
                .get(name)
                .map(|i| (name, &c.manifest.modules[*i]))
        })
        .take(limit as usize)
        .map(|(name, m)| {
            let mut item = json!({
        "name": name,
        "file": m.file,
        "import": catalog::import(&m.file),
        "sourceDigest": m.sha256,
        "installation": c.installed(m)});
            if !worker {
                item.as_object_mut().unwrap().shift_remove("installation");
            }
            item
        })
        .collect::<Vec<_>>();
    let packet = json!({
        "schema":"theorem-os.library-search.v1","evidence":"recorded-not-replayed","requiresFreshCheck":true,
        "preferenceEvidence":"recorded-metadata-not-applicability","total":groups.len(),"totalVersions":unique_ids.len(),
        "relationSearch":{"referenceSemantics":"local-transitive-closure","seedIds":seeds,"considered":0,"unresolved":unresolved,"truncated":false},
        "hits":Value::Null,"library":c.identity,"namedReferences":references
    });
    let packet = OutputObject {
        object: packet,
        overrides: [("hits", hits)],
    };
    if worker {
        serde_json::to_string(&packet)
    } else {
        serde_json::to_string_pretty(&packet)
    }
    .map_err(|e| e.to_string())
}

/// Rank the first hit in each available module, without the optional display-name index.
pub(super) fn select_modules(
    c: &Catalog,
    requests: &[(String, String)],
    excluded: &HashSet<usize>,
) -> Vec<Vec<String>> {
    let prepared: Vec<_> = requests
        .iter()
        .map(|(query, goal)| Search::new(query, goal))
        .collect();
    let corpus = Corpus::new(
        c,
        None,
        prepared.iter().any(|s| s.shape.is_some()),
        excluded,
    );
    prepared
        .iter()
        .map(|request| {
            let rows = request.assess(&corpus, true, false);
            let mut files = HashSet::new();
            group_interfaces(&rows)
                .into_iter()
                .filter_map(|group| group.into_iter().min_by(|a, b| version_order(a, b)))
                .filter(|row| files.insert(&row.doc.release.unwrap().0.file))
                .take(32)
                .map(|row| row.doc.release.unwrap().0.file.clone())
                .collect()
        })
        .collect()
}
