//! Search the frozen corpus and, when configured, query names in the sealed Lean project.
use super::*;
use std::{collections::HashMap, path::PathBuf};
use theoremos_lean::worker;
use theoremos_library::formalization::{elaboration, retrieval as packet};
use theoremos_retrieval::{Scanner, search};

const CORPUS: &str = "retrieval-corpus.json";
const RESULT: &str = "retrieval-result.json";

fn corpus(directory: &Path, config: &Value) -> Result<String> {
    let raw = io::text(&directory.join(CORPUS), isize::MAX as usize)?;
    if config["corpusSha256"] != hash(&raw) {
        return Err("formalization_retrieval_corpus_changed".into());
    }
    Ok(raw)
}

fn workspace(config: &Value) -> Result<&Path> {
    let root = Path::new(config["workspace"].as_str().unwrap());
    io::canonical(root)?;
    Ok(root)
}

fn verify_sources(root: &Path, raw: &str, cancel: &Cancellation) -> Result<()> {
    let mut scanner = Scanner::open(root, raw)?;
    while scanner.next_source()?.is_some() {
        if cancel.stopped() {
            return Err("formalization_cancelled".into());
        }
    }
    Ok(())
}

fn lexical(
    root: &Path,
    raw: &str,
    queries: &mut [Value],
    cancel: &Cancellation,
) -> Result<Vec<Value>> {
    let corpus: Value = serde_json::from_str(raw).map_err(|error| error.to_string())?;
    let mut lists = Vec::new();
    if queries.is_empty() {
        verify_sources(root, raw, cancel)?;
    }
    for batch in queries.chunks(8) {
        if cancel.stopped() {
            return Err("formalization_cancelled".into());
        }
        let names: Vec<_> = batch
            .iter()
            .map(|query| query["query"].as_str().unwrap().into())
            .collect();
        let found = search::run(root, raw, &names, None, 15., None, true)?;
        let found: Value = serde_json::from_str(&found).map_err(|error| error.to_string())?;
        lists.extend(found["queries"].as_array().unwrap().iter().cloned());
    }
    let identities = corpus["sources"]
        .as_array()
        .unwrap()
        .iter()
        .map(|source| {
            let path = source["identity"]["path"].as_str().unwrap();
            let lookup = if let Some(root) = corpus["packageSourceRoot"].as_str() {
                Path::new(root).join(path.strip_prefix(".lake/packages/").unwrap())
            } else if let Some(project) = corpus["projectSubdirectory"].as_str() {
                Path::new(project).join(path)
            } else {
                PathBuf::from(path)
            };
            (lookup, source)
        })
        .collect::<HashMap<_, _>>();
    for (query, list) in queries.iter_mut().zip(&lists) {
        query["totalMatches"] = list["totalMatches"].clone();
        query["truncated"] = list["truncated"].clone();
        query["resultCount"] = list["results"].as_array().unwrap().len().into();
    }

    let mut hints: Vec<Value> = Vec::new();
    let mut seen = HashMap::<(String, u64, String), usize>::new();
    let ranks = lists
        .iter()
        .map(|list| list["results"].as_array().unwrap().len())
        .max()
        .unwrap_or(0);
    for rank in 0..ranks {
        for (query_index, list) in lists.iter().enumerate() {
            let Some(found) = list["results"].get(rank) else {
                continue;
            };
            let mut hint = found.clone();
            let source = identities
                .get(Path::new(hint["sourceFile"].as_str().unwrap()))
                .ok_or("formalization_retrieval_source_unbound")?;
            let identity = &source["identity"];
            hint["sourceFile"] = identity["path"].clone();
            hint["sourceSha256"] = identity["sha256"].clone();
            hint["packageName"] = "mathlib".into();
            hint["packageRevision"] = source["packageRevision"].clone();
            let score = hint.as_object_mut().unwrap().shift_remove("score").unwrap();
            let key = (
                hint["sourceFile"].as_str().unwrap().to_owned(),
                hint["sourceLine"].as_u64().unwrap(),
                hint["qualifiedName"].as_str().unwrap().to_owned(),
            );
            let occurrence = json!({"queryIndex":query_index,"rank":rank+1,"score":score});
            let index = *seen.entry(key).or_insert(hints.len());
            if index == hints.len() {
                hint["occurrences"] = json!([occurrence]);
                hints.push(hint);
            } else {
                hints[index]["occurrences"]
                    .as_array_mut()
                    .unwrap()
                    .push(occurrence);
            }
        }
    }
    Ok(hints)
}

