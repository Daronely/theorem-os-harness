use crate::{browser::Listener, workbench_presentation::Locale};
use js_sys::Date;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{cell::RefCell, rc::Rc};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{Element, RequestCache, RequestInit, Response, UrlSearchParams, Window};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Status {
    checked_at: String,
    release: Value,
    service: Value,
}

struct View {
    window: Window,
    host: Element,
    english: bool,
    environment: String,
    loaded: Option<String>,
    diagnostics: RefCell<String>,
}

impl View {
    fn label(&self, zh: &'static str, en: &'static str) -> &'static str {
        if self.english { en } else { zh }
    }

    fn element(&self, id: &str) -> Element {
        self.host.query_selector(id).unwrap().unwrap()
    }

    fn text(&self, id: &str, text: &str) {
        self.element(id).set_text_content(Some(text));
    }

    fn visible(&self, id: &str, visible: bool) {
        let _ = self
            .element(id)
            .toggle_attribute_with_force("hidden", !visible);
    }

    fn frame(&self, feedback: &str) -> Result<(), JsValue> {
        let t = |zh, en| self.label(zh, en);
        self.host.set_inner_html(&format!(
            r#"<section class="product-status" data-product-status aria-labelledby="product-status-heading">
<h2 id="product-status-heading">{heading}</h2><p>{intro}</p>
<p role="alert" data-status-error hidden></p><p role="status" data-status-loading hidden>{loading}</p>
<dl class="research-facts" data-status-facts hidden>
  <div><dt>{release}</dt><dd><code data-status-release></code><span data-status-modified hidden> · {modified}</span></dd></div>
  <div><dt>{frontend}</dt><dd><code data-status-build></code></dd></div>
  <div data-status-built-row hidden><dt>{built}</dt><dd data-status-built></dd></div>
  <div><dt>{service}</dt><dd data-status-service></dd></div>
  <div><dt>{runtime}</dt><dd data-status-runtime></dd></div>
</dl>
<p role="status" data-status-updated hidden>{updated}</p>
<div class="research-actions"><button class="button" type="button" data-status-refresh>{refresh}</button>
<a class="button" href="guide.html?lang={lang}">{guide}</a></div>
<details><summary>{recent}</summary><ul><li>{journeys}</li><li>{drafts}</li><li>{continuity}</li></ul></details>
<details data-diagnostics-preview><summary>{preview}</summary><pre class="research-block-code" data-status-diagnostics></pre>
<button class="button" type="button" data-status-copy>{copy}</button><span role="status" data-status-copied hidden> {copied}</span></details>
<a class="text-button" data-status-feedback target="_blank" rel="noopener noreferrer">{report} ↗</a>
</section>"#,
            heading = t("版本与服务状态", "Version and service status"),
            intro = t("查看当前发布版本，或在反馈前复制诊断信息。", "Check the release or copy diagnostics before sending feedback."),
            loading = t("正在读取…", "Loading…"),
            release = t("发布版本", "Release"),
            modified = t("本地修改构建", "Build includes local changes"),
            frontend = t("前端构建", "Frontend build"),
            built = t("构建时间", "Built at"),
            service = t("服务状态", "Service status"),
            runtime = t("证明环境", "Proof runtime"),
            updated = t("服务已经更新。请先保存编辑内容，再刷新页面载入新版本。", "The service was updated. Save your edits, then refresh to load the new version."),
            refresh = t("刷新状态", "Refresh status"),
            lang = t("zh", "en"),
            guide = t("使用指南", "User guide"),
            recent = t("最近补充的功能", "Recent additions"),
            journeys = t("跨尝试路线、历史证据与节点协作", "Research journeys, historical evidence and collaboration on steps"),
            drafts = t("账号草稿、私人整理与整题预算", "Account drafts, personal organization and problem budgets"),
            continuity = t("研究接续、试用历史与成果交付", "Research continuity, trial history and outcome delivery"),
            preview = t("查看将要复制的诊断信息", "Preview diagnostics to copy"),
            copy = t("复制诊断信息", "Copy diagnostics"),
            copied = t("已复制", "Copied"),
            report = t("反馈问题", "Report a problem"),
        ));
        self.element("[data-status-feedback]")
            .set_attribute("href", feedback)?;
        self.update_diagnostics(None);
        Ok(())
    }

    fn update_diagnostics(&self, status: Option<&Status>) {
        let path = self.window.location().pathname().unwrap_or_default();
        let page = path
            .rsplit('/')
            .next()
            .filter(|part| !part.is_empty())
            .unwrap_or("index.html");
        let mut details = json!({
            "product":"TheoremOS", "environment":self.environment, "page":page,
            "language":self.label("zh", "en"),
        });
        if let Some(status) = status {
            details["release"] = status.release.clone();
            details["service"] = status.service.clone();
            details["checkedAt"] = json!(status.checked_at);
        }
        let text = serde_json::to_string_pretty(&details).unwrap();
        self.text("[data-status-diagnostics]", &text);
        *self.diagnostics.borrow_mut() = text;
        self.visible("[data-status-copied]", false);
    }

    fn update_status(&self, status: &Status) {
        let frontend = &status.release["frontend"];
        let short = |value: &str| value.chars().take(12).collect::<String>();
        let unknown = self.label("未标注", "Not recorded");
        let commit = status.release["commit"]
            .as_str()
            .or_else(|| frontend["commit"].as_str());
        self.text("[data-status-release]", &short(commit.unwrap_or(unknown)));
        self.visible("[data-status-modified]", frontend["modified"] == true);
        let digest = frontend["digest"].as_str();
        self.text("[data-status-build]", &short(digest.unwrap_or(unknown)));
        self.visible(
            "[data-status-updated]",
            matches!((digest, self.loaded.as_deref()), (Some(a), Some(b)) if a != b),
        );
        if let Some(built_at) = frontend["builtAt"].as_str() {
            let time = Date::new(&JsValue::from_str(built_at))
                .to_locale_string(self.label("zh-CN", "en"), &JsValue::UNDEFINED);
            self.text("[data-status-built]", &String::from(time));
        }
        self.visible("[data-status-built-row]", frontend["builtAt"].is_string());
        let service = if status.service["maintenance"] == true {
            self.label("维护中", "Under maintenance")
        } else if status.service["writable"] == true {
            self.label("正常", "Available")
        } else {
            self.label("暂时只读", "Temporarily read-only")
        };
        self.text("[data-status-service]", service);
        self.text(
            "[data-status-runtime]",
            if status.service["runtimeReady"] == true {
                self.label("已就绪", "Ready")
            } else {
                self.label("暂未就绪", "Not ready")
            },
        );
        self.visible("[data-status-facts]", true);
        self.update_diagnostics(Some(status));
    }

    async fn fetch_status(&self) -> Result<Status, JsValue> {
        let options = RequestInit::new();
        options.set_cache(RequestCache::NoStore);
        let response: Response = JsFuture::from(
            self.window
                .fetch_with_str_and_init("/api/product/status", &options),
        )
        .await?
        .dyn_into()?;
        if !response.ok() {
            return Err(JsValue::UNDEFINED);
        }
        let text = JsFuture::from(response.text()?)
            .await?
            .as_string()
            .ok_or(JsValue::UNDEFINED)?;
        serde_json::from_str(&text).map_err(|_| JsValue::UNDEFINED)
    }

    fn error(&self, text: Option<&str>) {
        self.text("[data-status-error]", text.unwrap_or(""));
        self.visible("[data-status-error]", text.is_some());
    }

    async fn refresh(&self) {
        let control = self.element("[data-status-refresh]");
        if control.has_attribute("disabled") {
            return;
        }
        let _ = control.set_attribute("disabled", "");
        self.error(None);
        self.visible("[data-status-loading]", true);
        match self.fetch_status().await {
            Ok(status) => self.update_status(&status),
            Err(_) => self.error(Some(self.label(
                "暂时无法读取服务状态，请重试。",
                "Service status is unavailable. Try again.",
            ))),
        }
        let _ = control.remove_attribute("disabled");
        self.visible("[data-status-loading]", false);
    }

    async fn copy(&self) {
        let text = self.diagnostics.borrow().clone();
        let clipboard = self.window.navigator().clipboard();
        let copied =
            !clipboard.is_undefined() && JsFuture::from(clipboard.write_text(&text)).await.is_ok();
        self.visible("[data-status-copied]", copied);
        self.error((!copied).then(|| {
            self.label(
                "复制失败，请从上方手动选择诊断文字。",
                "Copy failed. Select the diagnostics above to copy them manually.",
            )
        }));
    }
}

