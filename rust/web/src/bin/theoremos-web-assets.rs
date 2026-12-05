//! Publish the compiled workbench assets under their content hashes.
#[path = "theoremos-web-assets/classics.rs"]
mod classics;
#[path = "theoremos-web-assets/dependencies.rs"]
mod dependencies;
#[path = "theoremos-web-assets/public_site.rs"]
mod public_site;
#[path = "theoremos-web-assets/reference_pages.rs"]
mod reference_pages;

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
    for directory in ["chunks", "browser"] {
        let generated = root.join(directory);
        if generated.exists() {
            fs::remove_dir_all(generated)?;
        }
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
    for name in ["diff", "marked", "katex", "lucide"] {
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
    let commit = git(repo, &["rev-parse", "HEAD"])
        .filter(|s| valid_commit(s))
        .or_else(|| {
            env::var("THEOREMOS_SOURCE_COMMIT")
                .ok()
                .filter(|s| valid_commit(s))
        });
    let modified = git(
        repo,
        &[
            "status",
            "--porcelain",
            "--untracked-files=normal",
            "--",
            "apps/web",
            "docs/web",
            "docs/assets",
            "research/openai-math",
            "package.json",
            "bun.lock",
            "rust/web",
            "rust/browser",
            "rust/shared",
            "Cargo.lock",
        ],
    )
    .is_some_and(|s| !s.is_empty());
    let mut info = json!({"schema":"theorem-os.web-build.v1","builtAt":Utc::now().to_rfc3339_opts(SecondsFormat::Millis,true),"digest":digest});
    if let Some(commit) = commit {
        info["commit"] = commit.into();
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
fn check_status(status: std::process::ExitStatus, operation: &str) -> io::Result<()> {
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!("{operation} failed: {status}")))
    }
}

fn esbuild(repo: &Path) -> Command {
    let mut command = Command::new(repo.join("node_modules/.bin/esbuild"));
    command.current_dir(repo).args([
        "--bundle",
        "--minify",
        "--target=es2023",
        "--platform=browser",
        "--legal-comments=eof",
        "--log-level=warning",
        "--jsx=automatic",
        "--jsx-import-source=preact",
    ]);
    command
}

fn bundle(
    repo: &Path,
    directory: &str,
    entries: &[&str],
    english: Option<&Path>,
) -> io::Result<()> {
    let mut command = esbuild(repo);
    command.arg(format!("--outdir={directory}"));
    if let Some(english) = english {
        command.args([
            "--splitting",
            "--format=esm",
            "--chunk-names=chunks/[name]-[hash]",
        ]);
        command.arg(format!("--alias:#workbench-english={}", english.display()));
    } else {
        command.arg("--format=iife");
    }
    for entry in entries {
        command.arg(format!("apps/web/client/{entry}"));
    }
    check_status(command.status()?, &format!("Bundle {}", entries.join(", ")))
}

fn browser_assets(repo: &Path, temporary: &Path, public_site: bool) -> io::Result<PathBuf> {
    let (variable, flavor) = if public_site {
        ("THEOREMOS_PUBLIC_BROWSER_ASSETS", Some("public-site"))
    } else {
        ("THEOREMOS_BROWSER_ASSETS", None)
    };
    compile_browser_assets(repo, temporary, variable, flavor, "workbench")
}

fn compile_browser_assets(
    repo: &Path,
    temporary: &Path,
    variable: &str,
    flavor: Option<&str>,
    name: &str,
) -> io::Result<PathBuf> {
    match env::var_os(variable) {
        Some(dir) => Ok(PathBuf::from(dir)),
        None => {
            let cargo = env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
            let mut target = repo.join("target");
            let mut command = Command::new(cargo);
            if let Some(feature) = flavor {
                target = target.join(feature);
            }
            command
                .current_dir(repo)
                .args([
                    "build",
                    "--locked",
                    "--release",
                    "-p",
                    "theoremos-browser",
                    "--target",
                    "wasm32-unknown-unknown",
                    "--target-dir",
                ])
                .arg(&target);
            if let Some(feature) = flavor {
                command.args(["--no-default-features", "--features", feature]);
            }
            check_status(command.status()?, "Build Rust browser assets")?;
            check_status(
                Command::new("wasm-bindgen")
                    .args([
                        "--target",
                        "web",
                        "--no-typescript",
                        "--out-name",
                        name,
                        "--out-dir",
                    ])
                    .arg(temporary)
                    .arg(target.join("wasm32-unknown-unknown/release/theoremos_browser.wasm"))
                    .status()
                    .map_err(|error| {
                        io::Error::other(format!("Run wasm-bindgen 0.2.130: {error}"))
                    })?,
                "Generate browser bindings",
            )?;
            Ok(temporary.to_owned())
        }
    }
}

