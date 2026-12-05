use crate::archive_markup::text;
use js_sys::{Array, Date, Intl::DateTimeFormat, JsString, Object, Reflect, RegExp};
use wasm_bindgen::prelude::*;

pub(crate) fn status(value: Option<&str>, english: bool) -> &str {
    let labels = match value.filter(|value| !value.is_empty()) {
        Some("evaluated_passed") => ("本轮验收通过", "Run passed acceptance"),
        Some("kernel_verified") => ("Lean 检查通过", "Lean check passed"),
        Some("limit_reached") => ("本轮达到运行限制", "Run limit reached"),
        Some("prepared") => ("准备记录", "Preparation record"),
        Some("finished") => ("运行结束", "Run finished"),
        Some("runtime_error") => ("本轮运行出错", "Run encountered an error"),
        Some("evaluated_failed") => ("本轮验收未通过", "Run did not pass acceptance"),
        Some("incomplete") => ("本轮未完成", "Run incomplete"),
        Some("failed") => ("检查未通过", "Check failed"),
        Some("passed") => ("检查通过", "Check passed"),
        Some("error") => ("运行出错", "Run error"),
        Some("pending") => ("未完成", "Unfinished"),
        Some("blocked") => ("受阻", "Blocked"),
        Some("integrated") => ("已集成", "Integrated"),
        Some("completed") => ("已完成", "Completed"),
        Some("running") => ("进行中", "In progress"),
        Some("verified") => ("检查通过", "Verified"),
        Some("superseded") => ("已被后续版本替代", "Superseded"),
        Some("changes_requested") => ("需要修改", "Changes requested"),
        Some("accepted") => ("审阅通过", "Review accepted"),
        Some("rejected") => ("未获采用", "Rejected"),
        Some("applied") => ("已应用", "Applied"),
        Some("checked") => ("已检查", "Checked"),
        Some("not_assessed" | "not-assessed") => ("未评估", "Not assessed"),
        Some("advisory") => ("供后续研究参考", "For research reference"),
        Some("conditional") => ("附带待完成条件", "Remaining conditions"),
        Some("delivered") => ("已交付", "Delivered"),
        Some(value) => return value,
        None => ("未记录", "Not recorded"),
    };
    text(english, labels.0, labels.1)
}

pub(crate) fn time(at: Option<&str>, english: bool, compact: bool) -> Result<String, JsValue> {
    let date = Date::new(&at.unwrap_or("").into());
    if !date.get_time().is_finite() {
        return Ok("—".to_owned());
    }
    let options = Object::new();
    for (key, value) in [
        ("timeZone", "UTC"),
        ("hour", "2-digit"),
        ("minute", "2-digit"),
        ("second", "2-digit"),
        ("hourCycle", "h23"),
    ] {
        Reflect::set(&options, &key.into(), &value.into())?;
    }
    if !compact {
        Reflect::set(&options, &"month".into(), &"short".into())?;
        Reflect::set(&options, &"day".into(), &"numeric".into())?;
    }
    let locales = Array::of1(&text(english, "zh-CN", "en-GB").into());
    let format = DateTimeFormat::new(&locales, &options).format();
    Ok(format
        .call1(&JsValue::UNDEFINED, &date)?
        .as_string()
        .unwrap_or_default())
}

thread_local! {
    static PAYLOAD_LINE: RegExp = RegExp::new(
        r#"^\s*(?:```|(?:/usr/bin/)?python3?\b|from pathlib import|import (?:base64|Mathlib)|Reconstruct (?:from|with)|.*PAYLOAD_BEGIN|.*<<['"]?\w)"#,
        "iu",
    );
    static ENCODED_TOKEN: RegExp = RegExp::new(r"\S{240}", "u");
}

pub(crate) fn readable(value: &str, limit: u32) -> String {
    let mut prose = String::new();
    for (index, line) in value
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .lines()
        .enumerate()
    {
        if PAYLOAD_LINE.with(|pattern| pattern.test(line))
            || ENCODED_TOKEN.with(|pattern| pattern.test(line))
        {
            break;
        }
        if index > 0 {
            prose.push('\n');
        }
        prose.push_str(line);
    }
    // Keep the exact character limit used by the DOM and the previous reader.
    let prose = JsString::from(prose).trim();
    if prose.length() <= limit {
        prose.into()
    } else {
        format!("{}…", String::from(prose.slice(0, limit).trim_end()))
    }
}

pub(crate) fn message(value: &str, english: bool) -> String {
    let prose = readable(value, u32::MAX);
    if english {
        return prose;
    }
    match prose.as_str() {
        "Delivery belongs to a superseded assignment." => {
            "这份交付对应的任务版本已被后续版本替代。".into()
        }
        "Existing canonical helper checked against this exact task before starting a model." => {
            "复用已有引理，并针对当前任务重新检查。".into()
        }
        "Fixed declaration checked; unresolved lemma assumptions remain obligations." => {
            "目标声明已通过检查，其中尚未解决的引理条件仍需完成。".into()
        }
        "Supporting code saved at a context checkpoint. Inspect the retained commit and exact declarations before adopting typed work; the assigned proof remains unfinished." => {
            "已保存辅助代码和当前进度，分配的证明任务尚未完成。".into()
        }
        value if value.starts_with("math_research_checkpoint_unchanged:") => {
            "多次恢复后，保存的研究笔记、草稿和任务输入没有更新，本次尝试停止。".into()
        }
        _ => prose,
    }
}
