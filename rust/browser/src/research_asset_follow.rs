use crate::{
    browser::Listener,
    research_mutation::ResearchMutation,
    research_page::{element, field},
    research_transport::ResearchTransport,
};
use js_sys::{Array, Object, Reflect, encode_uri_component};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::spawn_local;
use web_sys::{AbortController, Element, HtmlButtonElement, HtmlElement, RequestInit};

const PATH: &str = "/api/research/asset-follows";

struct Follow {
    english: bool,
    transport: ResearchTransport,
    asset: String,
    version: String,
    button: HtmlButtonElement,
    write_error: HtmlElement,
    saved: HtmlElement,
    read_error: HtmlElement,
    retry: HtmlButtonElement,
    following: Cell<Option<bool>>,
    writing: Cell<bool>,
    mutation: RefCell<ResearchMutation>,
    lifetime: AbortController,
}

impl Follow {
    fn text<'a>(&self, zh: &'a str, en: &'a str) -> &'a str {
        if self.english { en } else { zh }
    }

    fn error(&self, cause: &JsValue) -> String {
        if field(cause, "name") == "AbortError" {
            self.text(
                "登录状态已更新，请重试。当前输入已保留。",
                "Your sign-in was renewed. Please retry. Your input is preserved.",
            )
            .into()
        } else {
            field(cause, "message").as_string().unwrap_or_else(|| {
                self.text("请求失败，请重试。", "Request failed. Please retry.")
                    .into()
            })
        }
    }

    fn controls(&self) {
        let following = self.following.get().unwrap_or_default();
        self.button
            .set_disabled(self.writing.get() || self.following.get().is_none());
        let _ = self
            .button
            .set_attribute("aria-pressed", if following { "true" } else { "false" });
        self.button.set_text_content(Some(if following {
            self.text("已关注新版本", "Following new releases")
        } else {
            self.text("关注新版本", "Follow new releases")
        }));
    }

    fn refresh(self: &Rc<Self>) {
        self.retry.set_disabled(true);
        let weak = Rc::downgrade(self);
        let transport = self.transport.clone();
        let signal = self.lifetime.signal();
        spawn_local(async move {
            let options = RequestInit::new();
            options.set_signal(Some(&signal));
            let result = loop {
                match transport
                    .request(PATH.to_owned(), options.clone().unchecked_into())
                    .await
                {
                    Err(error)
                        if !signal.aborted()
                            && transport.is_bound()
                            && field(&error, "name") == "AbortError" =>
                    {
                        continue;
                    }
                    result => break result,
                }
            };
            let Some(view) = weak.upgrade().filter(|_| !signal.aborted()) else {
                return;
            };
            view.retry.set_disabled(false);
            match result {
                Ok(data) => {
                    let items: Array = field(&data, "items").dyn_into().unwrap_or_default();
                    view.following.set(Some(
                        items
                            .iter()
                            .any(|item| field(&item, "assetId") == view.asset),
                    ));
                    view.read_error.set_hidden(true);
                    view.retry.set_hidden(true);
                }
                Err(cause) => {
                    if matches!(error_status(&cause), Some(401 | 403 | 404)) {
                        view.following.set(None);
                    }
                    view.read_error.set_text_content(Some(&view.error(&cause)));
                    view.read_error.set_hidden(false);
                    view.retry.set_hidden(false);
                }
            }
            view.controls();
        });
    }

    fn toggle(self: &Rc<Self>) -> Result<(), JsValue> {
        let Some(following) = self.following.get() else {
            return Ok(());
        };
        let payload = Object::new();
        Reflect::set(&payload, &"following".into(), &(!following).into())?;
        Reflect::set(&payload, &"version".into(), &self.version.as_str().into())?;
        let path = format!("{PATH}/{}", String::from(encode_uri_component(&self.asset)));
        let Some(packet) = self
            .mutation
            .borrow_mut()
            .begin("POST".into(), path, &payload)?
        else {
            return Ok(());
        };
        self.writing.set(true);
        self.controls();
        self.write_error.set_hidden(true);
        self.saved.set_hidden(true);
        let transport = self.transport.clone();
        let signal = self.lifetime.signal();
        let weak = Rc::downgrade(self);
        spawn_local(async move {
            let options = RequestInit::new();
            options.set_method(&packet.method);
            options.set_body_opt_str(Some(&packet.body));
            options.set_signal(Some(&signal));
            let result = transport
                .request(packet.url, options.unchecked_into())
                .await;
            let Some(view) = weak.upgrade().filter(|_| !signal.aborted()) else {
                return;
            };
            view.mutation
                .borrow_mut()
                .finish(result.is_ok(), result.as_ref().err().and_then(error_status));
            view.writing.set(false);
            match result {
                Ok(_) => {
                    view.following.set(Some(!following));
                    view.saved.set_hidden(false);
                    view.refresh();
                }
                Err(cause) => view.show_write_error(&cause),
            }
            view.controls();
        });
        Ok(())
    }

    fn show_write_error(&self, cause: &JsValue) {
        self.write_error.set_text_content(Some(&self.error(cause)));
        self.write_error.set_hidden(false);
    }
}

fn error_status(cause: &JsValue) -> Option<u16> {
    field(cause, "status").as_f64().map(|status| status as u16)
}

#[wasm_bindgen]
pub struct ResearchAssetFollow {
    view: Rc<Follow>,
    _listeners: [Listener; 2],
}

#[wasm_bindgen]
impl ResearchAssetFollow {
    #[wasm_bindgen(constructor)]
    pub fn new(
        root: Element,
        english: bool,
        transport: &ResearchTransport,
        asset: String,
        version: String,
    ) -> Result<Self, JsValue> {
        root.set_inner_html(
            r#"<button class="text-button" type="button" disabled></button>
            <p class="research-error" role="alert" data-follow-write-error hidden></p>
            <p class="research-status" role="status" hidden></p>
            <p class="research-error" role="alert" data-follow-read-error hidden></p>
            <button class="text-button" type="button" data-follow-retry hidden></button>"#,
        );
        let view = Rc::new(Follow {
            button: element(&root, "button")?.dyn_into()?,
            write_error: element(&root, "[data-follow-write-error]")?.dyn_into()?,
            saved: element(&root, "[role=status]")?.dyn_into()?,
            read_error: element(&root, "[data-follow-read-error]")?.dyn_into()?,
            retry: element(&root, "[data-follow-retry]")?.dyn_into()?,
            english,
            transport: transport.clone(),
            asset,
            version,
            following: Cell::default(),
            writing: Cell::default(),
            mutation: RefCell::default(),
            lifetime: AbortController::new()?,
        });
        view.saved
            .set_text_content(Some(view.text("已保存。", "Saved.")));
        view.retry
            .set_text_content(Some(view.text("重新读取关注状态", "Reload follow status")));
        view.controls();
        let target = Rc::downgrade(&view);
        let toggle = Listener::new(view.button.clone().into(), "click", move |_| {
            if let Some(view) = target.upgrade()
                && let Err(cause) = view.toggle()
            {
                view.show_write_error(&cause);
            }
        })?;
        let target = Rc::downgrade(&view);
        let retry = Listener::new(view.retry.clone().into(), "click", move |_| {
            if let Some(view) = target.upgrade() {
                view.refresh();
            }
        })?;
        view.refresh();
        Ok(Self {
            view,
            _listeners: [toggle, retry],
        })
    }
}

impl Drop for ResearchAssetFollow {
    fn drop(&mut self) {
        self.view.lifetime.abort();
    }
}
