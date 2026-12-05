use crate::workbench_messages::localize;
use js_sys::{Array, Date, Error, Function, Object, Reflect};
use std::{cell::RefCell, collections::HashMap, rc::Rc};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    AbortController, AbortSignal, Headers, RequestCache, RequestCredentials, RequestInit, Response,
    Window,
};

const SITE_SESSION: &str = "/api/session";
const RESEARCH_SESSION: &str = "/api/research/session";
const OWNER_HEADER: &str = "X-Theoremos-Owner";
const RENEWED: (&str, &str) = (
    "登录状态已更新，请重试。当前输入已保留。",
    "Your sign-in was renewed. Please retry. Your input is preserved.",
);

struct Binding {
    owner: String,
    csrf: String,
    changed: RefCell<Function>,
    controller: AbortController,
}

#[derive(Clone)]
struct Cooldown {
    error: JsValue,
    until: f64,
}

#[derive(Default)]
struct Cooldowns {
    address: Option<Cooldown>,
    routes: HashMap<String, Cooldown>,
}

#[derive(Clone)]
struct PresentationCallbacks {
    owner_of: Function,
    localize: Function,
    http_error: Function,
    changed_error: Function,
}

#[wasm_bindgen]
#[derive(Clone)]
pub struct ResearchTransport {
    english: bool,
    presentation: Option<PresentationCallbacks>,
    binding: Rc<RefCell<Option<Rc<Binding>>>>,
    cooldowns: Rc<RefCell<Cooldowns>>,
}

#[wasm_bindgen]
impl ResearchTransport {
    #[wasm_bindgen(constructor)]
    pub fn new(
        english: bool,
        owner_of: Function,
        localize: Function,
        http_error: Function,
        changed_error: Function,
    ) -> Self {
        Self::with_presentation(
            english,
            Some(PresentationCallbacks {
                owner_of,
                localize,
                http_error,
                changed_error,
            }),
        )
    }

    pub fn bind(&self, web: &JsValue, changed: Function) -> Result<(), JsValue> {
        let owner = self.owner(web)?;
        let csrf = field(web, "csrfToken").as_string().unwrap_or_default();
        self.bind_owner(owner, csrf, changed)
    }

    pub fn clear(&self) {
        let previous = self.binding.take();
        if let Some(previous) = previous {
            previous.controller.abort();
        }
    }

    pub fn is_bound(&self) -> bool {
        self.binding.borrow().is_some()
    }

    pub fn reset_cooldowns(&self) {
        self.cooldowns.replace(Cooldowns::default());
    }

    // Bootstrap reads never carry the preceding session's CSRF token.
    pub async fn read_web(&self, signal: Option<AbortSignal>) -> Result<JsValue, JsValue> {
        let route = "GET /api/session";
        self.check_cooldown(route)?;
        let bound = self
            .binding
            .borrow()
            .as_ref()
            .map(|binding| binding.controller.signal());
        let signal = match bound {
            Some(bound) => Some(combine_signals(bound, signal)),
            None => signal,
        };
        let response = fetch_json(
            SITE_SESSION,
            "GET",
            RequestInit::new(),
            signal.as_ref(),
            None,
        )
        .await?;
        self.response_body(response, route).await
    }

    pub async fn read_research(
        &self,
        web: JsValue,
        signal: Option<AbortSignal>,
    ) -> Result<JsValue, JsValue> {
        let route = "GET /api/research/session";
        self.check_cooldown(route)?;
        let owner = self.owner(&web)?;
        let response = fetch_json(
            RESEARCH_SESSION,
            "GET",
            RequestInit::new(),
            signal.as_ref(),
            None,
        )
        .await?;
        if header(&response, OWNER_HEADER).as_deref() != Some(owner.as_str())
            && response.status() != 429
            && !challenged(&response)
        {
            return Err(self.session_error());
        }
        self.response_body(response, route).await
    }

