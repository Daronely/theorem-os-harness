//! Generate the public website and archive from the checked source records.
#[path = "public_site/export.rs"]
pub(super) mod export;

use super::{classics, tree};
use base64::{Engine, engine::general_purpose::STANDARD};
use regex::Regex;
use serde::Deserialize;
use serde_json::Value;
use std::{collections::BTreeMap, fs, io, path::Path, process::Command};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Config {
    pages_origin: String,
    custom_domain: String,
    analytics_website_id: String,
}

fn text<'a>(record: &'a Value, key: &str) -> &'a str {
    record[key].as_str().unwrap_or_default()
}

fn accepted_rows(records: &[&Value], english: bool) -> String {
    let mut rows = String::new();
    for record in records {
        let localized = |key| {
            let en = &record["en"];
            classics::escape(if english {
                en[key].as_str().unwrap_or_else(|| text(record, key))
            } else {
                text(record, key)
            })
        };
        let id = text(record, "id");
        let title = localized("title");
        let subtitle = localized("subtitle");
        let area = localized("area");
        let credit = classics::escape(text(record, "model"));
        let result = classics::escape(text(&record["official"], "resultUrl"));
        let (pass, source, label) = if english {
            (
                "Official pass",
                "Lean source",
                format!("Official result for {title}"),
            )
        } else {
            ("官方通过", "Lean 源码", format!("{title} 官方验收记录"))
        };
        rows.push_str(&format!(r#"
    <tr class="proof-row" data-accepted-proof="{id}">
      <th scope="row"><h3><a href="archive.html#proof={id}">{title}</a></h3><p class="proof-subtitle">{subtitle}<span class="proof-area"> · {area}</span></p><p class="proof-credit">{credit}</p></th>
      <td><div class="proof-links"><a data-proof-source href="archive.html#proof={id}&tab=source">{source}<i data-lucide="arrow-right"></i></a><a class="official-link proof-pass" href="{result}" target="_blank" rel="noreferrer" aria-label="{label}"><i data-lucide="check"></i>{pass}<i data-lucide="arrow-up-right"></i></a></div></td>
    </tr>"#));
    }
    rows
}

fn featured(records: &[&Value], english: bool) -> io::Result<String> {
    let proof = records
        .iter()
        .find(|record| record["id"] == "dimitrov")
        .and_then(|record| {
            let source = record["sources"]
                .as_array()?
                .iter()
                .find(|file| file["name"] == "Submission.lean")?;
            let (_, code) = text(source, "code").split_once(":= by\n")?;
            let code = code.trim_end();
            let code = code.strip_suffix("\nend Submission").unwrap_or(code);
            Some((
                classics::escape(&format!("by\n{code}")),
                classics::escape(record["official"]["resultUrl"].as_str()?),
                classics::escape(text(record, "model")),
            ))
        })
        .ok_or_else(|| {
            io::Error::other(
                "The featured proof needs the archived Dimitrov source and its official result.",
            )
        })?;
    let template = if english {
        include_str!("featured-en.html")
    } else {
        include_str!("featured-zh.html")
    };
    Ok(template
        .trim_end()
        .replace("{{proof}}", &proof.0)
        .replace("{{result}}", &proof.1)
        .replace("{{credit}}", &proof.2))
}

#[derive(Deserialize)]
struct PublicIcons {
    icons: BTreeMap<String, String>,
}

fn render_icons(page: &str, marker: &Regex, icons: &PublicIcons) -> io::Result<String> {
    let mut rendered = String::with_capacity(page.len());
    let mut pos = 0;
    for icon in marker.captures_iter(page) {
        let placeholder = icon.get(0).expect("The whole icon match");
        let name = &icon[1];
        let paths = icons.icons.get(name).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("Unknown public site icon {name}"),
            )
        })?;
        rendered.push_str(&page[pos..placeholder.start()]);
        rendered.push_str(&format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" data-lucide="{name}" class="lucide lucide-{name}" aria-hidden="true">{paths}</svg>"#
        ));
        pos = placeholder.end();
    }
    rendered.push_str(&page[pos..]);
    Ok(rendered)
}

