//! Render the English versions of the public guide and legal pages at build time.
use regex::{Captures, Regex};
use std::{collections::HashMap, fs, io, path::Path};

const PAGES: [&str; 3] = ["guide", "terms", "privacy"];
const SITE: &str = r#"href="https://theoremos.top/"#;
const SWITCH_ZH: &str =
    r#"href="?lang=en" lang="en" title="将界面切换为英文" translate="no">English"#;
const SWITCH_EN: &str =
    r#"href="?lang=zh" lang="zh-CN" title="Switch the interface to Chinese" translate="no">中文"#;

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

pub fn build(repo: &Path, output: &Path) -> io::Result<()> {
    let mut translations = HashMap::<String, String>::new();
    for dictionary in ["content.json", "login.json", "reference-pages.json"] {
        translations.extend(serde_json::from_reader::<_, HashMap<String, String>>(
            fs::File::open(repo.join("apps/web/i18n").join(dictionary))?,
        )?);
    }
    let tokens = Regex::new(r"(?s)<!--.*?-->|<[^>]*>|[^<]+").unwrap();
    let attrs = Regex::new(
        r#"((?:\s)(?:aria-label|title|placeholder|alt|content|aria-description|data-label)=")([^"]*)""#,
    )
    .unwrap();
    for name in PAGES {
        let file = output.join(format!("{name}.html"));
        let source = fs::read_to_string(&file)?
            .replace(r#"<html lang="zh-CN""#, r#"<html lang="en-US""#)
            .replace(SITE, r#"href="https://theoremos.top/en/"#)
            .replace(SWITCH_ZH, SWITCH_EN)
            .replace(r#"href="privacy.html""#, r#"href="privacy.html?lang=en""#);
        let mut html = String::with_capacity(source.len());
        let mut cursor = 0;
        for token in tokens.find_iter(&source) {
            html.push_str(&source[cursor..token.start()]);
            let value = token.as_str();
            if value.starts_with("<!--") || value == "中文" {
                html.push_str(value);
            } else if value.starts_with('<') {
                html.push_str(&attrs.replace_all(value, |cap: &Captures<'_>| {
                    let label = &cap[2];
                    let translated = translations
                        .get(label)
                        .map_or_else(|| label.to_owned(), |text| escape(text));
                    format!("{}{}\"", &cap[1], translated)
                }));
            } else {
                let key = value.split_whitespace().collect::<Vec<_>>().join(" ");
                if let Some(text) = translations.get(&key) {
                    let first = value.len() - value.trim_start().len();
                    html.push_str(&value[..first]);
                    html.push_str(&escape(text));
                    html.push_str(&value[value.trim_end().len()..]);
                } else {
                    html.push_str(value);
                }
            }
            cursor = token.end();
        }
        html.push_str(&source[cursor..]);
        fs::write(output.join(format!("{name}.en.html")), html)?;
    }
    Ok(())
}
