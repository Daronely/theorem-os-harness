//! Operator-selected provider endpoints and keys for the native workbench.
use serde_json::{Map, Value};
use std::{collections::HashSet, env, path::Path};
use url::{Host, Url};

const PROVIDERS: &str = "THEOREMOS_WEB_PROVIDERS";
const ACCOUNT_URLS: &str = "THEOREMOS_WEB_ACCOUNT_PROVIDER_URLS";
const ADMIN_KEYS: &str = "THEOREMOS_WEB_ADMIN_KEYS";
const ADMINS: &str = "THEOREMOS_WEB_ADMINS";
const DEFAULT_PROVIDERS: &str = r#"[
    {"id":"sub2api","name":"Sub2API · DeepSeek","baseUrl":"http://host.docker.internal:8080/v1"},
    {"id":"openai","name":"OpenAI","baseUrl":"https://api.openai.com/v1"}
]"#;
const BAD_PROVIDER: &str = "Invalid provider configuration in THEOREMOS_WEB_PROVIDERS.";
const BAD_URL: &str = "Provider base URLs must use HTTPS or HTTP on host.docker.internal or a private IPv4 address, without credentials, queries or fragments.";
const BAD_OVERRIDES: &str =
    "THEOREMOS_WEB_ACCOUNT_PROVIDER_URLS must map account UUIDs to provider URLs.";
const BAD_KEYS: &str = "THEOREMOS_WEB_ADMIN_KEYS must be a JSON object of provider ID to key.";

pub(super) struct Providers {
    providers: Vec<Value>,
    account_urls: Option<Map<String, Value>>,
    admin_keys: Option<Map<String, Value>>,
}

type Result<T> = std::result::Result<T, String>;

fn trim(value: &str) -> &str {
    value.trim_matches(|c: char| c == '\u{feff}' || (c != '\u{85}' && c.is_whitespace()))
}

fn length(value: &str, min: usize, max: usize) -> bool {
    (min..=max).contains(&value.encode_utf16().count())
}

fn valid_id(id: &str) -> bool {
    (1..=40).contains(&id.len())
        && id.as_bytes()[0].is_ascii_lowercase()
        && id
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
}

fn valid_uuid(value: &str) -> bool {
    value.len() == 36
        && value.bytes().enumerate().all(|(offset, c)| {
            if [8, 13, 18, 23].contains(&offset) {
                c == b'-'
            } else {
                c.is_ascii_hexdigit()
            }
        })
}

pub(super) fn valid_key(key: &str) -> bool {
    (8..=4096).contains(&key.len()) && key.bytes().all(|c| (0x21..=0x7e).contains(&c))
}

fn base_url(value: &Value) -> Result<String> {
    let raw = value
        .as_str()
        .filter(|url| length(url, 1, 512))
        .ok_or(BAD_URL)?;
    let url = Url::parse(raw).map_err(|_| BAD_URL)?;
    let internal_http = url.scheme() == "http"
        && match url.host() {
            Some(Host::Domain(host)) => host == "host.docker.internal",
            Some(Host::Ipv4(ip)) => ip.is_private(),
            _ => false,
        };
    if !(internal_http || url.scheme() == "https")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(BAD_URL.into());
    }
    let url = url.as_str();
    Ok(url.strip_suffix('/').unwrap_or(url).to_owned())
}

fn ordinary_config_file(value: &str) -> bool {
    length(value, 1, 4096)
        && !Path::new(value).is_absolute()
        && !value
            .split(['/', '\\'])
            .any(|p| matches!(p, "" | "." | ".."))
        && value != "cli.json"
}

fn selectable_env(value: &str) -> bool {
    let name = value.as_bytes();
    (1..=64).contains(&name.len())
        && name[0].is_ascii_uppercase()
        && name
            .iter()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || *c == b'_')
        && !matches!(
            value,
            "HOME" | "PATH" | "TMPDIR" | "TMP" | "TEMP" | "ELAN_HOME" | "LAKE_HOME"
        )
        && !["LEAN_", "XDG_", "DEEPSCIENTIST_", "THEOREMOS_"]
            .iter()
            .any(|prefix| {
                value
                    .strip_prefix(prefix)
                    .is_some_and(|suffix| !suffix.is_empty())
            })
}

