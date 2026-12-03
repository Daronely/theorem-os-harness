//! Django session and CSRF authentication for the private import API.
use super::{Result, sources::string};
use crate::{io, trim};
use serde_json::{Map, Value, json};
use std::{fs, io::Read, os::unix::fs::PermissionsExt, path::Path, time::Duration};
use ureq::{
    Agent, Body,
    http::{Request, Response},
};
use url::Url;
const INVALID: &str = "huggingmath_session_profile_invalid";
const NETWORK: &str = "huggingmath_network_error: request outcome may be unknown; retain the original batch, plan and key";
fn base(raw: &str) -> Result<Url> {
    let url = Url::parse(raw).map_err(|_| "huggingmath_base_url_invalid")?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err("huggingmath_base_url_invalid".into());
    }
    Ok(url)
}
fn cookie(name: &str, value: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
        && value.bytes().all(|b| b > 32 && b != 127 && b != b';')
}
fn bytes(response: &mut Response<Body>, limit: usize) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    response
        .body_mut()
        .as_reader()
        .take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| NETWORK)?;
    if bytes.len() > limit {
        return Err("huggingmath_response_too_large".into());
    }
    Ok(bytes)
}
fn json_type(response: &Response<Body>) -> bool {
    header(response, "content-type")
        .split(';')
        .next()
        .is_some_and(|t| t.eq_ignore_ascii_case("application/json"))
}
fn header<'a>(response: &'a Response<Body>, name: &str) -> &'a str {
    response
        .headers()
        .get(name)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
}
fn failure(response: &mut Response<Body>, secrets: &[String]) -> String {
    let status = response.status().as_u16();
    if !json_type(response) {
        return if status == 403 {
            "huggingmath_http_403: CSRF or access denied (HTML response); refresh the session and CSRF token".into()
        } else {
            format!("huggingmath_http_{status}: non-JSON response")
        };
    }
    let Some(error) = bytes(response, 16 << 10)
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
    else {
        return format!("huggingmath_http_{status}: invalid or oversized error response");
    };
    let mut msg = format!("huggingmath_http_{status}");
    for (key, max) in [("error", 400), ("detail", 1600)] {
        if let Some(raw) = error[key].as_str().filter(|s| !s.is_empty()) {
            let mut clean = raw.to_owned();
            for secret in secrets.iter().filter(|s| !s.is_empty()) {
                clean = clean.replace(secret, "[redacted]")
            }
            msg.push_str(": ");
            msg.extend(clean.chars().take(max))
        }
    }
    msg
}
pub(super) struct Client {
    base: Url,
    cookies: Map<String, Value>,
    agent: Agent,
}
impl Client {
    fn new(base: Url, cookies: Map<String, Value>) -> Self {
        let agent = Agent::config_builder()
            .max_redirects(0)
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(30)))
            .build()
            .into();
        Self {
            base,
            cookies,
            agent,
        }
    }
    fn ready(&self) -> Result<()> {
        if ["sessionid", "csrftoken"].iter().any(|k| {
            self.cookies
                .get(*k)
                .and_then(Value::as_str)
                .is_none_or(str::is_empty)
        }) || self
            .cookies
            .iter()
            .any(|(k, v)| !v.as_str().is_some_and(|s| cookie(k, s)))
        {
            return Err(INVALID.into());
        }
        Ok(())
    }
    pub fn open(file: &Path) -> Result<Self> {
        let file = io::resolve(file)?;
        if fs::symlink_metadata(&file)
            .map_err(|e| e.to_string())?
            .permissions()
            .mode()
            & 0o077
            != 0
        {
            return Err("huggingmath_session_profile_permissions".into());
        }
        let p: Value = serde_json::from_str(&io::text(&file, 64 << 10)?).map_err(|_| INVALID)?;
        if p["schema"] != "theorem-os.huggingmath-session.v1"
            || p.as_object().is_none_or(|m| m.len() != 3)
        {
            return Err(INVALID.into());
        }
        let client = Self::new(
            base(p["baseUrl"].as_str().ok_or(INVALID)?)?,
            p["cookies"].as_object().ok_or(INVALID)?.clone(),
        );
        client.ready()?;
        Ok(client)
    }
    pub fn server(&self) -> &str {
        self.base.as_str().trim_end_matches('/')
    }
    fn request(
        &mut self,
        method: &str,
        path: &str,
        headers: &[(&str, &str)],
        body: &[u8],
        secret: Option<&str>,
    ) -> Result<Response<Body>> {
        let mut request = Request::builder()
            .method(method)
            .uri(format!("{}{path}", self.server()));
        for (key, value) in headers {
            request = request.header(*key, *value)
        }
        if !self.cookies.is_empty() {
            let header = self
                .cookies
                .iter()
                .map(|(k, v)| format!("{k}={}", string(v)))
                .collect::<Vec<_>>()
                .join("; ");
            request = request.header("Cookie", header);
        }
        let mut response = self
            .agent
            .run(request.body(body).map_err(|_| NETWORK)?)
            .map_err(|_| NETWORK)?;
        let mut secrets = self
            .cookies
            .values()
            .map(|v| string(v).to_owned())
            .collect::<Vec<_>>();
        secrets.extend(secret.map(str::to_owned));
        for h in response.headers().get_all("set-cookie") {
            let Ok(line) = h.to_str() else { continue };
            let mut fields = line.split(';');
            let Some((name, value)) = fields.next().and_then(|p| p.split_once('=')) else {
                continue;
            };
            if !cookie(name, value) {
                continue;
            }
            if value.is_empty() || fields.any(|p| p.trim_start().eq_ignore_ascii_case("max-age=0"))
            {
                self.cookies.shift_remove(name);
            } else {
                self.cookies.insert(name.to_owned(), json!(value));
            }
        }
        if !response.status().is_success() && !response.status().is_redirection() {
            secrets.extend(self.cookies.values().map(|v| string(v).to_owned()));
            return Err(failure(&mut response, &secrets));
        }
        Ok(response)
    }
    pub fn login(raw: &str, user: &str, password: &str) -> Result<Self> {
        let mut client = Self::new(base(raw)?, Map::new());
        if trim(user).is_empty() || password.is_empty() {
            return Err("huggingmath_login_credentials_required".into());
        }
        let path = "/accounts/login/";
        let form = client.request("GET", path, &[], &[], None)?;
        if !form.status().is_success() {
            return Err("huggingmath_login_unexpected_redirect".into());
        }
        drop(form);
        let csrf = client
            .cookies
            .get("csrftoken")
            .and_then(Value::as_str)
            .filter(|v| !v.is_empty())
            .ok_or("huggingmath_login_csrf_cookie_missing")?;
        let encoded = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("username", user)
            .append_pair("password", password)
            .append_pair("csrfmiddlewaretoken", csrf)
            .finish();
        let referer = format!("{}{path}", client.server());
        let origin = client.base.origin().ascii_serialization();
        let response = client.request(
            "POST",
            path,
            &[
                ("Content-Type", "application/x-www-form-urlencoded"),
                ("Origin", &origin),
                ("Referer", &referer),
            ],
            encoded.as_bytes(),
            Some(password),
        )?;
        if !matches!(response.status().as_u16(), 302 | 303) || client.ready().is_err() {
            return Err("huggingmath_login_failed: check the supplied account credentials".into());
        }
        let location = header(&response, "location");
        if location.is_empty()
            || Url::parse(&referer)
                .ok()
                .and_then(|u| u.join(location).ok())
                .is_none_or(|to| to.origin() != client.base.origin())
        {
            return Err("huggingmath_login_unexpected_redirect".into());
        }
        Ok(client)
    }
    pub fn profile(&self) -> Value {
        json!({"schema":"theorem-os.huggingmath-session.v1","baseUrl":self.server(),"cookies":self.cookies})
    }
    pub fn json(&mut self, path: &str, body: Option<(&str, &[u8])>) -> Result<Value> {
        let mut headers = vec![("Accept", "application/json")];
        let referer = format!("{}/", self.server());
        let origin = self.base.origin().ascii_serialization();
        let csrf = self
            .cookies
            .get("csrftoken")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let (method, payload) = if let Some((ty, data)) = body {
            if csrf.is_empty() {
                return Err("huggingmath_session_csrf_missing".into());
            }
            headers.extend([
                ("Content-Type", ty),
                ("Origin", &origin),
                ("Referer", &referer),
                ("X-CSRFToken", &csrf),
            ]);
            ("POST", data)
        } else {
            ("GET", &[][..])
        };
        let mut response = self.request(method, path, &headers, payload, None)?;
        if !response.status().is_success() {
            return Err(
                "huggingmath_unexpected_redirect: renew the session or check the base URL".into(),
            );
        }
        if !json_type(&response) {
            return Err("huggingmath_expected_json_response".into());
        }
        let bytes = bytes(&mut response, 8 << 20)?;
        let result: Value =
            serde_json::from_slice(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes))
                .map_err(|_| "huggingmath_invalid_json_response")?;
        if !result.is_object() {
            return Err("huggingmath_expected_json_object".into());
        }
        Ok(result)
    }
}
