//! Publish the compiled workbench assets under their content hashes.
use chrono::{SecondsFormat, Utc};
use regex::Regex;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    env, fs,
    io::{self, Read},
    path::{Path, PathBuf},
    process::{Command, ExitCode},
    sync::LazyLock,
};

static ENTRY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[a-z][a-z0-9-]*\.[a-f0-9]{16}\.(?:js|css)(?:\.br)?$").unwrap());
static BRAND: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:mark|favicon)\.[a-f0-9]{12}\.svg(?:\.br)?$").unwrap());
static HTML_ENTRY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(<(?:script\b[^>]*?\bsrc|link\b[^>]*?\bhref)=")([a-z][a-z0-9-]*\.(?:js|css))""#)
        .unwrap()
});

fn children(root: &Path) -> io::Result<Vec<PathBuf>> {
    fs::read_dir(root)?
        .map(|entry| entry.map(|e| e.path()))
        .collect()
}
fn tree(root: &Path) -> io::Result<Vec<PathBuf>> {
    let mut pending = vec![root.to_path_buf()];
    let mut files = vec![];
    while let Some(next) = pending.pop() {
        for entry in fs::read_dir(next)? {
            let entry = entry?;
            let kind = entry.file_type()?;
            if kind.is_file() {
                files.push(entry.path())
            } else if kind.is_dir() {
                pending.push(entry.path())
            } else {
                return Err(io::Error::other(format!(
                    "Unexpected asset type: {}",
                    entry.path().display()
                )));
            }
        }
    }
    Ok(files)
}
fn clean(root: &Path) -> io::Result<()> {
    fs::create_dir_all(root.join("assets"))?;
    let chunks = root.join("chunks");
    if chunks.exists() {
        fs::remove_dir_all(chunks)?
    }
    for (folder, pattern) in [
        (root.to_path_buf(), &*ENTRY),
        (root.join("assets"), &*BRAND),
    ] {
        for file in children(&folder)? {
            if file
                .file_name()
                .is_some_and(|n| pattern.is_match(&n.to_string_lossy()))
            {
                fs::remove_file(file)?;
            }
        }
    }
    Ok(())
}
fn hashed_copy(root: &Path, original: &str, digits: usize) -> io::Result<String> {
    let bytes = fs::read(root.join(original))?;
    let (base, extension) = original.rsplit_once('.').expect("asset extension");
    let hash = format!("{:x}", Sha256::digest(&bytes));
    let versioned = format!("{base}.{}.{extension}", &hash[..digits]);
    fs::write(root.join(&versioned), bytes)?;
    Ok(versioned)
}
type Brands = Vec<(String, String)>;
fn brand_names(root: &Path) -> io::Result<Brands> {
    ["assets/mark.svg", "assets/favicon.svg"]
        .into_iter()
        .map(|name| Ok((name.into(), hashed_copy(root, name, 12)?)))
        .collect()
}
fn brand_refs(text: String, brands: &Brands) -> String {
    brands
        .iter()
        .fold(text, |text, (from, to)| text.replace(from, to))
}
fn brand(root: &Path) -> io::Result<()> {
    let brands = brand_names(root)?;
    for file in tree(root)? {
        if file.extension().is_some_and(|e| e == "js") {
            fs::write(&file, brand_refs(fs::read_to_string(&file)?, &brands))?;
        }
    }
    Ok(())
}
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct StageManifest {
    public_client_files: Vec<String>,
    report_pages: Vec<String>,
    fonts: Vec<String>,
    stylesheets: HashMap<String, Vec<String>>,
}

