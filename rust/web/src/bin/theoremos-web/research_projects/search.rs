//! Search the current viewer's saved workspace with the same links and ranking as the browser expects.
use super::{
    ReadError, Value,
    history::{Run, Workspace},
    json, rows,
    view::Viewer,
};
use crate::{conversations, knowledge_reads, research_assets::reads as assets};
use icu_collator::Collator;
use std::collections::HashMap;
use theoremos_lean::declarations::whitespace;
use url::{Url, form_urlencoded};

const KINDS: [&str; 8] = [
    "problem",
    "conversation",
    "lemma",
    "route",
    "library",
    "history",
    "decision",
    "stage",
];
const PAGE_SIZE: usize = 40;
const BAD: ReadError = ReadError::Http(400, "研究请求格式无效。");

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

fn join(values: impl IntoIterator<Item = impl AsRef<str>>, delimiter: &str) -> String {
    values
        .into_iter()
        .map(|value| value.as_ref().to_owned())
        .collect::<Vec<_>>()
        .join(delimiter)
}

fn present(values: [&Value; 6]) -> String {
    join(
        values.into_iter().map(text).filter(|text| !text.is_empty()),
        "\n",
    )
}

fn href<'a>(page: &str, params: impl IntoIterator<Item = (&'a str, &'a str)>) -> String {
    let query = form_urlencoded::Serializer::new(String::new())
        .extend_pairs(params)
        .finish();
    format!("{page}?{query}")
}

fn uri_component(input: &str) -> String {
    use std::fmt::Write as _;
    let mut escaped = String::new();
    for byte in input.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&byte) {
            escaped.push(char::from(byte));
        } else {
            write!(escaped, "%{byte:02X}").unwrap();
        }
    }
    escaped
}

fn offset(raw: &str) -> Option<usize> {
    let raw = raw.trim_matches(whitespace);
    if raw.is_empty() {
        return Some(0);
    }
    let radix = match raw.get(..2) {
        Some("0x" | "0X") => Some(16),
        Some("0o" | "0O") => Some(8),
        Some("0b" | "0B") => Some(2),
        _ => None,
    };
    let number = if let Some(radix) = radix {
        let digits = &raw[2..];
        if digits.starts_with('+') {
            return None;
        }
        u32::from_str_radix(digits, radix).ok()? as f64
    } else {
        raw.parse::<f64>().ok()?
    };
    ((0.0..=100_000.0).contains(&number) && number.fract() == 0.0).then_some(number as usize)
}

pub(super) fn run_href(run: &Run, task: Option<(&str, &str, &str)>) -> String {
    let mut params = match run.project.as_deref() {
        Some(project) => vec![("id", project), ("run", text(&run.value["id"]))],
        None => vec![("run", text(&run.value["id"]))],
    };
    if let Some((id, version, commit)) = task {
        if run.project.is_none() {
            params.push(("view", "route"));
        }
        params.extend([("task", id), ("taskVersion", version)]);
        if !commit.is_empty() {
            params.push(("commit", commit));
        }
    }
    href(
        if run.project.is_some() {
            "theorems.html"
        } else {
            "./"
        },
        params,
    )
}

fn route_href(run: &Run) -> String {
    let mut link = run_href(run, None);
    if run.project.is_none() {
        link.push_str("&view=route");
    }
    link
}

struct Hit {
    id: String,
    kind: &'static str,
    title: String,
    context: String,
    href: String,
    updated_at: String,
    version: Option<String>,
}

impl Hit {
    fn new(
        id: String,
        kind: &'static str,
        title: &Value,
        context: &Value,
        href: String,
        updated_at: &Value,
    ) -> Self {
        Self {
            id,
            kind,
            title: text(title).into(),
            context: text(context).into(),
            href,
            updated_at: text(updated_at).into(),
            version: None,
        }
    }

    fn version(mut self, version: &str) -> Self {
        self.version = Some(version.into());
        self
    }

    fn json(self, excerpt: String) -> Value {
        let mut hit = json!({
            "id": self.id, "kind": self.kind, "title": self.title, "context": self.context,
            "href": self.href, "updatedAt": self.updated_at, "excerpt": excerpt,
        });
        if let Some(version) = self.version {
            hit["version"] = version.into();
        }
        hit
    }
}

struct Match {
    hit: Hit,
    excerpt: String,
    score: usize,
}

