//! Return addresses shared by the server redirect and the browser sign-in flow.
use form_urlencoded::{Serializer, parse};
use std::collections::HashMap;

pub(crate) const EXAMPLE_ENVIRONMENT: &str = "mathlib";

pub(crate) fn public_example_template(
    entry: &str,
    template: Option<&str>,
    environment: Option<&str>,
) -> Option<&'static str> {
    let expected = match entry {
        "statement" => "add-zero",
        "lean" => "polynomial",
        _ => return None,
    };
    let template_matches = template.is_none_or(|template| template == expected);
    // Published addition links predate the unified workbench environment.
    let environment_matches = environment.is_none_or(|environment| {
        environment == EXAMPLE_ENVIRONMENT || (entry == "statement" && environment == "standard")
    });
    (template_matches && environment_matches).then_some(expected)
}

pub fn query(search: &str) -> String {
    let mut params = HashMap::new();
    for (key, value) in parse(search.as_bytes()) {
        params.entry(key).or_insert(value);
    }
    let get = |key: &str| params.get(key).map(|v| v.as_ref()).unwrap_or("");
    let has = |key: &str| params.contains_key(key);
    let mut out = Serializer::new(String::new());
    let word = |s: &str| {
        s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
    };
    let record = |s: &str| (1..=128).contains(&s.len()) && word(s);
    let draft = |s: &str| record(s) && s.as_bytes()[0].is_ascii_alphanumeric();
    let identity = |s: &str| {
        (1..=200).contains(&s.len())
            && s.bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.' | b':' | b'-'))
    };
    let hex = |s: &str| {
        s.bytes()
            .all(|c| c.is_ascii_digit() || matches!(c, b'a'..=b'f'))
    };
    let dashed_hex = |s: &str| {
        s.bytes()
            .all(|c| c == b'-' || c.is_ascii_digit() || matches!(c, b'a'..=b'f'))
    };
    let run = |s: &str| (1..=36).contains(&s.len()) && dashed_hex(s);
    let uuid = |s: &str| s.len() == 36 && dashed_hex(s);
    let sha = |s: &str| s.len() == 64 && hex(s);
    let commit = |s: &str| matches!(s.len(), 40 | 64) && hex(s);
    let digits = |s: &str| (1..=13).contains(&s.len()) && s.bytes().all(|c| c.is_ascii_digit());
    macro_rules! keep {
        ($key:expr,$accept:expr) => {{
            let value = get($key);
            if !value.is_empty() && ($accept)(value) {
                out.append_pair($key, value);
            }
        }};
    }
    let dest = get("returnTo");
    if dest == "invite" {
        out.append_pair("returnTo", dest);
        keep!("invite", |s: &str| s.len() == 43 && word(s));
    } else if matches!(dest, "problem" | "library" | "workspace" | "theorems") {
        out.append_pair("returnTo", dest);
        keep!("run", run);
        keep!("project", record);
        keep!("task", identity);
        keep!("taskVersion", identity);
        keep!("commit", commit);
        for key in ["accountDraft", "draftVersion", "annotation", "feedback"] {
            keep!(key, record);
        }
        match dest {
            "problem" => {
                keep!("tab", |s| matches!(
                    s,
                    "overview"
                        | "route"
                        | "compare"
                        | "discussion"
                        | "outcomes"
                        | "stages"
                        | "brief"
                ));
                keep!("map", |s| matches!(s, "global" | "attempt"));
                keep!("compare", run);
                keep!("decision", identity);
                keep!("snapshot", sha);
                keep!("changeRecord", identity);
                keep!("at", |s: &str| digits(s) && !s.starts_with('0'));
                keep!("atState", sha);
            }
            "library" => {
                keep!("entry", record);
                keep!("version", identity);
                keep!("trial", record);
                keep!("action", |s| s == "bookmark");
                keep!("type", |s| matches!(s, "mathematics" | "agent" | "skill"));
                keep!("author", record);
                keep!("environment", |s| matches!(
                    s,
                    "all" | "target" | "standard" | "mathlib"
                ));
                keep!("mine", |s| s == "1");
                for (field, max) in [("q", 128), ("area", 200)] {
                    keep!(field, |s: &str| s.encode_utf16().count() <= max);
                }
            }
            "theorems" => {
                for key in ["id", "version", "revise", "reviewComment"] {
                    keep!(key, record);
                }
            }
            _ => {
                keep!("tab", |s| matches!(
                    s,
                    "inbox"
                        | "search"
                        | "usage"
                        | "brief"
                        | "collections"
                        | "drafts"
                        | "trials"
                        | "help"
                ));
                keep!("trial", record);
                keep!("asset", record);
                keep!("status", |s| matches!(
                    s,
                    "prepared" | "checking" | "passed" | "failed"
                ));
                keep!("inbox", |s| matches!(
                    s,
                    "all" | "pending" | "unread" | "decision" | "reply" | "progress"
                ));
                keep!("history", sha);
                keep!("kind", |s| matches!(
                    s,
                    "problem"
                        | "conversation"
                        | "lemma"
                        | "route"
                        | "library"
                        | "history"
                        | "decision"
                        | "stage"
                ));
                keep!("q", |s: &str| s.encode_utf16().count() <= 128);
                let offset = get("offset");
                if digits(offset)
                    && offset.len() <= 6
                    && let Ok(n @ 0..=100_000) = offset.parse::<u32>()
                {
                    out.append_pair("offset", &n.to_string());
                }
            }
        }
    } else {
        if run(get("run")) {
            keep!("run", run);
            keep!("view", |s| matches!(s, "route" | "source"));
            keep!("task", identity);
            keep!("taskVersion", identity);
            keep!("commit", commit);
            keep!("recovery", |s| matches!(
                s,
                "continue-checked"
                    | "ask-failed"
                    | "key"
                    | "retry"
                    | "budget"
                    | "tokens"
                    | "turns"
                    | "workers"
                    | "source"
                    | "task"
            ));
        } else if uuid(get("chat")) {
            keep!("chat", uuid);
            keep!("message", uuid);
        } else if has("researchAsset") && has("researchVersion") {
            let version = get("researchVersion");
            if record(get("researchAsset"))
                && (1..=64).contains(&version.len())
                && version.split('.').all(word)
            {
                out.append_pair("researchAsset", get("researchAsset"))
                    .append_pair("researchVersion", version);
                keep!("libraryReturn", uuid);
            }
        } else if has("accountDraft") {
            if draft(get("accountDraft")) {
                keep!("accountDraft", draft);
                keep!("draftVersion", draft);
            }
        } else if has("sharedDraft") {
            keep!("sharedDraft", draft);
        } else if has("budgetRun") {
            let n = get("budgetTokens");
            if run(get("budgetRun"))
                && digits(n)
                && n.parse::<u64>()
                    .is_ok_and(|n| (1..=1_000_000_000_000).contains(&n))
            {
                out.append_pair("budgetRun", get("budgetRun"))
                    .append_pair("budgetTokens", n);
                keep!("project", record);
            }
        } else if has("libraryTrial") && has("trialDigest") {
            if record(get("libraryTrial")) && sha(get("trialDigest")) {
                keep!("libraryTrial", record);
                keep!("trialDigest", sha);
            }
        } else if has("libraryProposal") && has("project") {
            if record(get("libraryProposal")) && record(get("project")) {
                keep!("libraryProposal", record);
                keep!("project", record);
            }
        } else if matches!(get("entry"), "lean" | "statement") {
            let entry = get("entry");
            let supplied = |key| params.get(key).map(|v| v.as_ref());
            if let Some(template) =
                public_example_template(entry, supplied("template"), supplied("environment"))
            {
                out.append_pair("entry", entry)
                    .append_pair("template", template)
                    .append_pair("environment", EXAMPLE_ENVIRONMENT);
            }
        } else {
            keep!("formalization", uuid);
        }
        keep!("fromClassic", draft);
        keep!("shareReturn", uuid);
    }
    keep!("lang", |s| matches!(s, "zh" | "en"));
    let query = out.finish();
    if query.is_empty() {
        query
    } else {
        format!("?{query}")
    }
}

