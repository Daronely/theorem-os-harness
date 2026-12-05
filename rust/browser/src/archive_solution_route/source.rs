use super::{Check, Language, Process, Record, Run, action, edge, excerpt, goal};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

#[derive(Deserialize)]
pub(super) struct ArchiveFiles {
    files: Vec<File>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct File {
    name: String,
    sha256: String,
    record_source: bool,
    code: Option<String>,
    declarations: Vec<Declaration>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Declaration {
    id: String,
    name: String,
    #[serde(rename = "type")]
    lean_type: String,
    line: usize,
    end_line: usize,
    references: Vec<String>,
    steps: Vec<Step>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Step {
    id: String,
    line: usize,
    end_line: usize,
    code: String,
}

pub(super) fn build(
    record: &Record,
    process: &Process,
    run: Option<&Run>,
    lang: Language,
) -> Value {
    let available = process
        .source_route
        .as_ref()
        .map_or(&[][..], |route| &route.files);
    let historical = run.is_some_and(|run| {
        Some(run.run_id.as_str())
            != record
                .campaign
                .as_ref()
                .map(|campaign| campaign.run_id.as_str())
    });
    let checks = run
        .and_then(|run| run.checks.as_deref())
        .unwrap_or_default();
    let files: Vec<_> = if historical {
        let mut ordered: Vec<_> = checks.iter().collect();
        ordered.sort_by(|left, right| left.at.cmp(&right.at));
        let mut last_by_path = HashMap::new();
        for check in ordered {
            if let Some(digest) = check
                .source_digest
                .as_deref()
                .filter(|value| !value.is_empty())
                && let Some(source) = process.sources.get(digest)
            {
                last_by_path.insert(source.path.as_str(), digest);
            }
        }
        let digests: HashSet<_> = last_by_path.into_values().collect();
        available
            .iter()
            .filter(|file| digests.contains(file.sha256.as_str()))
            .collect()
    } else {
        available.iter().filter(|file| file.record_source).collect()
    };
    let known = files
        .iter()
        .flat_map(|file| file.declarations.iter().map(|item| item.id.as_str()))
        .collect();
    let mut nodes = vec![goal(record, lang)];
    let mut edges = Vec::new();
    for file in &files {
        let checked = process.sources.get(&file.sha256);
        let check = checks
            .iter()
            .filter(|check| check.source_digest.as_deref() == Some(file.sha256.as_str()))
            .max_by(|left, right| left.at.cmp(&right.at));
        let code = checked
            .map(|source| source.code.as_str())
            .or(file.code.as_deref())
            .unwrap_or_default();
        let reader = FileRoute {
            file,
            lang,
            run,
            check,
            name: checked.map_or(file.name.as_str(), |source| &source.path),
        };
        reader.append(&mut nodes, &mut edges, code, &known);
    }
    if files.is_empty() {
        let message = if historical {
            lang.text(
                "本轮未保存可关联的检查源码。",
                "No checked source was saved for this run.",
            )
        } else {
            lang.text(
                "没有保存可展示的源码。",
                "No source was saved for this record.",
            )
        };
        nodes[0]["sections"]
            .as_array_mut()
            .expect("goal supplies sections")
            .push(lang.section("源码记录", "Source record", message));
    }
    let title = if historical {
        lang.text("本轮源码结构", "Source structure for this run")
    } else {
        lang.text("证明源码结构", "Proof source structure")
    };
    let mut output = json!({
        "schema": "theoremos.solution-route.v1", "id": format!("{}:source:{}", record.id, run.map_or("archive", |run| &run.run_id)),
        "locale": lang.code(), "basis": "source", "title": title, "nodes": nodes, "edges": edges, "initial": "problem",
    });
    if files.is_empty() {
        output["partial"] = true.into();
    }
    output
}

struct FileRoute<'a> {
    file: &'a File,
    lang: Language,
    run: Option<&'a Run>,
    check: Option<&'a Check>,
    name: &'a str,
}

impl FileRoute<'_> {
    fn source(&self, range: Option<(usize, usize)>) -> Value {
        let mut source = json!({ "name": self.name, "sha256": self.file.sha256 });
        if let Some((line, end_line)) = range {
            source["line"] = line.into();
            source["endLine"] = end_line.into();
        } else if let Some(commit) = self
            .check
            .and_then(|check| check.commit.as_deref())
            .filter(|value| !value.is_empty())
        {
            source["commit"] = commit.into();
        }
        source
    }

    fn action(&self, range: Option<(usize, usize)>) -> Value {
        let mut target = json!({});
        if let Some(run) = self.run {
            target["run"] = run.run_id.as_str().into();
        }
        if let Some(check) = self.check {
            target["node"] = check.node().into();
            target["step"] = format!("check:{}", check.id).into();
            target["code"] = "source".into();
        }
        target["sourceName"] = self.name.into();
        target["sourceDigest"] = self.file.sha256.as_str().into();
        if let Some((line, end_line)) = range.filter(|(line, _)| *line != 0) {
            target["sourceLine"] = line.into();
            target["sourceEndLine"] = end_line.into();
        }
        action(
            self.lang
                .text("打开对应源码", "Open the corresponding source"),
            target,
        )
    }

    fn append(
        &self,
        nodes: &mut Vec<Value>,
        edges: &mut Vec<Value>,
        code: &str,
        known: &HashSet<&str>,
    ) {
        let file = self.file;
        let id = format!("source:{}", file.sha256);
        let lines: Vec<_> = code.split('\n').collect();
        let declarations = file.declarations.len();
        let steps: usize = file.declarations.iter().map(|item| item.steps.len()).sum();
        let summary = if self.lang.0 {
            format!("{declarations} declarations · {steps} source steps")
        } else {
            format!("{declarations} 个声明 · {steps} 个源码步骤")
        };
        let mut sections = vec![self.lang.code_section("SHA-256", "SHA-256", &file.sha256)];
        if let Some(check) = self.check {
            sections.push(self.lang.section(
                "对应的检查结果",
                "Corresponding check result",
                &check.status,
            ));
        }
        if file.declarations.is_empty() {
            sections.push(self.lang.code_section("保存的源码", "Saved source", code));
        }
        nodes.push(json!({ "id": id, "kind": "proof", "title": file.name, "status": "recorded",
            "summary": summary, "source": self.source(None), "sections": sections, "action": self.action(None) }));
        edges.push(edge("problem", &id, "evidence"));
        const GROUP_SIZE: usize = 80;
        let group_id =
            |index: usize| format!("{id}:declarations:{}", index / GROUP_SIZE * GROUP_SIZE);
        let grouped = declarations > GROUP_SIZE;
        if grouped {
            for (group, members) in file.declarations.chunks(GROUP_SIZE).enumerate() {
                let start = group * GROUP_SIZE;
                let title = format!(
                    "{} {}–{}",
                    self.lang.text("声明", "Declarations"),
                    start + 1,
                    start + members.len()
                );
                let first = &members[0];
                let last = &members[members.len() - 1];
                let group_id = group_id(start);
                let range = Some((first.line, last.end_line));
                nodes.push(json!({ "id": group_id, "parentId": id, "kind": "group", "status": "recorded",
                    "title": title, "summary": format!("{} … {}", first.name, last.name), "source": self.source(range),
                    "sections": [self.lang.code_section("声明范围", "Declaration range", &format!("{}\n…\n{}", first.name, last.name))],
                    "action": self.action(range) }));
                edges.push(edge(&id, &group_id, "evidence"));
            }
        }
        for (index, declaration) in file.declarations.iter().enumerate() {
            let parent = grouped.then(|| group_id(index));
            self.declaration(
                nodes,
                edges,
                declaration,
                parent.as_deref(),
                &id,
                &lines,
                known,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn declaration(
        &self,
        nodes: &mut Vec<Value>,
        edges: &mut Vec<Value>,
        item: &Declaration,
        parent: Option<&str>,
        file_id: &str,
        lines: &[&str],
        known: &HashSet<&str>,
    ) {
        let lang = self.lang;
        let mut sections = vec![
            lang.code_section("声明类型", "Declaration type", &item.lean_type),
            lang.code_section(
                "对应源码",
                "Corresponding source",
                &excerpt(lines, item.line, item.end_line),
            ),
        ];
        let references: Vec<_> = item
            .references
            .iter()
            .filter(|id| known.contains(id.as_str()))
            .collect();
        if !references.is_empty() {
            sections.push(lang.section(
                "源码中的引用",
                "References in the source",
                lang.text(
                    "连线表示这段源码写到了相应声明的名字。",
                    "An edge means this source text mentions the named declaration.",
                ),
            ));
        }
        let range = Some((item.line, item.end_line));
        let mut node = json!({ "id": item.id, "kind": "declaration", "title": item.name, "status": "recorded",
            "summary": item.lean_type, "source": self.source(range), "sections": sections, "action": self.action(range) });
        super::optional(&mut node, "parentId", parent);
        nodes.push(node);
        edges.push(edge(parent.unwrap_or(file_id), &item.id, "evidence"));
        for reference in references {
            edges.push(edge(reference, &item.id, "reference"));
        }
        let mut prior = item.id.as_str();
        for (index, step) in item.steps.iter().enumerate() {
            let title = format!("{} {}", lang.text("源码步骤", "Source step"), index + 1);
            let range = Some((step.line, step.end_line));
            nodes.push(json!({ "id": step.id, "kind": "derivation", "parentId": item.id, "title": title, "status": "recorded",
                "summary": format!("{}:{}–{}", self.file.name, step.line, step.end_line),
                "source": self.source(range), "sections": [
                    lang.code_section("源码步骤", "Source step", &step.code),
                    lang.section("阅读顺序", "Reading order", lang.text(
                        "步骤按原始源码先后排列，连线表示源码阅读顺序。",
                        "Steps follow the original source; connecting arrows show source reading order.",
                    )),
                ], "action": self.action(range) }));
            edges.push(edge(
                prior,
                &step.id,
                if index == 0 { "evidence" } else { "sequence" },
            ));
            prior = &step.id;
        }
    }
}
