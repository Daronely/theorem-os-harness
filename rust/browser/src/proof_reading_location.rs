fn valid_position(anchor: &str, sha: &str) -> bool {
    if anchor.len() > 200
        || sha.len() != 64
        || !sha
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    {
        return false;
    }
    if let Some(step) = anchor.strip_prefix("proof-derivation-") {
        !step.is_empty()
            && step
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
    } else {
        let ordinal = anchor
            .strip_prefix("proof-source-target-")
            .or_else(|| anchor.strip_prefix("proof-source-helper-"));
        ordinal.is_some_and(|ordinal| {
            matches!(ordinal.as_bytes().first(), Some(b'1'..=b'9'))
                && ordinal.bytes().all(|byte| byte.is_ascii_digit())
        })
    }
}

#[cfg(target_arch = "wasm32")]
pub(crate) use wasm::{
    archive_reading_return, focused_problem_href, read_position, theorem_directory_return_js,
};

#[cfg(target_arch = "wasm32")]
mod wasm {
    use super::valid_position;
    use js_sys::{Object, Reflect};
    use wasm_bindgen::prelude::*;
    use web_sys::{Url, UrlSearchParams};

    #[wasm_bindgen]
    pub fn focused_problem_href(href: &str, anchor: &str) -> Result<String, JsValue> {
        let (prefix, query) = href.split_once('?').unwrap_or((href, ""));
        let parameters = UrlSearchParams::new_with_str(query)?;
        parameters.set("archiveFocus", anchor);
        Ok(format!("{prefix}?{}", String::from(parameters.to_string())))
    }

    pub(crate) fn read_position(parameters: &UrlSearchParams) -> Option<(String, String)> {
        let anchor = parameters.get("reading")?;
        let sha = parameters.get("readingSha")?;
        valid_position(&anchor, &sha).then_some((anchor, sha))
    }

    #[wasm_bindgen]
    pub fn read_proof_reading_position(parameters: &UrlSearchParams) -> Result<JsValue, JsValue> {
        let Some((anchor, sha)) = read_position(parameters) else {
            return Ok(JsValue::UNDEFINED);
        };
        let position = Object::new();
        Reflect::set(&position, &"anchor".into(), &anchor.into())?;
        Reflect::set(&position, &"proofSha".into(), &sha.into())?;
        Ok(position.into())
    }

    fn return_destination(value: Option<&str>, current: &Url) -> Option<Url> {
        let value = value.filter(|value| !value.is_empty())?;
        let destination = Url::new_with_base(value, &current.href()).ok()?;
        (destination.origin() == current.origin()
            && destination.username().is_empty()
            && destination.password().is_empty())
        .then_some(destination)
    }

    #[wasm_bindgen(js_name = theorem_directory_return)]
    pub fn theorem_directory_return_js(
        value: Option<String>,
        current_href: &str,
    ) -> Option<String> {
        theorem_directory_return(value.as_deref(), current_href)
    }

    fn theorem_directory_return(value: Option<&str>, current_href: &str) -> Option<String> {
        let current = Url::new(current_href).ok()?;
        let destination = return_destination(value, &current)?;
        let relative = if current.pathname().ends_with("/en/archive.html") {
            "../../theorems.html"
        } else {
            "../theorems.html"
        };
        let directory = Url::new_with_base(relative, &current.href()).ok()?;
        if destination.pathname() != directory.pathname()
            || destination.search_params().get("collection").as_deref() != Some("solved")
        {
            return None;
        }
        Some(format!(
            "{}{}{}",
            destination.pathname(),
            destination.search(),
            destination.hash()
        ))
    }

    #[wasm_bindgen(js_name = archive_reading_return)]
    pub fn archive_reading_return_js(
        value: Option<String>,
        proof_id: &str,
        current_href: &str,
        proof_sha: &str,
    ) -> Option<String> {
        archive_reading_return(value.as_deref(), proof_id, current_href, proof_sha)
    }

    pub(crate) fn archive_reading_return(
        value: Option<&str>,
        proof_id: &str,
        current_href: &str,
        proof_sha: &str,
    ) -> Option<String> {
        let current = Url::new(current_href).ok()?;
        let destination = return_destination(value, &current)?;
        if !matches!(
            destination.pathname().as_str(),
            "/classics/archive.html" | "/classics/en/archive.html"
        ) {
            return None;
        }
        let hash = destination.hash();
        let original =
            UrlSearchParams::new_with_str(hash.strip_prefix('#').unwrap_or(&hash)).ok()?;
        if original.get("proof").as_deref() != Some(proof_id)
            || original.get("tab").as_deref() != Some("reading")
        {
            return None;
        }
        let parameters = UrlSearchParams::new().ok()?;
        parameters.set("proof", proof_id);
        parameters.set("tab", "reading");
        parameters.set("status", "verified");
        if let Some((anchor, sha)) = read_position(&original).filter(|(_, sha)| sha == proof_sha) {
            parameters.set("reading", &anchor);
            parameters.set("readingSha", &sha);
        }
        if let Some(directory) =
            theorem_directory_return(original.get("return").as_deref(), &destination.href())
        {
            parameters.set("return", &directory);
        }
        destination.set_search("");
        destination.set_hash(&String::from(parameters.to_string()));
        Some(destination.href())
    }
}

#[cfg(test)]
mod tests {
    use super::valid_position;

    #[test]
    fn a_reading_position_requires_a_bounded_anchor_and_an_exact_digest() {
        let sha = "abcdef0123456789".repeat(4);
        let longest_step = format!("proof-derivation-{}", "s".repeat(183));
        for anchor in [
            "proof-derivation-label_and-extend",
            "proof-source-target-2",
            "proof-source-helper-17",
            &longest_step,
        ] {
            assert!(valid_position(anchor, &sha), "{anchor}");
        }
        for anchor in [
            "global-review",
            "proof-source-target-02",
            "proof-source-helper-0",
            "proof-source-helper-1x",
            "proof-derivation-",
            "proof-derivation-../../other",
            "proof-derivation-数学",
            &format!("{longest_step}s"),
        ] {
            assert!(!valid_position(anchor, &sha), "{anchor}");
        }
        assert!(!valid_position("proof-source-target-1", &sha[..63]));
        assert!(!valid_position(
            "proof-source-target-1",
            &sha.to_uppercase()
        ));
    }
}
