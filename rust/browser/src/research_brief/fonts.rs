use regex_lite::Regex;
use std::{collections::HashMap, ops::Range, sync::LazyLock};

static FONT_FACE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)@font-face\s*\{([^}]+)\}").unwrap());
static SOURCE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(?:^|;)\s*src\s*:\s*([^;}]+)").unwrap());
static WOFF2: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?i)url\(\s*([^)]+?\.woff2(?:["'])?)\s*\)"#).unwrap());
static UNICODE_RANGE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^u\+([0-9a-f?]+)(?:-([0-9a-f]+))?$").unwrap());

pub(crate) struct Sheet {
    pub(crate) css: String,
    pub(crate) url: String,
}

pub(crate) struct Usage {
    pub(crate) families: Vec<String>,
    pub(crate) style: String,
    pub(crate) weight: f64,
    pub(crate) text: String,
}

struct Face<'a> {
    sheet: usize,
    block: Range<usize>,
    family: &'a str,
    style: &'a str,
    weights: (f64, f64),
    ranges: Option<Vec<(u32, u32)>>,
    source: Option<(Range<usize>, &'a str)>,
}

struct Rule {
    block: Range<usize>,
    source: Option<(Range<usize>, usize)>,
}

pub(crate) struct FontPlan<'a> {
    sheets: &'a [Sheet],
    rules: Vec<Vec<Rule>>,
    urls: Vec<String>,
}

impl FontPlan<'_> {
    /// Each URL is requested once. Its position identifies its data URL in `embed`.
    pub(crate) fn urls(&self) -> &[String] {
        &self.urls
    }

    pub(crate) fn embed(&self, data: &[String]) -> Vec<String> {
        assert_eq!(data.len(), self.urls.len());
        self.sheets
            .iter()
            .zip(&self.rules)
            .map(|(sheet, rules)| {
                let mut css = String::new();
                let mut cursor = 0;
                for rule in rules {
                    css.push_str(&sheet.css[cursor..rule.block.start]);
                    if let Some((source, index)) = &rule.source {
                        css.push_str(&sheet.css[rule.block.start..source.start]);
                        css.push_str("url(\"");
                        css.push_str(&data[*index]);
                        css.push_str("\") format(\"woff2\")");
                        css.push_str(&sheet.css[source.end..rule.block.end]);
                    }
                    cursor = rule.block.end;
                }
                css.push_str(&sheet.css[cursor..]);
                css
            })
            .collect()
    }
}

pub(crate) fn plan<'a>(
    sheets: &'a [Sheet],
    usage: &[Usage],
    resolve_url: impl Fn(&str, &str) -> Option<String>,
) -> Result<FontPlan<'a>, String> {
    let faces: Vec<_> = sheets
        .iter()
        .enumerate()
        .flat_map(|(index, sheet)| {
            FONT_FACE.captures_iter(&sheet.css).map(move |captures| {
                let block = captures.get(0).unwrap().range();
                let body = captures.get(1).unwrap();
                let descriptors = body.as_str();
                let source = SOURCE
                    .captures(descriptors)
                    .and_then(|captures| captures.get(1))
                    .and_then(|value| {
                        WOFF2
                            .captures(value.as_str())
                            .and_then(|captures| captures.get(1))
                            .map(|url| {
                                (
                                    body.start() + value.start()..body.start() + value.end(),
                                    unquote(url.as_str()),
                                )
                            })
                    });
                Face {
                    sheet: index,
                    block,
                    family: unquote(descriptor(descriptors, "font-family").unwrap_or_default()),
                    style: descriptor(descriptors, "font-style").unwrap_or("normal"),
                    weights: weights(descriptor(descriptors, "font-weight").unwrap_or("400")),
                    ranges: descriptor(descriptors, "unicode-range")
                        .map(|ranges| ranges.split(',').filter_map(codepoints).collect()),
                    source,
                }
            })
        })
        .collect();

    let mut indices = vec![None; faces.len()];
    let mut urls = Vec::new();
    let mut by_url = HashMap::new();
    for used in usage {
        for family in &used.families {
            let mut matching = faces
                .iter()
                .enumerate()
                .filter(|(_, face)| {
                    face.family.to_lowercase() == unquote(family).to_lowercase()
                        && face.covers(&used.text)
                        && face.weights.0.is_finite()
                        && face.weights.1.is_finite()
                        && (face.style == used.style || face.style == "normal")
                })
                .map(|(index, face)| {
                    let distance = (face.weights.0 - used.weight)
                        .max(used.weight - face.weights.1)
                        .max(0.0);
                    (index, face.style != used.style, distance)
                });
            let Some((_, fallback, distance)) = matching
                .clone()
                .min_by(|left, right| left.1.cmp(&right.1).then(left.2.total_cmp(&right.2)))
            else {
                continue;
            };

            for (index, _, _) in matching
                .by_ref()
                .filter(|(_, alternate, weight)| *alternate == fallback && *weight == distance)
            {
                if indices[index].is_some() {
                    continue;
                }
                let face = &faces[index];
                let source = face
                    .source
                    .as_ref()
                    .ok_or_else(|| format!("Missing WOFF2 source for {}", face.family))?;
                let url = resolve_url(source.1, &sheets[face.sheet].url)
                    .ok_or_else(|| format!("Invalid font URL for {}", face.family))?;
                let position = *by_url.entry(url).or_insert_with_key(|url| {
                    urls.push(url.clone());
                    urls.len() - 1
                });
                indices[index] = Some(position);
            }
        }
    }

    let mut rules: Vec<Vec<Rule>> = (0..sheets.len()).map(|_| Vec::new()).collect();
    for (face, index) in faces.into_iter().zip(indices) {
        rules[face.sheet].push(Rule {
            block: face.block,
            source: face
                .source
                .zip(index)
                .map(|((range, _), index)| (range, index)),
        });
    }
    Ok(FontPlan {
        sheets,
        rules,
        urls,
    })
}

