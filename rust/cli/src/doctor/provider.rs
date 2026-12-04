use super::{Checks, probe};
use regex::Regex;
use serde_json::Value;
use std::{env, fs, path::Path};
use url::Url;

fn selected(profile: &str) -> Result<Value, ()> {
    let file = Path::new(profile).join("config.toml");
    if !file.exists() {
        return Ok(Value::Null);
    }
    let config: toml::Table =
        toml::from_str(&fs::read_to_string(file).map_err(|_| ())?).map_err(|_| ())?;
    let config = serde_json::to_value(config).map_err(|_| ())?;
    Ok(config["model_provider"]
        .as_str()
        .and_then(|name| config["model_providers"].get(name))
        .filter(|p| p.is_object())
        .cloned()
        .unwrap_or_default())
}
pub(super) async fn auth(
    checks: &mut Checks,
    codex: &Path,
    profile: &str,
    cwd: &Path,
    env: &Value,
) {
    if authentication(checks, codex, profile, cwd, env)
        .await
        .is_err()
    {
        checks.add(
            "codex-auth",
            "fail",
            "The provider authentication configuration could not be checked.",
            Some("Check config.toml in the selected CODEX_HOME."),
        );
    }
}
async fn authentication(
    checks: &mut Checks,
    codex: &Path,
    profile: &str,
    cwd: &Path,
    env: &Value,
) -> Result<(), ()> {
    let provider = selected(profile)?;
    let mut env = env.clone();
    env["CODEX_HOME"] = profile.into();
    if provider.is_null() || provider["requires_openai_auth"] == true {
        let result = probe(codex, &["login", "status"], cwd, &env, 5).await;
        checks.outcome(
            "codex-auth",
            result["exitCode"] == 0,
            &format!("Codex reports a login for profile: {profile}"),
            "Codex could not confirm a login for the selected profile.",
            "Use your existing authenticated CODEX_HOME, or run codex login with that profile.",
        );
    } else if let Some(key) = provider.get("env_key") {
        let key = key
            .as_str()
            .filter(|k| {
                Regex::new("^[A-Za-z_][A-Za-z0-9_]{0,127}$")
                    .unwrap()
                    .is_match(k)
            })
            .ok_or(())?;
        let available = env::var(key).is_ok_and(|s| !s.trim().is_empty());
        checks.outcome(
            "codex-auth",
            available,
            &format!("Provider credential is set in {key}."),
            &format!("Provider credential is missing: {key}."),
            &format!("Set {key} in the calling environment before running the CLI."),
        );
    } else if provider["auth"].is_object() {
        let input = &provider["auth"];
        let command = input["command"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .ok_or(())?;
        let cwd = match input.get("cwd") {
            Some(v) => Path::new(v.as_str().ok_or(())?),
            None => cwd,
        };
        let args = match input.get("args") {
            Some(v) => v
                .as_array()
                .ok_or(())?
                .iter()
                .map(|v| v.as_str().ok_or(()))
                .collect::<Result<Vec<_>, _>>()?,
            None => Vec::new(),
        };
        let result = probe(Path::new(command), &args, cwd, &env, 5).await;
        let output = result["stdout"].as_str().unwrap_or("").trim();
        let available =
            result["exitCode"] == 0 && !output.is_empty() && !output.contains(['\r', '\n']);
        checks.outcome(
            "codex-auth",
            available,
            "The provider authentication command returned a credential.",
            "The provider authentication command could not return a credential.",
            "Check the selected provider auth command and its credential source.",
        );
    } else if provider["experimental_bearer_token"]
        .as_str()
        .is_some_and(|s| !s.trim().is_empty())
    {
        checks.add(
            "codex-auth",
            "pass",
            "A bearer credential is configured for the selected provider.",
            None,
        );
    } else {
        checks.add("codex-auth","warn","The custom provider does not declare credential authentication.",Some("If the provider requires a key, configure env_key or an auth command in its Codex profile."));
    }
    Ok(())
}
async fn reachable(profile: &str, cwd: &Path, env: &Value) -> Result<bool, ()> {
    let provider = selected(profile)?;
    let mut url = Url::parse(
        provider["base_url"]
            .as_str()
            .unwrap_or("https://api.openai.com/v1"),
    )
    .map_err(|_| ())?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some_and(|q| !q.is_empty())
    {
        return Ok(false);
    }
    let path = url.path();
    url.set_path(&format!(
        "{}/models",
        path.strip_suffix('/').unwrap_or(path)
    ));
    url.set_fragment(None);
    let result = probe(
        Path::new("/usr/bin/curl"),
        &[
            "--head",
            "--silent",
            "--output",
            "/dev/null",
            "--connect-timeout",
            "3",
            "--max-time",
            "8",
            "--write-out",
            "%{http_code}",
            url.as_str(),
        ],
        cwd,
        env,
        10,
    )
    .await;
    Ok(result["exitCode"] == 0
        && result["stdout"]
            .as_str()
            .and_then(|s| s.trim().parse::<u16>().ok())
            .is_some_and(|n| (100..=599).contains(&n) && n != 407))
}
pub(super) async fn network(checks: &mut Checks, profile: &str, cwd: &Path, env: &Value) {
    match reachable(profile,cwd,env).await {
        Ok(ok)=>checks.outcome("provider",ok,"The provider HTTP endpoint is reachable. Model access is checked only during a real run.","The provider HTTP endpoint could not be reached.","Check the provider base URL, proxy and network route."),
        Err(())=>checks.add("provider","fail","The provider configuration could not be checked.",Some("Check config.toml in the selected CODEX_HOME."))
    }
}