fn validate_execution(execution: &mut Value, cli: bool) -> Result<()> {
    let execution = execution.as_object_mut().ok_or(BAD_PROVIDER)?;
    for (field, value) in execution.iter_mut() {
        match field.as_str() {
            "executable" if value.as_str().is_some_and(|s| length(s, 1, 4096)) => {}
            "cli" if cli => *value = theoremos_library::auto::normalize_cli_configuration(value)?,
            "files"
                if cli
                    && value.as_object().is_some_and(|files| {
                        files.len() <= 64
                            && files.iter().all(|(name, contents)| {
                                ordinary_config_file(name)
                                    && contents.as_str().is_some_and(|s| length(s, 0, 256 * 1024))
                            })
                    }) => {}
            "apiKeyEnvironment" | "baseUrlEnvironment"
                if cli && value.as_str().is_some_and(selectable_env) => {}
            _ => return Err(BAD_PROVIDER.into()),
        }
    }
    if cli {
        let config = execution.get("cli").ok_or(BAD_PROVIDER)?;
        let research = &config["researchProvider"];
        for (field, default) in [
            ("apiKeyEnvironment", "OPENAI_API_KEY"),
            ("baseUrlEnvironment", "OPENAI_BASE_URL"),
        ] {
            let name = execution
                .get(field)
                .and_then(Value::as_str)
                .unwrap_or(default);
            if research[field] != name {
                return Err("CLI providers must declare researchProvider for their key and base URL variables.".into());
            }
        }
    }
    Ok(())
}

fn parse_provider(value: &mut Value) -> Result<()> {
    let provider = value.as_object_mut().ok_or(BAD_PROVIDER)?;
    if provider.keys().any(|name| {
        !matches!(
            name.as_str(),
            "id" | "name" | "baseUrl" | "harness" | "execution"
        )
    }) || !provider
        .get("id")
        .and_then(Value::as_str)
        .is_some_and(valid_id)
    {
        return Err(BAD_PROVIDER.into());
    }
    let name = provider.get_mut("name").ok_or(BAD_PROVIDER)?;
    *name = trim(name.as_str().ok_or(BAD_PROVIDER)?).to_owned().into();
    if !name.as_str().is_some_and(|name| length(name, 1, 80)) {
        return Err(BAD_PROVIDER.into());
    }
    let url = provider.get_mut("baseUrl").ok_or(BAD_PROVIDER)?;
    *url = base_url(url)?.into();
    let cli = match provider.get("harness") {
        None => false,
        Some(value) => match value.as_str() {
            Some("cli") => true,
            Some("codex" | "claude-code" | "opencode") => false,
            _ => return Err(BAD_PROVIDER.into()),
        },
    };
    match provider.get_mut("execution") {
        Some(execution) => validate_execution(execution, cli),
        None if cli => Err(BAD_PROVIDER.into()),
        None => Ok(()),
    }
}

impl Providers {
    pub(super) fn from_env(gated: bool) -> Result<Self> {
        fn read(name: &str) -> Result<Option<String>> {
            match env::var(name) {
                Ok(value) => Ok((!value.is_empty()).then_some(value)),
                Err(env::VarError::NotPresent) => Ok(None),
                Err(env::VarError::NotUnicode(_)) => Err(format!("Invalid text in {name}.")),
            }
        }
        Self::parse(
            gated,
            read(ADMINS)?.is_some_and(|names| names.split(',').any(|name| !trim(name).is_empty())),
            read(PROVIDERS)?.as_deref(),
            read(ACCOUNT_URLS)?.as_deref(),
            read(ADMIN_KEYS)?.as_deref(),
        )
    }

