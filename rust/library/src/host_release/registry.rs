//! Immutable authorizations in the host registry. Both historical layouts bind the same bytes.
use super::{
    Result, array, auto_source, config::host_file, json_digest, module_name, schema, sha, text,
};
use crate::{author::pack, io};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::Write,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
};
use theoremos_lean::declarations::{self, Mode};

fn location(config: &Value, workspace: &Path, kind: &str, key: &str) -> Result<PathBuf> {
    let root = Path::new(text(&config["autoLibraryDirectory"]));
    if !root.is_absolute() {
        return Err("library_auto_registry_required".into());
    }
    if root.as_os_str() != io::absolute(root)?.as_os_str() {
        return Err("math_path_invalid".into());
    }
    io::canonical(root)?;
    if root.starts_with(workspace) || workspace.starts_with(root) {
        return Err("library_auto_registry_workspace_overlap".into());
    }
    Ok(root.join(kind).join(sha(key)).join("entry.json"))
}
fn read(file: &Path, workspace: &Path) -> Result<Option<Vec<u8>>> {
    let candidate = |file: &Path| -> Result<Option<Vec<u8>>> {
        io::canonical(file)?;
        if file.try_exists().map_err(|e| e.to_string())? {
            Ok(Some(host_file(file, workspace, 64 << 20)?))
        } else {
            Ok(None)
        }
    };
    let current = candidate(file)?;
    let old = candidate(&file.parent().unwrap().with_extension("json"))?;
    if matches!((&current,&old),(Some(a),Some(b)) if a != b) {
        return Err("library_auto_authorization_changed".into());
    }
    Ok(current.or(old))
}
pub(super) fn task(config: &Value, workspace: &Path) -> Result<Option<Value>> {
    let file = location(
        config,
        workspace,
        "tasks",
        workspace.to_str().ok_or("math_path_invalid")?,
    )?;
    read(&file, workspace)?
        .map(|bytes| schema("hostDerived", &super::json::parse(&bytes)?))
        .transpose()
}

fn sync_dir(path: &Path) -> std::io::Result<()> {
    fs::File::open(path)?.sync_all()
}

fn write(file: &Path, workspace: &Path, contents: &[u8]) -> Result<()> {
    let destination = file.parent().unwrap();
    let parent = destination.parent().unwrap();
    let compare = || {
        if read(file, workspace)?.as_deref() != Some(contents) {
            return Err("library_auto_authorization_changed".into());
        }
        sync_dir(parent).map_err(|e| e.to_string())
    };
    if read(file, workspace)?.is_some() {
        return compare();
    }
    let existing = parent
        .ancestors()
        .find(|p| p.is_dir())
        .ok_or("math_path_invalid")?;
    fs::DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(parent)
        .map_err(|e| e.to_string())?;
    for path in parent.ancestors() {
        sync_dir(path).map_err(|e| e.to_string())?;
        if path == existing {
            break;
        }
    }
    let tmp = tempfile::Builder::new()
        .prefix(".pending-")
        .tempdir_in(parent)
        .map_err(|e| e.to_string())?;
    let mut data = fs::OpenOptions::new()
        .mode(0o400)
        .write(true)
        .create_new(true)
        .open(tmp.path().join("entry.json"))
        .map_err(|e| e.to_string())?;
    data.write_all(contents)
        .and_then(|_| data.sync_all())
        .and_then(|_| sync_dir(tmp.path()))
        .map_err(|e| e.to_string())?;
    if read(file, workspace)?.is_none() {
        match fs::rename(tmp.path(), destination) {
            Ok(()) => {}
            Err(e) if matches!(e.raw_os_error(), Some(libc::EEXIST | libc::ENOTEMPTY)) => {}
            Err(e) => return Err(e.to_string()),
        }
    }
    compare()
}

