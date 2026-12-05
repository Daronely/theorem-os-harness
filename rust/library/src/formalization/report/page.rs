//! Inline the built Web report assets so the exported HTML can open offline.
mod standalone;

use super::{Result, Value};
use crate::{formal_eval::frozen, io, terms::re};
use base64::{Engine, engine::general_purpose::STANDARD};
use std::{
    fs,
    path::{Path, PathBuf},
};

const POLICY: &str = "default-src 'none'; script-src 'unsafe-inline' 'wasm-unsafe-eval'; style-src 'unsafe-inline'; font-src data:; img-src data:; base-uri 'none'; form-action 'none'";
use std::fmt::Write;

fn source_segments(html: &mut String, line: theoremos_lean_source::Line<'_>) {
    for segment in line.segments {
        let text = escaped(segment.text);
        if let Some(kind) = segment.kind {
            write!(
                html,
                r#"<span class="lean-tok-{}">{text}</span>"#,
                kind.label()
            )
            .unwrap();
        } else {
            html.push_str(&text);
        }
    }
}

fn escaped(value: &str) -> String {
    let mut text = String::with_capacity(value.len());
    for c in value.chars() {
        match c {
            '&' => text.push_str("&amp;"),
            '<' => text.push_str("&lt;"),
            '>' => text.push_str("&gt;"),
            '"' => text.push_str("&quot;"),
            '\'' => text.push_str("&#39;"),
            _ => text.push(c),
        }
    }
    text
}

fn source_template(source: &str) -> String {
    let mut html = String::from("<template id=\"report-lean-rows\">");
    let source = source.replace("\r\n", "\n");
    for (index, line) in theoremos_lean_source::lines(&source).enumerate() {
        let number = index + 1;
        // Use the same whitespace as trimStart() in the browser's hosted reader.
        let indent = line
            .raw
            .chars()
            .take_while(|&c| c == '\u{feff}' || (c.is_whitespace() && c != '\u{85}'))
            .take(8)
            .count();
        write!(
            html,
            r#"<div class="lean-row" data-line="{number}" style="--indent:{indent}"><span class="lean-line-number" aria-hidden="true">{number}</span><span class="lean-mark" aria-hidden="true"></span><span class="lean-text">"#,
        )
        .unwrap();
        source_segments(&mut html, line);
        html.push_str("</span></div>");
    }
    html.push_str("</template>");
    html
}

fn bytes(file: &Path) -> Result<Vec<u8>> {
    fs::read(file).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            format!(
                "static_report_build_missing: {} (run bun run build:web)",
                file.display()
            )
        } else {
            e.to_string()
        }
    })
}
fn read(file: &Path) -> Result<String> {
    Ok(String::from_utf8_lossy(&bytes(file)?).into_owned())
}
fn uri(mime: &str, path: &Path) -> Result<String> {
    Ok(format!(
        "data:{mime};base64,{}",
        STANDARD.encode(bytes(path)?)
    ))
}
fn replace_once(template: &mut String, find: &str, replacement: &str) -> Result<()> {
    let index = template
        .find(find)
        .filter(|&i| !template[i + 1..].contains(find))
        .ok_or_else(|| format!("static_report_template_changed: {find}"))?;
    template.replace_range(index..index + find.len(), replacement);
    Ok(())
}
fn script(web: &Path, file: &str) -> Result<String> {
    let js = read(&web.join(file))?;
    if re!(r"(?i)</script|<!--").is_match(&js) {
        return Err("static_report_script_unsafe".into());
    }
    Ok(format!("<script>{js}</script>"))
}
fn external_style(css: &str) -> bool {
    re!(r"(?i)url\(").find_iter(css).any(|m| {
        let url = &css[m.end()..];
        let url = url.strip_prefix(['\'', '"']).unwrap_or(url);
        !url.as_bytes()
            .get(..5)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(b"data:"))
    })
}
fn style(web: &Path) -> Result<String> {
    let mut css = read(&web.join("app.css"))?
        .split('\n')
        .filter(|line| !re!(r"^@font-face\{[^}]*NotoS(?:ans|erif)SC-").is_match(line))
        .collect::<Vec<_>>()
        .join("\n");
    for font in [
        "Geist-latin.woff2",
        "TheoremOSSerif-latin.woff2",
        "JetBrainsMono.woff2",
    ] {
        let path = format!("assets/fonts/{font}");
        replace_once(
            &mut css,
            &format!("url(\"{path}\")"),
            &format!("url(\"{}\")", uri("font/woff2", &web.join(path))?),
        )?;
    }
    if external_style(&css) {
        return Err("static_report_stylesheet_reference".into());
    }
    if re!(r"(?i)</style").is_match(&css) {
        return Err("static_report_stylesheet_unsafe".into());
    }
    let katex = web.join("assets/katex");
    let raw = read(&katex.join("katex.min.css"))?;
    let font_pattern = re!(
        r#"src:url\(fonts/([^()]+\.woff2)\) format\("woff2"\)(?:,url\([^)]*\) format\("[^"]+"\))*"#
    );
    let mut math = String::new();
    let mut start = 0;
    for captures in font_pattern.captures_iter(&raw) {
        let matched = captures.get(0).unwrap();
        math.push_str(&raw[start..matched.start()]);
        let font = uri("font/woff2", &katex.join("fonts").join(&captures[1]))?;
        math.push_str(&format!("src:url(\"{font}\") format(\"woff2\")"));
        start = matched.end();
    }
    math.push_str(&raw[start..]);
    if external_style(&math) || re!(r"(?i)</style").is_match(&math) {
        return Err("static_report_math_stylesheet_reference".into());
    }
    Ok(format!(
        "<style>{css}</style><style data-theoremos-math-style>{math}</style>"
    ))
}
pub fn write(root: &Path, output: &Path, data: &Value, checkout: bool) -> Result<(PathBuf, usize)> {
    write_page(root, output, data, "formalization", checkout)
}
pub fn write_explanation(
    root: &Path,
    output: &Path,
    data: &Value,
    checkout: bool,
) -> Result<(PathBuf, usize)> {
    write_page(root, output, data, "explain", checkout)
}
fn write_page(
    root: &Path,
    output: &Path,
    data: &Value,
    page: &str,
    checkout: bool,
) -> Result<(PathBuf, usize)> {
    let output = io::resolve(output)?;
    if output.starts_with(root) {
        return Err("Keep report files outside the source repository.".into());
    }
    if output.extension().is_none_or(|x| x != "html")
        || output.file_name().is_some_and(|n| n == ".html")
    {
        return Err("static_report_output_not_html".into());
    }
    if output.try_exists().map_err(|e| e.to_string())? {
        return Err("static_report_output_exists".into());
    }
    let template = checkout.then(|| interactive_template(root, page));
    let html = if let Some(template) = template.filter(|template| template.is_file()) {
        web_page(root, &template, data, page)?
    } else if page == "explain" {
        standalone::explanation(data)?
    } else {
        standalone::formalization(data)?
    };
    frozen(&output, &html)?;
    Ok((output, html.len()))
}