fn stage(output: &Path, repo: &Path, reports: &Path) -> io::Result<()> {
    let app = repo.join("apps/web");
    let client = app.join("client");
    let sources = repo.join("docs/assets");
    let assets = output.join("assets");
    let modules = repo.join("node_modules");
    let manifest: StageManifest =
        serde_json::from_reader(fs::File::open(app.join("workbench-assets.json"))?)?;
    for name in manifest.public_client_files {
        fs::copy(client.join(&name), output.join(name))?;
    }
    fs::create_dir_all(reports)?;
    for name in manifest.report_pages {
        fs::copy(client.join(&name), reports.join(name))?;
    }
    for (dest, sources) in manifest.stylesheets {
        let parts = sources
            .into_iter()
            .map(|name| fs::read_to_string(app.join(name)))
            .collect::<io::Result<Vec<_>>>()?;
        fs::write(output.join(dest), parts.join("\n"))?;
    }
    fs::create_dir_all(assets.join("fonts"))?;
    for name in manifest.fonts {
        fs::copy(
            sources.join("fonts").join(&name),
            assets.join("fonts").join(name),
        )?;
    }
    for name in ["mark.svg", "favicon.svg"] {
        fs::copy(sources.join(name), assets.join(name))?;
    }
    brand(output)?;
    let katex = modules.join("katex/dist");
    let from = katex.join("fonts");
    for font in tree(&from)? {
        let dest = assets
            .join("katex/fonts")
            .join(font.strip_prefix(&from).unwrap());
        fs::create_dir_all(dest.parent().unwrap())?;
        fs::copy(font, dest)?;
    }
    fs::copy(
        katex.join("katex.min.css"),
        assets.join("katex/katex.min.css"),
    )?;
    let licenses = assets.join("licenses");
    fs::create_dir_all(&licenses)?;
    for name in ["diff", "marked", "katex"] {
        fs::copy(
            modules.join(name).join("LICENSE"),
            licenses.join(format!("{name}-LICENSE.txt")),
        )?;
    }
    fs::copy(
        sources.join("licenses/gsap-NOTICE.txt"),
        licenses.join("gsap-NOTICE.txt"),
    )?;
    fs::copy(repo.join("LICENSE"), output.join("LICENSE.txt"))?;
    Ok(())
}

fn version_page(
    root: &Path,
    file: &Path,
    versions: &mut HashMap<String, String>,
    brands: &Brands,
) -> io::Result<()> {
    let source = fs::read_to_string(file)?;
    let mut html = String::new();
    let mut end = 0;
    for cap in HTML_ENTRY.captures_iter(&source) {
        let name = cap.get(2).unwrap();
        html.push_str(&source[end..name.start()]);
        let asset = match versions.get(name.as_str()) {
            Some(versioned) => versioned,
            None => {
                let versioned = hashed_copy(root, name.as_str(), 16)?;
                versions.entry(name.as_str().into()).or_insert(versioned)
            }
        };
        html.push_str(asset);
        end = name.end();
    }
    html.push_str(&source[end..]);
    if !matches!(
        file.file_name().and_then(|f| f.to_str()),
        Some("explain.html" | "formalization.html")
    ) {
        html = brand_refs(html, brands);
    }
    fs::write(file, html)
}

fn git(root: &Path, args: &[&str]) -> Option<String> {
    let output = Command::new("git")
        .current_dir(root)
        .args(args)
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().into())
}
fn valid_commit(v: &str) -> bool {
    v.len() == 40 && v.bytes().all(|b| matches!(b,b'0'..=b'9'|b'a'..=b'f'))
}