    pub async fn request(&self, url: String, init: Object) -> Result<JsValue, JsValue> {
        let binding = self
            .binding
            .borrow()
            .clone()
            .ok_or_else(|| self.session_error())?;
        let options: RequestInit = Object::assign(&Object::new(), &init).unchecked_into();
        let signal = combine_signals(binding.controller.signal(), options.get_signal());
        let method = options
            .get_method()
            .unwrap_or_else(|| "GET".into())
            .to_ascii_uppercase();
        let path = url.split_once('?').map_or(url.as_str(), |(path, _)| path);
        let route = format!("{method} {path}");
        self.check_cooldown(&route)?;
        let csrf = if matches!(method.as_str(), "GET" | "HEAD") {
            None
        } else {
            // Another tab may have changed the session cookie since the form was opened.
            self.confirm_owner(&binding, &signal).await?;
            Some(binding.csrf.as_str())
        };
        self.check_binding(&binding)?;
        let response = fetch_json(&url, &method, options, Some(&signal), csrf).await?;
        self.check_binding(&binding)?;
        let owner = header(&response, OWNER_HEADER).filter(|owner| !owner.is_empty());
        if owner.as_ref().is_some_and(|owner| owner != &binding.owner) {
            return Err(self.notify_changed(&binding));
        }
        // A public response may omit the owner header. Verify the session before delivering it.
        if owner.is_none()
            && !challenged(&response)
            && (response.ok() || matches!(response.status(), 401 | 403))
        {
            self.confirm_owner(&binding, &signal).await?;
        }
        let data = self.response_body(response, &route).await?;
        self.check_binding(&binding)?;
        Ok(data)
    }
}

impl ResearchTransport {
    pub(crate) fn rust(english: bool) -> Self {
        Self::with_presentation(english, None)
    }

    fn with_presentation(english: bool, presentation: Option<PresentationCallbacks>) -> Self {
        Self {
            english,
            presentation,
            binding: Rc::default(),
            cooldowns: Rc::default(),
        }
    }

    fn text<'a>(&self, labels: (&'a str, &'a str)) -> &'a str {
        if self.english { labels.1 } else { labels.0 }
    }

    pub(crate) fn owner(&self, web: &JsValue) -> Result<String, JsValue> {
        let owner = if let Some(presentation) = &self.presentation {
            presentation
                .owner_of
                .call1(&JsValue::UNDEFINED, web)?
                .as_string()
        } else if let Some(owner) = field(web, "draftOwner").as_string() {
            Some(owner)
        } else {
            let account = field(web, "account");
            if account.is_null() || account.is_undefined() {
                field(web, "csrfToken").as_string()
            } else {
                field(&account, "username")
                    .as_string()
                    .or_else(|| field(&account, "email").as_string())
                    .map(|login| format!("account:{login}"))
            }
        };
        owner.ok_or_else(|| self.session_error())
    }

    pub(crate) fn is_bound_for(&self, owner: &str) -> bool {
        self.binding
            .borrow()
            .as_ref()
            .is_some_and(|binding| binding.owner == owner)
    }

    fn bind_owner(&self, owner: String, csrf: String, changed: Function) -> Result<(), JsValue> {
        if let Some(binding) = self.binding.borrow().as_ref()
            && binding.owner == owner
            && binding.csrf == csrf
        {
            binding.changed.replace(changed);
            return Ok(());
        }
        let controller = AbortController::new()?;
        self.clear();
        self.binding.replace(Some(Rc::new(Binding {
            owner,
            csrf,
            controller,
            changed: RefCell::new(changed),
        })));
        Ok(())
    }

    fn is_current(&self, expected: &Rc<Binding>) -> bool {
        self.binding
            .borrow()
            .as_ref()
            .is_some_and(|current| Rc::ptr_eq(current, expected))
    }

    fn check_binding(&self, expected: &Rc<Binding>) -> Result<(), JsValue> {
        if self.is_current(expected) {
            return Ok(());
        }
        let signal = expected.controller.signal();
        Err(if signal.aborted() {
            signal.reason()
        } else {
            self.session_error()
        })
    }

    fn session_error(&self) -> JsValue {
        if let Some(presentation) = &self.presentation {
            return presentation
                .changed_error
                .call0(&JsValue::UNDEFINED)
                .unwrap_or_else(|error| error);
        }
        let message = self.text((
            "会话已更新，正在重新读取研究空间。",
            "Your session changed. Reloading the research space.",
        ));
        let error = native_error(message, 401, 0.0);
        error.set_name("ResearchSessionChangedError");
        error.into()
    }

