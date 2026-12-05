use serde::{Deserialize, Serialize};
use wasm_bindgen::prelude::*;
use web_sys::{UrlSearchParams, Window};

const PREFIX: &str = "theorem-os.share-return.";

fn address_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_')
}

pub(super) fn public_token(value: &str) -> bool {
    value.len() == 32 && value.bytes().all(address_byte)
}

pub(super) fn reading_id(value: &str) -> bool {
    value.len() <= 128
        && value
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
        && value.bytes().all(address_byte)
}

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Action {
    Bookmark,
    Prepare,
}

impl Action {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "bookmark" => Some(Self::Bookmark),
            "prepare" => Some(Self::Prepare),
            _ => None,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Bookmark => "bookmark",
            Self::Prepare => "prepare",
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct ReturnContext {
    #[serde(skip_serializing_if = "Option::is_none")]
    token: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reading_id: Option<String>,
    action: Action,
    language: String,
}

fn nonce(params: &UrlSearchParams) -> Option<String> {
    params.get("shareReturn").filter(|value| {
        value.len() == 36
            && value
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte) || byte == b'-')
    })
}

pub(super) fn query(params: &UrlSearchParams) -> String {
    String::from(params.to_string())
}

pub(super) fn login_link(
    window: &Window,
    token: Option<&str>,
    reading: Option<&str>,
    action: Action,
    language: &str,
) -> Result<String, JsValue> {
    if !token.is_some_and(public_token) && !reading.is_some_and(reading_id) {
        return Err(JsValue::from_str("share_return_invalid"));
    }
    let storage = window.session_storage()?.ok_or(JsValue::UNDEFINED)?;
    let nonce = window.crypto()?.random_uuid();
    let context = serde_json::to_string(&ReturnContext {
        token: token.map(str::to_owned),
        reading_id: reading.map(str::to_owned),
        action,
        language: language.to_owned(),
    })
    .map_err(|_| JsValue::UNDEFINED)?;
    // Only the tab-local nonce travels through login. The capability stays in the URL fragment.
    storage.set_item(&format!("{PREFIX}{nonce}"), &context)?;
    Ok(format!("login.html?shareReturn={nonce}&lang={language}"))
}

#[wasm_bindgen]
pub fn share_login_destination(search: &str) -> Option<String> {
    let window = web_sys::window()?;
    let incoming = UrlSearchParams::new_with_str(search).ok()?;
    let nonce = nonce(&incoming)?;
    let storage = window.session_storage().ok()??;
    let context = storage.get_item(&format!("{PREFIX}{nonce}")).ok()??;
    let context: ReturnContext = serde_json::from_str(&context).ok()?;
    if !matches!(context.language.as_str(), "zh" | "en") {
        return None;
    }
    let language = incoming
        .get("lang")
        .filter(|value| matches!(value.as_str(), "zh" | "en"))
        .unwrap_or(context.language);
    let mut destination = format!(
        "share.html?action={}&lang={language}&shareReturn={nonce}",
        context.action.as_str()
    );
    if let Some(token) = context.token.filter(|value| public_token(value)) {
        destination.push('#');
        destination.push_str(&token);
    } else if let Some(reading) = context.reading_id.filter(|value| reading_id(value)) {
        destination.push_str("&reading=");
        destination.push_str(&reading);
    } else {
        return None;
    }
    Some(destination)
}

pub(super) fn finish(window: &Window) -> Result<(), JsValue> {
    let location = window.location();
    let params = UrlSearchParams::new_with_str(&location.search()?)?;
    if !params.has("shareReturn") {
        return Ok(());
    }
    if let Some(nonce) = nonce(&params)
        && let Ok(Some(storage)) = window.session_storage()
    {
        let _ = storage.remove_item(&format!("{PREFIX}{nonce}"));
    }
    // Keep a pending return through login reloads and locale changes. Clear it on the share page.
    params.delete("shareReturn");
    let mut address = location.pathname()?;
    let rest = query(&params);
    if !rest.is_empty() {
        address.push('?');
        address.push_str(&rest);
    }
    address.push_str(&location.hash()?);
    window
        .history()?
        .replace_state_with_url(&JsValue::NULL, "", Some(&address))
}
