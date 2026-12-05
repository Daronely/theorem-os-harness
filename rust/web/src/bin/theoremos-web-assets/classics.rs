//! Build the workbench's account-independent bilingual archive from checked campaign inputs.
#[path = "classics/catalog.rs"]
mod catalog;
#[path = "classics/public_records.rs"]
mod public_records;
#[path = "classics/source_route.rs"]
mod source_route;

use regex::{Captures, Regex};
use serde_json::{Value, json};
use std::{fs, io, path::Path, process::Command};
use theoremos_lean::image::hash;
use url::form_urlencoded;

fn invalid(cause: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, cause.to_string())
}

fn string(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

fn array(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or_default()
}

fn read_json(file: &Path) -> io::Result<Value> {
    serde_json::from_slice(&fs::read(file)?).map_err(invalid)
}

fn write_json(file: &Path, value: Value) -> io::Result<()> {
    fs::write(file, format!("{value}\n"))
}

pub(super) fn copy_tree(from: &Path, to: &Path) -> io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let output = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_tree(&entry.path(), &output)?;
        } else {
            fs::copy(entry.path(), output)?;
        }
    }
    Ok(())
}

fn bundle_theme(repo: &Path, output: &Path) -> io::Result<()> {
    let mut command = Command::new(repo.join("node_modules/.bin/esbuild"));
    command
        .current_dir(repo)
        .arg(repo.join("apps/web/client/theme.ts"))
        .args([
            "--bundle",
            "--minify",
            "--format=iife",
            "--platform=browser",
            "--target=es2022",
        ])
        .arg(format!("--outfile={}", output.display()));
    let status = command.status()?;
    if !status.success() {
        return Err(io::Error::other(format!(
            "Build the workbench theme: {status}"
        )));
    }
    Ok(())
}

pub(super) fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