fn interactive_template(root: &Path, page: &str) -> PathBuf {
    let template = format!("{page}.html");
    let report = root.join("out/web-report").join(&template);
    if page == "explain" && !report.exists() {
        root.join("out/web").join(template)
    } else {
        report
    }
}

fn web_page(root: &Path, template: &Path, data: &Value, page: &str) -> Result<String> {
    let web = root.join("out/web");
    let pages = root.join("out/web-report");
    let bundles = if page == "explain" { &web } else { &pages };
    let mut html = read(template)?;
    if html.contains('\0') {
        return Err("static_report_template_changed".into());
    }
    replace_once(
        &mut html,
        "<meta charset=\"utf-8\">",
        &format!(
            "<meta charset=\"utf-8\">\n  <meta http-equiv=\"Content-Security-Policy\" content=\"{POLICY}\">"
        ),
    )?;
    let icon = uri("image/svg+xml", &web.join("assets/favicon.svg"))?;
    let mark = uri("image/svg+xml", &web.join("assets/mark.svg"))?;
    replace_once(
        &mut html,
        "<link rel=\"icon\" type=\"image/svg+xml\" href=\"assets/favicon.svg\">",
        &format!("<link rel=\"icon\" type=\"image/svg+xml\" href=\"{icon}\">"),
    )?;
    replace_once(
        &mut html,
        "<img src=\"assets/mark.svg\"",
        &format!("<img src=\"{mark}\""),
    )?;
    replace_once(&mut html, "<script src=\"theme.js\"></script>", "\0theme\0")?;
    replace_once(
        &mut html,
        "<link rel=\"stylesheet\" href=\"app.css\">",
        "\0style\0",
    )?;
    replace_once(
        &mut html,
        &format!("<script src=\"{page}.js\" defer></script>"),
        "\0data\0\n  \0lean\0\n  \0bundle\0",
    )?;
    if re!(r#"\ssrc="|<link[^>]*\shref=""#)
        .find_iter(&html)
        .any(|m| !html[m.end()..].starts_with("data:"))
    {
        return Err("static_report_reference".into());
    }
    let theme = script(&web, "theme.js")?;
    let styles = style(&web)?;
    let mut bundle = script(&web, "math.js")?;
    if page == "explain" {
        bundle.push_str(&script(&pages, "explanation-runtime.js")?);
    }
    bundle.push_str(&script(bundles, &format!("{page}.js"))?);
    let payload = serde_json::to_string(data)
        .map_err(|e| e.to_string())?
        .replace('<', "\\u003c")
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029");
    let payload =
        format!("<script type=\"application/json\" id=\"report-data\">{payload}</script>");
    let source = if page == "explain" {
        "proof"
    } else {
        "statement"
    };
    let lean = source_template(
        data[source]
            .as_str()
            .ok_or("static_report_source_missing")?,
    );
    let html =
        re!(r"\x00(theme|style|data|lean|bundle)\x00").replace_all(&html, |c: &regex::Captures| {
            match &c[1] {
                "theme" => theme.as_str(),
                "style" => styles.as_str(),
                "data" => payload.as_str(),
                "lean" => lean.as_str(),
                _ => bundle.as_str(),
            }
        });
    Ok(html.into_owned())
}
