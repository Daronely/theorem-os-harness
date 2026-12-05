const MAX_SAFE_LINE: u64 = (1 << 53) - 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tab {
    Source,
    Process,
}

impl Tab {
    fn parse(value: &str) -> Option<Self> {
        match value {
            "source" => Some(Self::Source),
            "process" => Some(Self::Process),
            _ => None,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Source => "source",
            Self::Process => "process",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Location {
    record: String,
    tab: Tab,
    name: String,
    digest: String,
    line: u64,
    end_line: u64,
    run: Option<String>,
    step: Option<String>,
}

struct Context {
    record: String,
    tab: String,
    run: String,
    step: String,
    code: String,
}

fn decimal_line(value: &str) -> Option<u64> {
    (!value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit()))
        .then(|| value.parse().ok())
        .flatten()
}

fn read_location(get: impl Fn(&str) -> Option<String>) -> Option<Location> {
    let tab = Tab::parse(&get("tab")?)?;
    let line = decimal_line(&get("line")?)?;
    let end_line = match get("endLine") {
        Some(end) => decimal_line(&end)?,
        None => line,
    };
    let (run, step) = match tab {
        Tab::Source => (None, None),
        Tab::Process => {
            let run = get("run").filter(|value| !value.is_empty())?;
            let step = get("step").filter(|value| value.starts_with("check:"))?;
            if get("code").as_deref() != Some("source") {
                return None;
            }
            (Some(run), Some(step))
        }
    };
    let location = Location {
        record: get("proof").filter(|value| !value.is_empty())?,
        tab,
        name: get("source").filter(|value| !value.is_empty())?,
        digest: get("sourceSha256")?,
        line,
        end_line,
        run,
        step,
    };
    location.valid_range().then_some(location)
}

impl Location {
    fn valid_range(&self) -> bool {
        self.line > 0
            && self.line <= self.end_line
            && self.end_line <= MAX_SAFE_LINE
            && self.digest.len() == 64
            && self
                .digest
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    }

    fn matches_context(&self, context: &Context) -> bool {
        self.valid_range()
            && self.record == context.record
            && self.tab.name() == context.tab
            && (self.tab == Tab::Source
                || (context.code == "source"
                    && !context.run.is_empty()
                    && !context.step.is_empty()
                    && self.run.as_deref() == Some(&context.run)
                    && self.step.as_deref() == Some(&context.step)))
    }

    fn matches_source(&self, name: &str, digest: &str) -> bool {
        self.name == name && self.digest == digest
    }

    fn matches_checked_source(&self, name: &str, digest: &str, check_digest: &str) -> bool {
        self.digest == check_digest && self.matches_source(name, digest)
    }

    fn verify(&self, context: &Context, source_lines: impl FnOnce() -> Option<u64>) -> bool {
        self.matches_context(context) && source_lines().is_some_and(|lines| self.end_line <= lines)
    }

    fn write(
        &self,
        context: &Context,
        process_loaded: bool,
        source_lines: impl FnOnce() -> Option<u64>,
        mut put: impl FnMut(&str, &str),
    ) {
        // Keep a process range in the URL during lazy loading, then require the check source.
        let retained = if self.tab == Tab::Process && !process_loaded {
            self.matches_context(context)
        } else {
            self.verify(context, source_lines)
        };
        if retained {
            put("source", &self.name);
            put("sourceSha256", &self.digest);
            put("line", &self.line.to_string());
            put("endLine", &self.end_line.to_string());
        }
    }
}

fn source_line_count(code: &str) -> u64 {
    code.lines().count() as u64
}

#[cfg(target_arch = "wasm32")]
pub(crate) mod wasm {
    use super::*;
    use crate::archive_source::{render_source_lines, reveal_source_lines};
    use js_sys::{Array, Object, Reflect};
    use wasm_bindgen::{JsCast, prelude::*};
    use web_sys::{HtmlElement, UrlSearchParams};

    fn property(object: &JsValue, key: &str) -> Option<JsValue> {
        Reflect::get(object, &JsValue::from_str(key))
            .ok()
            .filter(|value| !value.is_null() && !value.is_undefined())
    }

    fn text(object: &JsValue, key: &str) -> Option<String> {
        property(object, key)?.as_string()
    }

    fn line_number(object: &JsValue, key: &str) -> Option<u64> {
        let value = property(object, key)?.as_f64()?;
        (value.is_finite() && value.fract() == 0.0 && (0.0..=MAX_SAFE_LINE as f64).contains(&value))
            .then_some(value as u64)
    }

    fn find(object: &JsValue, key: &str, predicate: impl Fn(&JsValue) -> bool) -> Option<JsValue> {
        property(object, key)?
            .dyn_into::<Array>()
            .ok()?
            .iter()
            .find(predicate)
    }

    impl Location {
        fn from_js(value: &JsValue) -> Option<Self> {
            Some(Self {
                record: text(value, "recordId")?,
                tab: Tab::parse(&text(value, "tab")?)?,
                name: text(value, "name")?,
                digest: text(value, "sha256")?,
                line: line_number(value, "line")?,
                end_line: line_number(value, "endLine")?,
                run: text(value, "run"),
                step: text(value, "step"),
            })
        }

        fn into_js(self) -> JsValue {
            let object = Object::new();
            let set = |key: &str, value: JsValue| {
                let _ = Reflect::set(&object, &JsValue::from_str(key), &value);
            };
            set("recordId", self.record.into());
            set("tab", self.tab.name().into());
            set("name", self.name.into());
            set("sha256", self.digest.into());
            set("line", (self.line as f64).into());
            set("endLine", (self.end_line as f64).into());
            if let Some(run) = self.run {
                set("run", run.into());
            }
            if let Some(step) = self.step {
                set("step", step.into());
            }
            object.into()
        }
    }

    fn read_context(value: &JsValue) -> Option<(Context, JsValue, Option<JsValue>)> {
        let record = property(value, "record")?;
        let context = Context {
            record: text(&record, "id")?,
            tab: text(value, "tab")?,
            run: text(value, "run").unwrap_or_default(),
            step: text(value, "step").unwrap_or_default(),
            code: text(value, "code").unwrap_or_default(),
        };
        Some((context, record, property(value, "process")))
    }

    fn check_source(location: &Location, process: &JsValue) -> Option<JsValue> {
        property(&property(process, "sources")?, &location.digest)
    }

    fn source_lines(
        location: &Location,
        record: &JsValue,
        process: Option<&JsValue>,
    ) -> Option<u64> {
        match location.tab {
            Tab::Source => {
                let source = find(record, "sources", |item| {
                    let (Some(name), Some(digest)) = (text(item, "name"), text(item, "sha256"))
                    else {
                        return false;
                    };
                    location.matches_source(&name, &digest)
                })?;
                line_number(&source, "lines")
            }
            Tab::Process => {
                let process = process?;
                let run = find(process, "runs", |item| text(item, "runId") == location.run)?;
                let check_id = location.step.as_deref()?.strip_prefix("check:")?;
                let check = find(&run, "checks", |item| {
                    text(item, "id").as_deref() == Some(check_id)
                })?;
                let check_digest = text(&check, "sourceDigest")?;
                let source = check_source(location, process)?;
                if !location.matches_checked_source(
                    &text(&source, "path")?,
                    &text(&source, "sha256")?,
                    &check_digest,
                ) {
                    return None;
                }
                Some(source_line_count(&text(&source, "code")?))
            }
        }
    }

    #[wasm_bindgen]
    pub fn read_source_location(params: &UrlSearchParams) -> JsValue {
        read_location(|key| params.get(key)).map_or(JsValue::UNDEFINED, Location::into_js)
    }

    #[wasm_bindgen]
    pub fn verify_source_location(location: &JsValue, context: &JsValue) -> bool {
        let (Some(location), Some((context, record, process))) =
            (Location::from_js(location), read_context(context))
        else {
            return false;
        };
        location.verify(&context, || {
            source_lines(&location, &record, process.as_ref())
        })
    }

    #[wasm_bindgen]
    pub fn reveal_archive_source(
        location: &JsValue,
        context: &JsValue,
        focus_checked: bool,
    ) -> Result<(), JsValue> {
        let Some((context, record, process)) = read_context(context) else {
            return Ok(());
        };
        let Some(document) = web_sys::window().and_then(|window| window.document()) else {
            return Ok(());
        };
        let location = Location::from_js(location).filter(|location| {
            location.verify(&context, || {
                source_lines(location, &record, process.as_ref())
            })
        });
        if context.tab == "source" {
            if let Some(panel) = document
                .query_selector(".source-code")?
                .and_then(|panel| panel.dyn_into::<HtmlElement>().ok())
            {
                reveal_source_lines(
                    &panel,
                    location.as_ref().map(|location| location.line as f64),
                    location.as_ref().map(|location| location.end_line as f64),
                    location.is_some(),
                )?;
            }
            return Ok(());
        }
        let Some(location) = location else {
            return Ok(());
        };
        let Some(source) = process
            .as_ref()
            .and_then(|process| check_source(&location, process))
            .and_then(|source| text(&source, "code"))
        else {
            return Ok(());
        };
        let sections = document.query_selector_all(".process-check-source")?;
        for index in 0..sections.length() {
            let Some(section) = sections
                .item(index)
                .and_then(|section| section.dyn_into::<HtmlElement>().ok())
            else {
                continue;
            };
            if !section
                .query_selector(".process-code-digest")?
                .and_then(|digest| digest.text_content())
                .is_some_and(|digest| digest.contains(&location.digest))
            {
                continue;
            }
            if let Some(panel) = section
                .query_selector(".process-code:not(.process-diff)")?
                .and_then(|panel| panel.dyn_into::<HtmlElement>().ok())
                && let Some(code) = panel.query_selector("code")?
            {
                if panel.get_attribute("data-source-digest").as_deref() != Some(&location.digest) {
                    code.set_inner_html(&render_source_lines(&source, ""));
                }
                panel.set_attribute("data-source-name", &location.name)?;
                panel.set_attribute("data-source-digest", &location.digest)?;
                reveal_source_lines(
                    &panel,
                    Some(location.line as f64),
                    Some(location.end_line as f64),
                    focus_checked,
                )?;
            }
            break;
        }
        Ok(())
    }

    #[wasm_bindgen]
    pub fn write_source_location(params: &UrlSearchParams, location: &JsValue, context: &JsValue) {
        let (Some(location), Some((context, record, process))) =
            (Location::from_js(location), read_context(context))
        else {
            return;
        };
        location.write(
            &context,
            process.is_some(),
            || source_lines(&location, &record, process.as_ref()),
            |key, value| params.set(key, value),
        );
    }
}

#[cfg(test)]
mod tests;
