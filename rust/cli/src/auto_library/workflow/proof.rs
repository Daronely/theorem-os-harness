//! Prepare and verify ordinary Lean tasks and publish the declarations extracted from them.
use super::*;
use std::collections::{BTreeMap, VecDeque};
use theoremos_lean::{
    configuration::canonical_library_json,
    type_worker::{self, Query},
    worker::Cancellation,
};
use theoremos_library::{auto::build as pack, host_release::auto_source};

fn modules(pack: &Value) -> HashSet<String> {
    array(&pack["modules"])
        .iter()
        .map(|item| pack::import_name(string(&item["file"])))
        .collect()
}
fn closure(pack: &Value, source: &str) -> Value {
    let modules = array(&pack["modules"]);
    let imports = |source: &str| pack::imports(source).unwrap_or_default();
    let by_import: BTreeMap<_, _> = modules
        .iter()
        .map(|module| (pack::import_name(string(&module["file"])), module))
        .collect();
    let mut queue = VecDeque::from(imports(source));
    let mut reached = HashSet::new();
    while let Some(import) = queue.pop_front() {
        if let Some(item) = by_import.get(&import)
            && reached.insert(string(&item["file"]))
        {
            queue.extend(imports(string(&item["source"])));
        }
    }
    if reached.is_empty() {
        Value::Null
    } else {
        json!({"schema":pack::PACK_SCHEMA,"modules":modules.iter().filter(|m| reached.contains(string(&m["file"]))).collect::<Vec<_>>()})
    }
}
fn auto_file(name: &str) -> String {
    format!("Submission/Library/Auto/{name}.lean")
}
fn prover_task(name: &str) -> String {
    format!(
        "Prove the theorems of the TheoremOS library module {name} (namespace TheoremOS.Auto.{name}). Replace each sorry with a proof.\nDo not change any statement or definition. You may add helper lemmas inside the module namespace.\nTheorems left unproved are dropped from the library together with the declarations that mention them."
    )
}
fn header(source: &str, name: &str, plan: &Value) -> String {
    let import_end = theoremos_lean::header::header(source)
        .ok()
        .and_then(|header| header.imports.last().map(|span| span.end));
    let at = import_end
        .map(|end| {
            let offset = source
                .char_indices()
                .scan(0, |units, (byte, ch)| {
                    let boundary = *units;
                    *units += ch.len_utf16();
                    Some((boundary, byte))
                })
                .find(|(units, _)| *units >= end)
                .map_or(source.len(), |(_, byte)| byte);
            source[offset..]
                .find('\n')
                .map_or(source.len(), |line| offset + line + 1)
        })
        .unwrap_or(0);
    let comment = |s: &str| -> String {
        s.chars()
            .map(|c| {
                if matches!(c, '\u{0}'..='\u{8}' | '\u{b}'..='\u{1f}' | '\u{7f}') {
                    ' '
                } else {
                    c
                }
            })
            .collect::<String>()
            .replace("-/", "- /")
            .replace("/-", "/ -")
    };
    let (prefix, rest) = source.split_at(at);
    let mut out = prefix.to_owned();
    if !prefix.is_empty() && !prefix.ends_with('\n') {
        out.push('\n');
    }
    if import_end.is_some() {
        out.push('\n');
    }
    out += &format!(
        "/-! # TheoremOS auto-library module {name}\n\n{}\n\n",
        comment(string(&plan["summary"]).trim())
    );
    if plan["target"].is_string() && plan["application"].is_string() && plan["remaining"].is_array()
    {
        out += &format!(
            "Planned use for the triggering challenge:\n* {}: {}\n",
            comment(string(&plan["target"])),
            comment(string(&plan["application"]))
        );
        for item in array(&plan["remaining"]) {
            out += &format!("* Remaining: {}\n", comment(string(item)));
        }
        out.push('\n');
    }
    if !array(&plan["sources"]).is_empty() {
        out += "Sources:\n";
        for item in array(&plan["sources"]) {
            out += &format!("* {}\n", comment(string(item).trim()));
        }
        out.push('\n');
    }
    out += "Written by the TheoremOS library planner and proved by a TheoremOS solver run before solving the problem\nrecorded in the pool record. Only declarations Lean accepted with no gaps are kept. -/\n";
    out + rest
}
fn diagnostics(heading: &str, file: &Path) -> String {
    let value = load(file, 64 << 20).ok().flatten().unwrap_or(Value::Null);
    let body = if value["timedOut"] == true {
        "Lean did not finish in time. Make the definitions and statements cheaper to elaborate."
            .into()
    } else {
        let errors = array(&value["messages"])
            .iter()
            .filter(|message| {
                let text = string(&message["message"]);
                message["severity"] == "error"
                    || text.contains("declaration uses 'sorry'")
                    || text.contains("declaration uses sorry")
            })
            .take(12)
            .map(|message| {
                let line = message["line"]
                    .as_u64()
                    .map(|line| format!("line {line}:{}: ", number(&message["column"])))
                    .unwrap_or_default();
                line + &clip(string(&message["message"]).trim(), 1200)
            })
            .collect::<Vec<_>>();
        if errors.is_empty() {
            let raw = ["stderr", "stdout"]
                .into_iter()
                .map(|key| string(&value[key]).trim())
                .find(|s| !s.is_empty())
                .unwrap_or("Lean reported no message.");
            clip(raw, 4000)
        } else {
            errors.join("\n")
        }
    };
    clip(&format!("{heading}\n{body}"), 16_000)
}
fn result_path(directory: &Path) -> PathBuf {
    directory.join("result.json")
}
fn runtime_path(directory: &Path) -> PathBuf {
    directory.join("result.json.runtime")
}
fn result(directory: &Path) -> Result<Value> {
    Ok(load(&result_path(directory), 64 << 20)?.unwrap_or(Value::Null))
}
fn case_path(directory: &Path, case: &Value, prefix: &str) -> Result<PathBuf> {
    let case = case
        .as_str()
        .filter(|name| name.starts_with(prefix) && !name.contains('/') && !name.contains('\\'))
        .ok_or("auto_library_case_invalid")?;
    Ok(directory.join(case))
}
fn same_json(left: &Value, right: &Value) -> bool {
    canonical_library_json(left) == canonical_library_json(right)
}

