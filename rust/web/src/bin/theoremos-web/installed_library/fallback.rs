//! Search display for catalogs that do not have the built-in interface index.
#[path = "../../../../../shared/installed_library_math.rs"]
mod mathematics;

use serde_json::{Value, json};
use theoremos_library::author::Entry;

pub(super) fn interface(entry: &Entry) -> (String, Value) {
    let view = mathematics::interface(&entry.name, &entry.kind, &entry.ty, None, "", &[]);
    let (zh, en) = view.summary();
    (
        view.search_text(&entry.name, &entry.ty, &entry.description, "", ""),
        json!({"zh":zh,"en":en}),
    )
}