    fn notify_changed(&self, binding: &Rc<Binding>) -> JsValue {
        if self.is_current(binding) {
            let changed = binding.changed.borrow().clone();
            self.clear();
            if let Err(error) = changed.call0(&JsValue::UNDEFINED) {
                return error;
            }
        }
        self.session_error()
    }

    async fn confirm_owner(
        &self,
        binding: &Rc<Binding>,
        signal: &AbortSignal,
    ) -> Result<(), JsValue> {
        let web = self.read_web(Some(signal.clone())).await?;
        self.check_binding(binding)?;
        let owner = self.owner(&web)?;
        if owner != binding.owner {
            return Err(self.notify_changed(binding));
        }
        let csrf = field(&web, "csrfToken").as_string().unwrap_or_default();
        if csrf != binding.csrf {
            let changed = binding.changed.borrow().clone();
            self.bind_owner(owner, csrf, changed)?;
            return Err(Error::new(self.text(RENEWED)).into());
        }
        Ok(())
    }

    fn check_cooldown(&self, route: &str) -> Result<(), JsValue> {
        let now = Date::now();
        let mut cooldowns = self.cooldowns.borrow_mut();
        if cooldowns
            .routes
            .get(route)
            .is_some_and(|entry| entry.until <= now)
        {
            cooldowns.routes.remove(route);
        }
        if cooldowns
            .address
            .as_ref()
            .is_some_and(|entry| entry.until <= now)
        {
            cooldowns.address = None;
        }
        let local = cooldowns.routes.get(route);
        let address = cooldowns.address.as_ref();
        match local
            .filter(|local| address.is_none_or(|address| local.until > address.until))
            .or(address)
        {
            Some(entry) => Err(entry.error.clone()),
            None => Ok(()),
        }
    }

    fn make_error(&self, message: &str, status: u16, until: f64) -> JsValue {
        if let Some(presentation) = &self.presentation {
            presentation
                .http_error
                .call3(
                    &JsValue::UNDEFINED,
                    &message.into(),
                    &status.into(),
                    &until.into(),
                )
                .unwrap_or_else(|error| error)
        } else {
            native_error(message, status, until).into()
        }
    }

    async fn response_body(&self, response: Response, route: &str) -> Result<JsValue, JsValue> {
        let status = response.status();
        let challenge = challenged(&response);
        let payload = if challenge || status == 204 {
            JsValue::UNDEFINED
        } else {
            let result = match response.json() {
                Ok(promise) => JsFuture::from(promise).await,
                Err(cause) => Err(cause),
            };
            match result {
                Ok(payload) => payload,
                Err(cause) if field(&cause, "name") == "AbortError" => return Err(cause),
                Err(_) if response.ok() => return Err(Error::new(self.text((
                    "服务器响应未能完整读取，请重试。当前输入已保留。",
                    "The server response could not be read completely. Please retry. Your input is preserved.",
                ))).into()),
                Err(_) => JsValue::UNDEFINED,
            }
        };
        if response.ok() && !challenge {
            return Ok(payload);
        }
        let cloudflare = field(&payload, "cloudflare_error") == JsValue::TRUE;
        let limited =
            status == 429 || (cloudflare && field(&payload, "error_code").as_f64() == Some(1015.0));
        let now = Date::now();
        let until = if challenge || limited {
            now + retry_delay(&response, &payload, cloudflare, now).unwrap_or(30_000.0)
        } else {
            0.0
        };
        let limit_message = self.text((
            "请求太频繁，请稍后再试。",
            "Too many requests; please try again shortly.",
        ));
        let server_error = (!cloudflare)
            .then(|| field(&payload, "error").as_string())
            .flatten();
        let message = if challenge {
            self.text((
                "Cloudflare 安全验证阻止了请求，请稍后重试",
                "Cloudflare security challenge blocked the request; please try again shortly.",
            ))
        } else {
            server_error.as_deref().unwrap_or(if limited {
                limit_message
            } else {
                self.text(("请求失败", "Request failed"))
            })
        };
        let localized = if let Some(presentation) = &self.presentation {
            presentation
                .localize
                .call1(&JsValue::UNDEFINED, &message.into())
                .ok()
                .and_then(|value| value.as_string())
                .unwrap_or_else(|| message.to_owned())
        } else {
            localize(self.english, message).into_owned()
        };
        let error = self.make_error(
            &localized,
            if limited && !challenge { 429 } else { status },
            until,
        );
        if until > now {
            if !challenge
                && !cloudflare
                && limited
                && header(&response, "X-Theoremos-Rate-Limit-Scope").as_deref() == Some("api")
            {
                let limit = Cooldown {
                    error: self.make_error(limit_message, 429, until),
                    until,
                };
                let mut cooldowns = self.cooldowns.borrow_mut();
                if cooldowns
                    .address
                    .as_ref()
                    .is_none_or(|previous| until > previous.until)
                {
                    cooldowns.address = Some(limit);
                }
            } else {
                let mut cooldowns = self.cooldowns.borrow_mut();
                if cooldowns
                    .routes
                    .get(route)
                    .is_none_or(|previous| until > previous.until)
                {
                    cooldowns.routes.insert(
                        route.to_owned(),
                        Cooldown {
                            error: error.clone(),
                            until,
                        },
                    );
                }
            }
        }
        Err(error)
    }
}