#[cfg(any(target_arch = "wasm32", test))]
pub fn destination(search: &str) -> String {
    let search = search.strip_prefix('?').unwrap_or(search);
    if let Some(value) =
        parse(search.as_bytes()).find_map(|(key, value)| (key == "returnTo").then_some(value))
        && !value.is_empty()
        && !value.chars().any(|ch| ch == '\\' || ch.is_control())
    {
        let path = if value.starts_with("./") {
            value[1..].to_owned()
        } else if value.starts_with('/') {
            value.into_owned()
        } else {
            format!("/{value}")
        };
        if matches!(
            path.split(['?', '#']).next(),
            Some(
                "/" | "/index.html"
                    | "/people.html"
                    | "/theorems.html"
                    | "/library.html"
                    | "/formalize.html"
                    | "/formalization.html"
                    | "/explain.html"
                    | "/workspace.html"
                    | "/problem.html"
                    | "/practice.html"
                    | "/invite.html"
                    | "/community.html"
            )
        ) {
            return path;
        }
    }

    let query = query(search);
    if let Some(retained) = query.strip_prefix("?returnTo=") {
        let (page, rest) = retained.split_once('&').unwrap_or((retained, ""));
        if rest.is_empty() {
            format!("{page}.html")
        } else {
            format!("{page}.html?{rest}")
        }
    } else {
        format!("./{query}")
    }
}

#[cfg(test)]
mod tests {
    use super::{destination, query};

    #[test]
    fn canonicalizes_fixed_examples_on_login() {
        assert_eq!(
            query("entry=statement&environment=standard&lang=en&text=private"),
            "?entry=statement&template=add-zero&environment=mathlib&lang=en",
        );
        assert_eq!(query("entry=lean&template=private&lang=en"), "?lang=en",);
        assert_eq!(query("entry=lean&environment=standard"), "");
    }

    #[test]
    fn preserves_internal_targets_and_filters_legacy_queries() {
        assert_eq!(
            destination("?returnTo=%2Flibrary.html%3Fentry%3Dproof%23source"),
            "/library.html?entry=proof#source"
        );
        assert_eq!(
            destination("?returnTo=workspace&tab=drafts&unknown=hidden&lang=en"),
            "workspace.html?tab=drafts&lang=en"
        );
        assert_eq!(
            destination("?returnTo=%2F%2Fother.example&run=a123&view=source"),
            "./?run=a123&view=source"
        );
        assert_eq!(destination("?returnTo=%2Flibrary.html%5Cpath"), "./");
    }
}
