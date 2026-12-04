//! Compile the frozen proof and collect its elaborated declaration dependency closure.
use super::{Result, arr, frozen_json, mkdir, read_json, text, uuid};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
    time::Duration,
};
use theoremos_lean::{
    environment::Env,
    image, packages, readiness_async,
    worker::{self, Cancellation},
};
use theoremos_library::{formal_eval::frozen, lean_task};
use tokio::time::Instant;

const MARKER: &str = "fedefedefedefedefedefedefedefede";
const QUERY: &str = "TheoremOSInformalizationQuery.lean";
const INVALID: &str = "informalization_extraction_report_invalid";
const RANGE: &str = "informalization_declaration_range_invalid";

#[derive(Clone, Copy, Eq, PartialEq)]
struct Range {
    start: (usize, usize),
    end: (usize, usize),
}
impl Range {
    fn read(value: &Value) -> Result<Self> {
        let n = |key| {
            value[key]
                .as_u64()
                .and_then(|n| usize::try_from(n).ok())
                .ok_or(RANGE)
        };
        let span = Self {
            start: (n("line")?, n("column")?),
            end: (n("endLine")?, n("endColumn")?),
        };
        if span.start.0 == 0 || span.start > span.end {
            return Err(RANGE.into());
        }
        Ok(span)
    }
    fn encloses(self, inner: Self) -> bool {
        self.start <= inner.start && self.end >= inner.end
    }
}
struct Source<'a> {
    text: String,
    lines: Vec<usize>,
    record: &'a Value,
}
impl<'a> Source<'a> {
    fn new(record: &'a Value) -> Self {
        let text = text(&record["text"]).replace("\r\n", "\n");
        let lines = std::iter::once(0)
            .chain(text.match_indices('\n').map(|(offset, _)| offset + 1))
            .collect();
        Self {
            text,
            lines,
            record,
        }
    }
    fn offset(&self, (line, column): (usize, usize)) -> Result<usize> {
        let start = *self.lines.get(line - 1).ok_or(RANGE)?;
        let end = self
            .lines
            .get(line)
            .map_or(self.text.len(), |next| next - 1);
        self.text[start..end]
            .char_indices()
            .map(|(i, _)| i + start)
            .chain(std::iter::once(end))
            .nth(column)
            .ok_or_else(|| RANGE.into())
    }
    fn slice(&self, range: Range) -> Result<&str> {
        Ok(&self.text[self.offset(range.start)?..self.offset(range.end)?])
    }
}