fn native_error(message: &str, status: u16, retry_at: f64) -> Error {
    let error = Error::new(message);
    let _ = Reflect::set(&error, &"status".into(), &status.into());
    let _ = Reflect::set(&error, &"retryAt".into(), &retry_at.into());
    error
}

fn field(value: &JsValue, name: &str) -> JsValue {
    Reflect::get(value, &name.into()).unwrap_or(JsValue::UNDEFINED)
}

fn combine_signals(bound: AbortSignal, external: Option<AbortSignal>) -> AbortSignal {
    match external {
        Some(external) => AbortSignal::any(&Array::of2(&bound, &external)),
        None => bound,
    }
}

fn header(response: &Response, name: &str) -> Option<String> {
    response.headers().get(name).ok().flatten()
}

fn challenged(response: &Response) -> bool {
    header(response, "cf-mitigated").as_deref() == Some("challenge")
}

fn retry_delay(response: &Response, payload: &JsValue, cloudflare: bool, now: f64) -> Option<f64> {
    if let Some(value) = header(response, "Retry-After").filter(|value| !value.is_empty()) {
        let delay = if value.bytes().all(|byte| byte.is_ascii_digit()) {
            value.parse::<f64>().unwrap_or(f64::NAN) * 1_000.0
        } else {
            Date::parse(&value) - now
        };
        if delay.is_finite() {
            return Some(delay.max(0.0));
        }
    }
    if cloudflare && field(payload, "retryable") == JsValue::TRUE {
        return field(payload, "retry_after")
            .as_f64()
            .filter(|delay| {
                *delay >= 0.0 && *delay <= 9_007_199_254_740_991.0 && delay.fract() == 0.0
            })
            .map(|delay| delay * 1_000.0);
    }
    None
}

async fn fetch_json(
    url: &str,
    method: &str,
    options: RequestInit,
    signal: Option<&AbortSignal>,
    csrf: Option<&str>,
) -> Result<Response, JsValue> {
    let headers = Headers::new_with_str_sequence_sequence(&options.get_headers())?;
    headers.set("Accept", "application/json")?;
    if let Some(csrf) = csrf {
        headers.set("X-CSRF-Token", csrf)?;
    }
    if !options.get_body().is_undefined() {
        headers.set("Content-Type", "application/json")?;
    }
    options.set_headers_headers(&headers);
    options.set_method(method);
    options.set_signal(signal);
    options.set_credentials(RequestCredentials::SameOrigin);
    options.set_cache(RequestCache::NoStore);
    let global: Window = js_sys::global().unchecked_into();
    Ok(
        JsFuture::from(global.fetch_with_str_and_init(url, &options))
            .await?
            .unchecked_into(),
    )
}