/// The host supplies the canonical payload. A reader authenticates an exact byte match.
pub fn evidence(
    config_path: &Path,
    workspace: &Path,
    kind: &str,
    key: &str,
    contents: &str,
    publish: bool,
) -> Result<bool> {
    if !matches!(kind, "records" | "builds") {
        return Err("library_auto_registry_kind".into());
    }
    let workspace = io::absolute(workspace)?;
    let config = schema(
        "hostConfig",
        &super::json::parse(&host_file(config_path, &workspace, 2 << 20)?)?,
    )?;
    let file = location(&config, &workspace, kind, key)?;
    if publish {
        write(&file, &workspace, contents.as_bytes())?;
    }
    Ok(read(&file, &workspace)?.as_deref() == Some(contents.as_bytes()))
}

pub(super) fn derive(parent: &Value, entry: &Value) -> Result<Value> {
    let pack_value = &entry["pack"];
    if !pack_value.is_null() {
        let pack: pack::Pack = serde_json::from_value(pack_value.clone())
            .map_err(|e| format!("math_library_pack_invalid: {e}"))?;
        pack::validate(&pack)?;
        if pack.requires.is_some_and(|r| !r.is_empty()) {
            return Err("library_auto_external_requirement".into());
        }
    }
    let originals: HashMap<_, _> = array(&parent["pack"]["modules"])
        .iter()
        .map(|m| (text(&m["file"]), m))
        .collect();
    let sources = array(&pack_value["modules"]);
    let available: HashSet<String> = sources
        .iter()
        .map(|m| module_name(text(&m["file"])))
        .collect();
    let mut modules = Vec::new();
    let mut declarations = Vec::new();
    for item in sources {
        let file = text(&item["file"]);
        let source = text(&item["source"]);
        if let Some(original) = originals.get(file) {
            if *original != item {
                return Err("library_auto_base_changed".into());
            }
        } else {
            let name = Path::new(file)
                .file_stem()
                .and_then(|p| p.to_str())
                .unwrap_or("");
            if file != format!("Submission/Library/Auto/{name}.lean")
                || item["origin"]["kind"] != "run"
                || !auto_source::inspect(name, source, &available, false).is_empty()
            {
                return Err("library_auto_addition_invalid".into());
            }
        }
        let module = module_name(file);
        modules.push(json!({"file":file,"module":module,"sha256":sha(source)}));
        let regions = declarations::scan(source, Mode::Named);
        for name in declarations::qualified_names(source, &regions) {
            declarations.push(json!({"name":name,"module":module}));
        }
    }
    modules.sort_by(|a, b| text(&a["file"]).cmp(text(&b["file"])));
    let retained = array(&parent["declarations"])
        .iter()
        .filter(|d| modules.iter().any(|m| m["file"] == d["installed_file"]))
        .collect::<Vec<_>>();
    let mut binding = parent["binding"].clone();
    binding["taskId"] = entry["taskId"].clone();
    binding["effectivePackDigest"] =
        sha(theoremos_lean::configuration::canonical_json(pack_value)).into();
    binding["moduleSetSha256"] = json_digest(&json!(modules)).into();
    binding["declarationSetSha256"] = json_digest(&json!(declarations)).into();
    binding["autoComposition"] = json!({"parentTaskId":entry["parent"]["taskId"],"parentBindingSha256":json_digest(&parent["binding"]),"provenanceSha256":entry["provenanceSha256"]});
    Ok(json!({"pack":pack_value,"binding":binding,"modules":modules,"declarations":retained}))
}
pub(super) fn authorize(
    config: &Value,
    workspace: &Path,
    parent: &Value,
    entry: &Value,
    contents: &str,
) -> Result<()> {
    if entry["parentBinding"] != parent["binding"] {
        return Err("library_host_binding_changed".into());
    }
    if entry["taskId"] != entry["parent"]["taskId"]
        && array(&config["tasks"])
            .iter()
            .any(|m| m["taskId"] == entry["taskId"] && m.get("benchmarkCommit").is_none())
    {
        return Err("library_auto_task_mapping_conflict".into());
    }
    derive(parent, entry)?;
    let file = location(
        config,
        workspace,
        "tasks",
        workspace.to_str().ok_or("math_path_invalid")?,
    )?;
    write(&file, workspace, contents.as_bytes())
}