fn browser(repo: &Path, output: &Path, temporary: &Path) -> io::Result<()> {
    let assets = browser_assets(repo, temporary, false)?;
    let directory = output.join("browser");
    fs::create_dir_all(&directory)?;
    for file in ["workbench.js", "workbench_bg.wasm"] {
        fs::copy(assets.join(file), directory.join(file))?;
    }
    Ok(())
}

fn bundle_page_runtime(repo: &Path, assets: &Path, output: &Path) -> io::Result<()> {
    let wasm = assets.join("workbench_bg.wasm");
    let glue = assets.join("workbench.js");
    let archive = concat!(
        "mount_archive_page, ",
        "verify_source_location, ",
        "focused_problem_href, read_proof_reading_position, theorem_directory_return, archive_reading_return, ",
        "render_global_trajectory, retained_task_sources, ",
        "source_mathematics, archive_roadmap_mode, ",
        "build_archive_roadmap, render_archive_roadmap, render_proof_solution, render_proof_route, ",
        "layout_task_graph, ",
        "render_archive_process, ",
        "build_archive_solution_routes, build_solution_route, ",
        "SolutionRouteView, solution_route_layout, solution_route_visible_selection, ",
        "compare_source_files, source_change_locations, build_workbench_research_roadmap, ",
        "rich_prose_segments, rich_prose_linked, rich_prose_environment",
    );
    // A classic script with embedded bytes also works when these pages are opened from disk.
    bundle_embedded_browser(
        repo,
        output,
        format!(
            "import {{ initSync, {archive} }} from {};\n\
             import bytes from {};\n\
             initSync({{ module: bytes }});\n\
             globalThis.theoremosPage = {{ {archive} }};",
            json!(glue),
            json!(wasm)
        ),
    )
}

fn bundle_proof_figures(repo: &Path, output: &Path, temporary: &Path) -> io::Result<()> {
    let assets = compile_browser_assets(
        repo,
        temporary,
        "THEOREMOS_FIGURE_BROWSER_ASSETS",
        Some("proof-figures"),
        "proof-figures",
    )?;
    bundle_embedded_browser(
        repo,
        output,
        format!(
            "import {{ initSync, bind_proof_figures }} from {};\n\
             import bytes from {};\n\
             initSync({{ module: bytes }});\n\
             globalThis.theoremosBindProofFigures = bind_proof_figures;",
            json!(assets.join("proof-figures.js")),
            json!(assets.join("proof-figures_bg.wasm")),
        ),
    )
}

fn bundle_embedded_browser(repo: &Path, output: &Path, source: String) -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let entry = temp.path().join("browser-entry.js");
    fs::write(&entry, source)?;
    let status = Command::new(repo.join("node_modules/.bin/esbuild"))
        .current_dir(repo)
        .arg(entry)
        .args([
            "--bundle",
            "--minify",
            "--format=iife",
            "--platform=browser",
            "--target=es2022",
            "--loader:.wasm=binary",
            // Only initSync is called. The unused async entry has an import.meta URL.
            "--log-override:empty-import-meta=silent",
        ])
        .arg(format!("--outfile={}", output.display()))
        .status()?;
    check_status(
        status,
        &format!("Bundle Rust browser asset {}", output.display()),
    )
}

fn explanation_entry(loader: &str) -> String {
    format!(
        r#"void (async () => {{
    try {{
        {loader}
        await start_proof_explanation();
    }} catch {{
        const linked = new URLSearchParams(location.search).get("lang");
        let saved;
        try {{ saved = localStorage.getItem("theorem-os.web-locale.v1"); }} catch {{}}
        const lang = [linked, saved].find(value => value === "zh" || value === "en")
            ?? ((navigator.languages?.[0] ?? navigator.language ?? "").toLowerCase().startsWith("zh") ? "zh" : "en");
        const heading = document.getElementById("explain-missing-heading");
        heading.textContent = lang === "en" ? "Cannot open the proof explanation" : "无法打开证明讲解";
        const message = document.getElementById("explain-missing-text");
        message.textContent = lang === "en" ? "Request failed. Please try again." : "请求失败，请稍后重试。";
        document.getElementById("explain-page-heading").hidden = true;
        document.getElementById("explain-loading").hidden = true;
        document.getElementById("explain-missing").hidden = false;
    }}
}})();
"#
    )
}