fn outline(report: &Value, nonce: &str, target: &str, sources: &[Source]) -> Result<Value> {
    if report["nonce"] != nonce || report["target"] != target {
        return Err(INVALID.into());
    }
    let values = report["units"]
        .as_array()
        .filter(|a| !a.is_empty() && a.len() <= 2000)
        .ok_or(INVALID)?;
    let axioms = report["axioms"].as_array().ok_or(INVALID)?;
    if axioms.iter().any(|a| a == "sorryAx") {
        return Err("informalization_proof_incomplete: the target depends on sorryAx".into());
    }
    let assumed: Vec<_> = values
        .iter()
        .filter(|u| u["kind"] == "axiom")
        .map(|u| text(&u["displayName"]))
        .collect();
    if !assumed.is_empty() {
        return Err(format!(
            "informalization_proof_assumes_axiom: {}",
            assumed.join(", ")
        ));
    }
    let mut display = HashMap::new();
    let mut distinct = HashSet::new();
    for (index, unit) in values.iter().enumerate() {
        let real = unit["name"]
            .as_str()
            .filter(|n| !n.is_empty())
            .ok_or(INVALID)?;
        let name = unit["displayName"]
            .as_str()
            .filter(|n| !n.is_empty())
            .ok_or(INVALID)?;
        if display.insert(real, (name, index)).is_some() || !distinct.insert(name) {
            return Err(format!(
                "informalization_declaration_name_ambiguous: {name}"
            ));
        }
    }
    let &(target_name, target_index) = display.get(target).ok_or(INVALID)?;
    if values[target_index]["kind"] != "theorem" {
        return Err(INVALID.into());
    }
    let modules: HashMap<_, _> = sources
        .iter()
        .enumerate()
        .map(|(index, source)| (text(&source.record["module"]), (index, source)))
        .collect();
    let mut units = Vec::new();
    let mut positions = Vec::new();
    let mut pending = Vec::new();
    let mut dependents = vec![Vec::new(); values.len()];
    for (index, unit) in values.iter().enumerate() {
        let (module_index, source) = modules.get(text(&unit["module"])).ok_or_else(|| {
            format!(
                "informalization_declaration_outside_sources: {}",
                unit["displayName"]
            )
        })?;
        let range = Range::read(&unit["range"])?;
        let excerpt = source.slice(range)?;
        if excerpt.trim().is_empty() {
            return Err(RANGE.into());
        }
        let mut dependencies = HashSet::new();
        let mut names = |key| -> Result<Vec<&str>> {
            let mut names = Vec::new();
            for name in unit[key].as_array().ok_or(INVALID)? {
                let &(mapped, dependency) = display.get(text(name)).ok_or(INVALID)?;
                dependencies.insert(dependency);
                names.push(mapped);
            }
            names.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
            Ok(names)
        };
        units.push(json!({
            "name":unit["displayName"], "leanName":unit["name"], "kind":unit["kind"], "module":unit["module"],
            "file":source.record["file"], "range":unit["range"], "source":excerpt,
            "signature":unit["signature"], "statementDependencies":names("statementDependencies")?,
            "proofDependencies":names("proofDependencies")?, "external":unit["external"],
            "externalTruncated":unit["externalTruncated"],
        }));
        for dependency in &dependencies {
            dependents[*dependency].push(index);
        }
        pending.push(dependencies.len());
        positions.push((*module_index, range.start, index));
    }
    positions.sort_unstable();
    let mut ordered = Vec::new();
    let mut placed = HashSet::new();
    let mut cyclic = false;
    while placed.len() < units.len() {
        let ready = positions
            .iter()
            .find(|p| !placed.contains(&p.2) && pending[p.2] == 0);
        let next = if let Some(ready) = ready {
            ready.2
        } else {
            cyclic = true;
            positions
                .iter()
                .find(|p| !placed.contains(&p.2) && p.2 != target_index)
                .or_else(|| positions.iter().find(|p| !placed.contains(&p.2)))
                .unwrap()
                .2
        };
        placed.insert(next);
        if next != target_index {
            ordered.push(units[next].take());
        }
        for dependent in &dependents[next] {
            pending[*dependent] -= 1;
        }
    }
    ordered.push(units[target_index].take());
    Ok(json!({
        "schema":"theorem-os.informalization-outline.v1", "protocol":"lean-declaration-outline-v1",
        "target":target_name, "axioms":axioms, "cyclic":cyclic, "units":ordered,
        "library":report["library"], "libraryTruncated":report["libraryTruncated"],
    }))
}

fn add_goals(outline: &mut Value, source: &Source, report: &Value, nonce: &str) -> Result<bool> {
    let invalid = "informalization_goals_report_invalid";
    if report["nonce"] != nonce || report["module"] != source.record["module"] {
        return Err(invalid.into());
    }
    if let Some(error) = report["error"].as_str() {
        return Err(error.into());
    }
    let truncated = report["truncated"].as_bool().ok_or(invalid)?;
    let records = report["tactics"]
        .as_array()
        .filter(|a| a.len() <= 20_000)
        .ok_or(invalid)?;
    let units = outline["units"].as_array_mut().unwrap();
    let mut assigned = Vec::<(usize, Range, Vec<(Range, Value)>)>::new();
    for (index, unit) in units
        .iter()
        .enumerate()
        .filter(|(_, u)| u["module"] == source.record["module"])
    {
        assigned.push((index, Range::read(&unit["range"])?, Vec::new()));
    }
    for record in records {
        let span = Range::read(&record["range"])?;
        let excerpt = source.slice(span)?;
        for (key, count) in [("before", "beforeCount"), ("after", "afterCount")] {
            let goals = record[key].as_array().ok_or(invalid)?;
            if goals.len() as u64 != record[count].as_u64().ok_or(invalid)?.min(4)
                || goals
                    .iter()
                    .any(|v| v.as_str().is_none_or(|s| s.encode_utf16().count() > 6004))
            {
                return Err(invalid.into());
            }
        }
        let owner = assigned
            .iter()
            .enumerate()
            .filter(|(_, (_, range, _))| range.encloses(span))
            .reduce(|a, b| if a.1.1.encloses(b.1.1) { b } else { a });
        if let Some((index, _)) = owner {
            let mut tactic = excerpt.split('\n').next().unwrap_or("").trim().chars();
            let mut label: String = tactic.by_ref().take(200).collect();
            if tactic.next().is_some() {
                label.push_str(" …");
            }
            assigned[index].2.push((span, json!({
                "range":record["range"], "tactic":label, "before":record["before"],
                "after":record["after"], "beforeCount":record["beforeCount"], "afterCount":record["afterCount"],
            })));
        }
    }
    let mut cut = truncated;
    for (index, _, mut records) in assigned {
        records.sort_by(|a, b| a.0.start.cmp(&b.0.start).then(b.0.end.cmp(&a.0.end)));
        records.dedup_by_key(|r| r.0);
        let mut stack = Vec::<Range>::new();
        let mut rank = Vec::new();
        for (index, (span, _)) in records.iter().enumerate() {
            while stack.last().is_some_and(|outer| !outer.encloses(*span)) {
                stack.pop();
            }
            rank.push((stack.len(), index));
            stack.push(*span);
        }
        rank.sort_unstable();
        let mut keep = HashSet::new();
        let mut bytes = 0;
        for (_, index) in rank {
            let size = records[index].1.to_string().len();
            if bytes + size <= 48_000 {
                keep.insert(index);
                bytes += size;
            }
        }
        let dropped = keep.len() != records.len() || truncated;
        cut |= dropped;
        let tactics: Vec<_> = records
            .into_iter()
            .enumerate()
            .filter_map(|(i, (_, v))| keep.contains(&i).then_some(v))
            .collect();
        units[index]["goals"] = json!({"truncated":dropped, "tactics":tactics});
    }
    Ok(cut)
}

