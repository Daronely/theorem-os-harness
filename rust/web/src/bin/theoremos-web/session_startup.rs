//! Read the workbench configuration and restore existing session records in Rust.
use super::{Auth, Session, Sessions, Settings, digest, hex_id, record};
use crate::{ErrBox, run_queue};
use serde_json::{Value, json};
use std::{collections::HashSet, env, fs, io, path::Path};
use theoremos_library::{io as files, lean_task};

fn setting(name: &str) -> Option<String> {
    env::var(name).ok().filter(|value| !value.is_empty())
}

fn integer(name: &str, default: u64, min: u64, max: u64) -> Result<u64, ErrBox> {
    match setting(name) {
        None => Ok(default),
        Some(raw) => raw
            .trim()
            .parse()
            .ok()
            .filter(|number| (min..=max).contains(number))
            .ok_or_else(|| format!("Invalid integer for {name}.").into()),
    }
}

fn addresses(name: &str) -> Result<HashSet<String>, ErrBox> {
    setting(name)
        .unwrap_or_default()
        .split(',')
        .filter(|value| !value.trim().is_empty())
        .map(|value| {
            super::auth::normalize(&json!(value), true)
                .map_err(|_| format!("Invalid email address in {name}.").into())
        })
        .collect()
}

fn context(
    data: &Path,
    worker_image: &str,
    terms: Option<String>,
    auth: Option<&Auth>,
) -> Result<Value, ErrBox> {
    let mut context: Value =
        serde_json::from_str(include_str!("../../../workbench-defaults.json"))?;
    for environment in context["base"]["environments"].as_array_mut().unwrap() {
        let trusted = lean_task::current_environment(environment["id"].as_str().unwrap()).unwrap();
        for field in ["toolchain", "mathlibRevision"] {
            if let Some(value) = trusted.get(field) {
                environment[field] = value.clone();
            }
        }
    }
    context["dataRoot"] = json!(data.to_str().ok_or("Invalid workbench data path.")?);
    context["workerImage"] = json!(worker_image);
    let key = setting("THEOREMOS_WEB_KEY_SECRET").map(|value| value.trim().to_owned());
    let key = key.as_deref().filter(|key| !key.is_empty());
    if let Some(key) = key
        && (auth.is_none() || key.len() != 64 || !key.bytes().all(|byte| byte.is_ascii_hexdigit()))
    {
        return Err("THEOREMOS_WEB_KEY_SECRET requires email login and 64 hex digits.".into());
    }
    context["vault"] = json!(key.is_some());
    if let Some(auth) = auth {
        if let Some(terms) = terms {
            context["base"]["termsVersion"] = json!(terms);
        }
        if auth.signup == "open" {
            context["base"]["signup"] = json!("open");
        }
        context["quota"] = json!({
            "windowHours":integer("THEOREMOS_WEB_QUOTA_WINDOW_HOURS",24,1,24 * 30)?,
            "runs":integer("THEOREMOS_WEB_QUOTA_RUNS",30,0,10_000)?,
            "formalizations":integer("THEOREMOS_WEB_QUOTA_FORMALIZATIONS",8,0,10_000)?,
            "explanations":integer("THEOREMOS_WEB_QUOTA_EXPLANATIONS",4,0,10_000)?,
        });
    }
    Ok(context)
}

fn sample(context: &mut Value) -> Option<Box<Value>> {
    let saved = record(Path::new("apps/web/sample/run.json")).ok()??;
    if saved["schema"] != "theorem-os.web-sample.v1"
        || saved["run"]["id"] != crate::run_reads::SAMPLE
        || !saved["observations"].is_array()
        || !saved["events"].is_array()
    {
        return None;
    }
    let title = saved["run"]["title"].as_str()?;
    context["base"]["sample"] = json!({"id":crate::run_reads::SAMPLE,"title":title});
    Some(Box::new(saved))
}