async fn exact(
    dir: &Path,
    queries: &[Value],
    config: &Value,
    env: &environment::Env,
    deadline: Option<Instant>,
    cancel: Cancellation,
) -> Result<Value> {
    const FILE: &str = "LibrarySymbols.lean";
    const STAGE: &str = "lean_library_symbols";
    let project = compiler::project(dir, "mathlib")?;
    let source = packet::symbol_program(queries);
    let query_digest = hash(&source);
    frozen(&project.join(FILE), &source)?;
    let mut query = project_value(config, "theorem-os.lean-library-symbol-query.v1");
    query["names"] = queries.iter().map(|q| q["name"].clone()).collect();
    query["querySha256"] = query_digest.clone().into();
    replay::frozen_json(&dir.join("query.json"), &query)?;

    let (runtime, _mount) = compiler::prepare_runtime(
        dir,
        &project,
        "mathlib",
        env,
        deadline,
        cancel.clone(),
        STAGE,
    )
    .await?;
    let identity = worker::diagnostic_identity(&project, &runtime).await?;
    let tool = identity
        .1
        .as_deref()
        .ok_or("lean_library_symbols_tool_identity_unavailable")?;
    let diagnostics = worker::files_with_output_limit(
        &project,
        &[FILE.into()],
        runtime.clone(),
        compiler::time_left(deadline, STAGE)?,
        cancel.clone(),
        |_| {},
        1_000_000,
    )
    .await?;
    replay::frozen_json(&dir.join("diagnostics.json"), &diagnostics)?;
    if diagnostics["exitCode"].as_f64() != Some(0.)
        || diagnostics["timedOut"] == true
        || diagnostics["aborted"] == true
        || cancel.stopped()
    {
        return Err(format!(
            "lean_library_symbols_diagnostics_failed: {}",
            compiler::error_text(&diagnostics)
        ));
    }
    let observation = elaboration::observe_query(
        dir,
        FILE,
        &source,
        "mathlib",
        (&identity.0, tool),
        &diagnostics,
    )?;
    if worker::diagnostic_identity(&project, &runtime).await? != identity {
        return Err("lean_library_symbols_execution_changed".into());
    }
    compiler::time_left(deadline, STAGE)?;
    let symbols = inspect_json(&project.join(".lake/library-symbols.json"), 8_000_000)?;
    let mut value = project_value(config, "theorem-os.lean-library-symbols.v1");
    value["authority"] = "advisory-lean-process".into();
    value["observation"] = observation;
    value["querySha256"] = query_digest.into();
    value["symbolsSha256"] = digest(&symbols).into();
    value["symbols"] = symbols;
    replay::frozen_json(&dir.join("library-symbols.json"), &value)?;
    Ok(value)
}

fn project_value(config: &Value, schema: &str) -> Value {
    let mut value = project(
        config,
        &["environmentDigest", "toolchain", "mathlibRevision"],
    );
    value["schema"] = schema.into();
    value["environment"] = "mathlib".into();
    value
}

pub(super) fn instruction(config: &Value, instructions: &mut String) {
    instructions.push_str("\nUse INPUT.json retrieval hints from the pinned Mathlib sources to implement the plan. Headers may be truncated. Check declarations in the pinned Lean environment and preserve the original mathematical task.");
    if config.get("symbolProtocol").is_some() {
        instructions.push_str("\nThe librarySymbols section records exact case-sensitive name lookups in Lean. Existing entries include the closed type and direct structure fields. An absent exact name may still have aliases or equivalent definitions.");
    }
}

impl Job<'_> {
    pub(super) async fn retrieve(
        &mut self,
        round: &Path,
        config: &Value,
        plan: &Value,
    ) -> Result<Value> {
        let result = self.retrieve_inner(round, config, plan).await;
        result.map_err(|error| format!("formalization_retrieval_failed: {error}"))
    }

    async fn retrieve_inner(
        &mut self,
        round: &Path,
        config: &Value,
        plan: &Value,
    ) -> Result<Value> {
        let expected = self.state["activeRound"]["retrievalDigest"]
            .as_str()
            .map(str::to_owned);
        let directory = self.directory.to_owned();
        let retrieve = config.clone();
        let cancel = self.cancel.clone();
        let resolved = config.get("queryProtocol").is_some();
        let saved = expected.is_some();
        let raw = tokio::task::spawn_blocking(move || {
            let raw = corpus(&directory, &retrieve)?;
            if saved || resolved {
                verify_sources(workspace(&retrieve)?, &raw, &cancel)?;
            }
            Ok::<_, String>(raw)
        })
        .await
        .map_err(|error| error.to_string())??;
        self.check_running()?;
        if let Some(expected) = expected {
            let value = inspect_json(&round.join(RESULT), 16_000_000)?;
            if digest(&value) != expected {
                return Err("formalization_checkpoint_changed:retrieval".into());
            }
            packet::check_packet(config, plan, &value)?;
            return Ok(value);
        }

        let symbols = if config.get("symbolProtocol").is_some() {
            let queries = packet::symbol_queries(plan);
            let dir = round.join(format!("library-symbols-{}", id()?));
            let symbols = exact(
                &dir,
                &queries,
                config,
                &self.env,
                self.timeout("maxCompileSeconds"),
                self.cancel.clone(),
            )
            .await?;
            Some((queries, symbols))
        } else {
            None
        };
        self.check_running()?;
        let root = workspace(config)?.to_owned();
        let resolution = symbols
            .as_ref()
            .filter(|_| resolved)
            .map(|(q, s)| (q.as_slice(), s));
        let (mut queries, omitted) = packet::lexical_queries(plan, resolution);
        let cancel = self.cancel.clone();
        let (queries, hints) = tokio::task::spawn_blocking(move || {
            let hints = lexical(&root, &raw, &mut queries, &cancel)?;
            Ok::<_, String>((queries, hints))
        })
        .await
        .map_err(|error| error.to_string())??;
        self.check_running()?;
        let (version, algorithm) = if resolved {
            (3, "installed-plan-resolved-objects-v1")
        } else if symbols.is_some() {
            (2, "installed-plan-lexical-symbols-v1")
        } else {
            (1, "installed-plan-lexical-blend-v1")
        };
        let mut value = json!({
            "schema": format!("theorem-os.formalization-retrieval.v{version}"), "algorithm":algorithm,
            "configurationDigest":digest(config), "corpusSha256":config["corpusSha256"],
            "planDigest":digest(plan), "environmentDigest":config["environmentDigest"], "queries":queries, "hints":hints
        });
        if let Some((queries, symbols)) = symbols {
            value["librarySymbolQueries"] = json!(queries);
            value["librarySymbols"] = symbols;
        }
        if resolved {
            value["omittedObjectQueries"] = json!(omitted);
        }
        packet::check_packet(config, plan, &value)?;
        replay::durable(&round.join(RESULT), &value)?;
        self.state["activeRound"]["retrievalDigest"] = digest(&value).into();
        self.save()?;
        Ok(value)
    }
}