struct Compiler<'a> {
    dir: &'a Path,
    project: &'a Path,
    env: Env,
    cancel: Cancellation,
}
impl Compiler<'_> {
    async fn compile(&self, file: &str, stage: &str, deadline: Instant) -> Result<()> {
        if self.cancel.stopped() {
            return Err("This operation was aborted".into());
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err("informalization_extraction_timeout".into());
        }
        let result = worker::files_with_output_limit(
            self.project,
            &[file.to_owned()],
            self.env.clone(),
            Some(remaining),
            self.cancel.clone(),
            |_| {},
            200_000,
        )
        .await?;
        frozen_json(&self.dir.join(format!("{stage}-diagnostics.json")), &result)?;
        if self.cancel.stopped() || result["aborted"] == true {
            return Err("This operation was aborted".into());
        }
        if result["timedOut"] == true {
            return Err("informalization_extraction_timeout".into());
        }
        if result["exitCode"].as_f64() != Some(0.) {
            let prefix = if stage == "proof" {
                "informalization_proof_does_not_compile"
            } else {
                "informalization_extraction_failed"
            };
            let detail = [
                text(&result["firstBlocking"]["message"]),
                text(&result["stderr"]),
                text(&result["stdout"]),
            ]
            .into_iter()
            .find(|s| !s.is_empty())
            .unwrap_or("Lean did not finish.");
            return Err(format!(
                "{prefix}: {file}: {}",
                detail.chars().take(4000).collect::<String>()
            ));
        }
        Ok(())
    }
}