fn bundle_reports(repo: &Path, output: &Path, temporary: &Path) -> io::Result<()> {
    let assets = compile_browser_assets(
        repo,
        temporary,
        "THEOREMOS_REPORT_BROWSER_ASSETS",
        Some("formalization-report"),
        "formalization-report",
    )?;
    let glue = json!(assets.join("formalization-report.js"));
    let wasm = json!(assets.join("formalization-report_bg.wasm"));
    fs::create_dir_all(output)?;
    match fs::remove_file(output.join("explanation-runtime.js")) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    bundle_embedded_browser(
        repo,
        &output.join("formalization.js"),
        format!(
            "import {{ initSync, mount_formalization_report }} from {glue};\n\
             import bytes from {wasm};\n\
             initSync({{ module: bytes }});\n\
             mount_formalization_report();",
        ),
    )?;
    bundle_embedded_browser(
        repo,
        &output.join("explain.js"),
        format!(
            "import {{ initSync, start_proof_explanation }} from {glue};\n\
             import bytes from {wasm};\n\
             {}",
            explanation_entry("initSync({ module: bytes });"),
        ),
    )
}

fn hosted_page_entries(output: &Path) -> io::Result<()> {
    for (asset, mount, root, zh, en) in [
        (
            "community.js",
            "mount_community",
            "community-root",
            "暂时无法连接服务，请稍后重试。",
            "Could not connect. Please try again.",
        ),
        (
            "paper.js",
            "mount_paper",
            "paper",
            "无法读取论文初稿。",
            "Could not load the paper draft.",
        ),
        (
            "practice.js",
            "mount_practice_page",
            "practice-root",
            "暂时无法打开研究演练。",
            "Could not open the research exercise.",
        ),
        (
            "invite.js",
            "mount_research_invite",
            "main",
            "暂时无法打开研究邀请。",
            "Could not open the invitation.",
        ),
        (
            "workspace.js",
            "mount_research_workspace",
            "main",
            "暂时无法打开个人研究空间。",
            "Could not open your research workspace.",
        ),
        (
            "people.js",
            "mount_research_people",
            "main",
            "暂时无法打开数学家目录。",
            "Could not open the mathematician directory.",
        ),
        (
            "share.js",
            "mount_share",
            "share-missing-text",
            "暂时无法连接服务，请稍后重试。",
            "Could not connect. Please try again.",
        ),
    ] {
        fs::write(
            output.join(asset),
            format!(
                r#"try {{
    const {{ default: init, {mount} }} = await import("./browser/workbench.js");
    await init();
    const page = {mount}();
    function dispose(event) {{
        if (event.persisted) return;
        removeEventListener("pagehide", dispose);
        page.free();
    }}
    addEventListener("pagehide", dispose);
}} catch {{
    const root = document.getElementById({root});
    if (root) {{
        // The Rust locale reader is unavailable if WebAssembly could not start.
        function supported(value) {{ return value === "zh" || value === "en" ? value : undefined; }}
        let saved;
        try {{ saved = supported(localStorage.getItem("theorem-os.web-locale.v1")); }} catch {{}}
        const linked = supported(new URLSearchParams(location.search).get("lang"));
        const lang = linked ?? saved ?? ((navigator.languages?.[0] ?? navigator.language ?? "").toLowerCase().startsWith("zh") ? "zh" : "en");
        root.setAttribute("role", "alert");
        root.setAttribute("aria-busy", "false");
        root.textContent = lang === "en" ? {en} : {zh};
        root.closest("[data-wasm-error]")?.removeAttribute("hidden");
        document.querySelector("[data-wasm-loading]")?.setAttribute("hidden", "");
    }}
}}
"#,
                root = json!(root),
                en = json!(en),
                zh = json!(zh)
            ),
        )?;
    }
    Ok(())
}

