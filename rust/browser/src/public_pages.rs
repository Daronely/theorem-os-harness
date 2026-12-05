use wasm_bindgen::prelude::*;

#[wasm_bindgen(start)]
pub fn mount_public_page() -> Result<(), JsValue> {
    let Some(document) = web_sys::window().and_then(|window| window.document()) else {
        return Ok(());
    };
    let Some(page) = document
        .body()
        .and_then(|body| body.get_attribute("data-public-page"))
    else {
        return Ok(());
    };
    match page.as_str() {
        "landing" => crate::landing::mount_landing(),
        "feedback" => {
            crate::mount_language_links()?;
            crate::public_feedback::mount_public_feedback()
        }
        "legal" => {
            crate::mount_language_links()?;
            if let Some(root) = document.document_element() {
                root.set_attribute("data-legal-ready", "true")?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}
