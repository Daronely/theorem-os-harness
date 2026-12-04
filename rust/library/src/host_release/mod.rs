//! Host-selected library releases, their replay records and dependency exclusions.
pub mod auto_source;
mod config;
mod coverage;
pub mod legacy;
pub mod registry;
pub use config::{Target, authorize_task, resolve_host, resolve_mapped};
pub(crate) mod json;
mod policy;
use crate::{author::pack, catalog, knowledge::schema::parse_root};
pub use policy::effective;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeSet, HashMap, HashSet};
type Result<T> = std::result::Result<T, String>;
pub const LIMITS: [(&str, usize); 5] = [
    ("pack.json", 40 << 20),
    ("library.json", 8 << 20),
    ("verification.json", 32 << 20),
    ("declaration-metadata.jsonl", 32 << 20),
    ("search-index-manifest.json", 64 << 10),
];
pub type Artifacts = HashMap<String, Vec<u8>>;

fn check(valid: bool, reason: &str) -> Result<()> {
    if valid {
        Ok(())
    } else {
        Err(format!("library_release_{reason}"))
    }
}
fn array(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or_default()
}
fn text(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}
fn sha(bytes: impl AsRef<[u8]>) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn json_digest(v: &Value) -> String {
    sha(catalog::canonical(v.clone()))
}
fn module_name(file: &str) -> String {
    file.trim_end_matches(".lean").replace('/', ".")
}
fn schema(root: &str, value: &Value) -> Result<Value> {
    parse_root(root, value).ok_or_else(|| format!("library_release_schema_invalid: {root}"))
}
pub fn lock_digest(bytes: &[u8]) -> Result<String> {
    let lock = schema("hostLock", &json::parse(bytes)?)?;
    let mut names = HashSet::new();
    let mut packages = Vec::new();
    for package in array(&lock["packages"]) {
        if !names.insert(text(&package["name"])) {
            return Err("library_dependency_duplicate".into());
        }
        let mut identity = package.clone();
        for k in ["scope", "inputRev", "inherited"] {
            identity.as_object_mut().unwrap().shift_remove(k);
        }
        packages.push(identity);
    }
    packages.sort_by(|a, b| text(&a["name"]).cmp(text(&b["name"])));
    Ok(json_digest(&json!(packages)))
}
fn validate_module(
    source: &pack::Source,
    module: &Value,
    library: &Value,
    available: &HashSet<String>,
) -> Result<()> {
    let installed = module_name(&source.file);
    check(
        source.file == format!("Submission/Library/{}", text(&module["source_file"]))
            && module["module"] == installed
            && module["sha256"] == sha(&source.source)
            && json!(source.origin)
                == json!({"kind":"upstream","repository":library["repository"],"commit":library["commit"],"file":module["source_file"]}),
        "module_origin_mismatch",
    )?;
    let mut imports = BTreeSet::new();
    let mut original: Vec<u16> = source.source.encode_utf16().collect();
    for span in theoremos_lean::header::header(&source.source)?
        .imports
        .into_iter()
        .rev()
    {
        if let Some(suffix) = span.name.strip_prefix("Submission.Library.TheoremOS.") {
            let name = format!("TheoremOS.{suffix}");
            check(available.contains(&name), "import_binding_mismatch")?;
            original.splice(span.start..span.end, name.encode_utf16());
            imports.insert(name);
        } else {
            check(
                span.name == "Mathlib" || span.name.starts_with("Mathlib."),
                "import_missing",
            )?;
            imports.insert(span.name);
        }
    }
    check(
        module["imports"] == json!(imports),
        "import_binding_mismatch",
    )?;
    check(
        module["source_sha256"] == sha(String::from_utf16(&original).map_err(|e| e.to_string())?),
        "source_digest_mismatch",
    )
}

