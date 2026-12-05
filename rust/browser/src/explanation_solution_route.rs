use js_sys::{Function, RegExp};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use wasm_bindgen::prelude::*;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Document {
    target: String,
    language: String,
    overview: String,
    axioms: Option<Vec<String>>,
    sections: Vec<Declaration>,
    metrics: Metrics,
    problem: Option<Problem>,
    route: Option<Vec<AuditedStage>>,
    library: Option<Vec<LibraryUse>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Metrics {
    proof_lines: usize,
    explained_lines: usize,
}

#[derive(Deserialize)]
struct Problem {
    original: String,
    #[serde(default)]
    correspondences: Vec<Correspondence>,
}

#[derive(Deserialize)]
struct Correspondence {
    relation: String,
}

#[derive(Deserialize)]
struct AuditedStage {
    claim: String,
    declarations: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LibraryUse {
    name: String,
    used_by: Vec<String>,
}

#[derive(Clone, Copy, Deserialize)]
struct LineRange {
    start: usize,
    end: usize,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Declaration {
    name: String,
    kind: String,
    target: bool,
    title: String,
    statement: String,
    lines: LineRange,
    signature: LineRange,
    statement_reviews: Vec<String>,
    steps: Vec<Step>,
    summary: Option<String>,
    computed: Option<String>,
}

impl Declaration {
    fn title(&self) -> &str {
        if self.title.is_empty() {
            &self.name
        } else {
            &self.title
        }
    }

    fn summary(&self) -> &str {
        self.summary.as_deref().unwrap_or(&self.statement)
    }
}

#[derive(Deserialize)]
struct Step {
    text: String,
    uses: Vec<Citation>,
    lines: Vec<LineRange>,
    reviews: Vec<String>,
    goals: Option<Goals>,
}

#[derive(Deserialize)]
struct Citation {
    name: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Goals {
    before: Vec<String>,
    after: Vec<String>,
    after_count: usize,
}

enum Labels<'a> {
    Callback(&'a Function),
    Workbench(bool),
}

impl Labels<'_> {
    fn text(&self, key: &str) -> String {
        match self {
            Self::Callback(callback) => crate::browser_translate::translated(callback, key, &[]),
            Self::Workbench(english) => crate::workbench_messages::translate(*english, key, &[]),
        }
    }

    fn arg(&self, key: &str, value: String) -> String {
        match self {
            Self::Callback(callback) => {
                crate::browser_translate::translated(callback, key, &[&value])
            }
            Self::Workbench(english) => {
                crate::workbench_messages::translate(*english, key, &[&value])
            }
        }
    }

    fn count(&self, key: &str, count: usize) -> String {
        match self {
            Self::Callback(callback) => callback
                .call2(&JsValue::UNDEFINED, &key.into(), &(count as f64).into())
                .ok()
                .and_then(|value| value.as_string())
                .unwrap_or_else(|| key.to_owned()),
            Self::Workbench(english) => {
                crate::workbench_messages::translate(*english, key, &[&count.to_string()])
            }
        }
    }
}

fn section(sections: &mut Vec<Value>, title: String, text: &str, code: bool, detail: bool) {
    if text
        .trim_matches(|ch: char| (ch.is_whitespace() && ch != '\u{85}') || ch == '\u{feff}')
        .is_empty()
    {
        return;
    }
    let mut value = json!({ "title": title, "text": text });
    if code {
        value["code"] = Value::Bool(true);
    }
    if detail {
        value["detail"] = Value::Bool(true);
    }
    sections.push(value);
}

fn excerpt(code: &[&str], ranges: &[LineRange]) -> String {
    ranges
        .iter()
        .map(|range| {
            let start = if range.start == 0 {
                code.len().saturating_sub(1)
            } else {
                range.start - 1
            };
            code.get(start..range.end.min(code.len()))
                .unwrap_or_default()
                .join("\n")
        })
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
}

// Hide Lean's nested block comments, line comments and string literals for legacy source-only explanations.
fn mask_comments_and_strings(source: &str) -> String {
    let bytes = source.as_bytes();
    let mut masked = bytes.to_vec();
    let mut at = 0;
    while at < bytes.len() {
        let start = at;
        if bytes[at..].starts_with(b"--") {
            at = bytes[at..]
                .iter()
                .position(|&byte| byte == b'\n')
                .map_or(bytes.len(), |end| at + end);
        } else if bytes[at..].starts_with(b"/-") {
            at += 2;
            let mut depth = 1;
            while at < bytes.len() && depth > 0 {
                match bytes.get(at..at + 2) {
                    Some(b"/-") => {
                        depth += 1;
                        at += 2;
                    }
                    Some(b"-/") => {
                        depth -= 1;
                        at += 2;
                    }
                    _ => at += 1,
                }
            }
        } else if bytes[at] == b'"' {
            at += 1;
            while at < bytes.len() {
                match bytes[at] {
                    b'\\' => at = (at + 2).min(bytes.len()),
                    b'"' => {
                        at += 1;
                        break;
                    }
                    _ => at += 1,
                }
            }
        } else {
            at += 1;
            continue;
        }
        for byte in &mut masked[start..at] {
            if !matches!(byte, b'\r' | b'\n') {
                *byte = b' ';
            }
        }
    }
    String::from_utf8(masked).expect("masked comments and strings use ASCII spaces")
}

struct Graph {
    nodes: Vec<Value>,
    edges: Vec<Value>,
    links: HashSet<(String, String, &'static str)>,
}

impl Graph {
    fn connect(&mut self, from: &str, to: &str, kind: &'static str) {
        if from != to && self.links.insert((from.to_owned(), to.to_owned(), kind)) {
            self.edges
                .push(json!({ "from": from, "to": to, "kind": kind }));
        }
    }
}

fn derivation(declaration: &Declaration, step: usize) -> String {
    format!("derivation:{}:{step}", declaration.name)
}

fn step_sections(step: &Step, code: &[&str], labels: &Labels<'_>) -> Vec<Value> {
    let mut sections = Vec::new();
    section(
        &mut sections,
        labels.text("怎样推出来"),
        &step.text,
        false,
        false,
    );
    if let Some(goals) = &step.goals {
        section(
            &mut sections,
            labels.text("这一步之前"),
            &goals.before.join("\n\n"),
            true,
            false,
        );
        let after = if goals.after_count == 0 {
            labels.text("这个目标已经证完。")
        } else {
            let mut after = goals.after.join("\n\n");
            if goals.after_count > goals.after.len() {
                after.push('\n');
                after.push_str(
                    &labels.count("另有 {0} 个目标", goals.after_count - goals.after.len()),
                );
            }
            after
        };
        section(
            &mut sections,
            labels.text("这一步之后"),
            &after,
            true,
            false,
        );
    }
    let uses: Vec<_> = step.uses.iter().map(|entry| entry.name.as_str()).collect();
    section(
        &mut sections,
        labels.text("这一步使用的结论"),
        &uses.join("\n"),
        true,
        false,
    );
    section(
        &mut sections,
        labels.text("对应源码"),
        &excerpt(code, &step.lines),
        true,
        false,
    );
    section(
        &mut sections,
        labels.text("逐步审阅"),
        &step.reviews.join("\n\n"),
        false,
        true,
    );
    sections
}

fn measure(
    index: usize,
    inputs: &[Vec<usize>],
    depth: &mut [Option<usize>],
    visiting: &mut HashSet<usize>,
) -> usize {
    if let Some(known) = depth[index] {
        return known;
    }
    if !visiting.insert(index) {
        return 0;
    }
    let value = 1 + inputs[index]
        .iter()
        .map(|&other| measure(other, inputs, depth, visiting))
        .max()
        .unwrap_or(0);
    visiting.remove(&index);
    depth[index] = Some(value);
    value
}

fn stages(
    document: &Document,
    ids: &[String],
    names: &HashMap<&str, usize>,
    inputs: &[Vec<usize>],
    target: Option<usize>,
) -> Vec<Value> {
    let mut audited = Vec::new();
    for stage in document.route.iter().flatten() {
        let members: Vec<_> = stage
            .declarations
            .iter()
            .filter_map(|name| names.get(name.as_str()).copied())
            .collect();
        if members.is_empty() {
            continue;
        }
        let mut title = members
            .iter()
            .take(3)
            .map(|&index| document.sections[index].name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        if members.len() > 3 {
            title.push_str(" …");
        }
        let node_ids: Vec<_> = members.iter().map(|&index| &ids[index]).collect();
        audited.push(json!({ "title": title, "summary": stage.claim, "nodeIds": node_ids }));
    }
    if !audited.is_empty() {
        return audited;
    }

    let mut depth = vec![None; inputs.len()];
    let mut path = Vec::new();
    let mut at = target;
    let mut visiting = HashSet::new();
    while let Some(index) = at {
        path.push(index);
        // Each declaration's dependencies are ordered as cited. Break depth ties by original file order.
        let mut candidates: Vec<_> = inputs[index]
            .iter()
            .copied()
            .filter(|candidate| !path.contains(candidate))
            .collect();
        candidates.sort_by(|&a, &b| {
            let right = measure(b, inputs, &mut depth, &mut visiting);
            let left = measure(a, inputs, &mut depth, &mut visiting);
            right.cmp(&left).then(a.cmp(&b))
        });
        at = candidates.first().copied();
    }
    if path.len() < 2 {
        return Vec::new();
    }
    path.truncate(5);
    path.into_iter().rev().map(|index| {
        let declaration = &document.sections[index];
        json!({ "title": declaration.title(), "summary": declaration.summary(), "nodeIds": [&ids[index]] })
    }).collect()
}

fn overview(
    document: &Document,
    target: Option<&Declaration>,
    computed: &[bool],
    code: &[&str],
    labels: &Labels<'_>,
) -> Vec<Value> {
    let original = document
        .problem
        .as_ref()
        .map(|problem| problem.original.as_str());
    let mut overview = Vec::new();
    let goal = original
        .or_else(|| target.map(|item| item.statement.as_str()))
        .unwrap_or_default();
    section(&mut overview, labels.text("要证明什么"), goal, false, false);
    if let Some(target) = target {
        section(
            &mut overview,
            labels.text("Lean 陈述"),
            &excerpt(code, &[target.signature]),
            true,
            false,
        );
    }
    if let Some(problem) = &document.problem
        && !problem.correspondences.is_empty()
    {
        let labels_by_relation = [
            ("direct", "{0} 处直接对应"),
            ("equivalent", "{0} 处是等价的改写"),
            ("unresolved", "{0} 处未能确认"),
            ("mismatch", "{0} 处不一致"),
        ];
        let counts = labels_by_relation
            .into_iter()
            .filter_map(|(relation, key)| {
                let count = problem
                    .correspondences
                    .iter()
                    .filter(|item| item.relation == relation)
                    .count();
                (count > 0).then(|| labels.count(key, count))
            })
            .collect::<Vec<_>>()
            .join(&labels.text("，"));
        let bridge = labels.arg("形式化的审核模型逐项对照了原题和 Lean 陈述：{0}。", counts);
        section(
            &mut overview,
            labels.text("原题与 Lean 陈述的对应"),
            &bridge,
            false,
            false,
        );
    }
    section(
        &mut overview,
        labels.text("证明思路"),
        &document.overview,
        false,
        false,
    );
    let decided = document
        .sections
        .iter()
        .zip(computed)
        .filter(|&(_, &computed)| computed)
        .map(|(item, _)| {
            let explanation = match item.computed.as_deref() {
                Some("compiled") => "  (native_decide)",
                Some("kernel") => "  (decide)",
                _ => "",
            };
            format!("{}{explanation}", item.name)
        })
        .collect::<Vec<_>>()
        .join("\n");
    let key = if document.library.is_some() {
        "由计算判定的声明（依据 Lean 的证明项）"
    } else {
        "由计算判定的声明"
    };
    section(&mut overview, labels.text(key), &decided, true, false);

    if let Some(axioms) = &document.axioms {
        let checked = if axioms.is_empty() {
            labels.text("目标定理已通过 Lean 检查，不依赖 sorry，也不依赖任何公理。")
        } else if axioms
            .iter()
            .all(|name| matches!(name.as_str(), "propext" | "Classical.choice" | "Quot.sound"))
        {
            labels.arg(
                "目标定理已通过 Lean 检查，不依赖 sorry。依赖的公理：{0}（均为 Lean 标准公理）。",
                axioms.join(", "),
            )
        } else {
            labels.arg(
                "目标定理已通过 Lean 检查，不依赖 sorry。依赖的公理：{0}。",
                axioms.join(", "),
            )
        };
        section(
            &mut overview,
            labels.text("验证状态"),
            &checked,
            false,
            false,
        );
    }
    overview
}

fn model(document: &Document, proof: &str, id: &str, labels: &Labels<'_>) -> Value {
    let normalized = proof.replace("\r\n", "\n").replace('\r', "\n");
    let code: Vec<_> = normalized.split('\n').collect();
    let names: HashMap<_, _> = document
        .sections
        .iter()
        .enumerate()
        .map(|(index, item)| (item.name.as_str(), index))
        .collect();
    let ids: Vec<_> = document
        .sections
        .iter()
        .map(|item| format!("declaration:{}", item.name))
        .collect();
    let owner = |name: &str| {
        if let Some(&index) = names.get(name) {
            return Some(index);
        }
        let mut matches = document.sections.iter().enumerate().filter(|(_, item)| {
            let ends_with = |a: &str, b: &str| {
                a.strip_suffix(b)
                    .is_some_and(|prefix| prefix.ends_with('.'))
            };
            ends_with(&item.name, name) || ends_with(name, &item.name)
        });
        let first = matches.next()?.0;
        matches.next().is_none().then_some(first)
    };
    let decision_tactic = RegExp::new(
        r"(?<![\p{L}\p{N}_.'])(?:native_decide|bv_decide|decide)(?![\p{L}\p{N}_.'])",
        "u",
    );
    let computed: Vec<_> = document
        .sections
        .iter()
        .map(|item| {
            if document.library.is_some() {
                item.computed.is_some()
            } else if item.kind == "theorem" {
                let text = mask_comments_and_strings(&excerpt(&code, &[item.lines]));
                let body = text.find(":=").unwrap_or(0);
                decision_tactic.test(&text[body..])
            } else {
                false
            }
        })
        .collect();
    let mut problem = Vec::new();
    let original = document
        .problem
        .as_ref()
        .map(|problem| problem.original.as_str());
    section(
        &mut problem,
        labels.text("原题"),
        original.unwrap_or_default(),
        false,
        false,
    );
    section(
        &mut problem,
        labels.text("证明思路"),
        &document.overview,
        false,
        false,
    );
    let mut graph = Graph {
        nodes: vec![json!({
            "id": "problem", "kind": "problem", "title": document.target, "status": "recorded",
            "summary": original.unwrap_or(&document.overview), "sections": problem
        })],
        edges: Vec::new(),
        links: HashSet::new(),
    };
    let mut inputs = vec![Vec::new(); document.sections.len()];
    let mut cited = HashMap::<&str, Vec<usize>>::new();
    for (index, item) in document.sections.iter().enumerate() {
        let node_id = &ids[index];
        let mut seen = HashSet::new();
        let mut own = Vec::new();
        let mut library = Vec::new();
        for name in item
            .steps
            .iter()
            .flat_map(|step| &step.uses)
            .map(|entry| entry.name.as_str())
        {
            if !seen.insert(name) {
                continue;
            }
            if let Some(input) = owner(name) {
                own.push((name, input));
            } else {
                library.push(name);
                cited.entry(name).or_default().push(index);
            }
        }
        let origin = if item.target {
            "target"
        } else {
            match item.kind.as_str() {
                "axiom" => "given",
                "theorem" if computed[index] => "computation",
                "theorem" => "lemma",
                _ => "definition",
            }
        };
        let how = match item.computed.as_deref() {
            Some("compiled") => {
                labels.text("Lean 用编译后的程序求值判定（native_decide），内核信任编译器的结果。")
            }
            Some("kernel") => labels.text("Lean 内核直接求值判定（decide）。"),
            _ if computed[index] => labels.text("证明里写了判定策略（按源码文字识别）。"),
            _ => String::new(),
        };
        let mut sections = Vec::new();
        section(
            &mut sections,
            labels.text("一句话概要"),
            item.summary.as_deref().unwrap_or_default(),
            false,
            false,
        );
        section(
            &mut sections,
            labels.text("数学陈述"),
            &item.statement,
            false,
            false,
        );
        section(
            &mut sections,
            labels.text("Lean 声明"),
            &excerpt(&code, &[item.signature]),
            true,
            false,
        );
        section(&mut sections, labels.text("由计算判定"), &how, false, false);
        section(
            &mut sections,
            labels.text("引用的结论"),
            &own.iter()
                .map(|&(name, _)| name)
                .collect::<Vec<_>>()
                .join("\n"),
            true,
            false,
        );
        section(
            &mut sections,
            labels.text("引用的库结论"),
            &library.join("\n"),
            true,
            false,
        );
        section(
            &mut sections,
            labels.text("陈述审阅"),
            &item.statement_reviews.join("\n\n"),
            false,
            true,
        );
        graph.nodes.push(json!({
            "id": node_id, "kind": if item.target { "proof" } else { "declaration" }, "origin": origin,
            "title": item.title(), "status": "recorded", "summary": item.summary(), "sections": sections,
            "source": { "name": "Submission.lean", "line": item.lines.start, "endLine": item.lines.end },
            "action": { "label": labels.text("定位到证明"), "target": format!("section:{index}") }
        }));
        for (_, input) in own {
            if input != index && !inputs[index].contains(&input) {
                graph.connect(&ids[input], node_id, "dependency");
                inputs[index].push(input);
            }
        }
        if inputs[index].is_empty() {
            graph.connect("problem", node_id, "sequence");
        }
        for (step_index, step) in item.steps.iter().enumerate() {
            let child_id = derivation(item, step_index);
            graph.nodes.push(json!({
                "id": child_id, "parentId": node_id, "kind": "derivation", "status": "recorded",
                "title": labels.count("第 {0} 步", step_index + 1), "summary": step.text,
                "sections": step_sections(step, &code, labels),
                "source": {
                    "name": "Submission.lean",
                    "line": step.lines.first().unwrap_or(&item.lines).start,
                    "endLine": step.lines.last().unwrap_or(&item.lines).end
                },
                "action": { "label": labels.text("定位到这一步"), "target": format!("step:{index}:{step_index}") }
            }));
            graph.connect(node_id, &child_id, "evidence");
            if step_index > 0 {
                graph.connect(&derivation(item, step_index - 1), &child_id, "sequence");
            }
            for entry in &step.uses {
                if let Some(input) = owner(&entry.name)
                    && input != index
                {
                    graph.connect(&ids[input], &child_id, "reference");
                }
            }
        }
    }

    let elaborated: HashMap<_, _> = document
        .library
        .iter()
        .flatten()
        .map(|entry| (entry.name.as_str(), &entry.used_by))
        .collect();
    let mut libraries: Vec<_> = cited.into_iter().collect();
    libraries.sort_by(|(left, a), (right, b)| {
        b.len()
            .cmp(&a.len())
            .then_with(|| left.encode_utf16().cmp(right.encode_utf16()))
    });
    for (name, users) in libraries.into_iter().take(60) {
        let users_named: Vec<_> = users
            .iter()
            .map(|&index| document.sections[index].name.as_str())
            .collect();
        let others: Vec<_> = elaborated
            .get(name)
            .into_iter()
            .flat_map(|users| users.iter())
            .map(String::as_str)
            .filter(|user| !users_named.contains(user))
            .collect();
        let node_id = format!("library:{name}");
        let mut sections = Vec::new();
        section(
            &mut sections,
            labels.text("引用它的声明"),
            &users_named.join("\n"),
            true,
            false,
        );
        section(
            &mut sections,
            labels.text("Lean 的证明项里还用到它的声明"),
            &others.join("\n"),
            true,
            false,
        );
        graph.nodes.push(json!({
            "id": node_id, "kind": "declaration", "origin": "library", "title": name, "status": "recorded",
            "summary": labels.count("{0} 个声明的讲解引用了它", users.len()), "sections": sections
        }));
        for index in users {
            graph.connect(&node_id, &ids[index], "reference");
        }
    }

    let target = document.sections.iter().position(|item| item.target);
    let stages = stages(document, &ids, &names, &inputs, target);
    let initial = target.map_or_else(
        || "problem".to_owned(),
        |index| {
            let item = &document.sections[index];
            if item.steps.is_empty() {
                ids[index].clone()
            } else {
                derivation(item, 0)
            }
        },
    );
    let mut route = json!({
        "schema": "theoremos.solution-route.v1", "id": id, "title": labels.text("证明路线"),
        "locale": document.language, "basis": "explanation", "nodes": graph.nodes, "edges": graph.edges,
        "overview": overview(document, target.map(|i| &document.sections[i]), &computed, &code, labels),
        "initial": initial
    });
    if !stages.is_empty() {
        route["stages"] = Value::Array(stages);
    }
    if document.metrics.proof_lines > document.metrics.explained_lines {
        route["partial"] = Value::Bool(true);
    }
    route
}

/// The caller binds an approved explanation to its frozen proof and supplies a translator for that document.
pub(crate) fn build(document: &Value, proof: &str, id: &str, labels: &Function) -> Value {
    Document::deserialize(document).map_or(Value::Null, |document| {
        model(&document, proof, id, &Labels::Callback(labels))
    })
}

pub(crate) fn build_native(document: &Value, proof: &str, id: &str, english: bool) -> Value {
    Document::deserialize(document).map_or(Value::Null, |document| {
        model(&document, proof, id, &Labels::Workbench(english))
    })
}

#[wasm_bindgen]
pub fn build_explanation_solution_route(
    document: &str,
    proof: &str,
    id: &str,
    labels: &Function,
) -> Result<String, JsValue> {
    let document =
        serde_json::from_str(document).map_err(|error| JsValue::from_str(&error.to_string()))?;
    let route = build(&document, proof, id, labels);
    if route.is_null() {
        return Err(JsValue::from_str("Invalid explanation route document"));
    }
    Ok(route.to_string())
}