impl Face<'_> {
    fn covers(&self, text: &str) -> bool {
        self.ranges.as_ref().is_none_or(|ranges| {
            text.chars().any(|character| {
                let codepoint = u32::from(character);
                ranges
                    .iter()
                    .any(|&(start, end)| (start..=end).contains(&codepoint))
            })
        })
    }
}

fn descriptor<'a>(body: &'a str, key: &str) -> Option<&'a str> {
    body.split(';').find_map(|part| {
        let (name, value) = part.split_once(':')?;
        let value = value.trim();
        (name.trim().eq_ignore_ascii_case(key) && !value.is_empty()).then_some(value)
    })
}

fn weights(value: &str) -> (f64, f64) {
    let mut values = value.split_whitespace().map(|value| match value {
        "normal" => 400.0,
        "bold" => 700.0,
        value => value.parse().unwrap_or(f64::NAN),
    });
    let first = values.next().unwrap_or(400.0);
    (first, values.next().unwrap_or(first))
}

fn codepoints(range: &str) -> Option<(u32, u32)> {
    let captures = UNICODE_RANGE.captures(range.trim())?;
    let start = captures.get(1)?.as_str();
    let end = match captures.get(2) {
        Some(explicit) => u32::from_str_radix(explicit.as_str(), 16),
        None => u32::from_str_radix(&start.replace('?', "F"), 16),
    }
    .ok()?;
    let start = u32::from_str_radix(&start.replace('?', "0"), 16).ok()?;
    Some((start, end))
}

fn unquote(value: &str) -> &str {
    value.trim().trim_matches(['"', '\''])
}

#[cfg(test)]
mod tests {
    use super::*;
    use url::Url;