#[wasm_bindgen]
pub struct StatusPanel {
    _refresh: Listener,
    _copy: Listener,
}

#[wasm_bindgen]
pub fn mount_status(host: Element) -> Result<StatusPanel, JsValue> {
    let window = web_sys::window().ok_or(JsValue::UNDEFINED)?;
    let params = UrlSearchParams::new_with_str(&window.location().search()?)?;
    let locale = Locale::detect(&window, &params);
    mount_status_with_locale(window, host, locale)
}

pub(crate) fn mount_status_with_locale(
    window: Window,
    host: Element,
    locale: Locale,
) -> Result<StatusPanel, JsValue> {
    let document = window.document().ok_or(JsValue::UNDEFINED)?;
    let environment = locale.environment(&window, &document)?;
    let feedback = locale.feedback_url(&environment)?;
    let loaded = document
        .query_selector("meta[name=theoremos-build]")?
        .and_then(|meta| meta.get_attribute("content"));
    let view = Rc::new(View {
        window,
        host,
        english: locale == Locale::English,
        environment,
        loaded,
        diagnostics: RefCell::default(),
    });
    view.frame(&feedback)?;
    let refresh = Listener::new(view.element("[data-status-refresh]").into(), "click", {
        let view = view.clone();
        move |_| {
            let view = view.clone();
            spawn_local(async move { view.refresh().await });
        }
    })?;
    let copy = Listener::new(view.element("[data-status-copy]").into(), "click", {
        let view = view.clone();
        move |_| {
            let view = view.clone();
            spawn_local(async move { view.copy().await });
        }
    })?;
    spawn_local(async move { view.refresh().await });
    Ok(StatusPanel {
        _refresh: refresh,
        _copy: copy,
    })
}