fn hash_tree(root: &Path) -> io::Result<String> {
    let mut files = tree(root)?;
    // JS sorts strings by UTF-16 code units.
    files.sort_unstable_by(|a, b| {
        a.to_string_lossy()
            .encode_utf16()
            .cmp(b.to_string_lossy().encode_utf16())
    });
    let mut digest = Sha256::new();
    for file in files {
        let name = file.strip_prefix(root).unwrap().to_string_lossy();
        if name == "build-info.json" || name.ends_with(".br") {
            continue;
        }
        digest.update(name.as_bytes());
        digest.update([0]);
        io::copy(&mut fs::File::open(&file)?, &mut digest)?;
        digest.update([0]);
    }
    Ok(format!("{:x}", digest.finalize()))
}
fn compress(file: &Path) -> io::Result<()> {
    let mut sidecar = file.as_os_str().to_owned();
    sidecar.push(".br");
    let compressible = matches!(
        file.extension().and_then(|s| s.to_str()),
        Some("html" | "js" | "css" | "svg" | "txt")
    );
    if compressible && fs::metadata(file)?.len() > 1024 {
        let mut br = brotli::CompressorReader::new(fs::File::open(file)?, 65536, 11, 22);
        let mut bytes = Vec::new();
        br.read_to_end(&mut bytes)?;
        fs::write(sidecar, bytes)
    } else {
        match fs::remove_file(sidecar) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            other => other,
        }
    }
}
fn finish(output: &Path, repo: &Path) -> io::Result<()> {
    let brands = brand_names(output)?;
    let pages: Vec<_> = children(output)?
        .into_iter()
        .filter(|p| p.extension().is_some_and(|s| s == "html"))
        .collect();
    let mut versions = HashMap::new();
    for page in &pages {
        version_page(output, page, &mut versions, &brands)?;
    }
    let digest = hash_tree(output)?;
    let frontend = env::var("THEOREMOS_SOURCE_COMMIT")
        .ok()
        .filter(|s| valid_commit(s));
    let harness = env::var("THEOREMOS_HARNESS_COMMIT")
        .ok()
        .filter(|s| valid_commit(s));
    let commit = harness.clone().or_else(|| {
        git(repo, &["rev-parse", "HEAD"])
            .filter(|s| valid_commit(s))
            .or_else(|| frontend.clone())
    });
    let modified = if harness.is_some() {
        env::var("THEOREMOS_FRONTEND_MODIFIED").as_deref() == Ok("1")
    } else {
        git(
            repo,
            &[
                "status",
                "--porcelain",
                "--untracked-files=normal",
                "--",
                "apps/web",
                "scripts/build-web.ts",
                "rust/web",
            ],
        )
        .is_some_and(|s| !s.is_empty())
    };
    let mut info = json!({"schema":"theorem-os.web-build.v1","builtAt":Utc::now().to_rfc3339_opts(SecondsFormat::Millis,true),"digest":digest});
    if let Some(commit) = commit {
        info["commit"] = commit.into();
    }
    if let Some(frontend) = frontend.filter(|_| harness.is_some()) {
        info["frontendCommit"] = frontend.into();
    }
    if modified {
        info["modified"] = true.into();
    }
    fs::write(output.join("build-info.json"), info.to_string())?;
    for page in pages {
        let html = fs::read_to_string(&page)?;
        fs::write(
            &page,
            html.replacen(
                "</head>",
                &format!("<meta name=\"theoremos-build\" content=\"{digest}\"></head>"),
                1,
            ),
        )?;
    }
    let files: Vec<_> = tree(output)?
        .into_iter()
        .filter(|p| p.extension().is_none_or(|s| s != "br"))
        .collect();
    let jobs = std::thread::available_parallelism()?
        .get()
        .min(4)
        .min(files.len())
        .max(1);
    std::thread::scope(|scope| {
        let workers: Vec<_> = (0..jobs)
            .map(|offset| {
                let files = &files;
                scope.spawn(move || {
                    files
                        .iter()
                        .skip(offset)
                        .step_by(jobs)
                        .try_for_each(|p| compress(p))
                })
            })
            .collect();
        for worker in workers {
            worker
                .join()
                .map_err(|_| io::Error::other("compression worker failed"))??;
        }
        Ok(())
    })
}
fn run() -> io::Result<()> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    match args.as_slice() {
        [mode, output] if mode == "clean" => clean(Path::new(output)),
        [mode, output, repo, reports] if mode == "stage" => {
            stage(Path::new(output), Path::new(repo), Path::new(reports))
        }
        [mode, output, repo] if mode == "finish" => finish(Path::new(output), Path::new(repo)),
        _ => Err(io::Error::other(
            "Usage: theoremos-web-assets clean OUTPUT | stage OUTPUT REPO REPORTS | finish OUTPUT REPO",
        )),
    }
}
fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("web assets: {e}");
            ExitCode::FAILURE
        }
    }
}