pub fn validate(artifacts: &Artifacts, pin: &str) -> Result<Value> {
    for (name, limit) in LIMITS {
        check(
            artifacts.get(name).is_some_and(|b| b.len() <= limit),
            "artifact_size",
        )?;
    }
    let bytes = |k: &str| artifacts[k].as_slice();
    check(
        catalog::digest(pin) && sha(bytes("search-index-manifest.json")) == pin,
        "manifest_digest_mismatch",
    )?;
    let manifest = schema(
        "releaseManifest",
        &json::parse(bytes("search-index-manifest.json"))?,
    )?;
    let descriptors = manifest["artifacts"].as_object().unwrap();
    check(
        descriptors.len() == 4
            && LIMITS[..4]
                .iter()
                .all(|(k, _)| descriptors.contains_key(*k)),
        "artifact_set_mismatch",
    )?;
    for (name, _) in &LIMITS[..4] {
        check(
            descriptors[*name] == json!({"sha256":sha(bytes(name)),"bytes":bytes(name).len()}),
            "artifact_digest_mismatch",
        )?;
    }
    let pack: pack::Pack =
        serde_json::from_value(json::parse(bytes("pack.json"))?).map_err(|e| e.to_string())?;
    pack::validate(&pack)?;
    let library = schema("releaseLibrary", &json::parse(bytes("library.json"))?)?;
    let verification = schema(
        "releaseVerification",
        &json::parse(bytes("verification.json"))?,
    )?;
    check(
        manifest["commit"] == library["commit"] && verification["commit"] == library["commit"],
        "identity_mismatch",
    )?;
    let environment = &library["environment"];
    check(
        &manifest["environment"] == environment
            && &verification["environment"] == environment
            && library["toolchain"] == environment["toolchain"]
            && library["mathlib"] == environment["mathlib"],
        "environment_mismatch",
    )?;
    check(
        manifest["exclusions_sha256"] == json_digest(&library["exclusions"]),
        "exclusions_digest_mismatch",
    )?;
    let modules = array(&library["modules"]);
    let sources: HashSet<_> = modules.iter().map(|m| text(&m["source_file"])).collect();
    check(
        pack.requires.as_ref().is_none_or(Vec::is_empty)
            && sources.len() == modules.len()
            && modules.len() == pack.modules.len()
            && pack
                .modules
                .windows(2)
                .all(|pair| pair[0].file < pair[1].file)
            && pack
                .modules
                .iter()
                .zip(modules)
                .all(|(p, m)| m["file"] == p.file),
        "module_set_mismatch",
    )?;
    for files in library["exclusions"].as_object().unwrap().values() {
        let mut seen = HashSet::new();
        check(
            array(files)
                .iter()
                .map(text)
                .all(|f| sources.contains(f) && seen.insert(f)),
            "exclusions_invalid",
        )?;
    }
    let available = sources.iter().map(|f| module_name(f)).collect();
    for (file, module) in pack.modules.iter().zip(modules) {
        validate_module(file, module, &library, &available)?;
    }
    let identities = modules.iter().map(module_identity).collect::<Vec<_>>();
    check(
        manifest["module_set"]
            == json!({"count":modules.len(),"sha256":json_digest(&json!(identities))}),
        "module_set_mismatch",
    )?;
    let inventory = coverage::inventory(&verification, &library)?;
    let rows =
        std::str::from_utf8(bytes("declaration-metadata.jsonl")).map_err(|e| e.to_string())?;
    check(rows.is_empty() || rows.ends_with('\n'), "metadata_invalid")?;
    let rows = rows
        .split_terminator('\n')
        .map(|line| schema("releaseDeclaration", &json::parse(line.as_bytes())?))
        .collect::<Result<Vec<_>>>()?;
    let mut declared = HashMap::new();
    for module in modules {
        for name in array(&module["declarations"]) {
            check(
                declared.insert(text(name), module).is_none(),
                "declaration_set_mismatch",
            )?;
        }
    }
    check(declared.len() == rows.len(), "declaration_set_mismatch")?;
    for row in &rows {
        let name = text(&row["name"]);
        let module = declared
            .remove(name)
            .ok_or("library_release_declaration_set_mismatch")?;
        check(
            row["installed_file"] == module["file"],
            "declaration_binding_mismatch",
        )?;
        coverage::declaration(
            row,
            module,
            &library,
            inventory.get(name),
            &descriptors["verification.json"]["sha256"],
            &verification["replay"]["coverage"]["declaration_set_sha256"],
        )?;
    }
    check(
        rows.windows(2)
            .all(|pair| text(&pair[0]["id"]) <= text(&pair[1]["id"])),
        "declaration_order",
    )?;
    check(
        manifest["declaration_set"]
            == json!({"count":rows.len(),"sha256":json_digest(&json!(rows.iter().map(declaration_identity).collect::<Vec<_>>()))}),
        "declaration_set_mismatch",
    )?;
    Ok(
        json!({"manifestSha256":pin,"commit":library["commit"],"environment":environment,"pack":pack,"modules":modules,"exclusions":library["exclusions"],"declarations":rows}),
    )
}
fn module_identity(m: &Value) -> Value {
    json!({"file":m["file"],"module":m["module"],"sha256":m["sha256"]})
}
fn declaration_identity(d: &Value) -> Value {
    json!({"id":d["id"],"name":d["name"],"module":d["installed_module"]})
}
