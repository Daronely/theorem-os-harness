//! Import the worker's validated catalog into the owner's immutable catalog history.
use crate::{ReadError, identity, record_file};
use serde_json::{Map, Value, json};
use std::{collections::BTreeMap, fs, path::Path, sync::LazyLock};
use theoremos_lean::configuration::canonical_json;
use theoremos_library::knowledge::archive::Archive;

static COLLATOR: LazyLock<icu_collator::CollatorBorrowed<'static>> = LazyLock::new(|| {
    icu_collator::Collator::try_new(Default::default(), Default::default()).unwrap()
});

fn rows(base: &mut Value, incoming: &mut Value, field: &str) {
    let mut existing: BTreeMap<String, Value> = base[field]
        .take()
        .as_array_mut()
        .into_iter()
        .flat_map(std::mem::take)
        .map(|row| (row["id"].as_str().unwrap().to_owned(), row))
        .collect();
    for mut row in incoming[field]
        .take()
        .as_array_mut()
        .into_iter()
        .flat_map(std::mem::take)
    {
        let id = row["id"].as_str().unwrap().to_owned();
        let origins = row["provenance"].take();
        let entry = existing.entry(id).or_insert(row);
        if !entry["provenance"].is_array() {
            entry["provenance"] = json!([]);
        }
        let stored = entry["provenance"].as_array_mut().unwrap();
        for origin in origins.as_array().unwrap() {
            if !stored
                .iter()
                .any(|saved| canonical_json(saved) == canonical_json(origin))
            {
                stored.push(origin.clone());
            }
        }
        stored.sort_by(|a, b| COLLATOR.compare(&canonical_json(a), &canonical_json(b)));
    }
    if !existing.is_empty() || field == "entries" {
        base[field] = Value::Array(existing.into_values().collect());
    } else {
        base.as_object_mut().unwrap().shift_remove(field);
    }
}

fn merge(mut base: Value, mut incoming: Value) -> Result<Value, ReadError> {
    for field in ["contexts", "sources"] {
        let objects = incoming[field]
            .as_object_mut()
            .map(std::mem::take)
            .unwrap_or_default();
        base[field].as_object_mut().unwrap().extend(objects);
    }
    rows(&mut base, &mut incoming, "entries");
    rows(&mut base, &mut incoming, "routeFindings");
    Archive::validate_inline(base).map_err(ReadError::Invalid)
}

fn catalog_path(owner: &Path, digest: &Value) -> Result<std::path::PathBuf, ReadError> {
    let digest = digest
        .as_str()
        .filter(|value| {
            value.len() == 64
                && value
                    .bytes()
                    .all(|ch| matches!(ch, b'0'..=b'9' | b'a'..=b'f'))
        })
        .ok_or_else(|| ReadError::Invalid("web_knowledge_catalog_invalid".into()))?;
    Ok(owner.join("catalogs").join(digest).join("catalog.json"))
}

fn open(path: &Path, pin: Option<&str>) -> Result<Archive, ReadError> {
    Archive::open(
        path.to_str()
            .ok_or_else(|| ReadError::Invalid("math_path_invalid".into()))?,
        pin,
    )
    .map_err(ReadError::Invalid)
}

pub fn import(root: &Path, owner: &str, incoming: Value) -> Result<String, ReadError> {
    let incoming = Archive::validate_inline(incoming).map_err(ReadError::Invalid)?;
    let owner = root.join("owners").join(owner);
    let index = owner.join("catalogs.json");
    let mut records = match identity::record(&index)? {
        None => Vec::new(),
        Some(Value::Array(records)) => records,
        Some(_) => return Err(ReadError::Invalid("web_knowledge_catalog_invalid".into())),
    };
    let base = if let Some(previous) = records.last() {
        let path = catalog_path(&owner, &previous["digest"])?;
        let previous = open(&path, previous["manifestDigest"].as_str())?
            .materialize()
            .map_err(ReadError::Invalid)?;
        merge(previous, incoming)?
    } else {
        let empty = json!({
            "schema":"theorem-os.theorem-knowledge.v1",
            "evidence":"recorded-not-replayed", "requiresFreshCheck":true,
            "entries":[], "contexts":{}, "sources":{}
        });
        merge(empty, incoming)?
    };
    let canonical = canonical_json(&base) + "\n";
    let digest = identity::digest(&canonical);
    if records.iter().any(|entry| entry["digest"] == digest) {
        return Ok(digest);
    }
    let manifest = catalog_path(&owner, &Value::from(digest.clone()))?;
    let destination = manifest.parent().unwrap();
    let parent = destination.parent().unwrap();
    record_file::ensure_directory(parent)?;
    if !destination.is_dir() {
        let stage = tempfile::tempdir_in(parent)?;
        let inline = stage.path().join("inline.json");
        fs::write(&inline, canonical)?;
        let staging = stage.path().join("packed");
        record_file::ensure_directory(&staging)?;
        open(&inline, Some(&digest))?
            .pack(staging.join("catalog.json").to_str().unwrap())
            .map_err(ReadError::Invalid)?;
        fs::rename(staging, destination)?;
        fs::File::open(parent)?.sync_all()?;
    }
    let archive = open(&manifest, None)?;
    let mut info: Map<String, Value> = archive.stats().as_object().unwrap().clone();
    let manifest_digest = archive.digest.clone();
    let saved = archive.materialize().map_err(ReadError::Invalid)?;
    if identity::digest(&(canonical_json(&saved) + "\n")) != digest {
        return Err(ReadError::Invalid("math_knowledge_identity_changed".into()));
    }
    info.insert("manifestDigest".into(), manifest_digest.into());
    info.insert("digest".into(), digest.clone().into());
    info.insert("createdAt".into(), super::now().into());
    records.push(info.into());
    record_file::write_record(&index, &records)?;
    Ok(digest)
}
