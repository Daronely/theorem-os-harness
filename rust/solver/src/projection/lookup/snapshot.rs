//! Immutable committed sources and declaration indexes shared by a batch of task checks.
mod files;
use super::{Candidate, Declaration, Lookup, graph};
use crate::projection::{compact, leaf, opens, syntax, target};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use theoremos_lean::{
    configuration::canonical_json,
    declarations::{self, whitespace},
    offsets::Offsets,
    projection_notation, projection_scope,
};
const INVALID: &str = "math_task_source_invalid";
fn decode<T: DeserializeOwned>(v: Value) -> Result<T, String> {
    serde_json::from_value(v).map_err(|e| e.to_string())
}
fn hash(text: &str) -> String {
    format!("{:x}", Sha256::digest(text.as_bytes()))
}
fn id(file: &str, name: &str) -> String {
    format!("{file}\0{name}")
}
fn field<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or("")
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Span {
    start_offset: usize,
    end_offset: usize,
    body_offset: usize,
    #[serde(default)]
    name: String,
}
struct Node {
    written: String,
    declaration_type: String,
    declaration: Declaration,
    end_offset: usize,
    raw_opens: Vec<opens::OpenCommand>,
}
impl Node {
    fn parse(
        file: &str,
        source: &str,
        offsets: &Offsets,
        record: Value,
        notation: bool,
    ) -> Result<Self, String> {
        let region: Span = decode(record.clone())?;
        let start = region.start_offset;
        let body = region.body_offset;
        let raw = source
            .get(offsets.byte(start)?..offsets.byte(region.end_offset)?)
            .ok_or(INVALID)?;
        let relative_body = offsets.byte(body)? - offsets.byte(start)?;
        let header = &raw[..relative_body];
        let (parameters, info, refs, parser, name) = if notation {
            let bound = record["bound"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|b| json!({"name":b,"offset":start,"scope":body}))
                .collect::<Vec<_>>();
            (
                body,
                json!({"resultOffset":body,"resultType":"","parameters":"","bound":bound}),
                syntax::tokens(&raw[relative_body..], body),
                Some(decode(record.clone())?),
                format!("@notation:{start}"),
            )
        } else {
            let parameters = record["parametersOffset"].as_u64().ok_or(INVALID)? as usize;
            let name = record["qualifiedName"]
                .as_str()
                .map_or_else(|| format!("@{start}"), str::to_owned);
            (
                parameters,
                syntax::binding_info(header, (parameters - start) as u32, start as u32)?,
                syntax::tokens(raw, start),
                None,
                name,
            )
        };
        let head = header.split(whitespace).next().unwrap_or("");
        let d = Declaration {
            id: id(file, &name),
            qualified_name: field(&record, "qualifiedName").to_owned(),
            file: file.to_owned(),
            source: raw.to_owned(),
            body_offset: body,
            start_offset: start,
            parameters_offset: parameters,
            parser,
            syntax_text: String::new(),
            notation,
            namespace: field(&record, "namespace").to_owned(),
            opens: vec![],
            result_offset: info["resultOffset"].as_u64().ok_or(INVALID)? as usize,
            result_type: field(&info, "resultType").into(),
            parameters: field(&info, "parameters").into(),
            bound: decode(info["bound"].clone())?,
            theorem: !notation && matches!(head, "theorem" | "lemma"),
            instance: !notation && head == "instance",
            references: refs,
        };
        Ok(Node {
            written: region.name,
            declaration_type: field(&record, "declarationType").into(),
            declaration: d,
            end_offset: region.end_offset,
            raw_opens: decode(record["opens"].clone())?,
        })
    }
}
struct LeanFile {
    masked: String,
    regions: Vec<Span>,
    by_offset: HashMap<usize, usize>,
    notations: Vec<usize>,
}
pub struct Snapshot {
    problem: Value,
    commit: String,
    sources: Map<String, Value>,
    files: HashMap<String, LeanFile>,
    nodes: Vec<Node>,
    opens: opens::OpenIndex,
    frozen_modules: HashMap<String, String>,
    digest: String,
}
impl Snapshot {
    pub fn new(
        problem: Value,
        commit: String,
        entries: Vec<(String, String)>,
    ) -> Result<Self, String> {
        let mut nodes = vec![];
        let mut notations = vec![];
        let mut files = HashMap::new();
        let mut sources = Map::new();
        let mut checksums = vec![];
        for (file, source) in entries {
            checksums.push(json!([file, hash(&source)]));
            if file.ends_with(".lean") {
                let offsets = Offsets::new(&source);
                let mut by_offset = HashMap::new();
                let regions = projection_scope::index(&source);
                let syntax_regions = regions
                    .iter()
                    .cloned()
                    .map(decode)
                    .collect::<Result<Vec<_>, _>>()?;
                for region in regions {
                    let item = Node::parse(&file, &source, &offsets, region, false)?;
                    by_offset.insert(item.declaration.start_offset, nodes.len());
                    nodes.push(item);
                }
                for notation in projection_notation::index(&source, &syntax_regions)? {
                    notations.push(Node::parse(&file, &source, &offsets, notation, true)?);
                }
                let masked = declarations::without_comments(&source);
                let regions = projection_scope::index(&masked)
                    .into_iter()
                    .map(decode)
                    .collect::<Result<_, _>>()?;
                files.insert(
                    file.clone(),
                    LeanFile {
                        masked,
                        regions,
                        by_offset,
                        notations: vec![],
                    },
                );
            }
            sources.insert(file, source.into());
        }
        for n in notations {
            files
                .get_mut(&n.declaration.file)
                .unwrap()
                .notations
                .push(nodes.len());
            nodes.push(n);
        }
        let items = nodes
            .iter_mut()
            .map(|node| opens::Item {
                file: node.declaration.file.clone(),
                qualified_name: node.declaration.qualified_name.clone(),
                namespace: node.declaration.namespace.clone(),
                opens: std::mem::take(&mut node.raw_opens),
            })
            .collect::<Vec<_>>();
        let mut opens = opens::build(&sources, &items)?;
        for (node, opened) in nodes.iter_mut().zip(opens.opened.drain(..)) {
            node.declaration.opens = opened;
        }
        let frozen_modules = nodes
            .iter()
            .filter(|n| {
                !n.written.is_empty() && problem["frozenFiles"].get(&n.declaration.file).is_some()
            })
            .map(|n| {
                (
                    n.declaration.qualified_name.clone(),
                    n.declaration
                        .file
                        .strip_suffix(".lean")
                        .unwrap()
                        .replace('/', "."),
                )
            })
            .collect();
        Ok(Self {
            problem,
            commit,
            sources,
            files,
            nodes,
            opens,
            frozen_modules,
            digest: hash(&canonical_json(&json!(checksums))),
        })
    }
    fn resolve_name<'a>(&'a self, file: &str, name: &'a str) -> &'a str {
        self.nodes
            .iter()
            .find(|n| {
                n.declaration.file == file
                    && (n.declaration.qualified_name == name
                        || !name.contains('.') && n.written == name)
            })
            .map_or(name, |n| &n.declaration.qualified_name)
    }
    fn key(&self, t: &Value) -> String {
        let file = field(t, "proofPath");
        id(file, self.resolve_name(file, field(t, "theoremName")))
    }
    fn inputs(&self, conditions: &[Value]) -> Vec<Value> {
        conditions
            .iter()
            .map(|t| {
                let name = self.resolve_name(field(t, "proofPath"), field(t, "theoremName"));
                json!({"theoremName":name.strip_prefix("_root_.").unwrap_or(name),"type":t["type"]})
            })
            .collect()
    }
    pub fn expected(&self, task: &Value, conditions: &[Value]) -> Option<String> {
        if task["kind"] != "lemma" {
            return None;
        }
        let ty = task["type"].as_str()?;
        if conditions.is_empty() {
            Some(ty.to_owned())
        } else {
            Some(syntax::conditional_expected(
                field(task, "theoremName"),
                ty,
                &json!(self.inputs(conditions)),
            ))
        }
    }
    // Git reads remain lazy, including the error precedence for a missing/ambiguous candidate.
    fn candidate(&self, task: &Value) -> Result<&Node, String> {
        let file = field(task, "proofPath");
        let name = field(task, "theoremName");
        let mut matches = self.nodes.iter().filter(|n| {
            n.declaration.file == file && !n.written.is_empty() && leaf(&n.written) == leaf(name)
        });
        let candidate = matches.next();
        target::location(
            field(&self.problem, "projectRelative"),
            file,
            name,
            usize::from(candidate.is_some()) + usize::from(matches.next().is_some()),
        )?;
        Ok(candidate.unwrap())
    }
    fn original_target(&self, task: &Value) -> Option<&Value> {
        self.problem["targets"].as_array()?.iter().find(|t| {
            task["kind"] == "goal"
                && t["proofPath"] == task["proofPath"]
                && t["theoremName"] == task["theoremName"]
        })
    }
    pub fn needs_base(&self, task: &Value) -> Result<bool, String> {
        self.candidate(task)?;
        Ok(self.original_target(task).is_some())
    }
    pub fn project(&self, request: &Value, original: Option<&str>) -> Result<Value, String> {
        let task = &request["task"];
        let conditions = request["conditions"]
            .as_array()
            .map_or(&[][..], Vec::as_slice);
        let target = self.key(task);
        let retained: Vec<String> = decode(request["retained"].clone())?;
        let observe = request["observe"] == true;
        let candidate = self.candidate(task)?;
        let original_target = self.original_target(task);
        let definition = target::Assignment {
            task,
            project: field(&self.problem, "projectRelative"),
            original_target,
            originals: self.problem["declarations"][field(task, "proofPath")]
                .as_array()
                .map_or(&[], Vec::as_slice),
            original_source: original.filter(|_| original_target.is_some()),
        }
        .check(
            &candidate.declaration.source,
            &candidate.written,
            &candidate.declaration_type,
            &candidate.declaration.qualified_name,
        )?;
        let targets = self.problem["targets"].as_array().ok_or(INVALID)?;
        let mut keep: HashSet<_> = targets
            .iter()
            .filter(|t| retained.iter().any(|n| t["theoremName"] == *n))
            .map(|t| self.key(t))
            .collect();
        keep.insert(target.clone());
        let assumptions: HashMap<_, _> = conditions
            .iter()
            .enumerate()
            .map(|(i, t)| (self.key(t), i))
            .collect();
        let roots = targets
            .iter()
            .map(|t| self.key(t))
            .chain(assumptions.keys().cloned())
            .filter(|id| !keep.contains(id))
            .map(|id| {
                let reason = if assumptions.contains_key(&id) {
                    "assumed-input"
                } else {
                    "excluded-original-target"
                };
                (id, reason.to_owned())
            })
            .collect();
        let mut bindings: Vec<(String, Vec<Candidate>)> = vec![];
        let mut positions = HashMap::new();
        let mut add = |name: &str, file: &str, id: &str| {
            let i = *positions.entry(name.to_owned()).or_insert_with(|| {
                bindings.push((name.into(), vec![]));
                bindings.len() - 1
            });
            bindings[i].1.push(Candidate {
                file: file.into(),
                id: id.into(),
            });
        };
        for n in &self.nodes {
            let d = &n.declaration;
            if !n.written.is_empty() {
                add(&d.qualified_name, &d.file, &d.id);
            }
        }
        for t in conditions {
            let key = self.key(t);
            let (file, name) = key.split_once('\0').ok_or(INVALID)?;
            add(name, file, &key);
        }
        let lookup = Lookup::new(
            self.nodes.iter().map(|n| n.declaration.clone()).collect(),
            self.opens
                .visible
                .iter()
                .map(|(k, v)| (k.clone(), v.iter().cloned().collect()))
                .collect(),
            bindings,
        );
        let requested = field(task, "theoremName");
        let selected = lookup.select(graph::Request {
            target: target.clone(),
            keep,
            roots,
            conditions: conditions.iter().map(|t| field(t, "type").into()).collect(),
            task_type: field(task, "type").into(),
            requested: requested
                .strip_prefix("_root_.")
                .unwrap_or(requested)
                .into(),
            observe,
        })?;
        if observe {
            return Ok(self.observations(request, &selected));
        }
        let input = self.inputs(conditions);
        let mut sources = self.sources.clone();
        for file in self.sources.keys() {
            let Some(data) = self.files.get(file) else {
                continue;
            };
            let rendered = self.render_file(
                file,
                data,
                &lookup,
                &selected,
                &FileRequest {
                    task,
                    target: &target,
                    definition,
                    conditions,
                    assumptions: &assumptions,
                    inputs: &input,
                },
            )?;
            sources.insert(file.clone(), rendered.into());
        }
        if request["compact"] == true {
            sources = compact(
                &self.problem["declarations"],
                &sources,
                task,
                &retained,
                request["preserved"].as_array().map_or(&[], Vec::as_slice),
            )?;
        }
        Ok(Value::Object(sources))
    }
    fn observations(&self, req: &Value, sel: &graph::Selection) -> Value {
        let describe = |i: usize| {
            let d = &self.nodes[i].declaration;
            json!({"file":d.file,"name":d.qualified_name,"declarationDigest":hash(&d.source)})
        };
        let hints:Vec<_>=sel.routes.iter().map(|(route,reason)|{
            let mut root=describe(*route.last().unwrap());root["removedBecause"]=json!(reason);
            let path:Vec<_>=route.iter().filter(|&&i|!self.nodes[i].written.is_empty()).map(|&i|describe(i)).collect();
            let mut hint=json!({"authority":"unambiguous-source-reference","proofAcceptance":"not-assessed","problemReceiptDigest":self.problem["receiptDigest"],"sourceCommit":self.commit,"sourceDigest":self.digest,"consumer":{"taskId":req["task"]["id"],"taskDigest":crate::projection::assignment::task_version(&req["task"]),"declaration":describe(route[0])},"path":path,"root":root});
            hint["id"]=json!(hash(&canonical_json(&hint)));hint
        }).collect();
        json!({"hints":hints,"closure":sel.closure.iter().map(|&i|describe(i)).collect::<Vec<_>>(),"context":sel.context.iter().map(|&i|describe(i)).collect::<Vec<_>>()})
    }
}
struct FileRequest<'a> {
    task: &'a Value,
    target: &'a str,
    definition: bool,
    conditions: &'a [Value],
    assumptions: &'a HashMap<String, usize>,
    inputs: &'a [Value],
}
