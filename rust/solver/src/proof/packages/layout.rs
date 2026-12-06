//! Elaborate Lake configuration in its own namespace. A loaded config can run Lean
//! code; its output can only select files from the independent, Git-verified image.
use super::{Library, Result, UNSUPPORTED, packages};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    fs,
    path::{Component, Path, PathBuf},
    time::Duration,
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Report {
    dir: PathBuf,
    src_dir: PathBuf,
    roots: Vec<String>,
    globs: Vec<String>,
    source_only: bool,
    id: Option<String>,
    options: serde_json::Map<String, Value>,
}

pub(super) async fn read(
    image: &packages::Packages,
    project: &Path,
    manifest: &Value,
    (toolchain, env): (&str, &Value),
    timeout: Duration,
) -> Result<Vec<Library>> {
    let scratch = tempfile::tempdir().map_err(|e| e.to_string())?;
    let root = scratch.path();
    fs::create_dir(root.join(".lake")).map_err(|e| e.to_string())?;
    for name in ["lakefile.toml", "lake-manifest.json", "lean-toolchain"] {
        fs::copy(project.join(name), root.join(name)).map_err(|e| e.to_string())?;
    }
    let mut rows = manifest["packages"].as_array().ok_or(UNSUPPORTED)?.clone();
    let mut names = BTreeSet::new();
    for (i, row) in rows.iter_mut().enumerate() {
        let raw = row["name"].as_str().ok_or(UNSUPPORTED)?;
        let name = raw
            .strip_prefix('«')
            .and_then(|s| s.strip_suffix('»'))
            .unwrap_or(raw);
        names.insert(name.to_owned());
        let config = row["configFile"].as_str().unwrap_or_else(|| {
            if image
                .verified_source(&Path::new(name).join("lakefile.lean"))
                .is_some()
            {
                "lakefile.lean"
            } else {
                "lakefile.toml"
            }
        });
        if !matches!(config, "lakefile.lean" | "lakefile.toml") {
            return Err(UNSUPPORTED.into());
        }
        let source = image
            .verified_source(&Path::new(name).join(config))
            .ok_or(UNSUPPORTED)?;
        let dir = Path::new("packages").join(name);
        fs::create_dir_all(root.join(&dir)).map_err(|e| e.to_string())?;
        fs::copy(source, root.join(&dir).join(config)).map_err(|e| e.to_string())?;
        let lake_dir = Path::new(".lake").join(i.to_string());
        fs::create_dir(root.join(&lake_dir)).map_err(|e| e.to_string())?;
        std::os::unix::fs::symlink(
            Path::new("/workspace").join(lake_dir),
            root.join(&dir).join(".lake"),
        )
        .map_err(|e| e.to_string())?;
        row["dir"] = json!(Path::new("/workspace").join(dir));
        row["type"] = "path".into();
    }
    fs::write(
        root.join("overrides.json"),
        json!({"schemaVersion":"1.2.0","packages":rows}).to_string(),
    )
    .map_err(|e| e.to_string())?;
    let source = include_str!("../layout.lean");
    let source = if toolchain == crate::proof::PIN {
        std::borrow::Cow::Borrowed(source)
    } else {
        std::borrow::Cow::Owned(source.replace(
            "!lib.precompileImports && !lib.config.precompileLibrary",
            "!lib.precompileModules",
        ))
    };
    fs::write(root.join("Layout.lean"), source.as_bytes()).map_err(|e| e.to_string())?;
    let compiler = crate::proof::kernel::compiler(toolchain, env)?;
    let output = crate::statement::isolated(
        root,
        &compiler,
        &[
            "lean".into(),
            "--load-dynlib=/toolchains/elan/lib/lean/libLake_shared.so".into(),
            "--run".into(),
            "Layout.lean".into(),
        ],
        timeout,
    )
    .await;
    if let Some(e) = output.error {
        return Err(e.to_string());
    }
    if !output.status.is_some_and(|s| s.success()) {
        return Err(format!(
            "{UNSUPPORTED}: {} {}",
            String::from_utf8_lossy(&output.stderr).trim(),
            String::from_utf8_lossy(&output.stdout).trim()
        ));
    }
    let reports: Vec<Report> =
        serde_json::from_slice(&output.stdout).map_err(|e| format!("{UNSUPPORTED}: {e}"))?;
    reports
        .into_iter()
        .map(|lib| {
            let dir = lib
                .dir
                .strip_prefix("/workspace/packages")
                .map_err(|_| UNSUPPORTED)?;
            if !dir.to_str().is_some_and(|s| names.contains(s))
                || !lib
                    .src_dir
                    .components()
                    .all(|s| matches!(s, Component::Normal(_) | Component::CurDir))
            {
                return Err(UNSUPPORTED.into());
            }
            Ok(Library {
                source: dir.join(
                    lib.src_dir
                        .components()
                        .filter_map(|c| match c {
                            Component::Normal(part) => Some(part),
                            _ => None,
                        })
                        .collect::<PathBuf>(),
                ),
                roots: lib.roots,
                globs: lib.globs,
                source_only: lib.source_only,
                setup: Some(json!({"package":lib.id,"options":lib.options,"isModule":false,"importArts":{},"dynlibs":[],"plugins":[]})),
            })
        })
        .collect()
}