struct Search<'a> {
    query: &'a str,
    terms: &'a [&'a str],
    kind: Option<&'a str>,
    counts: HashMap<&'static str, usize>,
    matches: Vec<Match>,
}

impl Search<'_> {
    fn add(&mut self, hit: Hit, body: &str) {
        let corpus = format!("{}\n{}\n{body}", hit.title, hit.context).to_lowercase();
        if !self.terms.iter().all(|term| corpus.contains(term)) {
            return;
        }
        *self.counts.entry(hit.kind).or_default() += 1;
        if self.kind.is_some_and(|kind| kind != hit.kind) {
            return;
        }
        let title = hit.title.to_lowercase();
        let score = self
            .terms
            .iter()
            .map(|term| if title.contains(term) { 10 } else { 1 })
            .sum();
        let lowercase = body.to_lowercase();
        let position = lowercase
            .find(self.terms[0])
            .map_or(0, |byte| lowercase[..byte].encode_utf16().count());
        let start = position.saturating_sub(70);
        let utf16 = body.encode_utf16().collect::<Vec<_>>();
        let end = (start + 340).min(utf16.len());
        let excerpt = format!(
            "{}{}{}",
            if start != 0 { "…" } else { "" },
            String::from_utf16_lossy(&utf16[start.min(end)..end]),
            if end < utf16.len() { "…" } else { "" },
        );
        self.matches.push(Match {
            hit,
            excerpt,
            score,
        });
    }

    fn finish(mut self, offset: usize) -> Result<Value, ReadError> {
        let collator = Collator::try_new(icu_locale_core::locale!("en").into(), Default::default())
            .map_err(|error| ReadError::Invalid(error.to_string()))?;
        self.matches.sort_by(|left, right| {
            right
                .score
                .cmp(&left.score)
                .then_with(|| collator.compare(&right.hit.updated_at, &left.hit.updated_at))
                .then_with(|| collator.compare(&left.hit.id, &right.hit.id))
        });
        let total = self.matches.len();
        let counts = KINDS
            .into_iter()
            .map(|kind| (kind, self.counts.get(kind).copied().unwrap_or(0)))
            .collect::<HashMap<_, _>>();
        let items = self
            .matches
            .into_iter()
            .skip(offset)
            .take(PAGE_SIZE)
            .map(|item| item.hit.json(item.excerpt))
            .collect::<Vec<_>>();
        let mut output =
            json!({"query": self.query, "items": items, "counts": counts, "total": total});
        if total > offset + PAGE_SIZE {
            output["nextOffset"] = (offset + PAGE_SIZE).into();
        }
        Ok(output)
    }

    fn projects_and_runs(&mut self, workspace: &Workspace) {
        for (_, project) in &workspace.projects {
            let id = text(&project["id"]);
            let body = rows(&project["versions"]).iter().map(|version| {
                format!(
                    "{}\n{}",
                    text(&version["statement"]),
                    text(&version["source"])
                )
            });
            let body = join(
                std::iter::once(text(&project["description"]).to_owned()).chain(body),
                "\n",
            );
            self.add(
                Hit::new(
                    format!("project:{id}"),
                    "problem",
                    &project["title"],
                    &json!(join(rows(&project["fields"]).iter().map(text), " · ")),
                    href("theorems.html", [("id", id)]),
                    &project["updatedAt"],
                ),
                &body,
            );
        }
        for item in &workspace.runs {
            let run = &item.value;
            let id = text(&run["id"]);
            let updated = &run["updatedAt"];
            self.add(
                Hit::new(
                    format!("run:{id}"),
                    "problem",
                    &run["title"],
                    &run["environment"],
                    run_href(item, None),
                    updated,
                ),
                &join(
                    [
                        &run["formalization"]["original"],
                        &run["task"],
                        &run["source"],
                    ]
                    .into_iter()
                    .map(text)
                    .filter(|text| !text.is_empty()),
                    "\n",
                ),
            );
            let tasks = rows(&run["observation"]["inspection"]["tasks"]);
            for task in tasks {
                let task_id = text(&task["id"]);
                let version = text(&task["version"]);
                let kind = if matches!(text(&task["kind"]), "lemma" | "goal") {
                    "lemma"
                } else {
                    "route"
                };
                let title = if text(&task["theorem"]).is_empty() {
                    &task["objective"]
                } else {
                    &task["theorem"]
                };
                self.add(
                    Hit::new(
                        format!("task:{id}:{task_id}:{version}"),
                        kind,
                        title,
                        &run["title"],
                        run_href(item, Some((task_id, version, text(&task["commit"])))),
                        updated,
                    )
                    .version(version),
                    &present([
                        &task["objective"],
                        &task["type"],
                        &task["informalStatement"],
                        &task["informalProof"],
                        &task["finding"],
                        &task["feedback"],
                    ]),
                );
            }
            for route in rows(&run["observation"]["plan"]["proofRoutes"]) {
                let route_id = text(&route["id"]);
                let order = std::iter::once(&route["targetTaskId"])
                    .chain(rows(&route["prerequisiteTaskIds"]))
                    .chain(std::iter::once(&route["closingTaskId"]));
                let body = order.map(|task_id| {
                    let (objective, proof) = tasks
                        .iter()
                        .find(|task| task["id"] == *task_id)
                        .map_or(("", ""), |task| {
                            (text(&task["objective"]), text(&task["informalProof"]))
                        });
                    format!("{}: {objective} {proof}", text(task_id))
                });
                self.add(
                    Hit::new(
                        format!("route:{id}:{route_id}"),
                        "route",
                        &route["id"],
                        &run["title"],
                        route_href(item),
                        updated,
                    ),
                    &join(body, "\n"),
                );
            }
        }
    }

    fn conversations(
        &mut self,
        store: &conversations::Store,
        owner: &str,
    ) -> Result<(), ReadError> {
        for conversation in store.saved_conversations(owner)? {
            let id = text(&conversation["id"]);
            for message in rows(&conversation["messages"]) {
                let message_id = text(&message["id"]);
                let context = if message["role"] == "user" {
                    "User"
                } else {
                    "TheoremOS"
                };
                self.add(
                    Hit::new(
                        format!("message:{id}:{message_id}"),
                        "conversation",
                        &conversation["title"],
                        &json!(context),
                        href("./", [("chat", id), ("message", message_id)]),
                        &message["createdAt"],
                    ),
                    text(&message["text"]),
                );
            }
        }
        Ok(())
    }

    fn assets(&mut self, viewer: &Viewer, url: &Url) -> Result<(), ReadError> {
        let mut unfiltered = url.clone();
        unfiltered.set_query(None);
        let visible = assets::list(viewer.root, viewer.owner, &unfiltered)?;
        for asset in rows(&visible["items"]) {
            let id = text(&asset["id"]);
            if asset["editable"] == true && !asset["draft"].is_null() {
                self.add(
                    Hit::new(
                        format!("asset:{id}:draft"),
                        "library",
                        &asset["name"],
                        &asset["area"],
                        format!("library.html?entry={}", uri_component(id)),
                        &asset["updatedAt"],
                    ),
                    &format!("{}\n{}", text(&asset["description"]), asset["draft"]),
                );
            }
            for info in rows(&asset["releases"])
                .iter()
                .filter(|info| info["withdrawn"] != true)
            {
                let version = text(&info["version"]);
                let release = assets::detail_release(viewer.root, id, version, viewer.owner)?;
                let declarations =
                    rows(&release["mathematics"]["declarations"])
                        .iter()
                        .map(|declaration| {
                            format!(
                                "{} {}",
                                text(&declaration["name"]),
                                text(&declaration["type"])
                            )
                        });
                let body = [
                    text(&release["description"]),
                    text(&release["releaseNotes"]),
                ]
                .into_iter()
                .map(str::to_owned)
                .chain(declarations)
                .chain(std::iter::once(release["content"].to_string()));
                self.add(
                    Hit::new(
                        format!("asset:{id}:{version}"),
                        "library",
                        &release["name"],
                        &release["area"],
                        href("library.html", [("entry", id), ("version", version)]),
                        &release["createdAt"],
                    )
                    .version(version),
                    &join(body.filter(|part| !part.is_empty()), "\n"),
                );
            }
        }
        Ok(())
    }

    fn catalog(&mut self, viewer: &Viewer, workspace: &Workspace) -> Result<(), ReadError> {
        let Some(catalog) = knowledge_reads::workspace_catalog(viewer.root, viewer.owner)? else {
            return Ok(());
        };
        let runs: HashMap<&str, &Run> = workspace
            .runs
            .iter()
            .map(|run| (text(&run.value["id"]), run))
            .collect();
        for entry in rows(&catalog["entries"]) {
            let id = text(&entry["id"]);
            let provenance = rows(&entry["provenance"])
                .iter()
                .find_map(|origin| runs.get(text(&origin["runId"])).map(|run| (origin, *run)));
            let (link, updated) = if let Some((origin, run)) = provenance {
                let task_id = text(&origin["taskId"]);
                let task_version = text(&origin["taskDigest"]);
                let task = (!task_id.is_empty() && !task_version.is_empty()).then_some((
                    task_id,
                    task_version,
                    "",
                ));
                (run_href(run, task), &run.value["updatedAt"])
            } else {
                (self.knowledge_href(id), &Value::Null)
            };
            self.add(
                Hit::new(
                    format!("knowledge:{id}"),
                    "lemma",
                    &entry["name"],
                    &entry["file"],
                    link,
                    updated,
                )
                .version(id),
                &join(
                    [&entry["description"], &entry["type"], &entry["declaration"]]
                        .into_iter()
                        .map(text),
                    "\n",
                ),
            );
        }
        for finding in rows(&catalog["routeFindings"]) {
            let id = text(&finding["id"]);
            let run = rows(&finding["provenance"])
                .iter()
                .find_map(|origin| runs.get(text(&origin["runId"])));
            let (link, updated) = run.map_or_else(
                || (self.knowledge_href(id), &Value::Null),
                |run| (route_href(run), &run.value["updatedAt"]),
            );
            self.add(
                Hit::new(
                    format!("finding:{id}"),
                    "route",
                    &finding["summary"],
                    &finding["conclusion"],
                    link,
                    updated,
                )
                .version(id),
                &format!(
                    "{}\n{}\n{}",
                    text(&finding["finding"]),
                    text(&finding["notes"]),
                    join(
                        rows(&finding["remainingObligations"]).iter().map(text),
                        "\n"
                    )
                ),
            );
        }
        Ok(())
    }

    fn knowledge_href(&self, id: &str) -> String {
        format!(
            "workspace.html?tab=search&q={}&record={}",
            uri_component(self.query),
            uri_component(id)
        )
    }

    fn history(&mut self, workspace: &Workspace, viewer: &Viewer) -> Result<(), ReadError> {
        for record in workspace.history(viewer, None)? {
            let kind = match text(&record["kind"]) {
                "decision" => "decision",
                "stage" => "stage",
                _ => "history",
            };
            let mut hit = Hit::new(
                text(&record["id"]).into(),
                kind,
                &record["title"],
                &record["context"],
                text(&record["href"]).into(),
                &record["updatedAt"],
            );
            hit.version = record["version"].as_str().map(str::to_owned);
            self.add(hit, text(&record["text"]));
        }
        Ok(())
    }
}

