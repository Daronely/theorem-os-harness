use crate::browser::Listener;
use js_sys::{Array, Function, Object, Promise, Reflect};
use std::cell::Cell;
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{
    Blob, BlobPropertyBag, Document, HtmlAnchorElement, HtmlElement, HtmlTextAreaElement, Url,
};

thread_local! {
    static TOAST_SEQUENCE: Cell<u32> = const { Cell::new(0) };
}

fn document() -> Result<Document, JsValue> {
    web_sys::window()
        .and_then(|window| window.document())
        .ok_or_else(|| JsValue::from_str("Missing archive document"))
}

pub(crate) fn toast(message: &str) {
    let Some(window) = web_sys::window() else {
        return;
    };
    let Some(target) = window
        .document()
        .and_then(|document| document.get_element_by_id("toast"))
        .and_then(|element| element.dyn_into::<HtmlElement>().ok())
    else {
        return;
    };
    target.set_text_content(Some(message));
    target.set_hidden(false);
    let sequence = TOAST_SEQUENCE.with(|current| {
        let next = current.get().wrapping_add(1);
        current.set(next);
        next
    });
    let hide = Closure::once_into_js(move || {
        if TOAST_SEQUENCE.get() == sequence {
            target.set_hidden(true);
        }
    });
    let _ =
        window.set_timeout_with_callback_and_timeout_and_arguments_0(hide.unchecked_ref(), 2400);
}

fn clipboard_fallback(value: &str) -> Result<bool, JsValue> {
    let document = document()?;
    let field = document
        .create_element("textarea")?
        .dyn_into::<HtmlTextAreaElement>()?;
    field.set_value(value);
    field.style().set_property("position", "fixed")?;
    field.style().set_property("opacity", "0")?;
    let command: Function = Reflect::get(document.as_ref(), &"execCommand".into())?.dyn_into()?;
    let body = document.body().ok_or("Missing archive body")?;
    body.append_child(&field)?;
    field.select();
    let result = command.call1(document.as_ref(), &"copy".into());
    field.remove();
    Ok(result?.as_bool() == Some(true))
}

fn write_clipboard(value: &str) -> Result<Option<Promise>, JsValue> {
    let window = web_sys::window().ok_or("Missing archive window")?;
    let clipboard = window.navigator().clipboard();
    if clipboard.is_null() || clipboard.is_undefined() {
        return Ok(None);
    }
    let write = Reflect::get(clipboard.as_ref(), &"writeText".into())?;
    if !write.is_function() {
        return Ok(None);
    }
    let value = write
        .unchecked_into::<Function>()
        .call1(clipboard.as_ref(), &value.into())?;
    Ok(Some(Promise::resolve(&value)))
}

fn copied_notice(copied: bool, english: bool) {
    toast(match (copied, english) {
        (true, true) => "Copied",
        (true, false) => "已复制",
        (false, true) => "Copy failed. Check the clipboard permission of your browser.",
        (false, false) => "复制失败，请检查浏览器剪贴板权限",
    });
}

#[wasm_bindgen]
pub fn copy_archive_text(value: &str, english: bool) {
    // Start copy during the click so browsers can use its transient activation.
    match write_clipboard(value) {
        Ok(Some(pending)) => spawn_local(async move {
            copied_notice(JsFuture::from(pending).await.is_ok(), english);
        }),
        Ok(None) => copied_notice(clipboard_fallback(value).unwrap_or(false), english),
        Err(_) => copied_notice(false, english),
    }
}

#[wasm_bindgen]
pub fn download_archive_text(name: &str, content: &str, mime: &str) -> Result<(), JsValue> {
    let document = document()?;
    let link = document
        .create_element("a")?
        .dyn_into::<HtmlAnchorElement>()?;
    // The generated link handles its own click while the archive's click handler is running.
    let _click = Listener::new(link.clone().into(), "click", |event| {
        event.stop_propagation()
    })?;
    let body = document.body().ok_or("Missing archive body")?;
    let window = web_sys::window().ok_or("Missing archive window")?;
    let parts = Array::of1(&content.into());
    let options = BlobPropertyBag::new();
    options.set_type(mime);
    let blob = Blob::new_with_str_sequence_and_options(&parts, &options)?;
    let url = Url::create_object_url_with_blob(&blob)?;
    link.set_href(&url);
    link.set_download(name);
    let result = body.append_child(&link);
    if result.is_ok() {
        link.click();
        link.remove();
    }
    let revoke = Closure::once_into_js(move || {
        let _ = Url::revoke_object_url(&url);
    });
    window.set_timeout_with_callback_and_timeout_and_arguments_0(revoke.unchecked_ref(), 1000)?;
    result.map(|_| ())
}

pub(crate) fn download_record(
    id: &str,
    record: &Object,
    sources: &JsValue,
    process: &JsValue,
) -> Result<(), JsValue> {
    let export = Object::assign(&Object::new(), record);
    Reflect::delete_property(&export, &"excerpt".into())?;
    if process.is_object() {
        let process = Object::assign(&Object::new(), process.unchecked_ref());
        Reflect::delete_property(&process, &"sourceRoute".into())?;
        Reflect::set(&export, &"process".into(), &process)?;
    }
    let files: Array = Reflect::get(record, &"sources".into())?.dyn_into()?;
    let full_files = Array::new();
    for file in files.iter() {
        let file = Object::assign(&Object::new(), file.unchecked_ref());
        let name = Reflect::get(&file, &"name".into())?;
        let code = Reflect::get(sources, &name)?
            .as_string()
            .unwrap_or_default();
        Reflect::set(&file, &"code".into(), &code.into())?;
        full_files.push(&file);
    }
    Reflect::set(&export, &"sources".into(), &full_files)?;
    let json = js_sys::JSON::stringify_with_replacer_and_space(&export, &JsValue::NULL, &2.into())?;
    download_archive_text(
        &format!("{id}.json"),
        &String::from(json),
        "application/json",
    )
}
