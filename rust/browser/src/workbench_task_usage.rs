use crate::browser_translate::translated;
use js_sys::{Function, Number};
use serde::Deserialize;
use serde_json::Value;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Usage {
    input_tokens: Option<Value>,
    cached_input_tokens: Option<Value>,
    output_tokens: Option<Value>,
    total_tokens: Option<Value>,
}

impl Usage {
    pub(super) fn total(&self) -> Option<f64> {
        // Cached input and reasoning output are already included.
        count(&self.total_tokens)
            .or_else(|| Some(count(&self.input_tokens)? + count(&self.output_tokens)?))
    }

    pub(super) fn detail(&self, translate: &Function, english: bool) -> String {
        let mut parts = Vec::new();
        if let Some(input) = count(&self.input_tokens) {
            let cache = count(&self.cached_input_tokens)
                .filter(|value| *value > 0.0)
                .map(|value| {
                    translated(
                        translate,
                        "（缓存命中 {0}）",
                        &[&token_label(value, english)],
                    )
                })
                .unwrap_or_default();
            parts.push(translated(
                translate,
                "输入 {0}{1}",
                &[&token_label(input, english), &cache],
            ));
        }
        if let Some(output) = count(&self.output_tokens) {
            parts.push(translated(
                translate,
                "输出 {0}",
                &[&token_label(output, english)],
            ));
        }
        parts.join(" · ")
    }
}

fn count(value: &Option<Value>) -> Option<f64> {
    value
        .as_ref()?
        .as_f64()
        .filter(|n| *n >= 0.0 && *n <= 9_007_199_254_740_991.0 && n.fract() == 0.0)
}

pub(super) fn token_label(tokens: f64, english: bool) -> String {
    let fixed = |value, precision| {
        Number::from(value)
            .to_fixed(precision)
            .map(String::from)
            .unwrap_or_default()
    };
    if english && tokens >= 1e6 {
        format!(
            "{}M",
            fixed(
                tokens / 1e6,
                if tokens >= 1e8 {
                    0
                } else if tokens >= 1e7 {
                    1
                } else {
                    2
                }
            )
        )
    } else if english && tokens >= 1e3 {
        format!("{}K", (tokens / 1e3).round())
    } else if tokens >= 1e8 {
        format!("{} 亿", fixed(tokens / 1e8, 1))
    } else if tokens >= 1e6 {
        format!("{} 万", (tokens / 1e4).round())
    } else if tokens >= 1e4 {
        format!("{} 万", fixed(tokens / 1e4, 1).trim_end_matches(".0"))
    } else {
        tokens.to_string()
    }
}