pub(super) fn read(
    viewer: &Viewer,
    store: &conversations::Store,
    url: &Url,
) -> Result<Value, ReadError> {
    let parameter = |name| {
        url.query_pairs()
            .find_map(|(key, value)| (key == name).then(|| value.into_owned()))
    };
    let query = parameter("q").unwrap_or_default();
    let query = query.trim_matches(whitespace);
    let kind = parameter("kind").filter(|kind| !kind.is_empty());
    let offset = offset(parameter("offset").as_deref().unwrap_or_default()).ok_or(BAD)?;
    if query.encode_utf16().count() > 128
        || kind
            .as_ref()
            .is_some_and(|kind| !KINDS.contains(&kind.as_str()))
    {
        return Err(BAD);
    }
    if viewer.owner == "public" {
        return Err(ReadError::Http(401, "请先登录。"));
    }
    let lower = query.to_lowercase();
    let terms = lower
        .split(whitespace)
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>();
    let mut search = Search {
        query,
        terms: &terms,
        kind: kind.as_deref(),
        counts: HashMap::new(),
        matches: Vec::new(),
    };
    if !terms.is_empty() {
        let workspace = Workspace::read(viewer)?;
        search.projects_and_runs(&workspace);
        search.conversations(store, viewer.owner)?;
        search.assets(viewer, url)?;
        search.catalog(viewer, &workspace)?;
        search.history(&workspace, viewer)?;
    }
    search.finish(offset)
}