fn restore(data: &Path) -> Result<Vec<Session>, ErrBox> {
    let entries = match fs::read_dir(data.join("sessions")) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
        Err(error) => return Err(error.into()),
    };
    let mut sessions = Vec::new();
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name();
        let Some(id) = name
            .to_str()
            .and_then(|name| name.strip_suffix(".json"))
            .filter(|name| hex_id(name))
        else {
            continue;
        };
        let Some(value) = record(&entry.path())
            .map_err(|error| io::Error::other(format!("Cannot read session: {error:?}")))?
        else {
            continue;
        };
        let session: Session =
            serde_json::from_value(value).map_err(|_| "Invalid saved session.")?;
        if !hex_id(&session.id) || !hex_id(&session.csrf) || digest(&session.id) != id {
            return Err("Saved session identity does not match its filename.".into());
        }
        sessions.push(session);
    }
    Ok(sessions)
}

impl Sessions {
    pub(super) fn install(&mut self, mut settings: Settings, sessions: Vec<Session>) {
        if let Some(providers) = &self.providers {
            settings.context["base"]["providers"] = providers.public();
            if let Some(urls) = providers.account_urls() {
                settings.context["accountUrls"] = urls;
            }
            if let Some(ids) = providers.admin_key_ids() {
                settings.context["adminKeyIds"] = ids;
            }
        }
        self.operations = None;
        self.research = run_queue::Queue::new(std::mem::take(&mut settings.research_queue));
        self.settings = Some(settings);
        self.active = sessions.into_iter().map(|s| (s.id.clone(), s)).collect();
    }

    pub(crate) fn start_native(
        &mut self,
        data: &Path,
        worker_image: &str,
        gated: bool,
        loopback: bool,
    ) -> Result<(), ErrBox> {
        let persistent = setting("THEOREMOS_WEB_DATA_ROOT").is_some();
        let signup = setting("THEOREMOS_WEB_SIGNUP").unwrap_or_else(|| "allowlist".into());
        if !matches!(signup.as_str(), "allowlist" | "open") || (signup == "open" && !gated) {
            return Err("Invalid THEOREMOS_WEB_SIGNUP for the authentication mode.".into());
        }
        let terms = setting("THEOREMOS_WEB_TERMS_VERSION")
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty())
            .or_else(|| (signup == "open").then(|| "2026-11-07".into()));
        if terms.as_deref().is_some_and(|value| {
            value.len() > 32
                || !value
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
        }) {
            return Err("Invalid THEOREMOS_WEB_TERMS_VERSION.".into());
        }
        let admins = addresses("THEOREMOS_WEB_ADMINS")?;
        if !gated && !admins.is_empty() {
            return Err("THEOREMOS_WEB_ADMINS requires email login.".into());
        }
        let auth = if gated {
            let smtp_url = setting("THEOREMOS_WEB_SMTP_URL").unwrap_or_default();
            if !super::mail::supported(&smtp_url) || (smtp_url == "log:" && !loopback) {
                return Err(
                    "Email login requires a native SMTP URL. Use log: only on loopback.".into(),
                );
            }
            let from = setting("THEOREMOS_WEB_MAIL_FROM")
                .or_else(|| (smtp_url == "log:").then(|| "TheoremOS <login@localhost>".into()))
                .ok_or("Email login requires THEOREMOS_WEB_MAIL_FROM.")?;
            let allowlist_file = setting("THEOREMOS_WEB_ALLOWLIST_FILE")
                .map(|value| files::absolute(Path::new(&value)))
                .transpose()?
                .or_else(|| persistent.then(|| data.join("allowlist.txt")));
            Some(Auth {
                smtp_url,
                from,
                admins,
                signup,
                allowlist_file,
                allowlist: addresses("THEOREMOS_WEB_ALLOWLIST")?,
            })
        } else {
            None
        };
        let mut context = context(data, worker_image, terms, auth.as_ref())?;
        let sample = sample(&mut context);
        let settings = Settings {
            ttl: 1000
                * integer(
                    "THEOREMOS_WEB_SESSION_TTL_SECONDS",
                    if persistent { 30 * 24 * 3600 } else { 3600 },
                    60,
                    365 * 24 * 3600,
                )? as i64,
            context,
            auth,
            locale: "en-US".into(),
            sample,
            research_queue: run_queue::Limits::from_env(
                integer("THEOREMOS_WEB_CONCURRENCY", 1, 1, 8)? as usize,
                integer("THEOREMOS_WEB_QUEUE_LIMIT", 8, 1, 32)? as u32,
            ),
        };
        self.install(settings, restore(data)?);
        self.native_only = true;
        self.operations = Some(Default::default());
        Ok(())
    }
}
