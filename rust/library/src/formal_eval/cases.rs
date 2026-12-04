use super::*;
use theoremos_lean::declarations::whitespace;
use unicode_normalization::UnicodeNormalization;

pub(super) struct Record {
    pub input: Value,
    pub metadata: Value,
}
fn find(parents: &mut [usize], mut index: usize) -> usize {
    while parents[index] != index {
        parents[index] = parents[parents[index]];
        index = parents[index]
    }
    index
}
fn original_family(value: &str) -> String {
    let normalized = value.nfkc().collect::<String>();
    hash(
        &normalized
            .split(whitespace)
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" "),
    )
}
pub(super) fn parse(
    raw: &str,
    format: &Value,
    provenance: &Value,
    config: &Value,
) -> Result<Vec<Record>> {
    let normalized = format == "normalized";
    if normalized != (config["method"] == "explicit-source-family") {
        return Err("formalization_eval_split_configuration_mismatch".into());
    }
    let mut ids = HashSet::<String>::new();
    let mut cases = HashSet::new();
    let mut records = Vec::new();
    let mut parents = Vec::new();
    let mut families = HashMap::new();
    let mut originals = HashMap::new();
    for (offset, line) in raw.split('\n').enumerate() {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if crate::trim(line).is_empty() {
            continue;
        }
        let idx = records.len();
        if idx >= 50_000 || line.len() > 512 << 10 {
            return Err("formalization_eval_input_limit".into());
        }
        let row = offset + 1;
        let value = decoded(line).map_err(|_| format!("formalization_eval_jsonl_invalid:{row}"))?;
        let item = schema(
            if normalized {
                "evalNormalized"
            } else {
                "evalProofnet"
            },
            &value,
        )
        .map_err(|_| format!("formalization_eval_row_invalid:{row}"))?;
        let (original, header, candidate, mut metadata) = if normalized {
            if !ids.insert(text(&item["id"]).into()) {
                return Err("formalization_eval_source_id_duplicate".into());
            }
            let mut metadata = json!({"sourceId": item["id"]});
            for k in [
                "sourceFamily",
                "split",
                "label",
                "labelProvenance",
                "kind",
                "reference",
                "mutation",
            ] {
                if let Some(v) = item.get(k) {
                    metadata[k] = v.clone()
                }
            }
            (
                &item["original"],
                &item["header"],
                &item["candidate"],
                metadata,
            )
        } else {
            let id = item["id"]
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| canonical_json(&item["id"]));
            (
                &item["nl_statement"],
                &item["lean4_src_header"],
                &item["lean4_prediction"],
                json!({"sourceId":id,"sourceFamily":format!("proofnetverif:{id}"),
            "label":if item["correct"]==true || item["correct"].as_f64()==Some(1.){"correct"}else{"incorrect"},"labelProvenance":provenance["labelProvenance"],
            "kind":"external","reference":item["lean4_formalization"]}),
            )
        };
        let mathematics = json!({"original":original,"header":header,"candidate":candidate});
        let id = format!("case_{}", digest(&mathematics));
        if !cases.insert(id.clone()) {
            return Err("formalization_eval_case_duplicate".into());
        }
        let input = json!({"schema":"theorem-os.formalization-review-input.v1","caseId":id,"original":original,"header":header,"candidate":candidate});
        let family = original_family(text(original));
        parents.push(idx);
        for previous in [
            families.insert(text(&metadata["sourceFamily"]).to_owned(), idx),
            originals.insert(family.clone(), idx),
        ]
        .into_iter()
        .flatten()
        {
            let current = find(&mut parents, idx);
            parents[current] = find(&mut parents, previous)
        }
        metadata["caseId"] = json!(id);
        metadata["inputDigest"] = json!(digest(&input));
        metadata["inputFile"] = json!(format!("inputs/{id}.json"));
        metadata["sourceRow"] = row.into();
        metadata["originalFamilySha256"] = family.into();
        if let Some(reference) = metadata.get("reference") {
            metadata["referenceSha256"] = json!(hash(text(reference)))
        }
        records.push(Record { input, metadata });
    }
    if records.is_empty() {
        return Err("formalization_eval_input_empty".into());
    }
    let mut groups = HashMap::<usize, Vec<usize>>::new();
    for i in 0..records.len() {
        groups.entry(find(&mut parents, i)).or_default().push(i)
    }
    let mut bytes = 0;
    for group in groups.values() {
        let values = |k: &str| {
            let mut v = group
                .iter()
                .map(|&i| text(&records[i].metadata[k]))
                .collect::<Vec<_>>();
            v.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
            v.dedup();
            v
        };
        let identity = digest(
            &json!({"sourceFamilies":values("sourceFamily"),"originals":values("originalFamilySha256")}),
        );
        let split = match text(&config["method"]) {
            "explicit-source-family" => {
                let splits = values("split");
                if splits.len() != 1 {
                    return Err("formalization_eval_split_family_leakage".into());
                }
                splits[0].to_owned()
            }
            "supplied-upstream" => text(&config["split"]).into(),
            _ => {
                let sha = hash(&format!("{}\n{identity}", text(&config["seed"])));
                let bucket = u64::from_str_radix(&sha[..12], 16).unwrap() % 10000;
                if bucket < config["validationPercent"].as_u64().unwrap() * 100 {
                    "validation"
                } else {
                    "test"
                }
                .into()
            }
        };
        for &i in group {
            let meta = &mut records[i].metadata;
            meta["splitGroupSha256"] = json!(identity);
            meta["split"] = json!(split);
            bytes += canonical_json(meta).len();
            if bytes > 120 << 20 {
                return Err("formalization_eval_metadata_limit".into());
            }
        }
    }
    Ok(records)
}
pub(super) fn index(records: &[Record]) -> Value {
    json!({"schema":"theorem-os.formalization-review-index.v1","cases":records.iter().map(|r|json!({"caseId":r.metadata["caseId"],"inputDigest":r.metadata["inputDigest"],"inputFile":r.metadata["inputFile"]})).collect::<Vec<_>>()})
}
