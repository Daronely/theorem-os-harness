//! Project-local compiler diagnostics. The caller supplies the actual isolated
//! compiler invocation while this session owns dependency order, captures and cache identity.
use crate::{
    artifacts,
    configuration::{canonical, canonical_json},
    diagnostics::parse_lean_diagnostic_output,
    sources::{self, Module},
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
};
type Result<T> = std::result::Result<T, String>;
const CONFIG: [&str; 5] = [
    "lean-toolchain",
    "lakefile.toml",
    "lakefile.lean",
    "lake-manifest.json",
    ".lake/package-overrides.json",
];
const NOTICE: &str =
    "\n[truncated; inspect diagnosticArtifacts for captured output and completeness]";
pub const CAPTURE_LIMIT: usize = 4_000_000;
fn hash(bytes: impl AsRef<[u8]>) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn read_hash(file: &Path) -> Result<String> {
    fs::read(file)
        .map(hash)
        .map_err(|e| crate::file_error(e, "open", file))
}
fn cap(value: &str, limit: usize) -> String {
    if value.len() <= limit {
        return value.into();
    }
    let head = limit.saturating_sub(NOTICE.len());
    format!(
        "{}{}",
        &value[..value.floor_char_boundary(head)],
        &NOTICE[..NOTICE.len().min(limit)]
    )
}
fn append_output(previous: &mut String, next: &str, limit: usize) {
    if !previous.is_empty() && !previous.ends_with('\n') && !next.is_empty() {
        previous.push('\n');
    }
    previous.push_str(next);
    if previous.len() > limit {
        *previous = cap(previous, limit);
    }
}
fn render(output: &str) -> String {
    let parsed = parse_lean_diagnostic_output(output.into());
    let mut lines = Vec::new();
    for m in parsed["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|m| m["format"] == "lean-json")
    {
        let mut line = String::new();
        if let Some(file) = m["file"].as_str().filter(|s| !s.is_empty()) {
            line.push_str(file);
            if let Some(n) = m["line"].as_u64() {
                line.push_str(&format!(":{n}:{}", m["column"].as_u64().unwrap_or(0) + 1));
            }
            line.push_str(": ");
        }
        line.push_str(m["severity"].as_str().unwrap());
        if let Some(code) = m["code"].as_str().filter(|s| !s.is_empty()) {
            line.push_str(&format!("({code})"));
        }
        line.push_str(": ");
        line.push_str(m["message"].as_str().unwrap());
        lines.push(line);
    }
    if let Some(raw) = parsed["raw"].as_str().filter(|s| !s.is_empty()) {
        lines.push(raw.into());
    }
    lines.join("\n")
}
fn snapshot(root: &Path, modules: &[Module]) -> Result<(Vec<String>, Vec<Value>, String)> {
    let config = CONFIG
        .iter()
        .map(|name| {
            let file = root.join(name);
            canonical(&file)?;
            if file.exists() {
                read_hash(&file)
            } else {
                Ok(String::new())
            }
        })
        .collect::<Result<Vec<_>>>()?;
    let mut files = Vec::new();
    let mut pairs = Vec::new();
    for m in modules {
        let file = root.join(&m.file);
        canonical(&file)?;
        let digest = read_hash(&file)?;
        pairs.push(json!([m.file, digest]));
        files.push(json!({"file":m.file,"digest":digest}));
    }
    let digest = hash(json!([config, pairs]).to_string());
    Ok((config, files, digest))
}

struct Pending {
    file: String,
    source_root: String,
    sources: Value,
    output: PathBuf,
    cache_key: String,
}
pub struct Session {
    root: PathBuf,
    library: String,
    requested: Vec<String>,
    skip: HashSet<String>,
    modules: Vec<Module>,
    config: Vec<String>,
    files: Vec<Value>,
    source: String,
    environment: String,
    tool: Option<String>,
    limit: usize,
    cache: Value,
    built: HashMap<String, String>,
    cursor: usize,
    pending: Option<Pending>,
    phases: Vec<Value>,
    refs: Vec<Value>,
    messages: Vec<Value>,
    stdout: String,
    stderr: String,
}
pub struct Options {
    pub root: PathBuf,
    pub library: String,
    pub files: Vec<String>,
    pub skip: Vec<String>,
    pub environment: String,
    pub tool: Option<String>,
    pub limit: usize,
}
impl Session {
    pub fn new(opts: Options) -> Result<Self> {
        if !(1..=CAPTURE_LIMIT).contains(&opts.limit) {
            return Err("math_diagnostics_output_limit_invalid".into());
        }
        let root = fs::canonicalize(opts.root).map_err(|e| e.to_string())?;
        let project = root.to_str().ok_or("math_path_invalid")?;
        sources::validate(project, &opts.files)?;
        let modules = sources::graph(project, &opts.files)?;
        let cache_file = root.join(".lake/lean-diagnostics.json");
        canonical(&cache_file)?;
        let cache = fs::read(cache_file)
            .ok()
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
            .filter(Value::is_object)
            .unwrap_or_else(|| json!({}));
        let (config, files, source) = snapshot(&root, &modules)?;
        Ok(Self {
            root,
            library: opts.library,
            requested: opts.files,
            skip: opts.skip.into_iter().collect(),
            modules,
            config,
            files,
            source,
            environment: opts.environment,
            tool: opts.tool,
            limit: opts.limit,
            cache,
            built: HashMap::new(),
            cursor: 0,
            pending: None,
            phases: Vec::new(),
            refs: Vec::new(),
            messages: Vec::new(),
            stdout: String::new(),
            stderr: String::new(),
        })
    }
    fn remember(&mut self, p: &Pending, artifact: Option<&str>) {
        self.built.insert(
            p.file.clone(),
            hash(canonical_json(&json!([
                p.file,
                p.source_root,
                p.sources,
                artifact
            ]))),
        );
    }
    fn current(&self) -> Result<bool> {
        Ok(snapshot(&self.root, &self.modules)?.2 == self.source)
    }
    fn preview(&self, m: &Value) -> Value {
        let mut p = m.clone();
        let text = m["message"].as_str().unwrap_or_default();
        p["message"] = cap(text, self.limit).into();
        if let Some(goal) = m["goalText"].as_str() {
            p["goalText"] = cap(goal, self.limit).into();
        }
        p["truncated"] = (text.len() > self.limit).into();
        p
    }
    pub fn checkpoint(&self, result: &Value) -> Result<()> {
        let mut latest = json!({"schema":"theoremos.lean-diagnostics-latest.v1","authority":"advisory-lean-process",
            "sourceDigest":self.source,"environmentDigest":self.environment,"requestedFiles":self.requested,
            "configuration":CONFIG.iter().zip(&self.config).map(|(f,d)|json!({"file":f,"digest":if d.is_empty(){None}else{Some(d)}})).collect::<Vec<_>>(),
            "sourceFiles":self.files,"exitCode":result["exitCode"],"timedOut":result["timedOut"],"aborted":result["aborted"].as_bool().unwrap_or(false),
            "diagnosticArtifacts":self.refs});
        if let Some(t) = &self.tool {
            latest["toolIdentity"] = t.as_str().into();
        }
        if let Some(blocking) = result.get("blockingError") {
            latest["blockingError"] = blocking.clone();
        }
        artifacts::latest(&self.root, latest)
    }
    fn finish(&self, mut result: Value) -> Result<Value> {
        self.checkpoint(&result)?;
        result["phases"] = json!(self.phases);
        result["sourceDigest"] = self.source.as_str().into();
        result["environmentDigest"] = self.environment.as_str().into();
        result["diagnosticArtifacts"] = json!(self.refs);
        let first = self
            .messages
            .iter()
            .find(|m| m["severity"] == "error")
            .map(|m| self.preview(m));
        let truncated = first.as_ref().is_some_and(|m| m["truncated"] == true);
        if let Some(m) = first {
            result["firstBlocking"] = m;
        }
        let mut size = 0;
        let msgs = self
            .messages
            .iter()
            .take(64)
            .map(|m| self.preview(m))
            .take_while(|m| {
                // Sorting keys does not change their encoded size. Match JS numeric spelling.
                size += canonical_json(m).len();
                size <= self.limit
            })
            .collect::<Vec<_>>();
        result["omittedMessages"] = (self.messages.len() - msgs.len()).into();
        result["previewTruncated"] = (msgs.len() < self.messages.len()
            || truncated
            || self.refs.iter().any(|r| r["captureComplete"] == false)
            || self.stdout.contains("[truncated;")
            || self.stderr.contains("[truncated;"))
        .into();
        result["messages"] = msgs.into();
        Ok(json!({"kind":"done","result":result}))
    }
    pub fn next(&mut self, expired: bool) -> Result<Value> {
        if self.pending.is_some() {
            return Err("Lean module result is pending".into());
        }
        let Some(module) = self.modules.get(self.cursor) else {
            let current = self.current()?;
            return self.finish(json!({"exitCode":if current {0}else{1},"timedOut":false,"stdout":self.stdout,"stderr":if current {&self.stderr}else{"math_diagnostics_source_changed: saved sources changed during diagnostics"}}));
        };
        let mut imports = Vec::new();
        for name in &module.imports {
            imports.push(json!([
                name,
                self.built
                    .get(name)
                    .ok_or("math_local_module_graph_incomplete")?
            ]));
        }
        let sources = json!([read_hash(&self.root.join(&module.file))?, imports]);
        let relative = Path::new(&module.file)
            .strip_prefix(&module.source_root)
            .unwrap_or(Path::new(&module.file));
        let output = Path::new(&self.library)
            .join(relative)
            .with_extension("olean");
        let absolute = self.root.join(&output);
        canonical(&absolute)?;
        let cache_key = hash(canonical_json(&json!([
            "lean-diagnostics-module.v2",
            self.environment,
            self.config,
            self.library,
            module.file,
            module.source_root,
            sources
        ])));
        let p = Pending {
            file: module.file.clone(),
            source_root: module.source_root.clone(),
            sources,
            output: absolute,
            cache_key,
        };
        self.cursor += 1;
        if self.skip.contains(&p.file) {
            let artifact = if p.output.exists() {
                Some(artifacts::outputs(
                    p.output.to_str().ok_or("math_path_invalid")?,
                )?)
            } else {
                None
            };
            self.remember(&p, artifact.as_deref());
            return Ok(json!({"kind":"next"}));
        }
        let saved = &self.cache[&p.file];
        if saved["source"] == p.cache_key
            && p.output.exists()
            && saved["output"] == artifacts::outputs(p.output.to_str().ok_or("math_path_invalid")?)?
            && artifacts::captured(&self.root, &saved["diagnosticArtifact"], &self.environment)
        {
            self.phases
                .push(json!({"file":p.file,"cached":true,"durationMs":0,"exitCode":0}));
            append_output(
                &mut self.stdout,
                &cap(saved["stdout"].as_str().unwrap_or_default(), self.limit),
                self.limit,
            );
            append_output(
                &mut self.stderr,
                &cap(saved["stderr"].as_str().unwrap_or_default(), self.limit),
                self.limit,
            );
            self.refs.push(saved["diagnosticArtifact"].clone());
            self.messages
                .extend(saved["messages"].as_array().into_iter().flatten().cloned());
            let artifact = saved["output"].as_str().map(str::to_owned);
            self.remember(&p, artifact.as_deref());
            return Ok(json!({"kind":"next"}));
        }
        if expired {
            return self.finish(
                json!({"exitCode":null,"timedOut":true,"stdout":self.stdout,"stderr":self.stderr}),
            );
        }
        let plan =
            json!({"kind":"compile","file":p.file,"sourceRoot":p.source_root,"output":output});
        self.pending = Some(p);
        Ok(plan)
    }
    pub fn record(&mut self, mut result: Value) -> Result<Value> {
        let p = self.pending.take().ok_or("No pending Lean module")?;
        self.phases.push(json!({"file":p.file,"cached":false,"durationMs":result["durationMs"],"exitCode":result["exitCode"]}));
        let mut context = json!({"sourceDigest":self.source,"environmentDigest":self.environment,"file":p.file,"sourceCurrent":self.current()?,"sourceFiles":self.files,"captureLimit":CAPTURE_LIMIT});
        if let Some(t) = &self.tool {
            context["toolIdentity"] = t.as_str().into();
        }
        let retained = artifacts::retain(&self.root, context, &result)?;
        self.refs.push(retained["reference"].clone());
        self.messages.extend(
            retained["observed"]
                .as_array()
                .into_iter()
                .flatten()
                .cloned(),
        );
        let stdout = render(result["stdout"].as_str().ok_or("missing compiler stdout")?);
        let stderr = render(result["stderr"].as_str().ok_or("missing compiler stderr")?);
        let out = cap(&stdout, self.limit);
        let err = cap(&stderr, self.limit);
        if !self.current()? {
            return self.finish(json!({"exitCode":1,"timedOut":false,"stdout":out,"stderr":"math_diagnostics_source_changed: saved sources changed during compilation"}));
        }
        append_output(&mut self.stdout, &out, self.limit);
        append_output(&mut self.stderr, &err, self.limit);
        if result["exitCode"] != 0
            || result["timedOut"] == true
            || result["aborted"] == true
            || result["started"] != true
        {
            if result["exitCode"].as_i64().is_some_and(|code| code != 0)
                && result["timedOut"] == false
                && result["aborted"] != true
                && let Some(detail) = self
                    .messages
                    .iter()
                    .find(|m| m["severity"] == "error")
                    .and_then(|m| m["message"].as_str())
                && let Ok(attempt) = fs::read_to_string("/proc/sys/kernel/random/uuid")
            {
                let fingerprint = hash(detail.split_whitespace().collect::<Vec<_>>().join(" "));
                result["blockingError"] =
                    json!({"file":p.file,"fingerprint":fingerprint,"attempt":attempt.trim()});
            }
            result["stdout"] = out.into();
            result["stderr"] = err.into();
            return self.finish(result);
        }
        if p.output.exists() {
            let artifact = artifacts::outputs(p.output.to_str().ok_or("math_path_invalid")?)?;
            self.cache[&p.file] = json!({"source":p.cache_key,"output":artifact,"stdout":stdout,"stderr":stderr,"diagnosticArtifact":retained["reference"],"messages":retained["observed"]});
            self.remember(&p, Some(&artifact));
            let file = self.root.join(".lake/lean-diagnostics.json");
            artifacts::save(&file, &(self.cache.to_string() + "\n"))?;
        } else {
            self.remember(&p, None);
        }
        if self.cursor == self.modules.len() {
            return self.next(false);
        }
        Ok(json!({"kind":"next"}))
    }
}
