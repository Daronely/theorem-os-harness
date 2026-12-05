use crate::{archive_assets::load_script, browser::Listener};
use js_sys::{Error, Function, Promise, Reflect};
use std::{cell::RefCell, rc::Rc};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::{JsFuture, future_to_promise, spawn_local};
use web_sys::{AbortController, Element};

thread_local! {
    static CURRENT: RefCell<Option<Rc<Figures>>> = const { RefCell::new(None) };
    static PENDING: RefCell<Option<Promise>> = const { RefCell::new(None) };
}

struct Figures {
    root: Element,
    items: Vec<Element>,
    url: String,
    controls: RefCell<Option<AbortController>>,
    retries: RefCell<Vec<Listener>>,
}

impl Drop for Figures {
    fn drop(&mut self) {
        if let Some(controls) = self.controls.get_mut().take() {
            controls.abort();
        }
    }
}

fn renderer() -> Result<Function, JsValue> {
    Reflect::get(&js_sys::global(), &"theoremosBindProofFigures".into())?
        .dyn_into::<Function>()
        .map_err(|_| Error::new("Missing mathematical figures").into())
}

fn load_renderer(url: &str) -> Promise {
    if let Ok(bind) = renderer() {
        return Promise::resolve::<JsValue>(bind.as_ref());
    }
    PENDING.with_borrow_mut(|pending| {
        pending
            .get_or_insert_with(|| {
                let url = url.to_owned();
                future_to_promise(async move {
                    let result = load_script(&url).await.and_then(|()| renderer());
                    PENDING.with_borrow_mut(|pending| *pending = None);
                    result.map(Into::into)
                })
            })
            .clone()
    })
}

impl Figures {
    fn bind(self: &Rc<Self>) {
        let _ = self
            .root
            .set_attribute("data-proof-figures-state", "loading");
        for item in &self.items {
            let _ = item.set_attribute("aria-busy", "true");
            if let Ok(Some(button)) = item.query_selector("[data-proof-figure-retry]") {
                button.remove();
            }
        }
        // Retain the retry listener until its current callback returns.
        let old_retries = self.retries.take();
        let request = load_renderer(&self.url);
        let figures = Rc::downgrade(self);
        spawn_local(async move {
            drop(old_retries);
            let result = JsFuture::from(request).await;
            let Some(figures) = figures.upgrade() else {
                return;
            };
            let result = result.and_then(|bind| {
                let controller = AbortController::new()?;
                let bind: Function = bind.unchecked_into();
                if let Err(error) =
                    bind.call2(&JsValue::UNDEFINED, &figures.root, &controller.signal())
                {
                    controller.abort();
                    return Err(error);
                }
                figures.controls.replace(Some(controller));
                Ok(())
            });
            let state = if result.is_ok() { "ready" } else { "failed" };
            let _ = figures
                .root
                .set_attribute("data-proof-figures-state", state);
            for item in &figures.items {
                let _ = item.remove_attribute("aria-busy");
                if result.is_err() {
                    let _ = figures.add_retry(item);
                }
            }
        });
    }

    fn add_retry(self: &Rc<Self>, item: &Element) -> Result<(), JsValue> {
        let document = item
            .owner_document()
            .ok_or_else(|| Error::new("Figure has no document"))?;
        let button = document.create_element("button")?;
        button.set_attribute("type", "button")?;
        button.set_attribute("data-proof-figure-retry", "")?;
        button.set_text_content(Some(
            if item.get_attribute("data-locale").as_deref() == Some("en") {
                "Retry interactive controls"
            } else {
                "重新加载图示交互"
            },
        ));
        let figures = Rc::downgrade(self);
        let listener = Listener::new(button.clone().into(), "click", move |_| {
            if let Some(figures) = figures.upgrade() {
                figures.bind();
            }
        })?;
        item.append_child(&button)?;
        self.retries.borrow_mut().push(listener);
        Ok(())
    }
}

#[wasm_bindgen]
pub fn mount_archive_figures(url: String) -> Result<(), JsValue> {
    let Some(document) = web_sys::window().and_then(|window| window.document()) else {
        return Ok(());
    };
    let root = document.query_selector("[data-proof-walkthrough]")?;
    CURRENT.with_borrow_mut(|current| {
        if current
            .as_ref()
            .is_some_and(|figures| Some(&figures.root) == root.as_ref())
        {
            return Ok(());
        }
        current.take();
        let Some(root) = root else {
            return Ok(());
        };
        let nodes = root.query_selector_all("[data-proof-figure]")?;
        let items: Vec<_> = (0..nodes.length())
            .filter_map(|index| nodes.item(index)?.dyn_into().ok())
            .collect();
        if items.is_empty() {
            return Ok(());
        }
        let figures = Rc::new(Figures {
            root,
            items,
            url,
            controls: RefCell::default(),
            retries: RefCell::default(),
        });
        figures.bind();
        *current = Some(figures);
        Ok(())
    })
}