    fn parse(
        gated: bool,
        has_admins: bool,
        providers: Option<&str>,
        account_urls: Option<&str>,
        admin_keys: Option<&str>,
    ) -> Result<Self> {
        let mut providers: Vec<Value> =
            serde_json::from_str(providers.unwrap_or(DEFAULT_PROVIDERS))
                .map_err(|_| BAD_PROVIDER)?;
        if !(1..=20).contains(&providers.len()) {
            return Err(BAD_PROVIDER.into());
        }
        let mut ids = HashSet::new();
        for provider in &mut providers {
            parse_provider(provider)?;
            if !ids.insert(provider["id"].as_str().expect("validated provider ID")) {
                return Err("Provider IDs must be unique.".into());
            }
        }
        let account_urls = if let Some(raw) = account_urls {
            if !gated {
                return Err(
                    "THEOREMOS_WEB_ACCOUNT_PROVIDER_URLS needs THEOREMOS_WEB_AUTH=email.".into(),
                );
            }
            let mut accounts: Map<String, Value> =
                serde_json::from_str(raw).map_err(|_| BAD_OVERRIDES)?;
            for (account, by_provider) in &mut accounts {
                if !valid_uuid(account) {
                    return Err(BAD_OVERRIDES.into());
                }
                for (id, url) in by_provider.as_object_mut().ok_or(BAD_OVERRIDES)? {
                    if !ids.contains(id.as_str()) {
                        return Err(
                            "THEOREMOS_WEB_ACCOUNT_PROVIDER_URLS names an unknown provider.".into(),
                        );
                    }
                    *url = base_url(url)?.into();
                }
            }
            Some(accounts)
        } else {
            None
        };
        let admin_keys = if let Some(raw) = admin_keys {
            if !gated || !has_admins {
                return Err("THEOREMOS_WEB_ADMIN_KEYS needs THEOREMOS_WEB_ADMINS.".into());
            }
            let keys: Map<String, Value> = serde_json::from_str(raw).map_err(|_| BAD_KEYS)?;
            for (id, key) in &keys {
                if !ids.contains(id.as_str()) {
                    return Err("THEOREMOS_WEB_ADMIN_KEYS names an unknown provider.".into());
                }
                if !key.as_str().is_some_and(valid_key) {
                    return Err(format!(
                        "THEOREMOS_WEB_ADMIN_KEYS has an invalid key for {id}."
                    ));
                }
            }
            Some(keys)
        } else {
            None
        };
        Ok(Self {
            providers,
            account_urls,
            admin_keys,
        })
    }

    pub(super) fn find(&self, id: &str) -> Option<&Value> {
        self.providers.iter().find(|provider| provider["id"] == id)
    }

    pub(super) fn effective(&self, id: &str, account: Option<&str>) -> Option<Value> {
        let mut provider = self.find(id)?.clone();
        if let Some(url) =
            account.and_then(|account| self.account_urls.as_ref()?.get(account)?.get(id))
        {
            provider["baseUrl"] = url.clone();
        }
        Some(provider)
    }

    pub(super) fn public(&self) -> Value {
        Value::Array(
            self.providers
                .iter()
                .map(|provider| {
                    let mut public = provider.clone();
                    let execution = public
                        .as_object_mut()
                        .expect("validated provider")
                        .remove("execution");
                    if public["harness"] == "cli" {
                        let efforts = execution
                            .as_ref()
                            .and_then(|value| value["cli"]["efforts"].as_array());
                        public["efforts"] = Value::Array(
                            efforts
                                .into_iter()
                                .flatten()
                                .filter(|value| {
                                    matches!(
                                        value.as_str(),
                                        Some("none" | "low" | "medium" | "high" | "xhigh" | "max")
                                    )
                                })
                                .cloned()
                                .collect(),
                        );
                    }
                    public
                })
                .collect(),
        )
    }

