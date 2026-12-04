//! Compile each local module in its own project, passing only its harvested outputs to dependants.
use super::*;
use theoremos_lean::{configuration::FILES, module_store};

struct Built {
    key: String,
    stem: PathBuf,
    suffixes: Vec<String>,
}
fn stage(source: &Path, root: &Path, store: &Path, imports: &[&Built]) -> Result<()> {
    fs::create_dir(root)?;
    for file in FILES {
        let src = source.join(file);
        canonical(&src)?;
        if src.try_exists()? {
            let dest = root.join(file);
            fs::create_dir_all(dest.parent().ok_or("math_path_invalid")?)?;
            fs::copy(src, dest)?;
        }
    }
    for module in imports {
        for suffix in &module.suffixes {
            let mut name = module.stem.as_os_str().to_owned();
            name.push(suffix);
            let dest = root.join(name);
            fs::create_dir_all(dest.parent().ok_or("math_path_invalid")?)?;
            fs::copy(store.join(format!("{}{suffix}", module.key)), dest)?;
        }
    }
    Ok(())
}

pub(super) fn compile(
    run: &Verification,
    modules: &[sources::Module],
    file: &str,
    program: &str,
    queries: &[Value],
) -> Result<(Value, Value)> {
    let directory = tempfile::Builder::new()
        .prefix("theoremos-seed-lean-")
        .tempdir_in(
            std::env::var_os("TMPDIR")
                .map(PathBuf::from)
                .unwrap_or_else(std::env::temp_dir),
        )?;
    let store = directory.path().join("objects");
    fs::create_dir(&store)?;
    let mut built = HashMap::<String, Built>::new();
    let mut closures = HashMap::<String, HashSet<String>>::new();
    let compile = |root: &Path, path: &str| {
        run.runner.runtime.block_on(worker::generated_query(
            root,
            path,
            run.runner.env.clone(),
            run.runner
                .timeout
                .map(|limit| limit.saturating_sub(run.clock.elapsed())),
            run.runner.cancel.clone(),
        ))
    };
    for (i, module) in modules.iter().enumerate() {
        run.runner.cancellation()?;
        let mut closure = HashSet::new();
        for import in &module.imports {
            closure.extend(
                closures
                    .get(import)
                    .ok_or("math_local_module_graph_incomplete")?
                    .iter()
                    .cloned(),
            );
            closure.insert(import.clone());
        }
        let root = directory.path().join(i.to_string());
        let deps = closure.iter().map(|name| &built[name]).collect::<Vec<_>>();
        stage(run.project, &root, &store, &deps)?;
        let path = root.join(&module.file);
        fs::create_dir_all(path.parent().ok_or("math_path_invalid")?)?;
        let bytes = fs::read(run.project.join(&module.file))?;
        if crate::recovery::digest(&bytes) != module.source_digest {
            return Err("math_declaration_artifact_source_changed".into());
        }
        fs::write(path, bytes)?;
        let result = compile(&root, &module.file)?;
        if result["exitCode"] != 0 {
            return Ok((result, Value::Null));
        }
        let key = crate::recovery::digest(&module.file);
        let stem = Path::new(worker::library_dir(&root)).join(module.module.replace('.', "/"));
        let assets = module_store::harvest(
            &store,
            &key,
            &root,
            stem.to_str().ok_or("math_path_invalid")?,
        )
        .filter(|v| !v.is_empty())
        .ok_or("math_lean_module_compiler_output_invalid")?;
        let suffixes = assets.into_iter().map(|a| a.suffix().to_owned()).collect();
        built.insert(
            module.file.clone(),
            Built {
                key,
                stem,
                suffixes,
            },
        );
        closures.insert(module.file.clone(), closure);
    }
    let root = directory.path().join("query");
    stage(
        run.project,
        &root,
        &store,
        &built.values().collect::<Vec<_>>(),
    )?;
    let path = Path::new(file)
        .parent()
        .unwrap_or(Path::new(""))
        .join(format!(".theoremos-seed-{}.lean", random()?));
    fs::create_dir_all(root.join(&path).parent().ok_or("math_path_invalid")?)?;
    fs::write(root.join(&path), program)?;
    let result = compile(&root, path.to_str().ok_or("math_path_invalid")?)?;
    let exports = if result["exitCode"] == 0 {
        declaration_exports(
            &stdout_for_query(&result),
            queries,
            &json!({"files":modules.iter().map(|m| &m.file).collect::<Vec<_>>()}),
        )?
    } else {
        Value::Null
    };
    Ok((result, exports))
}