fn build(repo: &Path) -> io::Result<()> {
    let repo = repo.canonicalize()?;
    let output = repo.join("out/web");
    let reports = repo.join("out/web-report");
    let temporary = tempfile::tempdir()?;
    let english = temporary.path().join("workbench-english.ts");
    fs::write(
        &english,
        format!(
            "import {{ locale }} from {};\nimport content from {};\nexport const en = locale === 'en' ? (await import({})).en : content;\n",
            json!(repo.join("apps/web/i18nLocale.ts")),
            json!(repo.join("apps/web/i18n/content.json")),
            json!(repo.join("apps/web/i18n/en.ts")),
        ),
    )?;

    clean(&output)?;
    browser(&repo, &output, temporary.path())?;
    fs::write(
        output.join("login.js"),
        r#"import init, { mount_login } from "./browser/workbench.js";
try {
    await init();
    const page = mount_login();
    addEventListener("pagehide", event => {
        if (!event.persisted) page.free();
    });
} catch {
    const error = document.getElementById("login-error");
    error.textContent = error.dataset.loadError;
    error.hidden = false;
}
"#,
    )?;
    fs::write(
        output.join("reference-page.js"),
        r#"import init, { mount_reference_page } from "./browser/workbench.js";
try {
    await init();
    const page = mount_reference_page();
    if (page) addEventListener("pagehide", event => {
        if (!event.persisted) page.free();
    });
} catch {
    document.getElementById("status-load-error")?.removeAttribute("hidden");
}
"#,
    )?;
    fs::write(
        output.join("formalize.js"),
        r##"const boot = new AbortController();
let edited = false;
for (const [selector, event] of [
    ["#formalize-original", "input"],
    ["#formalize-environment", "change"],
    ["#formalize-effort", "change"],
]) {
    document.querySelector(selector)?.addEventListener(event, () => { edited = true; }, { signal: boot.signal });
}
try {
    const { default: init, mount_formalization } = await import("./browser/workbench.js");
    await init();
    const page = mount_formalization(edited);
    addEventListener("pagehide", event => {
        if (!event.persisted) page.free();
    });
} catch (cause) {
    const note = document.getElementById("formalize-error");
    if (note) {
        const linked = new URLSearchParams(location.search).get("lang");
        let saved;
        try { saved = localStorage.getItem("theorem-os.web-locale.v1"); } catch {}
        const lang = [linked, saved].find(value => value === "en" || value === "zh")
            ?? ((navigator.languages?.[0] ?? navigator.language ?? "").toLowerCase().startsWith("zh") ? "zh" : "en");
        note.textContent = cause?.message || (lang === "en" ? "The request failed. Please try again." : "请求失败，请稍后重试。");
        note.hidden = false;
    }
} finally {
    boot.abort();
}
"##,
    )?;
    hosted_page_entries(&output)?;
    fs::write(
        output.join("explain.js"),
        explanation_entry(
            r#"const { default: init, start_proof_explanation } = await import("./browser/workbench.js");
        await init();"#,
        ),
    )?;
    // Each page has its own entry so the English dictionary stays an on-demand import.
    for entry in ["app.ts", "research.ts"] {
        bundle(&repo, "out/web", &[entry], Some(&english))?;
    }
    bundle(&repo, "out/web", &["theme.ts", "math.ts"], None)?;
    bundle_reports(&repo, &reports, temporary.path())?;
    stage(&output, &repo, &reports)?;
    reference_pages::build(&repo, &output)?;
    let classics = classics::build(&repo, &output)?;
    finish(&output, &repo)?;
    println!("Built the workbench, {classics} classic solutions and offline reports.");
    Ok(())
}

fn run() -> io::Result<()> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    match args.as_slice() {
        [repo] => build(Path::new(repo)),
        [command, repo, output] if command == "browser" => {
            let temporary = tempfile::tempdir()?;
            browser(
                &Path::new(repo).canonicalize()?,
                Path::new(output),
                temporary.path(),
            )
        }
        [command, repo] if command == "dependencies" => dependencies::install(Path::new(repo)),
        [site, command, repo] if site == "site" && command == "build" => {
            public_site::build(Path::new(repo))
        }
        [site, command, repo, target] if site == "site" && command == "export" => {
            public_site::export::run(Path::new(repo), Path::new(target))
        }
        _ => Err(io::Error::other(
            "Usage: theoremos-web-assets REPO | browser REPO OUTPUT | dependencies REPO | site build REPO | site export REPO TARGET",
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
