use js_sys::{
    Array,
    Intl::{SegmentData, Segmenter, SegmenterGranularity, SegmenterOptions},
    JsString, RegExp,
};
use wasm_bindgen::{JsCast, JsValue};

pub(super) struct Query {
    literal: Vec<String>,
    natural: Vec<String>,
    reference: Option<(String, bool)>,
    han: RegExp,
    tokens: RegExp,
}

impl Query {
    pub(super) fn new(text: &str) -> Self {
        let han = RegExp::new(r"\p{Script=Han}", "u");
        let tokens = RegExp::new(r"[a-z0-9]+|\p{Script=Han}+", "gu");
        let literal: Vec<_> = text
            .to_lowercase()
            .split_whitespace()
            .map(str::to_owned)
            .collect();
        let mut natural: Vec<String> = Vec::new();
        let chinese = han.test(text);
        let segmenter = chinese.then(|| {
            let options = SegmenterOptions::new();
            options.set_granularity(SegmenterGranularity::Word);
            Segmenter::new(&Array::of1(&"zh".into()), options.as_ref())
        });
        for token in words(text, &tokens) {
            let parts = match segmenter.as_ref() {
                Some(segmenter) if han.test(&token) => js_sys::try_iter(&segmenter.segment(&token))
                    .ok()
                    .flatten()
                    .into_iter()
                    .flatten()
                    .filter_map(Result::ok)
                    .filter_map(|part| part.unchecked_into::<SegmentData>().segment().as_string())
                    .collect(),
                _ => vec![token],
            };
            for part in parts {
                if !matches!(
                    part.as_str(),
                    "a" | "an"
                        | "the"
                        | "of"
                        | "to"
                        | "for"
                        | "with"
                        | "in"
                        | "on"
                        | "by"
                        | "and"
                        | "or"
                        | "is"
                        | "are"
                        | "its"
                        | "their"
                        | "find"
                        | "show"
                        | "prove"
                        | "how"
                        | "please"
                        | "does"
                        | "gives"
                        | "give"
                        | "theorem"
                        | "lemma"
                        | "identity"
                        | "的"
                        | "了"
                        | "请"
                        | "求"
                        | "怎样"
                        | "如何"
                        | "怎么"
                        | "定理"
                        | "恒等式"
                ) && !natural.contains(&part)
                {
                    natural.push(part);
                }
            }
        }
        if natural.len() > 24
            || !(natural.len() >= 2 && (chinese || literal.len() >= 2)
                || natural.len() == 1 && chinese && !han.test(&natural[0]))
        {
            natural.clear();
        }
        let raw = text.trim();
        let raw = raw
            .strip_prefix("#check")
            .filter(|rest| rest.starts_with(char::is_whitespace))
            .map(str::trim_start)
            .unwrap_or(raw);
        let raw = raw.strip_prefix('@').unwrap_or(raw);
        let reference = RegExp::new(
            r"^[\p{L}_][\p{L}\p{M}\p{N}_'?!]*(?:\.[\p{L}_][\p{L}\p{M}\p{N}_'?!]*)*$",
            "u",
        )
        .test(raw)
        .then(|| match raw.strip_prefix("_root_.") {
            Some(name) => (name.to_lowercase(), true),
            None => (raw.to_lowercase(), false),
        });
        Self {
            literal,
            natural,
            reference,
            han,
            tokens,
        }
    }

    pub(super) fn matches(&self, text: &str, name: &str) -> bool {
        let qualified = name.to_lowercase();
        let short = qualified.rsplit('.').next().unwrap_or(&qualified);
        if self
            .reference
            .as_ref()
            .is_some_and(|(name, rooted)| name == &qualified || !*rooted && name == short)
            || self.natural.len() == 1 && self.natural[0] == short
            || self.literal.iter().all(|part| text.contains(part))
        {
            return true;
        }
        if self.natural.is_empty() {
            return false;
        }
        let words = words(text, &self.tokens);
        self.natural.iter().all(|part| {
            if self.han.test(part) {
                words.iter().any(|word| word.contains(part))
            } else {
                words.contains(part)
            }
        })
    }
}

fn words(value: &str, tokenizer: &RegExp) -> Vec<String> {
    // Match the normalization used by the generated frozen search index.
    const REPLACEMENTS: &[(&str, &str)] = &[
        (r"\b([a-z]+)'s\b", "$1"),
        ("帕[塞斯]瓦尔", " parseval "),
        ("傅[里立]叶", " fourier "),
        ("平方和", " square sum "),
        (r"平方|\b(?:squares?|squared)\b", " square "),
        (r"平均值|\b(?:mean|average)s?\b", " average "),
        (r"等于|\b(?:equals?|equalled)\b|=", " equal "),
        (r"系数|\bcoefficients?\b", " coeff "),
        (r"\bsums\b", " sum "),
        (r"\bfunctions?\b", " 函数 "),
    ];
    let mut value = JsString::from(value)
        .normalize("NFC")
        .replace_by_pattern(&RegExp::new("([a-z0-9])([A-Z])", "gu"), "$1 $2")
        .replace_by_pattern(&RegExp::new("([A-Z]+)([A-Z][a-z])", "gu"), "$1 $2")
        .to_lower_case()
        .replace_by_pattern(&RegExp::new("’", "gu"), "'");
    for (pattern, replacement) in REPLACEMENTS {
        value = value.replace_by_pattern(&RegExp::new(pattern, "gu"), replacement);
    }
    value
        .match_(tokenizer)
        .map(|parts| {
            parts
                .unchecked_into::<Array>()
                .iter()
                .filter_map(|value: JsValue| value.as_string())
                .collect()
        })
        .unwrap_or_default()
}