    fn plan<'a>(sheets: &'a [Sheet], usage: &[Usage]) -> Result<FontPlan<'a>, String> {
        super::plan(sheets, usage, |source, base| {
            Url::parse(base).ok()?.join(source).ok().map(Into::into)
        })
    }

    fn usage(family: &str, text: &str, style: &str, weight: f64) -> Usage {
        Usage {
            families: vec![family.into()],
            style: style.into(),
            weight,
            text: text.into(),
        }
    }

    #[test]
    fn embeds_used_unicode_subsets_and_removes_remaining_font_faces() {
        let sheets = [Sheet {
            url: "https://local.invalid/assets/katex/style.css".into(),
            css: concat!(
                "@font-face{font-family:KaTeX_Main;src:url(fonts/main.woff2),url(fonts/main.woff)}",
                "@font-face{font-family:KaTeX_Fraktur;src:url(fonts/fraktur.woff2)}",
                "@font-face{font-family:Chinese;src:url(fonts/chinese.woff2);unicode-range:U+4E00-9FFF}",
                "@font-face{font-family:Chinese;src:url(fonts/latin.woff2);unicode-range:U+00??}",
                "@font-face{font-family:Chinese;src:url(fonts/emoji.woff2);unicode-range:U+1F6??}",
                ".formula{color:inherit}"
            )
            .into(),
        }];
        let plan = plan(
            &sheets,
            &[
                usage("KaTeX_Main", "x + 1", "normal", 400.0),
                usage("Chinese", "证明🚀", "normal", 400.0),
            ],
        )
        .unwrap();
        assert_eq!(
            plan.urls(),
            [
                "https://local.invalid/assets/katex/fonts/main.woff2",
                "https://local.invalid/assets/katex/fonts/chinese.woff2",
                "https://local.invalid/assets/katex/fonts/emoji.woff2"
            ]
        );
        let data = ["AA==", "AQ==", "Ag=="].map(|data| format!("data:font/woff2;base64,{data}"));
        assert_eq!(
            plan.embed(&data)[0],
            concat!(
                "@font-face{font-family:KaTeX_Main;src:url(\"data:font/woff2;base64,AA==\") format(\"woff2\")}",
                "@font-face{font-family:Chinese;src:url(\"data:font/woff2;base64,AQ==\") format(\"woff2\");unicode-range:U+4E00-9FFF}",
                "@font-face{font-family:Chinese;src:url(\"data:font/woff2;base64,Ag==\") format(\"woff2\");unicode-range:U+1F6??}",
                ".formula{color:inherit}"
            )
        );
    }

    #[test]
    fn selects_style_and_weight_and_reads_each_resolved_url_once() {
        let sheets = [
            Sheet {
                url: "https://local.invalid/app.css".into(),
                css: r#"@font-face{font-family:"Body Face";font-weight:100 900;src:url("assets/body.woff2")}"#
                    .into(),
            },
            Sheet {
                url: "https://local.invalid/assets/katex/style.css".into(),
                css: concat!(
                    "@font-face{font-family:KaTeX_Main;src:url(fonts/regular.woff2)}",
                    "@font-face{font-family:KaTeX_Main;font-style:italic;src:url(fonts/italic.woff2)}",
                    "@font-face{font-family:KaTeX_Main;font-style:italic;font-weight:bold;src:url(fonts/bold-italic.woff2)}",
                    "@font-face{font-family:Chinese;src:url(../body.woff2)}"
                )
                .into(),
            },
        ];
        let plan = plan(
            &sheets,
            &[
                usage("body face", "Body", "normal", 600.0),
                usage("KaTeX_Main", "x", "italic", 650.0),
                usage("Chinese", "证明", "italic", 400.0),
            ],
        )
        .unwrap();
        assert_eq!(
            plan.urls(),
            [
                "https://local.invalid/assets/body.woff2",
                "https://local.invalid/assets/katex/fonts/bold-italic.woff2"
            ]
        );
        let data = ["AA==", "AQ=="].map(|data| format!("data:font/woff2;base64,{data}"));
        let result = plan.embed(&data);
        assert!(result[0].contains("font-weight:100 900"));
        assert_eq!(
            result[1],
            concat!(
                "@font-face{font-family:KaTeX_Main;font-style:italic;font-weight:bold;src:url(\"data:font/woff2;base64,AQ==\") format(\"woff2\")}",
                "@font-face{font-family:Chinese;src:url(\"data:font/woff2;base64,AA==\") format(\"woff2\")}"
            )
        );
    }

    #[test]
    fn rejects_a_selected_face_without_a_woff2_source() {
        let sheets = [Sheet {
            url: "https://local.invalid/style.css".into(),
            css: "@font-face{font-family:KaTeX_Main;src:url(fonts/main.woff)}".into(),
        }];
        let error = plan(&sheets, &[usage("KaTeX_Main", "x", "normal", 400.0)])
            .err()
            .unwrap();
        assert_eq!(error, "Missing WOFF2 source for KaTeX_Main");
    }
}