pub(super) fn replay(repo: &Path) -> io::Result<(String, String)> {
    let evidence = read_json(&repo.join("docs/assets/replay.json"))?;
    let targets = array(&evidence["targets"]);
    if evidence["schema"] != "theoremos.site-replay-evidence.v1"
        || evidence["source"] != "preset-replay"
        || evidence["modelInvoked"] != false
        || evidence["official"] != false
        || evidence["status"] != "evaluated_passed"
        || targets.len() != 2
        || targets
            .iter()
            .any(|target| target["status"] != "kernel_verified" || target["sorryCount"] != 0)
    {
        return Err(invalid(
            "The website replay needs a recorded, model-free local verification.",
        ));
    }
    let targets: String = targets.iter().map(|target| {
        let theorem = string(&target["theorem"]);
        let declaration = string(&target["declaration"]).replacen(&format!("{theorem} "), "", 1);
        format!(r#"<div><i data-lucide="check"></i><span><strong>{}</strong><code>{}</code></span></div>"#, escape(theorem), escape(&declaration))
    }).collect();
    let date = string(&evidence["checkedAt"]);
    let formatted = |template: &str| {
        template
            .replace("{{targets}}", &targets)
            .replace("{{checked_date}}", &escape(date.get(..10).unwrap_or(date)))
    };
    Ok((
        formatted(include_str!("classics/replay-zh.html")),
        formatted(include_str!("classics/replay-en.html")),
    ))
}

fn pages(repo: &Path, output: &Path, count: usize) -> io::Result<()> {
    let (zh_replay, en_replay) = replay(repo)?;
    let description = Regex::new(r#"(?s)<p class="page-description">.*?</p>"#).unwrap();
    let alternate = Regex::new(r#"<link rel="alternate"[^>]+>"#).unwrap();
    let tag = Regex::new(r#"<span class="preview-tag">[^<]*</span>"#).unwrap();
    let navigation = Regex::new(r#"(?s)<nav class="header-links".*?</nav>"#).unwrap();
    let versions = asset_versions(output)?;
    for english in [false, true] {
        let (dir, relative, workbench, home, nav, replay, label) = if english {
            (
                "en",
                "../",
                "../../",
                "https://theoremos.top/en/",
                include_str!("classics/navigation-en.html"),
                &en_replay,
                "Classic problems, proofs and research processes shared by all accounts. No API key needed.",
            )
        } else {
            (
                "",
                "",
                "../",
                "https://theoremos.top/",
                include_str!("classics/navigation-zh.html"),
                &zh_replay,
                "所有账户共享的经典题目、证明与解题过程。无需 API Key。",
            )
        };
        let file = Path::new(dir).join("archive.html");
        let mut page = fs::read_to_string(repo.join("docs").join(&file))?;
        page = archive_counts(&page, count, 0, count);
        page = page
            .replacen(r##"<meta name="theme-color" content="#fafbfc">"##,
                r##"<meta name="theme-color" content="#f5f4ee">"##, 1)
            .replacen(&format!(r#"<link rel="stylesheet" href="{relative}site.css">"#),
                &format!("<script src=\"{relative}theme.js\"></script>\n  <link rel=\"stylesheet\" href=\"{relative}site.css\">"), 1)
            .replacen("<!-- research-replay -->", replay, 1)
            .replacen("<body>", &format!(r#"<body class="shared-classics" data-workbench-root="{workbench}">"#), 1)
            .replace(r#"href="index.html""#, &format!(r#"href="{workbench}""#))
            .replace(r#"href="index.html#start""#, &format!(r#"href="{workbench}""#))
            .replace(r#"href="feedback.html""#, &format!(r#"href="{home}feedback.html""#))
            .replace(r#"href="privacy.html""#, &format!(r#"href="{home}privacy.html""#));
        page = description
            .replace(&page, format!(r#"<p class="page-description">{label}</p>"#))
            .into_owned();
        page = alternate.replace_all(&page, "").into_owned();
        page = tag.replace(&page, "").into_owned();
        page = navigation.replace(&page, nav).into_owned();
        page = if english {
            page.replace("Proof archive", "Classic problems")
                .replace("proof archive", "classic problem library")
                .replacen(">Request access<", ">Research workbench<", 1)
                .replacen(
                    r#"aria-label="TheoremOS home""#,
                    r#"aria-label="Back to workbench""#,
                    1,
                )
        } else {
            page.replace("证明档案", "经典题库")
                .replacen(">申请内测<", ">研究工作台<", 1)
                .replacen(
                    r#"aria-label="TheoremOS 首页""#,
                    r#"aria-label="返回工作台""#,
                    1,
                )
        };
        page = version_page(&page, &versions);
        let destination = output.join(file);
        fs::create_dir_all(destination.parent().unwrap())?;
        fs::write(destination, page)?;
    }
    Ok(())
}

pub(super) fn archive_counts(page: &str, total: usize, official: usize, local: usize) -> String {
    let progress = total - official - local;
    let mut page = page.to_owned();
    for (id, count) in [
        ("nav-count", total),
        ("all-filter-count", total),
        ("accepted-count", official),
        ("accepted-filter-count", official),
        ("verified-count", local),
        ("verified-filter-count", local),
        ("progress-count", progress),
        ("progress-filter-count", progress),
    ] {
        let pattern = Regex::new(&format!(r#"(id="{id}">)[^<]*"#)).unwrap();
        page = pattern
            .replace(&page, format!("${{1}}{count}"))
            .into_owned();
    }
    page
}

pub(super) fn asset_versions(output: &Path) -> io::Result<[String; 3]> {
    Ok([
        hash(fs::read(output.join("site.js"))?)[..16].into(),
        hash(fs::read(output.join("process.css"))?)[..16].into(),
        hash(fs::read(output.join("public-browser.js"))?)[..16].into(),
    ])
}

pub(super) fn version_page(page: &str, versions: &[String; 3]) -> String {
    let assets = Regex::new(r#"(\s(?:src|href)\s*=\s*)(["'])((?:\.\.?/)*(site\.js|process\.css|public-browser\.js))(\?[^"'#]*)?(#[^"']*)?(["'])"#).unwrap();
    assets
        .replace_all(page, |captures: &Captures<'_>| {
            if captures[2] != captures[7] {
                return captures[0].to_owned();
            }
            let query = captures
                .get(5)
                .map_or("", |part| &part.as_str()[1..])
                .replace("&amp;", "&");
            let digest = match &captures[4] {
                "site.js" => &versions[0],
                "process.css" => &versions[1],
                _ => &versions[2],
            };
            let mut parameters = form_urlencoded::Serializer::new(String::new());
            let mut version = false;
            for (name, value) in form_urlencoded::parse(query.as_bytes()) {
                if name == "v" {
                    if !version {
                        parameters.append_pair("v", digest);
                        version = true;
                    }
                } else {
                    parameters.append_pair(&name, &value);
                }
            }
            if !version {
                parameters.append_pair("v", digest);
            }
            let query = parameters.finish().replace('&', "&amp;");
            let fragment = captures.get(6).map_or("", |part| part.as_str());
            format!(
                "{}{}{}?{query}{fragment}{}",
                &captures[1], &captures[2], &captures[3], &captures[2]
            )
        })
        .into_owned()
}

pub(super) fn public_archive(repo: &Path, output: &Path, revision: &str) -> io::Result<Vec<Value>> {
    let (mut snapshot, mut records) = public_records::read(repo)?;
    for record in &mut records {
        let mut process = json!({ "runs": [] });
        process["sourceRoute"] = source_route::build(&record["sources"], &process)?;
        record["process"] = process;
        record["processSummary"] = json!({ "runs": 0, "tasks": 0 });
    }
    if repo
        .join("research/openai-math/manifest.json")
        .try_exists()?
    {
        let mut campaign = catalog::read(repo)?;
        if campaign.snapshot > snapshot {
            snapshot = campaign.snapshot;
        }
        records.append(&mut campaign.records);
    }
    let mut seen = std::collections::HashSet::new();
    if records
        .iter()
        .any(|record| !seen.insert(string(&record["id"])))
    {
        return Err(invalid("Duplicate archive problem"));
    }
    records.sort_by(|a, b| string(&b["updatedAt"]).cmp(string(&a["updatedAt"])));
    archive_files(repo, output, &snapshot, revision, &records)?;
    Ok(records)
}

fn archive_files(
    repo: &Path,
    output: &Path,
    snapshot: &str,
    revision: &str,
    records: &[Value],
) -> io::Result<()> {
    let count = records.len();
    let data = output.join("data");
    if data.exists() {
        fs::remove_dir_all(&data)?;
    }
    for directory in ["sources", "process", "proofs", "reading"] {
        fs::create_dir_all(data.join(directory))?;
    }
    let mut index = Vec::with_capacity(count);
    let mut portable = Vec::with_capacity(count);
    for record in records {
        let id = string(&record["id"]);
        let process = record
            .get("process")
            .map(|_| catalog::process_script(record));
        let reading = catalog::reading_script(record);
        fs::write(
            data.join("sources").join(format!("{id}.js")),
            catalog::source_script(record),
        )?;
        if let Some(process) = &process {
            fs::write(data.join("process").join(format!("{id}.js")), process)?;
        }
        if let Some(reading) = &reading {
            fs::write(
                data.join("process").join(format!("{id}-reading.js")),
                reading,
            )?;
        }
        if let Some(context) = catalog::reading_context(record) {
            write_json(&data.join("reading").join(format!("{id}.json")), context)?;
        }
        index.push(catalog::index_record(
            record,
            process.as_deref(),
            reading.as_deref(),
        ));
        portable.push(catalog::portable(record));
        if record.get("campaign").is_none() {
            continue;
        }
        let proofs = data.join("proofs").join(id);
        fs::create_dir_all(&proofs)?;
        for source in array(&record["sources"]) {
            let destination = proofs.join(string(&source["name"]));
            fs::create_dir_all(destination.parent().unwrap())?;
            fs::write(destination, string(&source["code"]))?;
        }
        let campaign = repo
            .join("research/openai-math")
            .join(string(&record["campaign"]["target"]));
        for file in ["process.json", "verification.json"] {
            fs::copy(campaign.join(file), proofs.join(file))?;
        }
    }
    let index = catalog::packet(snapshot, revision, index);
    write_json(&data.join("index.json"), index.clone())?;
    write_json(
        &data.join("catalog.json"),
        catalog::packet(snapshot, revision, portable),
    )?;

    let temporary = tempfile::tempdir()?;
    let katex = repo.join("node_modules/katex");
    let math = data.join("math.js");
    fs::copy(katex.join("dist/katex.min.js"), &math)?;
    let math_version = &hash(fs::read(math)?)[..16];
    let figures = data.join("proof-figures.js");
    super::bundle_proof_figures(repo, &figures, temporary.path())?;
    let figures_version = &hash(fs::read(figures)?)[..16];
    // The catalog stays inline in this external script so file:// previews need no fetch.
    fs::write(
        output.join("site.js"),
        format!(
            "globalThis.theoremosPage.mount_archive_page(JSON.parse({}),{},{});\n",
            json!(index.to_string()),
            json!(figures_version),
            json!(math_version),
        ),
    )?;
    fs::write(
        output.join("process.css"),
        [
            fs::read_to_string(repo.join("docs/process.css"))?,
            fs::read_to_string(repo.join("apps/web/solutionRoute.css"))?,
            fs::read_to_string(repo.join("apps/web/math.css"))?,
        ]
        .join("\n"),
    )?;
    let assets = output.join("assets");
    copy_tree(&katex.join("dist/fonts"), &assets.join("katex/fonts"))?;
    fs::copy(
        katex.join("dist/katex.min.css"),
        assets.join("katex/katex.min.css"),
    )?;
    fs::create_dir_all(assets.join("licenses"))?;
    fs::copy(
        katex.join("LICENSE"),
        assets.join("licenses/katex-LICENSE.txt"),
    )?;
    fs::copy(
        repo.join("node_modules/lucide/LICENSE"),
        output.join("lucide-LICENSE.txt"),
    )?;
    Ok(())
}

pub(super) fn build(repo: &Path, web_output: &Path) -> io::Result<usize> {
    let catalog = catalog::read(repo)?;
    let count = catalog.records.len();
    let output = web_output.join("classics");
    archive_files(repo, &output, &catalog.snapshot, "main", &catalog.records)?;
    super::bundle_page_runtime(
        repo,
        &web_output.join("browser"),
        &output.join("public-browser.js"),
    )?;
    let theme = web_output.join("theme.js");
    if theme.exists() {
        fs::copy(theme, output.join("theme.js"))?;
    } else {
        bundle_theme(repo, &output.join("theme.js"))?;
    }
    fs::write(
        output.join("site.css"),
        fs::read_to_string(repo.join("docs/site.css"))? + include_str!("classics/navigation.css"),
    )?;
    fs::copy(repo.join("docs/replay.css"), output.join("replay.css"))?;
    pages(repo, &output, count)?;
    let assets = output.join("assets");
    copy_tree(&repo.join("docs/assets/fonts"), &assets.join("fonts"))?;
    for file in ["mark.svg", "favicon.svg", "replay.png", "replay.json"] {
        fs::copy(repo.join("docs/assets").join(file), assets.join(file))?;
    }
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::{asset_versions, version_page};
    use std::fs;

    #[test]
    fn archive_version_query_tracks_content_and_preserves_links() {
        let dir = tempfile::tempdir().unwrap();
        let site = dir.path().join("site.js");
        fs::write(&site, "window.archive = 1;").unwrap();
        fs::write(dir.path().join("process.css"), ".process {}").unwrap();
        fs::write(dir.path().join("public-browser.js"), "/* runtime */").unwrap();
        let before = asset_versions(dir.path()).unwrap();
        fs::write(site, "window.archive = 2;").unwrap();
        let after = asset_versions(dir.path()).unwrap();
        assert_ne!(before[0], after[0]);
        assert_eq!(before[1], after[1]);

        for prefix in ["", "../", "./"] {
            let page = format!(
                r#"<link href="{prefix}process.css"><script src="{prefix}site.js?lang=zh&amp;v=old&amp;v=older#archive"></script><script src="/site.js"></script>"#
            );
            let updated = format!(
                r#"<link href="{prefix}process.css?v={}"><script src="{prefix}site.js?lang=zh&amp;v={}#archive"></script><script src="/site.js"></script>"#,
                after[1], after[0]
            );
            assert_eq!(version_page(&page, &after), updated);
            assert_eq!(version_page(&updated, &after), updated);
        }
    }
}
