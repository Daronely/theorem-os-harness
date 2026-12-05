use crate::archive_directory::ArchiveDirectory;
use crate::proof_reading_location::{read_position, theorem_directory_return_js};
use crate::source_location::wasm::{read_source_location, write_source_location};
use js_sys::{JSON, Reflect};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{HtmlAnchorElement, UrlSearchParams, Window};

fn window() -> Result<Window, JsValue> {
    web_sys::window().ok_or_else(|| "Missing archive window".into())
}

fn location_params(window: &Window) -> Result<UrlSearchParams, JsValue> {
    let hash = window.location().hash()?;
    UrlSearchParams::new_with_str(hash.strip_prefix('#').unwrap_or(&hash))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct State {
    view: String,
    selected: String,
    tab: String,
    return_to: Option<String>,
}

#[derive(Clone, Deserialize, Serialize)]
pub(crate) struct Selection {
    pub(crate) run: String,
    pub(crate) task: String,
    pub(crate) step: String,
    pub(crate) node: String,
    pub(crate) code: String,
    pub(crate) view: String,
    pub(crate) filter: String,
}

impl Default for Selection {
    fn default() -> Self {
        Self {
            run: String::new(),
            task: String::new(),
            step: String::new(),
            node: String::new(),
            code: "closed".to_owned(),
            view: "global".to_owned(),
            filter: "all".to_owned(),
        }
    }
}

impl Selection {
    fn read(params: &UrlSearchParams) -> Self {
        let code = match params.get("code").as_deref() {
            Some("source") => "source",
            Some("diff") => "diff",
            _ => "closed",
        };
        let view = match params.get("mode").as_deref() {
            Some("steps") => "steps",
            Some("roadmap") => "roadmap",
            Some("global") => "global",
            _ if ["run", "node", "task", "step"]
                .iter()
                .any(|key| params.has(key)) =>
            {
                "roadmap"
            }
            _ => "global",
        };
        let filter = match params.get("filter").as_deref() {
            Some("checks") => "checks",
            Some("decisions") => "decisions",
            _ => "all",
        };
        Self {
            run: params.get("run").unwrap_or_default(),
            task: params.get("task").unwrap_or_default(),
            step: params.get("step").unwrap_or_default(),
            node: params.get("node").unwrap_or_default(),
            code: code.to_owned(),
            view: view.to_owned(),
            filter: filter.to_owned(),
        }
    }

    fn write(&self, params: &UrlSearchParams) {
        params.set("mode", &self.view);
        set_present(params, "run", &self.run);
        if self.view == "global" {
            return;
        }
        set_present(params, "task", &self.task);
        set_present(params, "step", &self.step);
        if self.node != "problem" {
            set_present(params, "node", &self.node);
        }
        if self.filter != "all" {
            params.set("filter", &self.filter);
        }
        if self.code != "closed" {
            params.set("code", &self.code);
        }
    }
}

fn set_present(params: &UrlSearchParams, key: &str, value: &str) {
    if !value.is_empty() {
        params.set(key, value);
    }
}

fn decode<T: DeserializeOwned>(value: &JsValue) -> Result<T, JsValue> {
    let json = String::from(JSON::stringify(value)?);
    serde_json::from_str(&json).map_err(|error| error.to_string().into())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Location<'a> {
    view: &'a str,
    selected: &'a str,
    tab: &'a str,
    return_to: Option<String>,
    requested: bool,
    process: Selection,
}

#[wasm_bindgen]
impl ArchiveDirectory {
    pub fn restore_location(&self) -> Result<JsValue, JsValue> {
        let window = window()?;
        let params = location_params(&window)?;
        self.restore_filters(&params);
        let proof = params.get("proof");
        let (selected, default_tab) = self.location_record(proof.as_deref());
        let requested = proof.as_deref() == Some(selected);
        let view = match params.get("view").as_deref() {
            Some("quickstart") => "quickstart",
            _ => "archive",
        };
        let tab = match params.get("tab").as_deref() {
            Some("reading") => "reading",
            Some("source") => "source",
            Some("evidence") => "evidence",
            Some("process") => "process",
            None if proof.as_ref().is_some_and(|id| !id.is_empty()) => default_tab,
            _ => "overview",
        };
        let state = Location {
            view,
            selected,
            tab,
            return_to: theorem_directory_return_js(
                params.get("return"),
                &window.location().href()?,
            ),
            requested,
            process: Selection::read(&params),
        };
        let json =
            serde_json::to_string(&state).map_err(|error| JsValue::from_str(&error.to_string()))?;
        let result = JSON::parse(&json)?;
        if requested {
            Reflect::set(&result, &"source".into(), &read_source_location(&params))?;
        }
        Ok(result)
    }

    pub fn write_location(
        &self,
        state: &JsValue,
        selection: &JsValue,
        source: &JsValue,
        context: &JsValue,
        push: bool,
    ) -> Result<(), JsValue> {
        let state: State = decode(state)?;
        let window = window()?;
        let params = UrlSearchParams::new()?;
        if let Some(destination) = state.return_to {
            set_present(&params, "return", &destination);
        }
        if state.view == "quickstart" {
            params.set("view", "quickstart");
        } else {
            set_present(&params, "proof", &state.selected);
            params.set("tab", &state.tab);
            self.write_filters(&params);
            let previous = location_params(&window)?;
            if previous.get("proof").as_deref() == Some(state.selected.as_str())
                && let Some((anchor, sha)) = read_position(&previous)
            {
                params.set("reading", &anchor);
                params.set("readingSha", &sha);
            }
            let process: Selection = decode(selection)?;
            if state.tab == "process" {
                process.write(&params);
            }
            if state.tab != "process" || process.view != "global" {
                write_source_location(&params, source, context);
            }
        }
        let hash = format!("#{}", String::from(params.to_string()));
        let history = window.history()?;
        if push {
            history.push_state_with_url(&JsValue::NULL, "", Some(&hash))?;
        } else {
            history.replace_state_with_url(&JsValue::NULL, "", Some(&hash))?;
        }
        if let Some(document) = window.document() {
            let links = document.query_selector_all("a.lang-link")?;
            for index in 0..links.length() {
                if let Some(link) = links
                    .item(index)
                    .and_then(|node| node.dyn_into::<HtmlAnchorElement>().ok())
                {
                    link.set_hash(&hash);
                }
            }
        }
        Ok(())
    }
}

#[wasm_bindgen]
pub fn has_archive_reading_position() -> Result<bool, JsValue> {
    Ok(read_position(&location_params(&window()?)?).is_some())
}

#[wasm_bindgen]
pub fn open_archive_reading(
    proof: &str,
    anchor: Option<String>,
    sha: Option<String>,
) -> Result<bool, JsValue> {
    let window = window()?;
    let params = location_params(&window)?;
    let (anchor, sha) = match anchor {
        Some(anchor) => (anchor, sha),
        None => {
            let Some((anchor, sha)) = read_position(&params) else {
                return Ok(false);
            };
            if proof.is_empty() {
                return Ok(true);
            }
            (anchor, Some(sha))
        }
    };
    set_present(&params, "proof", proof);
    params.set("tab", "reading");
    params.set("reading", &anchor);
    if let Some(sha) = sha {
        set_present(&params, "readingSha", &sha);
    }
    let hash = format!("#{}", String::from(params.to_string()));
    window
        .history()?
        .replace_state_with_url(&JsValue::NULL, "", Some(&hash))?;
    Ok(true)
}
