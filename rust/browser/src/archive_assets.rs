use crate::browser::Listener;
use js_sys::{Array, Error, Object, Promise, Reflect};
use std::{cell::RefCell, collections::HashMap, rc::Rc};
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::{JsFuture, future_to_promise, spawn_local};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Asset {
    Sources,
    Process,
    Reading,
}

impl Asset {
    fn registry(self) -> &'static str {
        match self {
            Self::Sources => "theoremosSources",
            Self::Process => "theoremosProcesses",
            Self::Reading => "theoremosReadingProcesses",
        }
    }

    fn path(self, root: &str, id: &str, version: &str) -> String {
        let file = match self {
            Self::Sources => format!("sources/{id}.js"),
            Self::Process => format!("process/{id}.js"),
            Self::Reading => format!("process/{id}-reading.js"),
        };
        let mut url = format!("{root}data/{file}");
        if !version.is_empty() {
            url.push_str("?v=");
            url.push_str(version);
        }
        url
    }

    fn loaded(self, id: &str) -> Option<JsValue> {
        let global = web_sys::window()?;
        let registry = Reflect::get(global.as_ref(), &self.registry().into()).ok()?;
        let value = Reflect::get(&registry, &id.into()).ok()?;
        value.is_object().then_some(value)
    }
}

type Requests = RefCell<HashMap<(Asset, String), Promise>>;

#[wasm_bindgen]
pub struct ArchiveAssets {
    root: String,
    requests: Rc<Requests>,
    english: bool,
}

#[wasm_bindgen]
impl ArchiveAssets {
    #[wasm_bindgen(constructor)]
    pub fn new(english: bool) -> Self {
        Self {
            root: if english { "../" } else { "" }.to_owned(),
            requests: Rc::default(),
            english,
        }
    }

    pub fn sources(&self, id: &str) -> Option<JsValue> {
        Asset::Sources.loaded(id)
    }

    pub fn process(&self, id: &str) -> Option<JsValue> {
        Asset::Process.loaded(id)
    }

    pub fn reading(&self, id: &str) -> Option<JsValue> {
        self.process(id).or_else(|| Asset::Reading.loaded(id))
    }

    pub fn load_sources(&self, id: &str) -> Promise {
        self.load(Asset::Sources, id, "")
    }

    pub fn load_process(&self, id: &str, version: Option<String>) -> Promise {
        match version {
            Some(version) => self.load(Asset::Process, id, &version),
            None => Promise::resolve(&JsValue::UNDEFINED),
        }
    }

    pub fn download_record(&self, id: String, record: Object, process_version: Option<String>) {
        let pending = Promise::all(&Array::of2(
            &self.load_sources(&id),
            &self.load_process(&id, process_version),
        ));
        let english = self.english;
        spawn_local(async move {
            let result = JsFuture::from(pending).await.and_then(|assets| {
                let assets = Array::from(&assets);
                crate::archive_export::download_record(&id, &record, &assets.get(0), &assets.get(1))
            });
            if result.is_err() {
                crate::archive_export::toast(if english {
                    "The source could not be loaded. You can use the original file link."
                } else {
                    "源码载入失败。可以通过原文件链接查看。"
                });
            }
        });
    }

    pub fn load_reading(
        &self,
        id: &str,
        process_version: Option<String>,
        reading_version: Option<String>,
    ) -> Promise {
        if let Some(value) = self.reading(id) {
            return Promise::resolve(&value);
        }
        let Some(version) = reading_version.filter(|version| !version.is_empty()) else {
            return self.load_process(id, process_version);
        };
        let projection = self.load(Asset::Reading, id, &version);
        let assets = Self {
            root: self.root.clone(),
            requests: self.requests.clone(),
            english: self.english,
        };
        let id = id.to_owned();
        future_to_promise(async move {
            match JsFuture::from(projection).await {
                Ok(value) => Ok(value),
                // Older archives can read the complete process without a reading projection.
                Err(_) => JsFuture::from(assets.load_process(&id, process_version)).await,
            }
        })
    }
}

impl ArchiveAssets {
    fn load(&self, asset: Asset, id: &str, version: &str) -> Promise {
        if let Some(value) = asset.loaded(id) {
            return Promise::resolve(&value);
        }
        let key = (asset, id.to_owned());
        if let Some(pending) = self.requests.borrow().get(&key) {
            return pending.clone();
        }
        let url = asset.path(&self.root, id, version);
        let requests = self.requests.clone();
        let request_key = key.clone();
        // Generated classic scripts also work on archive pages opened from disk.
        let pending = future_to_promise(async move {
            let result = load_script(&url).await.and_then(|()| {
                asset.loaded(&request_key.1).ok_or_else(|| {
                    Error::new(&format!("Missing archive data after loading {url}")).into()
                })
            });
            requests.borrow_mut().remove(&request_key);
            result
        });
        self.requests.borrow_mut().insert(key, pending.clone());
        pending
    }
}

pub(crate) async fn load_script(url: &str) -> Result<(), JsValue> {
    let document = web_sys::window()
        .and_then(|window| window.document())
        .ok_or_else(|| Error::new("Archive page has no document"))?;
    let script = document.create_element("script")?;
    script.set_attribute("src", url)?;
    let result = load_element(&document, &script, url).await;
    script.remove();
    result
}

pub(crate) async fn load_element(
    document: &web_sys::Document,
    element: &web_sys::Element,
    url: &str,
) -> Result<(), JsValue> {
    let head = document
        .query_selector("head")?
        .ok_or_else(|| Error::new("Archive page has no head"))?;
    let mut listeners = None;
    let completion = Promise::new(&mut |resolve, reject| {
        let load = Listener::new(element.clone().into(), "load", move |_| {
            let _ = resolve.call0(&JsValue::UNDEFINED);
        });
        let error = Error::new(&format!("Could not load archive asset {url}"));
        let fail = Listener::new(element.clone().into(), "error", move |_| {
            let _ = reject.call1(&JsValue::UNDEFINED, &error);
        });
        listeners = Some(load.and_then(|load| fail.map(|fail| (load, fail))));
    });
    let _listeners = listeners.expect("Promise executor runs synchronously")?;
    head.append_child(element)?;
    JsFuture::from(completion).await.map(|_| ())
}
