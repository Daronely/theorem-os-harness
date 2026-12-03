//! Rank historical contextual versions and expand recorded local references.
use super::*;
use crate::knowledge::{
    archive::{arr, digest_json},
    pages::version,
};
use serde_json::value::RawValue;

fn field<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("")
}
fn scope_key(entry: &Value, file: &str, name: &str) -> String {
    json!([
        entry["contextDigest"],
        entry["environmentDigest"],
        file,
        name.strip_prefix("_root_.").unwrap_or(name)
    ])
    .to_string()
}
fn own_key(e: &Value) -> String {
    scope_key(e, field(e, "file"), field(e, "name"))
}
fn known(e: &Value) -> bool {
    !trim(field(e, "environmentDigest")).is_empty()
}
struct Expansion {
    relations: Vec<Value>,
    unresolved: Vec<Value>,
    truncated: bool,
}
impl Expansion {
    fn diagnose(&mut self, seed: &Value, file: &str, name: &str, resolution: &str) {
        if self.unresolved.len() < 8 {
            self.unresolved
                .push(json!({"seedId":seed["id"],"file":file,"name":name,"resolution":resolution}));
        } else {
            self.truncated = true;
        }
    }
    fn add(
        &mut self,
        seen: &mut HashSet<String>,
        seed: &Value,
        item: &Value,
        direction: &str,
        kind: &str,
        coverage: &Value,
    ) {
        let id = field(item, "id");
        if seen.contains(id) {
            return;
        }
        if self.relations.len() >= 12 {
            self.truncated = true;
            return;
        }
        seen.insert(id.into());
        self.relations.push(json!({"seedId":seed["id"],"entryId":id,"direction":direction,"kind":kind,"coverage":coverage,"referenceSemantics":"local-transitive-closure"}));
    }
}
fn expand(base: &Value, seeds: &[&str]) -> Expansion {
    let mut list: Vec<_> = arr(&base["entries"]).iter().collect();
    let by_id: HashMap<_, _> = list.iter().map(|e| (field(e, "id"), *e)).collect();
    let mut endpoints = HashMap::<String, Vec<&Value>>::new();
    for e in list.iter().filter(|e| known(e)) {
        endpoints.entry(own_key(e)).or_default().push(e);
    }
    list.sort_by(|a, b| field(a, "id").cmp(field(b, "id")));
    let mut incoming = HashMap::<String, Vec<(&Value, &str)>>::new();
    let mut result = Expansion {
        relations: vec![],
        unresolved: vec![],
        truncated: false,
    };
    for e in list.into_iter().filter(|e| {
        known(e)
            && base["contexts"][field(e, "contextDigest")]
                .get(field(e, "file"))
                .is_some()
    }) {
        for kind in ["statement", "proof"] {
            let refs = arr(&e["dependencies"][kind]);
            result.truncated |= refs.len() > 256;
            for r in refs.iter().take(256) {
                incoming
                    .entry(scope_key(e, field(r, "file"), field(r, "name")))
                    .or_default()
                    .push((e, kind));
            }
        }
    }
    let mut seen: HashSet<String> = seeds.iter().map(|s| s.to_string()).collect();
    for id in seeds {
        let e = by_id[id];
        if !base["contexts"].is_object() {
            continue;
        }
        if !known(e) {
            result.diagnose(e, field(e, "file"), field(e, "name"), "unknown-environment");
            continue;
        }
        let files = &base["contexts"][field(e, "contextDigest")];
        if files.get(field(e, "file")).is_none() {
            result.diagnose(e, field(e, "file"), field(e, "name"), "missing-source");
            continue;
        }
        let own = own_key(e);
        if endpoints[&own].len() != 1 {
            result.diagnose(e, field(e, "file"), field(e, "name"), "ambiguous");
            continue;
        }
        for kind in ["statement", "proof"] {
            for reference in arr(&e["dependencies"][kind]).iter().take(256) {
                let file = field(reference, "file");
                let name = field(reference, "name");
                if files.get(file).is_none() {
                    result.diagnose(e, file, name, "missing-source");
                    continue;
                }
                match endpoints
                    .get(&scope_key(e, file, name))
                    .map(Vec::as_slice)
                    .unwrap_or_default()
                {
                    [target] => result.add(
                        &mut seen,
                        e,
                        target,
                        "dependency",
                        kind,
                        &e["dependencies"]["coverage"],
                    ),
                    [] => result.diagnose(e, file, name, "source-available"),
                    _ => result.diagnose(e, file, name, "ambiguous"),
                }
            }
        }
        let consumers = incoming.get(&own).map(Vec::as_slice).unwrap_or_default();
        result.truncated |= consumers.len() > 256;
        for (consumer, kind) in consumers.iter().take(256) {
            if endpoints[&own_key(consumer)].len() != 1 {
                result.diagnose(
                    e,
                    field(consumer, "file"),
                    field(consumer, "name"),
                    "ambiguous",
                );
            } else {
                result.add(
                    &mut seen,
                    e,
                    consumer,
                    "consumer",
                    kind,
                    &consumer["dependencies"]["coverage"],
                );
            }
        }
    }
    result
}
fn preference(summary: &Value) -> [i8; 4] {
    let receipt = field(summary, "problemReceiptMatch");
    let env = field(summary, "environmentMatch");
    [
        i8::from(receipt == "match") + i8::from(env == "match"),
        -(i8::from(receipt == "different") + i8::from(env == "different")),
        i8::from(receipt == "match"),
        i8::from(env == "match"),
    ]
}
struct VersionGroup<'a> {
    members: Vec<&'a Row<'a>>,
    score: f64,
}
impl<'a> VersionGroup<'a> {
    fn top(&self) -> &Row<'a> {
        self.members[0]
    }
}
pub(crate) fn batch(
    base: &Value,
    requests: &[(String, String)],
    options: &Value,
) -> Result<Vec<String>, String> {
    let invalid = "math_knowledge_invalid_query";
    let limit = options["limit"]
        .as_f64()
        .or_else(|| options.get("limit").is_none().then_some(10.))
        .ok_or(invalid)?;
    if !(1.0..=32.).contains(&limit)
        || limit.fract() != 0.
        || !(1..=8).contains(&requests.len())
        || requests.iter().any(|(query, goal)| {
            query.len() > 4000
                || goal.len() > 16000
                || trim(query).is_empty() && trim(goal).is_empty()
        })
        || ["environmentDigest", "problemReceiptDigest"]
            .iter()
            .any(|k| {
                options.get(*k).is_some_and(|v| {
                    v.as_str()
                        .is_none_or(|s| s.len() > 256 || trim(s).is_empty())
                })
            })
    {
        return Err(invalid.into());
    }
    let limit = limit as usize;
    let searches: Vec<_> = requests.iter().map(|(q, g)| Search::new(q, g)).collect();
    let shape = searches.iter().any(|s| s.shape.is_some());
    let mut docs = Vec::new();
    let mut entries = HashMap::new();
    let mut preferences = HashMap::new();
    for e in arr(&base["entries"]) {
        let origins = arr(&e["provenance"]);
        if options["problemId"].as_str().is_some_and(|problem| {
            !problem.is_empty() && !origins.iter().any(|p| p["problemId"] == problem)
        }) {
            continue;
        }
        let ty = if e["typeKind"] == "source-header" {
            terms::expression(field(e, "type"))
        } else {
            field(e, "type").into()
        };
        let name = field(e, "name");
        let id = field(e, "id");
        let group = digest_json(
            &json!({"name":name,"type":e["type"],"typeKind":e["typeKind"],"declaration":e["declaration"]}),
        );
        let deps = ["statement", "proof"]
            .into_iter()
            .flat_map(|k| arr(&e["dependencies"][k]).iter().map(|r| field(r, "name")))
            .collect::<Vec<_>>()
            .join(" ");
        let origin = origins
            .iter()
            .map(|p| field(p, "problemId"))
            .collect::<Vec<_>>()
            .join(" ");
        let fields = [
            tokens(name, false),
            tokens(&ty, true),
            tokens(&deps, false),
            tokens(field(e, "description"), false),
            tokens(&origin, false),
        ];
        docs.push(Document::new(name, &ty, id.into(), group, fields, shape));
        entries.insert(id, e);
        preferences.insert(id, preference(&version(e, options)));
    }
    let corpus = Corpus::from_docs(docs);
    let mut packets = Vec::with_capacity(searches.len());
    let mut cache = HashMap::new();
    for (request, search) in requests.iter().zip(searches) {
        if let Some(i) = cache.get(request).copied() {
            let prior: &String = &packets[i];
            packets.push(prior.clone());
        } else {
            cache.insert(request, packets.len());
            packets.push(rank(
                base,
                &corpus,
                &entries,
                &preferences,
                search,
                limit,
                options,
            )?);
        }
    }
    Ok(packets)
}
fn rank<'a>(
    base: &Value,
    corpus: &Corpus<'a>,
    entries: &HashMap<&str, &Value>,
    preferences: &HashMap<&str, [i8; 4]>,
    search: Search<'a>,
    limit: usize,
    options: &Value,
) -> Result<String, String> {
    let rows = search.assess_all(corpus, true, false, true);
    let mut index = HashMap::<&str, usize>::new();
    let mut groups: Vec<VersionGroup> = Vec::new();
    let mut matched_ids = HashSet::new();
    let ordered = |rows: &mut Vec<&Row>| {
        rows.sort_by(|a, b| {
            preferences[b.doc.id.as_str()]
                .cmp(&preferences[a.doc.id.as_str()])
                .then_with(|| version_order(a, b))
        })
    };
    for row in rows.iter().filter(|r| r.eligible) {
        matched_ids.insert(row.doc.id.as_str());
        let next = groups.len();
        let i = *index.entry(&row.doc.group).or_insert(next);
        if i == next {
            groups.push(VersionGroup {
                members: vec![],
                score: row.score,
            });
        }
        groups[i].members.push(row);
    }
    let mut total = groups.len();
    for group in &mut groups {
        ordered(&mut group.members);
    }
    let lexical = groups.len().min(limit);
    let mut selected: Vec<_> = (0..lexical).collect();
    let seeds: Vec<_> = selected
        .iter()
        .filter_map(|i| {
            let r = groups[*i].top();
            (!r.low).then_some(r.doc.id.as_str())
        })
        .take(3)
        .collect();
    let expansion = expand(base, &seeds);
    let related_groups: HashSet<_> = rows
        .iter()
        .filter(|r| {
            expansion
                .relations
                .iter()
                .any(|link| link["entryId"] == r.doc.id)
        })
        .map(|r| r.doc.group.as_str())
        .collect();
    let mut available = HashMap::<&str, Vec<&Row>>::new();
    for row in &rows {
        if related_groups.contains(row.doc.group.as_str()) {
            available.entry(&row.doc.group).or_default().push(row);
        }
    }
    let mut candidates = Vec::new();
    for (group, mut members) in available {
        let score = members[0].score;
        ordered(&mut members);
        let i = if let Some(i) = index.get(group).copied().filter(|i| *i < lexical) {
            i
        } else {
            let i = groups.len();
            groups.push(VersionGroup { members, score });
            i
        };
        if let Some(link) = expansion
            .relations
            .iter()
            .find(|link| link["entryId"] == groups[i].top().doc.id)
        {
            candidates.push((i, link));
        }
    }
    candidates.sort_by(|(a, _), (b, _)| {
        let a = groups[*a].top();
        let b = groups[*b].top();
        a.low.cmp(&b.low).then_with(|| version_order(a, b))
    });
    let supplement = candidates.first().copied();
    if let Some((i, _)) = supplement {
        let insertion = 2.min(lexical).max(
            selected
                .iter()
                .rposition(|j| groups[*j].top().exact.is_some())
                .map_or(0, |j| j + 1),
        );
        let previous = selected.iter().position(|j| *j == i);
        selected.retain(|j| *j != i);
        selected.insert(
            previous
                .filter(|p| *p < insertion)
                .unwrap_or(insertion)
                .min(selected.len()),
            i,
        );
        selected.truncate(limit);
        if selected.contains(&i) {
            if !index.contains_key(groups[i].top().doc.group.as_str()) {
                total += 1;
            }
            matched_ids.extend(groups[i].members.iter().map(|r| r.doc.id.as_str()));
        }
    }
    let mut hits = Vec::new();
    for i in selected {
        let group = &groups[i];
        let row = group.top();
        let e = entries[row.doc.id.as_str()];
        let summary = version(e, options);
        let linked = supplement.filter(|(j, _)| *j == i);
        let mut hit = json!({"id":e["id"],"name":e["name"],"kind":e["kind"],"typeKind":e["typeKind"],"consumers":{"command":"knowledge consumers","id":e["id"]},"typePreview":null,
            "typeTruncated":field(e,"type").encode_utf16().count()>800,"description":null,"problemIds":summary["problemIds"],"sourceKinds":summary["sourceKinds"],
            "dependencyCoverage":e["dependencies"]["coverage"],"score":null,"matched":row.matched,"lowInformationMatch":row.low&&linked.is_none()});
        if let Some(exact) = row.exact {
            hit["exactMatch"] = exact.into();
        }
        if let Some((_, link)) = linked {
            hit["relation"] = link.clone();
        }
        for key in ["environmentMatch", "problemReceiptMatch"] {
            hit[key] = summary[key].clone();
        }
        hit["versionCount"] = group.members.len().into();
        hit["versions"] = json!(
            group
                .members
                .iter()
                .take(8)
                .map(|r| version(entries[r.doc.id.as_str()], options))
                .collect::<Vec<_>>()
        );
        hit["versionsTruncated"] = (group.members.len() > 8).into();
        let raw = |s| RawValue::from_string(s).map_err(|e| e.to_string());
        hits.push(OutputObject {
            object: hit,
            overrides: [
                ("typePreview", raw(json_preview(field(e, "type"), 800))?),
                (
                    "description",
                    raw(json_preview(field(e, "description"), 500))?,
                ),
                (
                    "score",
                    raw(ryu_js::Buffer::new().format_finite(group.score).to_owned())?,
                ),
            ],
        });
    }
    let object = json!({"schema":"theorem-os.theorem-knowledge-search.v1","evidence":base["evidence"],"requiresFreshCheck":true,"preferenceEvidence":"recorded-metadata-not-applicability","total":total,"totalVersions":matched_ids.len(),
        "relationSearch":{"referenceSemantics":"local-transitive-closure","seedIds":seeds,"considered":expansion.relations.len(),"unresolved":expansion.unresolved,"truncated":expansion.truncated},"hits":null});
    serde_json::to_string(&OutputObject {
        object,
        overrides: [("hits", hits)],
    })
    .map_err(|e| e.to_string())
}