    pub(super) fn account_urls(&self) -> Option<Value> {
        self.account_urls.clone().map(Value::Object)
    }

    pub(super) fn admin_key(&self, id: &str) -> Option<&str> {
        self.admin_keys.as_ref()?.get(id)?.as_str()
    }

    pub(super) fn admin_key_ids(&self) -> Option<Value> {
        let keys = self
            .admin_keys
            .as_ref()?
            .keys()
            .cloned()
            .map(Value::String)
            .collect();
        Some(Value::Array(keys))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const ACCOUNT: &str = "c50374bc-716d-4c3a-9ba4-d5cb477af480";
    const KEY: &str = "synthetic-admin-key";

    #[test]
    fn restricts_overrides_and_public_provider_details_to_their_intended_scope() {
        let definition = json!([{
            "id":"fixture", "name":" Fixture ", "baseUrl":"https://fixture.invalid/v1/",
            "harness":"cli",
            "execution":{
                "cli":{
                    "schema":"theorem-os.cli-harness.v1",
                    "executable":"/usr/bin/synthetic-harness",
                    "researchProvider":{
                        "wireApi":"responses", "apiKeyEnvironment":"OPENAI_API_KEY",
                        "baseUrlEnvironment":"OPENAI_BASE_URL"
                    }
                },
                "files":{"settings.json":"internal operator configuration"}
            }
        }]);
        let urls = json!({ACCOUNT: {"fixture":"http://192.168.10.5:9080/v1/"}});
        let keys = json!({"fixture": KEY});
        let config = Providers::parse(
            true,
            true,
            Some(&definition.to_string()),
            Some(&urls.to_string()),
            Some(&keys.to_string()),
        )
        .unwrap();
        let private = config.effective("fixture", Some(ACCOUNT)).unwrap();
        assert_eq!(private["baseUrl"], "http://192.168.10.5:9080/v1");
        assert_eq!(private["execution"]["cli"]["session"]["mode"], "fresh");
        assert_eq!(
            config.effective("fixture", None).unwrap()["baseUrl"],
            "https://fixture.invalid/v1"
        );
        assert_eq!(
            config.effective("fixture", Some("other")).unwrap()["baseUrl"],
            "https://fixture.invalid/v1"
        );
        assert_eq!(
            config.public(),
            json!([{"id":"fixture","name":"Fixture","baseUrl":"https://fixture.invalid/v1","harness":"cli","efforts":["none"]}])
        );
        assert_eq!(config.admin_key_ids().unwrap(), json!(["fixture"]));
        assert_eq!(config.admin_key("fixture"), Some(KEY));
    }

    #[test]
    fn rejects_unsupported_provider_destinations_and_secret_configuration() {
        for url in [
            "http://open.example/v1",
            "http://127.0.0.1/v1",
            "http://host.docker.internal.example/v1",
            "https://user:example@example.com/v1",
            "https://example.com/v1?query=value",
            "https://example.com/v1#fragment",
        ] {
            assert!(base_url(&json!(url)).is_err(), "{url}");
        }
        let urls = json!({ACCOUNT: {"unknown":"https://other.invalid/v1"}}).to_string();
        assert!(Providers::parse(true, true, None, Some(&urls), None).is_err());
        let urls = json!({ACCOUNT: {"sub2api":"https://other.invalid/v1"}}).to_string();
        assert!(Providers::parse(false, false, None, Some(&urls), None).is_err());
        let keys = json!({"sub2api": KEY}).to_string();
        assert!(Providers::parse(true, false, None, None, Some(&keys)).is_err());
        let keys = json!({"unknown": KEY}).to_string();
        assert!(
            !Providers::parse(true, true, None, None, Some(&keys))
                .err()
                .unwrap()
                .contains(KEY)
        );
        let keys = json!({"sub2api": format!("{KEY} ")}).to_string();
        assert!(
            !Providers::parse(true, true, None, None, Some(&keys))
                .err()
                .unwrap()
                .contains(KEY)
        );
    }
}