fn pages(repo: &Path, output: &Path, records: &[Value]) -> io::Result<()> {
    let icons =
        serde_json::from_str::<PublicIcons>(include_str!("../../../../assets/lucide.json"))?;
    let icon_marker = Regex::new(r#"<i data-lucide="([a-z0-9-]+)"></i>"#).unwrap();
    let accepted: Vec<_> = records
        .iter()
        .filter(|record| record["status"] == "official_accepted")
        .collect();
    let local = records
        .iter()
        .filter(|record| record["status"] == "locally_verified")
        .count();
    let versions = classics::asset_versions(output)?;
    let (replay_zh, replay_en) = classics::replay(repo)?;
    for (directory, english, replay) in [("", false, &replay_zh), ("en", true, &replay_en)] {
        let from = repo.join("docs").join(directory);
        let to = output.join(directory);
        fs::create_dir_all(&to)?;
        let homepage = fs::read_to_string(from.join("index.html"))?
            .replacen("<!-- featured-proof -->", &featured(&accepted, english)?, 1)
            .replacen("<!-- accepted-count -->", &accepted.len().to_string(), 1)
            .replacen("<!-- local-count -->", &local.to_string(), 1)
            .replacen(
                "<!-- accepted-proofs -->",
                &accepted_rows(&accepted, english),
                1,
            );
        fs::write(
            to.join("index.html"),
            classics::version_page(&render_icons(&homepage, &icon_marker, &icons)?, &versions),
        )?;
        let archive = fs::read_to_string(from.join("archive.html"))?;
        let archive = classics::archive_counts(&archive, records.len(), accepted.len(), local)
            .replacen("<!-- research-replay -->", replay.trim_end(), 1);
        fs::write(
            to.join("archive.html"),
            classics::version_page(&archive, &versions),
        )?;
        for file in ["feedback.html", "privacy.html"] {
            let page = fs::read_to_string(from.join(file))?;
            fs::write(
                to.join(file),
                classics::version_page(&render_icons(&page, &icon_marker, &icons)?, &versions),
            )?;
        }
    }
    Ok(())
}

fn branding(output: &Path, config: Config) -> io::Result<()> {
    let origin = if config.custom_domain.is_empty() {
        config.pages_origin.clone()
    } else {
        format!("https://{}", config.custom_domain)
    };
    let analytics = if config.analytics_website_id.is_empty() {
        None
    } else {
        let url = url::Url::parse(&origin).map_err(io::Error::other)?;
        let host = url
            .host_str()
            .ok_or_else(|| io::Error::other("Site URL needs a host"))?;
        let id = classics::escape(&config.analytics_website_id);
        Some(format!(
            r#"  <script defer src="https://cloud.umami.is/script.js" data-website-id="{id}" data-domains="{host}"></script>
</head>"#
        ))
    };
    let block = Regex::new(r"(?s)<!-- analytics -->.*?<!-- /analytics -->").unwrap();
    for file in tree(output)?
        .into_iter()
        .filter(|p| p.extension().is_some_and(|ext| ext == "html"))
    {
        let page = fs::read_to_string(&file)?.replace(&config.pages_origin, &origin);
        let page = if let Some(snippet) = &analytics {
            page.replacen("</head>", snippet, 1)
                .replace("<!-- analytics -->", "")
                .replace("<!-- /analytics -->", "")
        } else {
            block.replace_all(&page, "").into_owned()
        };
        fs::write(file, page)?;
    }
    if !config.custom_domain.is_empty() {
        fs::write(output.join("CNAME"), format!("{}\n", config.custom_domain))?;
    }
    Ok(())
}

fn landing_style(repo: &Path, output: &Path) -> io::Result<()> {
    let source = fs::read_to_string(repo.join("docs/landing.css"))?;
    // Embed the Latin fonts for file:// previews. CJK subsets stay in separate files.
    let fonts = Regex::new(r#"url\("assets/fonts/([^"/]+\.woff2)"\)"#).unwrap();
    let mut css = String::with_capacity(source.len());
    let mut pos = 0;
    for capture in fonts.captures_iter(&source) {
        let whole = capture.get(0).unwrap();
        css.push_str(&source[pos..whole.start()]);
        let file = &capture[1];
        if file.starts_with("NotoSerifSC-") || file.starts_with("NotoSansSC-") {
            css.push_str(whole.as_str());
        } else {
            let bytes = fs::read(repo.join("docs/assets/fonts").join(file))?;
            css.push_str(&format!(
                r#"url("data:font/woff2;base64,{}")"#,
                STANDARD.encode(bytes)
            ));
        }
        pos = whole.end();
    }
    css.push_str(&source[pos..]);
    fs::write(output.join("landing.css"), css)
}

pub(super) fn build(repo: &Path) -> io::Result<()> {
    let repo = repo.canonicalize()?;
    let revision = Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(&repo)
        .output()?;
    if !revision.status.success() {
        return Err(io::Error::other(
            String::from_utf8_lossy(&revision.stderr).into_owned(),
        ));
    }
    let revision = String::from_utf8_lossy(&revision.stdout);
    let revision = revision.trim();
    let out = repo.join("out");
    fs::create_dir_all(&out)?;
    let stage = tempfile::tempdir_in(&out)?;
    let output = &stage.path().join("site");
    let records = classics::public_archive(&repo, output, revision)?;
    let bindings = tempfile::tempdir()?;
    let assets = super::browser_assets(&repo, bindings.path(), true)?;
    super::bundle_page_runtime(&repo, &assets, &output.join("public-browser.js"))?;
    pages(&repo, output, &records)?;
    for file in ["site.css", "replay.css", "feedback.css", "legal.css"] {
        fs::copy(repo.join("docs").join(file), output.join(file))?;
    }
    landing_style(&repo, output)?;
    classics::copy_tree(&repo.join("docs/assets"), &output.join("assets"))?;
    fs::write(output.join(".nojekyll"), "")?;
    let config = serde_json::from_slice(&fs::read(repo.join("docs/site-config.json"))?)?;
    branding(output, config)?;

    let site = out.join("site");
    if site.try_exists()? {
        fs::remove_dir_all(&site)?;
    }
    fs::rename(output, site)?;
    println!(
        "Built {} archive records in out/site ({})",
        records.len(),
        &revision[..7]
    );
    Ok(())
}