pub(super) async fn extract(
    directory: &Path,
    request: &Value,
    sources: &Value,
    mut env: Env,
    deadline: Instant,
    cancel: Cancellation,
) -> Result<Value> {
    let sources: Vec<_> = arr(sources).iter().map(Source::new).collect();
    let config = lean_task::current_environment(text(&request["environment"]))
        .ok_or("informalization_environment_changed")?;
    let project = directory.join("project");
    mkdir(&project)?;
    let files = lean_task::bytes_for(config)?;
    for (file, contents) in &files {
        frozen(&project.join(file), text(contents))?;
    }
    for source in &sources {
        let file = text(&source.record["file"]);
        let goals_query_name = file
            .strip_prefix("TheoremOSInformalizationGoals")
            .and_then(|suffix| suffix.strip_suffix(".lean"))
            .is_some_and(|suffix| !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit()));
        if files.contains_key(file) || file == QUERY || goals_query_name {
            return Err("informalization_source_name_reserved".into());
        }
        let target = project.join(file);
        mkdir(target.parent().ok_or("informalization_source_invalid")?)?;
        frozen(&target, text(&source.record["text"]))?;
    }
    let ready = readiness_async(
        project.to_str().ok_or("math_path_invalid")?,
        &Value::Object(env.clone()),
        Some(
            deadline
                .saturating_duration_since(Instant::now())
                .as_millis()
                .clamp(1, 10_000) as u32,
        ),
    )
    .await
    .map_err(|e| e.to_string())?;
    frozen_json(&directory.join("toolchain-readiness.json"), &ready)?;
    if ready["status"] != "ready" {
        return Err(format!(
            "informalization_lean_toolchain_unavailable: {}",
            text(&ready["diagnostics"])
        ));
    }
    let manifest = read_json(&project.join("lake-manifest.json"), 8_000_000)?;
    let _image = if !arr(&manifest["packages"]).is_empty() {
        let scope = Value::Object(env.clone());
        let cache = packages::verified_cache(
            &project,
            &project,
            text(&scope["DEEPSCIENTIST_MATH_TRUSTED_CACHE_ROOTS"]),
        )
        .ok_or("informalization_lake_packages_unavailable")?;
        let mounted = image::open_bounded(
            project.clone(),
            cache,
            directory.join("environment-cache"),
            scope,
            Some(deadline.saturating_duration_since(Instant::now())),
            cancel.clone(),
        )
        .await?;
        env.insert(
            "DEEPSCIENTIST_MATH_PROOF_ENVIRONMENT".into(),
            mounted.descriptor.to_string().into(),
        );
        Some(mounted)
    } else {
        None
    };
    let compiler = Compiler {
        dir: directory,
        project: &project,
        env,
        cancel,
    };
    let root = sources.last().ok_or("informalization_source_invalid")?;
    compiler
        .compile(text(&root.record["file"]), "proof", deadline)
        .await?;
    // The nonce is created after the frozen proof has compiled, outside its sandbox.
    let nonce = uuid()?.replace('-', "");
    let modules = sources
        .iter()
        .map(|s| format!("{}.toName", s.record["module"]))
        .collect::<Vec<_>>()
        .join(", ");
    let query = include_str!("outline.lean")
        .replace(MARKER, &nonce)
        .replace(
            r#""TheoremOSRootMarker".toName, "TheoremOSModulesMarker".toName"#,
            &modules,
        )
        .replace(r#""TheoremOSTargetMarker""#, &request["target"].to_string())
        .replace(
            "import TheoremOSRootMarker\n",
            &format!("import {}\n", text(&request["rootModule"])),
        );
    frozen(&project.join(QUERY), &query)?;
    compiler.compile(QUERY, "query", deadline).await?;
    let report = read_json(
        &project.join(format!(".lake/informalization-{nonce}.json")),
        64_000_000,
    )
    .map_err(|e| format!("informalization_extraction_failed: {e}"))?;
    let mut outline = outline(&report, &nonce, text(&request["target"]), &sources)?;
    let mut failures = Vec::new();
    let mut covered = 0;
    let mut truncated = false;
    for (index, source) in sources.iter().enumerate() {
        let result = async {
            let deadline = deadline.min(Instant::now() + Duration::from_secs(1800));
            if deadline.saturating_duration_since(Instant::now()) < Duration::from_secs(1) {
                return Err("informalization_goals_timeout".into());
            }
            let file = format!("TheoremOSInformalizationGoals{index}.lean");
            let stage = format!("goals-{index}");
            let output = format!(".lake/informalization-goals-{nonce}-{index}.json");
            let query = include_str!("goals.lean")
                .replace(MARKER, &nonce)
                .replace("-123456.json", &format!("-{index}.json"))
                .replace(
                    r#""TheoremOSModuleMarker""#,
                    &source.record["module"].to_string(),
                )
                .replace(
                    r#""TheoremOSFileMarker.lean""#,
                    &source.record["file"].to_string(),
                );
            frozen(&project.join(&file), &query)?;
            compiler.compile(&file, &stage, deadline).await?;
            let report = read_json(&project.join(output), 64_000_000)?;
            add_goals(&mut outline, source, &report, &nonce)
        }
        .await;
        match result {
            Ok(cut) => {
                covered += 1;
                truncated |= cut;
            }
            Err(error) if compiler.cancel.stopped() => return Err(error),
            Err(error) => failures.push(format!(
                "{}: {}",
                text(&source.record["module"]),
                error.chars().take(2000).collect::<String>()
            )),
        }
    }
    outline["goalStates"] = json!({"protocol":"lean-tactic-goals-v1",
        "status":if covered == 0 {"unavailable"} else if truncated || !failures.is_empty() {"truncated"} else {"complete"},
    });
    if !failures.is_empty() {
        outline["goalStates"]["reason"] = failures
            .join("\n")
            .chars()
            .take(4000)
            .collect::<String>()
            .into();
    }
    frozen_json(&directory.join("outline.json"), &outline)?;
    Ok(outline)
}
