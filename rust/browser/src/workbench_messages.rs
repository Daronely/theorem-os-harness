use regex_lite::Regex;
use serde_json::{Map, Value};
use std::{borrow::Cow, collections::HashMap, sync::LazyLock};

macro_rules! dictionary {
    ($name:literal) => {
        include_str!(concat!("../../../apps/web/i18n/", $name, ".json"))
    };
}

// Use the same precedence as apps/web/i18n/en.ts.
static ENGLISH: LazyLock<HashMap<String, String>> = LazyLock::new(|| {
    [
        dictionary!("server"),
        dictionary!("pages"),
        dictionary!("common"),
        dictionary!("app"),
        dictionary!("collaboration"),
        dictionary!("modules"),
        dictionary!("editor"),
        dictionary!("guide"),
        dictionary!("reference-pages"),
        dictionary!("admin"),
        dictionary!("errors"),
        dictionary!("explain"),
        dictionary!("formalize"),
        dictionary!("process"),
        dictionary!("release"),
        dictionary!("libraryTrials"),
        dictionary!("login"),
        dictionary!("content"),
    ]
    .into_iter()
    .flat_map(|source| serde_json::from_str::<HashMap<String, String>>(source).unwrap())
    .collect()
});

static SLOT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\{([0-9]+)\}").unwrap());
static TEMPLATES: LazyLock<Vec<(Regex, String)>> = LazyLock::new(|| {
    let mut errors: Map<String, Value> = serde_json::from_str(dictionary!("errors")).unwrap();
    errors
        .extend(serde_json::from_str::<Map<String, Value>>(dictionary!("libraryTrials")).unwrap());
    errors
        .into_iter()
        .filter(|(key, _)| SLOT.is_match(key))
        .map(|(key, _)| {
            let pattern = SLOT
                .split(&key)
                .map(regex_lite::escape)
                .collect::<Vec<_>>()
                .join(r"([^\n\r\u{2028}\u{2029}]+?)");
            (Regex::new(&format!("^{pattern}$")).unwrap(), key)
        })
        .collect()
});

pub(crate) fn english(key: &str) -> Option<&'static str> {
    ENGLISH.get(key).map(String::as_str)
}

fn substitute<'a>(text: &'a str, arg: impl Fn(usize) -> Option<&'a str>) -> Cow<'a, str> {
    SLOT.replace_all(text, |slot: &regex_lite::Captures<'_>| {
        slot[1]
            .parse()
            .ok()
            .and_then(&arg)
            .unwrap_or(&slot[0])
            .to_owned()
    })
}

pub(crate) fn translate(in_english: bool, key: &str, args: &[&str]) -> String {
    let text = if in_english {
        english(key).unwrap_or(key)
    } else {
        key
    };
    if args.is_empty() {
        return text.to_owned();
    }
    let text = substitute(text, |index| args.get(index).copied());
    if in_english {
        singular(&text)
    } else {
        text.into_owned()
    }
}

pub(crate) fn localize_text(in_english: bool, text: &str) -> Cow<'_, str> {
    if !in_english || text.is_empty() {
        return Cow::Borrowed(text);
    }
    if let Some(translation) = english(text) {
        return Cow::Borrowed(translation);
    }
    if let Some((key, suffix)) = text.rsplit_once(" · ")
        && !suffix.is_empty()
        && !suffix.contains('·')
        && let Some(translation) = english(key)
    {
        return Cow::Owned(format!("{translation} · {suffix}"));
    }
    Cow::Borrowed(text)
}

pub(crate) fn localize(in_english: bool, message: &str) -> Cow<'_, str> {
    if !in_english || message.is_empty() {
        return Cow::Borrowed(message);
    }
    if let Some(translation) = english(message) {
        return Cow::Borrowed(translation);
    }
    for (pattern, key) in TEMPLATES.iter() {
        if let Some(values) = pattern.captures(message) {
            let text = substitute(english(key).unwrap_or(key), |index| {
                values.get(index + 1).map(|value| value.as_str())
            });
            return Cow::Owned(singular(&text));
        }
    }
    Cow::Borrowed(message)
}

fn singular(value: &str) -> String {
    static COUNT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"\b1 ((?:(?:more|research|original|helper|open|unchanged|new|custom|platform|route|knowledge|model|run|statement) ){0,2})",
            r"(agents|Agents|lines|theorems|tasks|tokens|findings|strategies|runs|records|minutes|hours|entries|bytes|times|matches|characters|goals|subgoals|targets|declarations|auditors|actions|attempts|steps|changes|errors|warnings|results|messages|files|catalogs|turns|reviews|reviewers|slots|modules)\b( are\b)?"
        )).unwrap()
    });
    let counted = COUNT.replace_all(value, |count: &regex_lite::Captures<'_>| {
        let occurrence = count.get(0).unwrap();
        let prefix = &value[..occurrence.start()];
        if prefix.ends_with(['.', ',']) {
            return occurrence.as_str().to_owned();
        }
        let noun = match &count[2] {
            "strategies" => "strategy",
            "entries" => "entry",
            "matches" => "match",
            noun => noun.strip_suffix('s').unwrap_or(noun),
        };
        let verb = match count.get(3) {
            Some(_)
                if prefix.is_empty() || prefix.trim_end().ends_with(['.', ';', ':', '!', '?']) =>
            {
                " is"
            }
            Some(_) => " are",
            None => "",
        };
        format!("1 {}{noun}{verb}", &count[1])
    });
    static LINES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\bLines ([0-9]+)").unwrap());
    LINES
        .replace_all(&counted, |line: &regex_lite::Captures<'_>| {
            let occurrence = line.get(0).unwrap();
            if counted[occurrence.end()..].starts_with(['–', ',', '-']) {
                occurrence.as_str().to_owned()
            } else {
                format!("Line {}", &line[1])
            }
        })
        .into_owned()
}

#[cfg(test)]
mod tests {
    use super::{localize, localize_text, translate};

    #[test]
    fn translates_api_errors_and_preserves_diagnostic_values() {
        assert_eq!(
            localize(true, "论文初稿还没有生成。"),
            "The paper draft has not been generated yet."
        );
        assert_eq!(
            localize(true, "每小时最多提交 1 次。"),
            "You can submit at most 1 time per hour."
        );
        assert_eq!(
            localize(true, "PDF 编译失败（main.tex:12）。Missing $ inserted"),
            "PDF compilation failed at main.tex:12. Missing $ inserted"
        );
        assert_eq!(
            localize(true, "Unrecognized compiler diagnostic"),
            "Unrecognized compiler diagnostic"
        );
        assert_eq!(
            localize(false, "论文初稿还没有生成。"),
            "论文初稿还没有生成。"
        );
    }

    #[test]
    fn shares_translate_proof_labels_without_changing_a_suffix_or_the_proof_text() {
        assert_eq!(translate(true, "{0} 分钟", &["1"]), "1 min");
        assert_eq!(translate(true, "约 {0} 分钟", &["1"]), "about 1 minute");
        assert_eq!(translate(false, "{0} 分钟", &["2"]), "2 分钟");
        assert_eq!(
            localize_text(true, "Lean 标准库 · v4.36.0"),
            "Lean standard library · v4.36.0"
        );
        assert_eq!(
            translate(true, "方式：{0}", &["⟨a, {0}⟩"]),
            "Method: ⟨a, {0}⟩"
        );
    }
}
