use regex_lite::Regex;
use serde_json::{Map, Value};
use std::{borrow::Cow, sync::LazyLock};

const ERRORS: &str = include_str!("../../../apps/web/i18n/errors.json");
const LIBRARY_TRIALS: &str = include_str!("../../../apps/web/i18n/libraryTrials.json");

static SLOT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\{([0-9]+)\}").unwrap());
static MESSAGES: LazyLock<Messages> = LazyLock::new(|| {
    let mut exact: Map<String, Value> = serde_json::from_str(ERRORS).unwrap();
    exact.extend(serde_json::from_str::<Map<String, Value>>(LIBRARY_TRIALS).unwrap());
    let templates = exact
        .keys()
        .filter(|key| SLOT.is_match(key))
        .map(|key| {
            let pattern = SLOT
                .split(key)
                .map(regex_lite::escape)
                .collect::<Vec<_>>()
                .join(r"([^\n\r\u{2028}\u{2029}]+?)");
            (Regex::new(&format!("^{pattern}$")).unwrap(), key.clone())
        })
        .collect();
    Messages { exact, templates }
});

struct Messages {
    exact: Map<String, Value>,
    templates: Vec<(Regex, String)>,
}

pub(crate) fn localize(english: bool, message: &str) -> Cow<'_, str> {
    if !english || message.is_empty() {
        return Cow::Borrowed(message);
    }
    if let Some(translation) = MESSAGES.exact.get(message).and_then(Value::as_str) {
        return Cow::Borrowed(translation);
    }
    for (pattern, key) in &MESSAGES.templates {
        if let Some(values) = pattern.captures(message) {
            let translated = SLOT.replace_all(
                MESSAGES.exact[key].as_str().unwrap(),
                |slot: &regex_lite::Captures<'_>| {
                    slot[1]
                        .parse::<usize>()
                        .ok()
                        .and_then(|index| values.get(index + 1))
                        .map_or_else(|| slot[0].to_owned(), |value| value.as_str().to_owned())
                },
            );
            // These are the counted nouns used by the server's translated error templates.
            return Cow::Owned(singular(&translated));
        }
    }
    Cow::Borrowed(message)
}

fn singular(value: &str) -> String {
    static COUNT: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\b1 (hours|times|run records|research runs)\b").unwrap());
    COUNT
        .replace_all(value, |count: &regex_lite::Captures<'_>| {
            let occurrence = count.get(0).unwrap();
            if value[..occurrence.start()].ends_with(['.', ',']) {
                return occurrence.as_str().to_owned();
            }
            occurrence.as_str().trim_end_matches('s').to_owned()
        })
        .into_owned()
}

#[cfg(test)]
mod tests {
    use super::localize;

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
}
