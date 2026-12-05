use js_sys::{Error, Reflect};
use std::cell::RefCell;
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::JsFuture;
use web_sys::{AbortSignal, Headers, RequestCache, RequestCredentials, RequestInit, Response};

mod feeds;
mod join;
mod shell;
mod task;
mod task_list;

#[derive(Default)]
struct Session {
    csrf: RefCell<String>,
}

impl Session {
    async fn request(
        &self,
        route: &str,
        body: Option<&str>,
        signal: Option<&AbortSignal>,
    ) -> Result<JsValue, JsValue> {
        let headers = Headers::new()?;
        headers.set("Accept", "application/json")?;
        let options = RequestInit::new();
        options.set_cache(RequestCache::NoStore);
        options.set_credentials(RequestCredentials::SameOrigin);
        options.set_headers_headers(&headers);
        options.set_signal(signal);
        if let Some(body) = body {
            headers.set("Content-Type", "application/json")?;
            headers.set("X-CSRF-Token", &self.csrf.borrow())?;
            options.set_method("POST");
            options.set_body_opt_str(Some(body));
        }
        let response: Response = JsFuture::from(window().fetch_with_str_and_init(route, &options))
            .await?
            .dyn_into()?;
        let body = JsFuture::from(response.json()?)
            .await
            .unwrap_or_else(|_| js_sys::Object::new().into());
        if !response.ok() {
            let message = Reflect::get(&body, &"error".into())
                .ok()
                .and_then(|value| value.as_string())
                .unwrap_or_else(|| format!("HTTP {}", response.status()));
            return Err(Error::new(&message).into());
        }
        Ok(body)
    }
}

fn window() -> web_sys::Window {
    web_sys::window().expect("community workspace needs a browser window")
}