impl Workflow<'_> {
    async fn solve(&self, directory: &Path, mut flags: Vec<String>) -> Result<()> {
        self.lease.held().map_err(|e| e.to_string())?;
        let prover = &self.request["prover"];
        let mut args = vec![
            "--workspace".into(),
            directory.join("workspace").to_string_lossy().into_owned(),
            "--task-file".into(),
            directory.join("task.md").to_string_lossy().into_owned(),
            "--output".into(),
            result_path(directory).to_string_lossy().into_owned(),
            "--build-manifest".into(),
            string(&self.request["buildManifestRef"]).into(),
            format!("--model={}", string(&prover["model"])),
            format!("--effort={}", string(&prover["effort"])),
            format!("--max-turns={}", number(&prover["maxTurns"])),
            format!("--max-turn-seconds={}", number(&prover["maxTurnSeconds"])),
            format!(
                "--prepare-timeout-seconds={}",
                number(&prover["prepareTimeoutSeconds"])
            ),
            "--no-explanations".into(),
        ];
        // The preflight and proof must freeze the same delegation strategy for solver resume.
        // Independent verification uses a separate workspace and does not start model turns.
        if directory
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with("prove-"))
            && let Some(capacity) = prover["agentTeam"].as_u64()
        {
            args.push(format!("--agent-team={capacity}"));
        } else {
            args.push("--workers=1".into());
        }
        let startup_only = flags.iter().any(|f| f == "--startup-only");
        if runtime_path(directory).join("state.json").is_file() {
            flags.push("--resume".into());
        }
        args.append(&mut flags);
        if self.preset.is_some() {
            let path = self.directory.to_owned();
            let data = json!({"args":args,"root":self.root});
            tokio::task::spawn_blocking(move || replay::round(&path, &data))
                .await
                .map_err(|e| e.to_string())??;
        } else {
            if let Some(harness) = prover.get("agentHarness")
                && harness["id"] != "codex"
            {
                return Err("The Rust automatic library prover needs a Codex profile. Resume this build with its pinned historical runtime.".into());
            }
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let profile = prover["agentHarness"]["profile"]
                .as_str()
                .unwrap_or_else(|| string(&self.request["planner"]["profile"]));
            let mut command = tokio::process::Command::new(exe);
            command
                .env("CODEX_HOME", profile)
                .current_dir(self.root)
                .stdin(std::process::Stdio::null())
                .kill_on_drop(true);
            if startup_only {
                command.arg("run");
            } else {
                command.arg("__independent-turn").arg(self.root);
            }
            args.push(format!("--codex={}", string(&prover["executable"])));
            // Keep stdout reserved for the command's structured summary.
            // Solver events remain available through its durable state and log files.
            command.stdout(std::process::Stdio::null());
            let outcome = command
                .args(args)
                .status()
                .await
                .map_err(|e| e.to_string())?;
            if outcome.code() == Some(78) {
                return Err(
                    "This prover configuration requires its pinned historical runtime.".into(),
                );
            }
            if !outcome.success() && !result_path(directory).is_file() {
                return Err(format!("auto_library_solver_failed: {outcome}"));
            }
        }
        self.lease.held().map_err(|e| e.to_string())
    }

    async fn bootstrap(
        &self,
        (m, r): (usize, usize),
        case: &Path,
        source: &str,
        task: &str,
        pack: Value,
        consumer: bool,
    ) -> Result<Value> {
        let mut input =
            json!({"source":source, "task":task, "environment":self.request["environment"]});
        if !pack.is_null() {
            input["libraryPack"] = pack;
        }
        if consumer && let Some(targets) = self.request.get("definitionTargets") {
            input["definitionTargets"] = targets.clone();
        }
        let mut pinned = self.pinned(self.round(m, r));
        pinned.as_object_mut().unwrap().remove("pool");
        pinned["requestDigest"] = self.identity.clone().into();
        let directory = self.directory.to_owned();
        let workspace = case.join("workspace");
        tokio::task::spawn_blocking(move || {
            auto::build::bootstrap(&directory, &workspace, &input, &pinned)
        })
        .await
        .map_err(|e| e.to_string())?
    }

    pub(super) async fn check(&mut self, m: usize, r: usize, pack: &Value) -> Result<()> {
        self.limits()?;
        let round = self.round(m, r);
        let name = string(&round["name"]).to_owned();
        let spec = string(&round["plan"]["lean"]).to_owned();
        let dir = self.round_directory(m, r);
        let case = match round
            .get("prove")
            .map(|v| case_path(&dir, v, "prove-"))
            .transpose()?
        {
            Some(case) if case.join("workspace/active-problem.json").is_file() => case,
            _ => {
                mkdir(&dir)?;
                let case = tempfile::Builder::new()
                    .prefix("prove-")
                    .tempdir_in(&dir)
                    .map_err(|e| e.to_string())?
                    .keep();
                let name_of_case = case
                    .file_name()
                    .and_then(|name| name.to_str())
                    .ok_or("math_path_invalid")?;
                self.update(m, r, |round| round["prove"] = json!(name_of_case))?;
                let task = prover_task(&name);
                write_new(&case.join("task.md"), format!("{task}\n"))?;
                if let Err(reason) = self
                    .bootstrap((m, r), &case, &spec, &task, closure(pack, &spec), false)
                    .await
                {
                    return self.finish(
                        m,
                        r,
                        "rejected",
                        Some(rejected(&[format!(
                            "the statement could not be set up as a proof task: {reason}"
                        )])),
                    );
                }
                case
            }
        };
        let mut report = result(&case)?;
        if report["status"] != "prepared" && report["reason"] != "math_statement_check_failed" {
            self.solve(
                &case,
                vec![
                    "--startup-only".into(),
                    "--check-statement".into(),
                    "--max-run-seconds=0".into(),
                ],
            )
            .await?;
            report = result(&case)?;
        }
        if report["reason"] == "math_statement_check_failed" {
            return self.finish(
                m,
                r,
                "statement_failed",
                Some(diagnostics(
                    "Lean rejected the module statement (theorem bodies may stay sorry):",
                    &runtime_path(&case).join("statement-diagnostics.json"),
                )),
            );
        }
        if report["status"] != "prepared" {
            return Err(format!("auto_library_check_failed: {}", status(&report)));
        }
        self.update(m, r, |round| round["phase"] = "prove".into())
    }

    pub(super) async fn prove(&mut self, m: usize, r: usize) -> Result<()> {
        let case = case_path(
            &self.round_directory(m, r),
            &self.round(m, r)["prove"],
            "prove-",
        )?;
        let mut report = result(&case)?;
        let budget = self.admission()?;
        let seconds = budget["seconds"].as_f64();
        let tokens = budget["tokens"].as_f64();
        if !matches!(
            report["status"].as_str(),
            Some("evaluated_passed" | "evaluated_failed")
        ) && seconds.is_none_or(|s| s >= 1.)
            && tokens.is_none_or(|t| t > 0.)
        {
            self.solve(
                &case,
                vec![
                    format!("--max-run-seconds={}", seconds.unwrap_or(0.) as u64),
                    format!("--max-total-tokens={}", tokens.unwrap_or(0.) as u64),
                ],
            )
            .await?;
            report = result(&case)?;
        }
        self.update(m, r, |round| {
            round["proof"] = json!({"status":report["status"].as_str().unwrap_or("unavailable"),
                "tokens":report["tokenBudget"]["reportedTotalTokens"],"turns":report["turns"]});
            round["phase"] = "extract".into();
        })
    }

    pub(super) async fn extract(&mut self, m: usize, r: usize, pack: &Value) -> Result<()> {
        let round = self.round(m, r);
        let name = string(&round["name"]);
        let spec = string(&round["plan"]["lean"]);
        let case = case_path(&self.round_directory(m, r), &round["prove"], "prove-")?;
        let extracted = case.join("extracted.json");
        if !extracted.try_exists().map_err(|e| e.to_string())? {
            let report = result(&case)?;
            let file = runtime_path(&case).join("state.json");
            let saved = load(&file, 64 << 20)?.unwrap_or(Value::Null);
            let mut commits = Vec::new();
            for value in [
                &report["solution_commit"],
                &saved["cooperation"]["canonicalCommit"],
            ] {
                if let Some(commit) = value.as_str()
                    && !commits.contains(&commit)
                {
                    commits.push(commit);
                }
            }
            let pack = closure(pack, spec);
            let wanted = planner::theorems(spec);
            let module_file = auto_file(name);
            let mut failures = Vec::new();
            for commit in commits {
                let mut selection = json!({"stateFile":file,"files":["Submission.lean"],"commit":commit,
                    "keepOriginals":true,"dropUnproved":true,"modulePaths":{"Submission.lean":module_file}});
                if !pack.is_null() {
                    selection["base"] = pack.clone();
                }
                let extracted_pack = match tokio::task::spawn_blocking(move || {
                    theoremos_library::packing::build(
                        "extract",
                        selection,
                        &std::env::vars().collect(),
                    )
                })
                .await
                .map_err(|e| e.to_string())?
                {
                    Ok(pack) => pack,
                    Err(reason) => {
                        failures.push(reason);
                        continue;
                    }
                };
                let item = array(&extracted_pack["modules"])
                    .iter()
                    .find(|item| item["file"] == module_file)
                    .ok_or("auto_library_extracted_module_missing")?;
                let source = string(&item["source"]);
                let kept = planner::theorems(source)
                    .into_iter()
                    .filter(|lemma| wanted.contains(lemma))
                    .collect::<Vec<_>>();
                if kept.is_empty() {
                    failures.push("no stated theorem was proved".into());
                    continue;
                }
                let source = header(source, name, &round["plan"]);
                let problems = auto_source::inspect(name, &source, &modules(&pack), false);
                if !problems.is_empty() {
                    failures.extend(problems);
                    continue;
                }
                if item["origin"]["kind"] != "run" {
                    return Err("auto_library_extract_origin_invalid".into());
                }
                crate::startup::write(
                    &extracted,
                    &json!({"source":source,"kept":kept,"origin":item["origin"]}),
                    0o400,
                    &self.lease,
                )
                .map_err(|e| e.to_string())?;
                break;
            }
            if !extracted.is_file() {
                let mut reasons = vec![
                    "It proved none of the stated theorems in a form the library can keep.".into(),
                ];
                reasons.extend(failures.into_iter().take(6));
                reasons.push("State smaller lemmas, or a different module.".into());
                return self.finish(
                    m,
                    r,
                    "no_progress",
                    Some(feedback(
                        "The solver run did not prove the module:",
                        &reasons,
                    )),
                );
            }
        }
        self.update(m, r, |round| round["phase"] = "verify".into())
    }

    fn extracted(&self, m: usize, r: usize) -> Result<Value> {
        let case = case_path(
            &self.round_directory(m, r),
            &self.round(m, r)["prove"],
            "prove-",
        )?;
        load(&case.join("extracted.json"), 4 << 20)?
            .ok_or_else(|| "auto_library_extract_missing".into())
    }

    pub(super) async fn verify(&mut self, m: usize, r: usize, pack: &Value) -> Result<()> {
        let round = self.round(m, r);
        let name = string(&round["name"]).to_owned();
        let item = self.extracted(m, r)?;
        let closed = closure(pack, string(&item["source"]));
        if !auto_source::inspect(&name, string(&item["source"]), &modules(&closed), false)
            .is_empty()
        {
            return Err("auto_library_extracted_source_invalid".into());
        }
        let own = json!({"schema":pack::PACK_SCHEMA,"modules":[{"file":auto_file(&name),"source":item["source"],"origin":item["origin"]}]});
        let dir = self.round_directory(m, r);
        let case = match round
            .get("verify")
            .map(|v| case_path(&dir, v, "verify-"))
            .transpose()?
        {
            Some(case) if case.join("workspace/active-problem.json").is_file() => case,
            _ => {
                mkdir(&dir)?;
                let case = tempfile::Builder::new()
                    .prefix("verify-")
                    .tempdir_in(&dir)
                    .map_err(|e| e.to_string())?
                    .keep();
                let name_of_case = case
                    .file_name()
                    .and_then(|name| name.to_str())
                    .ok_or("math_path_invalid")?;
                self.update(m, r, |round| round["verify"] = json!(name_of_case))?;
                let task = format!("Check that the library module {name} installs.");
                write_new(&case.join("task.md"), format!("{task}\n"))?;
                let merged = auto::build::merge_pack(closed, own.clone());
                let installed = match merged {
                    Ok(pack) => {
                        self.bootstrap(
                            (m, r),
                            &case,
                            "theorem auto_library_installed : True := trivial\n",
                            &task,
                            pack,
                            false,
                        )
                        .await
                    }
                    Err(reason) => Err(reason),
                };
                if let Err(reason) = installed {
                    return self.finish(
                        m,
                        r,
                        "verify_failed",
                        Some(rejected(&[format!(
                            "the proved module could not be installed: {reason}"
                        )])),
                    );
                }
                case
            }
        };
        let mut report = result(&case)?;
        if report["status"] != "prepared" && report["reason"] != "math_library_pack_failed" {
            self.solve(
                &case,
                vec![
                    "--startup-only".into(),
                    "--check-statement".into(),
                    "--max-run-seconds=0".into(),
                ],
            )
            .await?;
            report = result(&case)?;
        }
        if report["reason"] == "math_library_pack_failed" {
            return self.finish(
                m,
                r,
                "verify_failed",
                Some(diagnostics(
                    "Lean rejected the proved module as a frozen library file:",
                    &runtime_path(&case).join("library-pack-diagnostics.json"),
                )),
            );
        }
        if report["status"] != "prepared" {
            return Err(format!("auto_library_verify_failed: {}", status(&report)));
        }
        let round = self.round(m, r);
        let application = round["plan"]["consumerApplication"].clone();
        if !application.is_null() && round.get("applicationCheck").is_none() {
            let case = dir.join("consumer-application");
            let merged = auto::build::merge_pack(pack.clone(), own)?;
            let checked = self
                .application(m, r, &case, merged, application, &name)
                .await;
            self.update(m, r, |round| round["applicationCheck"] = checked)?;
        }
        self.update(m, r, |round| round["phase"] = "publish".into())
    }

    async fn application(
        &self,
        m: usize,
        r: usize,
        case: &Path,
        pack: Value,
        mut selected: Value,
        name: &str,
    ) -> Value {
        let mut check = json!({"authority":"advisory-application-elaboration","proofAcceptance":"not-assessed",
            "consumerCoverage":"not-assessed","commit":"","environmentDigest":""});
        let outcome: Result<()> = async {
            let task = "Check the selected library application at its original consumer.";
            let source = format!(
                "import Submission.Library.Auto.{name}\n{}",
                string(&self.request["challengeSource"])
            );
            let receipt_file = case.join("workspace/active-problem.json");
            let receipt = match load(&receipt_file, 64 << 20)? {
                Some(receipt) => receipt,
                None => {
                    self.bootstrap((m, r), case, &source, task, pack, true)
                        .await?
                }
            };
            if receipt["contract"]["formalStatement"] != source {
                return Err("auto_library_application_source_changed".into());
            }
            check["commit"] = receipt["baseCommit"].clone();
            check["environmentDigest"] = receipt["environmentDigest"].as_str().unwrap_or("").into();
            let mut identity =
                json!({"source":source,"pack":receipt["libraryPack"],"selected":selected});
            if let Some(definitions) = self.request.get("definitionTargets") {
                identity["definitionTargets"] = definitions.clone();
            }
            let expected = digest(&identity);
            let file = case.join("application.sha256");
            if file.try_exists().map_err(|e| e.to_string())? {
                if edit::read(&file, 64).map_err(|e| e.to_string())? != expected.as_bytes() {
                    return Err("auto_library_application_identity_changed".into());
                }
            } else {
                write_new(&file, expected)?;
            }
            if !case.join("task.md").is_file() {
                write_new(&case.join("task.md"), format!("{task}\n"))?;
            }
            if result(case)?["status"] != "prepared" {
                self.solve(
                    case,
                    vec!["--startup-only".into(), "--max-run-seconds=0".into()],
                )
                .await?;
            }
            if result(case)?["status"] != "prepared" {
                return Err("auto_library_application_environment_unavailable".into());
            }
            let report = &selected["application"];
            let (_cancel, cancel) = tokio::sync::watch::channel(false);
            let env = std::env::vars()
                .map(|(key, value)| (key, Value::String(value)))
                .collect();
            let elaboration = type_worker::check(
                Path::new(string(&receipt["projectRoot"])),
                Query {
                    file: string(&report["context"]["file"]),
                    context: string(&report["context"]["declaration"]),
                    ty: string(&report["expectedType"]),
                    term: report["expression"].as_str(),
                },
                env,
                None,
                Cancellation::new(cancel),
                |_| {},
            )
            .await?;
            let passed = elaboration["status"] == "elaborated";
            check["status"] = if passed {
                "elaborated"
            } else if elaboration["exitCode"] == 1 && elaboration["timedOut"] != true {
                "failed"
            } else {
                "unavailable"
            }
            .into();
            check["reason"] = if passed {
                "selected-expression-elaborated-against-requested-type"
            } else {
                "selected-expression-did-not-elaborate"
            }
            .into();
            for (field, value) in [
                ("sourceSnapshotDigest", &elaboration["sourceSnapshotDigest"]),
                ("projectionDigest", &elaboration["projectionDigest"]),
                (
                    "diagnosticEnvironmentDigest",
                    &elaboration["environment"]["environmentDigest"],
                ),
                ("toolIdentity", &elaboration["environment"]["toolIdentity"]),
                ("files", &elaboration["sourceFiles"]),
                ("artifact", &elaboration["artifact"]),
                ("elaboratedType", &elaboration["type"]),
            ] {
                if !value.is_null() {
                    check[field] = value.clone();
                }
            }
            if passed {
                let theorem = string(&selected["declaration"]);
                check["selectedDeclarationUsed"] = array(&elaboration["constants"])
                    .iter()
                    .any(|item| item == theorem.strip_prefix("_root_.").unwrap_or(theorem))
                    .into();
            } else {
                let message = [
                    &elaboration["firstBlocking"]["message"],
                    &elaboration["stderr"],
                    &elaboration["stdout"],
                ]
                .iter()
                .filter_map(|v| v.as_str())
                .find(|s| !s.is_empty())
                .unwrap_or("No diagnostic");
                check["diagnostic"] = clip(message, 8000).into();
            }
            Ok(())
        }
        .await;
        if let Err(reason) = outcome {
            check["status"] = "unavailable".into();
            check["reason"] = clip(&reason, 1000).into();
        }
        selected["check"] = check;
        selected
    }

    pub(super) fn publish(&mut self, m: usize, r: usize) -> Result<()> {
        let round = self.round(m, r);
        let name = string(&round["name"]).to_owned();
        let item = self.extracted(m, r)?;
        let source = string(&item["source"]);
        let file = auto_file(&name);
        let dir = self.round_directory(m, r);
        let current = closure(&self.pack(round)?, source);
        let mut requires = array(&current["modules"])
            .iter()
            .map(|item| json!({"file":item["file"],"digest":hash(string(&item["source"]))}))
            .collect::<Vec<_>>();
        requires.sort_by(|a, b| {
            string(&a["file"])
                .encode_utf16()
                .cmp(string(&b["file"]).encode_utf16())
        });
        let mut visible = BTreeMap::new();
        for module in array(&self.state["modules"]).iter().take(m + 1) {
            for earlier in array(&module["rounds"]) {
                for item in array(&self.pack(earlier)?["modules"]) {
                    visible
                        .entry(string(&item["file"]).to_owned())
                        .or_insert_with(|| hash(string(&item["source"])));
                }
            }
        }
        let mut files = visible.keys().collect::<Vec<_>>();
        files.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
        let visible_digest = files
            .iter()
            .map(|file| json!({"file":file,"digest":visible[file.as_str()]}))
            .collect::<Vec<_>>();
        let plan = &round["plan"];
        let record_file = dir.join("record.json");
        let binder = self.request.get("libraryBinding");
        let record = match load(&record_file, 4 << 20)? {
            Some(record) => record,
            None => {
                let case = case_path(&dir, &round["prove"], "prove-")?;
                let run =
                    load(&runtime_path(&case).join("state.json"), 64 << 20)?.unwrap_or(Value::Null);
                let origin = &item["origin"];
                let summary = auto::build::summary(
                    self.directory,
                    &json!({
                        "sessions":array(&self.state["sessions"]).iter().filter(|s| s["module"] == m).collect::<Vec<_>>(),
                        "modules":[self.state["modules"][m]],"elapsedMs":self.elapsed()
                    }),
                );
                let mut record = json!({
                    "schema":"theorem-os.auto-library-record.v1","name":name,"file":file,"source":source,"sourceDigest":hash(source),
                    "summary":plan["summary"],"sources":plan["sources"],"theorems":planner::theorems(source),
                    "requires":requires,"visible":files,
                    "environment":{"id":self.request["environment"],"digest":self.request["environmentDigest"]},
                    "trigger":{"challengeId":self.request["challengeId"],"challengeDigest":hash(string(&self.request["challengeSource"])),"taskDigest":hash(string(&self.request["task"]))},
                    "cost":{"plannerTokens":summary["plannerTokens"],"proverTokens":summary["proverTokens"],
                        "wallMs":self.elapsed().saturating_sub(number(&self.state["modules"][m]["openedAtMs"])),
                        "rounds":array(&self.state["modules"][m]["rounds"]).len()},
                    "planner":{"model":self.request["planner"]["model"],"effort":self.request["planner"]["effort"]},
                    "prover":{"runId":run["runId"].as_str().unwrap_or_else(|| string(&origin["runId"])),
                        "commit":origin["commit"],"model":self.request["prover"]["model"],
                        "dropped":array(&origin["dropped"]).iter().filter(|item| item["reason"] != "original").collect::<Vec<_>>()},
                    "buildId":self.request["buildId"],"buildDigest":self.request["buildDigest"],
                    "publishedAt":chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
                });
                for key in ["receiptDigest", "environmentDigest"] {
                    if let Some(value) = origin.get(key) {
                        record["prover"][key] = value.clone();
                    }
                }
                if let Some(binding) = binder {
                    record["provenance"] = json!({"binding":binding,"visible":visible_digest});
                }
                record
            }
        };
        let verified = case_path(&dir, &round["verify"], "verify-")?;
        let receipt = load(&verified.join("workspace/active-problem.json"), 64 << 20)?
            .ok_or("auto_library_verify_receipt_missing")?;
        if record["name"] != name
            || record["source"] != source
            || record["buildId"] != self.request["buildId"]
            || !same_json(&record["requires"], &json!(requires))
            || !same_json(&record["visible"], &json!(files))
            || result(&verified)?["status"] != "prepared"
            || receipt["libraryPack"]["files"][&file] != record["sourceDigest"]
            || binder.is_some()
                && !same_json(&record["provenance"]["visible"], &json!(visible_digest))
        {
            return Err("auto_library_publication_changed".into());
        }
        let record = auto::build::checked_record(self.directory, &canonical_json(&record))?;
        if !record_file.is_file() {
            crate::startup::write(&record_file, &record, 0o400, &self.lease)
                .map_err(|e| e.to_string())?;
        }
        self.operation(
            "publish",
            json!({"module":m,"round":r+1,"recordDigest":digest(&record)}),
        )?;
        self.state["modules"][m]["published"] = name.into();
        self.finish(m, r, "published", None)
    }
}

fn status(report: &Value) -> &str {
    report["reason"]
        .as_str()
        .or_else(|| report["status"].as_str())
        .unwrap_or("no result")
}
