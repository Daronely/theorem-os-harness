use js_sys::{Error, Function};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::Storage;

/// Draft keys belong to a single account within the current tab.
#[wasm_bindgen]
pub struct OwnedDrafts {
    storage: Function,
    owner_key: String,
    keys: Box<[String]>,
    owner: Option<String>,
}

#[wasm_bindgen]
impl OwnedDrafts {
    #[wasm_bindgen(constructor)]
    pub fn new(storage: Function, owner_key: String, keys: Box<[String]>) -> Self {
        Self {
            storage,
            owner_key,
            keys,
            owner: None,
        }
    }

    pub fn bind(&mut self, owner: String) {
        // A failed storage operation leaves editing available in the page.
        let _ = self.bind_storage(&owner);
        self.owner = Some(owner);
    }

    pub fn clear(&mut self) {
        self.owner = None;
        // Attempt every key even if an individual removal fails.
        for key in self.keys.iter().chain(std::iter::once(&self.owner_key)) {
            let _ = self.remove_item(key);
        }
    }

    #[wasm_bindgen(js_name = getItem)]
    pub fn get_item(&self, key: &str) -> Result<Option<String>, JsValue> {
        match self.owned_storage()? {
            Some(storage) => storage.get_item(key),
            None => Ok(None),
        }
    }

    #[wasm_bindgen(js_name = setItem)]
    pub fn set_item(&self, key: &str, value: &str) -> Result<(), JsValue> {
        self.owned_storage()?
            .ok_or_else(|| Error::new("Draft owner unavailable"))?
            .set_item(key, value)
    }

    #[wasm_bindgen(js_name = removeItem)]
    pub fn remove_item(&self, key: &str) -> Result<(), JsValue> {
        self.storage()?.remove_item(key)
    }
}

impl OwnedDrafts {
    fn storage(&self) -> Result<Storage, JsValue> {
        // In production this retrieves the tab's sessionStorage on demand. Tests can
        // provide a plain storage object with the same methods.
        self.storage
            .call0(&JsValue::UNDEFINED)
            .map(JsCast::unchecked_into)
    }

    fn bind_storage(&self, owner: &str) -> Result<(), JsValue> {
        let storage = self.storage()?;
        if storage.get_item(&self.owner_key)?.as_deref() != Some(owner) {
            for key in &self.keys {
                storage.remove_item(key)?;
            }
            // Publish the new owner only after the old and unbound drafts were removed.
            storage.set_item(&self.owner_key, owner)?;
        }
        Ok(())
    }

    fn owned_storage(&self) -> Result<Option<Storage>, JsValue> {
        let Some(owner) = self.owner.as_deref().filter(|owner| !owner.is_empty()) else {
            return Ok(None);
        };
        let storage = self.storage()?;
        let stored_owner = storage.get_item(&self.owner_key)?;
        Ok((stored_owner.as_deref() == Some(owner)).then_some(storage))
    }
}
