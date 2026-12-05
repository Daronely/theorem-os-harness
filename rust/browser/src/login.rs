#[path = "../../web/src/bin/theoremos-web/login_return.rs"]
mod login_return;
mod presentation;

use crate::browser::Listener;
use js_sys::Date;
use presentation::Presentation;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{
    cell::{Cell, RefCell},
    future::Future,
    rc::Rc,
};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{
    Document, Event, Headers, HtmlButtonElement, HtmlElement, HtmlImageElement, HtmlInputElement,
    RequestCache, RequestInit, Response, Window,
};

const PROGRESS_KEY: &str = "theorem-os.login-progress.v1";

#[derive(Clone, Copy, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum Step {
    Email,
    Password,
    Code,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Challenge {
    email: String,
    expires_at: f64,
    resend_at: f64,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Progress {
    owner: String,
    step: Step,
    email: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    terms_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    challenge: Option<Challenge>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Session {
    auth: String,
    csrf_token: String,
    draft_owner: Option<String>,
    signup: Option<String>,
    terms_version: Option<String>,
    #[serde(default)]
    terms_required: bool,
    account: Option<Account>,
}

#[derive(Deserialize)]
struct Account {
    username: Option<String>,
    email: Option<String>,
}

#[derive(Deserialize)]
struct Captcha {
    id: String,
    image: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SentCode {
    email: String,
    expires_in_seconds: u32,
    resend_after_seconds: u32,
}

enum Failure {
    Network,
    InvalidResponse,
    Http { status: u16, reason: Option<String> },
}

struct State {
    csrf: String,
    captcha_id: String,
    step: Step,
    revision: u32,
    owner: String,
    challenge: Option<Challenge>,
    terms_version: Option<String>,
    terms_account: Option<String>,
    terms_owner: Option<String>,
}

struct Login {
    window: Window,
    document: Document,
    destination: String,
    presentation: Presentation,
    state: RefCell<State>,
    resend_timer: Cell<Option<i32>>,
    resend_tick: Closure<dyn FnMut()>,
}

impl Login {
    fn element<T: JsCast>(&self, id: &str) -> T {
        self.document
            .get_element_by_id(id)
            .unwrap()
            .unchecked_into()
    }

    fn input(&self, id: &str) -> HtmlInputElement {
        self.element(id)
    }

    fn button(&self, id: &str) -> HtmlButtonElement {
        self.element(id)
    }

    fn hidden(&self, id: &str, hidden: bool) {
        self.element::<HtmlElement>(id).set_hidden(hidden);
    }

    fn text(&self, id: &str, text: &str) {
        self.element::<HtmlElement>(id).set_text_content(Some(text));
    }

    fn t(&self, key: &str, args: &[&str]) -> String {
        self.presentation.text(key, args)
    }

    async fn request<T: DeserializeOwned>(
        &self,
        path: &str,
        method: &str,
        body: Option<Value>,
    ) -> Result<T, Failure> {
        let options = RequestInit::new();
        options.set_method(method);
        options.set_cache(RequestCache::NoStore);
        let headers = Headers::new().map_err(|_| Failure::InvalidResponse)?;
        let _ = headers.set("Accept", "application/json");
        if let Some(body) = body {
            let _ = headers.set("Content-Type", "application/json");
            headers
                .set("X-CSRF-Token", &self.state.borrow().csrf)
                .map_err(|_| Failure::InvalidResponse)?;
            options.set_body(&JsValue::from_str(&body.to_string()));
        }
        options.set_headers_headers(&headers);
        let response: Response =
            JsFuture::from(self.window.fetch_with_str_and_init(path, &options))
                .await
                .map_err(|_| Failure::Network)?
                .dyn_into()
                .map_err(|_| Failure::InvalidResponse)?;
        let text = match response.text() {
            Ok(text) => JsFuture::from(text)
                .await
                .ok()
                .and_then(|value| value.as_string()),
            Err(_) => None,
        };
        if !response.ok() {
            let reason = text
                .and_then(|text| serde_json::from_str::<Value>(&text).ok())
                .and_then(|value| value["error"].as_str().map(str::to_owned));
            return Err(Failure::Http {
                status: response.status(),
                reason,
            });
        }
        text.and_then(|text| serde_json::from_str(&text).ok())
            .ok_or(Failure::InvalidResponse)
    }

    fn show_error(&self, message: &str) {
        self.text("login-error", message);
        self.hidden("login-error", message.is_empty());
    }

    fn invalid(&self, message: &str, control: &HtmlInputElement) {
        self.show_error(&self.t(message, &[]));
        let _ = control.focus();
    }

    async fn guard(&self, action: impl Future<Output = Result<(), Failure>>) {
        self.show_error("");
        let Err(error) = action.await else { return };
        let message = match error {
            Failure::Network => self.t("暂时无法连接服务，请稍后重试。", &[]),
            Failure::InvalidResponse => self.t("登录失败，请稍后重试。", &[]),
            Failure::Http { status, reason } => {
                if matches!(status, 401 | 403)
                    && reason.as_deref().is_some_and(|text| text.contains("会话"))
                {
                    let _ = self.start().await;
                    self.t("登录页面已过期，已经刷新，请重新输入。", &[])
                } else {
                    if status == 428 {
                        if self.state.borrow().step == Step::Code {
                            self.stop_resend_timer();
                            self.set_step(Step::Email);
                        }
                        let _ = self.start().await;
                    }
                    match reason {
                        Some(reason) => self.presentation.error(&reason),
                        None => self.t("请求失败 ({0})", &[&status.to_string()]),
                    }
                }
            }
        };
        self.show_error(&message);
    }

    fn clear_progress(&self) {
        self.state.borrow_mut().challenge = None;
        self.stop_resend_timer();
        if let Ok(Some(storage)) = self.window.session_storage() {
            let _ = storage.remove_item(PROGRESS_KEY);
        }
    }

    fn remember(&self) {
        let state = self.state.borrow();
        if state.owner.is_empty() {
            return;
        }
        let email = self.input(match state.step {
            Step::Password => "password-email",
            Step::Email | Step::Code => "login-email",
        });
        let progress = Progress {
            owner: state.owner.clone(),
            step: state.step,
            email: email.value(),
            terms_version: state.terms_version.clone(),
            challenge: state.challenge.clone(),
        };
        if let Ok(Some(storage)) = self.window.session_storage() {
            let _ = storage.set_item(PROGRESS_KEY, &serde_json::to_string(&progress).unwrap());
        }
    }

    fn set_step(&self, next: Step) {
        {
            let mut state = self.state.borrow_mut();
            state.step = next;
            state.revision += 1;
        }
        self.hidden("email-step", next != Step::Email);
        self.hidden("password-step", next != Step::Password);
        self.hidden("code-step", next != Step::Code);
        self.remember();
    }

    fn restore(&self) {
        let saved = self
            .window
            .session_storage()
            .ok()
            .flatten()
            .and_then(|storage| storage.get_item(PROGRESS_KEY).ok().flatten())
            .and_then(|text| serde_json::from_str::<Progress>(&text).ok())
            .filter(|saved| {
                let state = self.state.borrow();
                saved.owner == state.owner && saved.terms_version == state.terms_version
            });
        let Some(saved) = saved else {
            self.clear_progress();
            self.set_step(Step::Email);
            return;
        };
        let email: String = saved.email.chars().take(254).collect();
        self.input("password-email").set_value(&email);
        if email.contains('@') {
            self.input("login-email").set_value(&email);
        }
        self.state.borrow_mut().challenge = saved
            .challenge
            .filter(|pending| pending.expires_at > Date::now());
        if saved.step == Step::Code && self.show_code_step() {
            return;
        }
        self.set_step(if saved.step == Step::Password {
            Step::Password
        } else {
            Step::Email
        });
    }

    fn stop_resend_timer(&self) {
        if let Some(timer) = self.resend_timer.take() {
            self.window.clear_interval_with_handle(timer);
        }
    }

    fn draw_resend(&self) -> bool {
        let resend_at = self
            .state
            .borrow()
            .challenge
            .as_ref()
            .map_or(0., |c| c.resend_at);
        let left = ((resend_at - Date::now()) / 1000.).ceil().max(0.) as u32;
        self.button("resend-code").set_disabled(left > 0);
        if left > 0 {
            self.text(
                "resend-code",
                &self.t("{0} 秒后可重新发送", &[&left.to_string()]),
            );
        } else {
            self.text("resend-code", &self.t("重新发送", &[]));
            self.stop_resend_timer();
        }
        left > 0
    }

    fn show_code_step(&self) -> bool {
        let Some(challenge) = self.state.borrow().challenge.clone() else {
            return false;
        };
        let now = Date::now();
        if challenge.expires_at <= now {
            return false;
        }
        let minutes = ((challenge.expires_at - now) / 60_000.).ceil().max(1.) as u32;
        self.text(
            "code-sent",
            &self.t(
                "验证码已发送至 {0}，{1} 分钟内有效。",
                &[&challenge.email, &minutes.to_string()],
            ),
        );
        self.set_step(Step::Code);
        let code = self.input("login-code");
        code.set_value("");
        let _ = code.focus();
        self.stop_resend_timer();
        if self.draw_resend() {
            let callback = self.resend_tick.as_ref().unchecked_ref();
            self.resend_timer.set(
                self.window
                    .set_interval_with_callback_and_timeout_and_arguments_0(callback, 1000)
                    .ok(),
            );
        }
        true
    }

    async fn load_captcha(&self) -> Result<(), Failure> {
        self.input("login-captcha").set_value("");
        self.button("send-code").set_disabled(true);
        self.state.borrow_mut().captcha_id.clear();
        let refresh = self.button("refresh-captcha");
        refresh.set_disabled(true);
        let next = self
            .request::<Captcha>("/api/auth/captcha", "POST", Some(json!({})))
            .await;
        refresh.set_disabled(false);
        let next = next?;
        self.state.borrow_mut().captcha_id = next.id;
        self.element::<HtmlImageElement>("captcha-image")
            .set_src(&next.image);
        self.button("send-code").set_disabled(false);
        Ok(())
    }

    async fn start(&self) -> Result<(), Failure> {
        let revision = self.state.borrow().revision;
        let session: Session = self.request("/api/session", "GET", None).await?;
        if session.auth != "email" || (session.account.is_some() && !session.terms_required) {
            self.finish();
            return Ok(());
        }
        let open_signup = session.signup.as_deref() == Some("open");
        self.hidden("login-access", open_signup || session.terms_required);
        {
            let mut state = self.state.borrow_mut();
            if state.terms_version != session.terms_version {
                self.input("accept-terms").set_checked(false);
            }
            state.csrf = session.csrf_token;
            state.owner = session.draft_owner.clone().unwrap_or_default();
            state.terms_version = session.terms_version;
            state.terms_account = session
                .account
                .and_then(|account| account.username.or(account.email));
            state.terms_owner = session.draft_owner.or_else(|| {
                state
                    .terms_account
                    .as_ref()
                    .map(|login| format!("account:{login}"))
            });
            self.hidden("terms-option", state.terms_version.is_none());
        }
        self.hidden("terms-step", !session.terms_required);
        if session.terms_required {
            self.clear_progress();
            for id in ["email-step", "code-step", "password-step"] {
                self.hidden(id, true);
            }
            self.text("login-heading", &self.t("请确认更新后的条款", &[]));
            self.text(
                "login-lead",
                &self.t(
                    "使用条款已更新。请阅读当前版本并确认，已有记录和运行会保留。",
                    &[],
                ),
            );
            let _ = self.input("accept-terms").focus();
            return Ok(());
        }
        self.text("login-heading", &self.t("登录研究工作台", &[]));
        if let Ok(Some(storage)) = self.window.session_storage() {
            let _ = storage.remove_item("theorem-os.web-api-key.v1");
        }
        let lead = if open_signup {
            self.t("用邮箱登录，新用户会自动创建账号。", &[])
        } else {
            self.t(
                "可使用已分配的用户名和密码，或已获准邮箱的验证码登录。",
                &[],
            )
        };
        self.text("login-lead", &lead);
        self.button("password-submit").set_disabled(false);
        if self.state.borrow().revision == revision {
            self.restore();
        } else {
            self.remember();
        }
        self.load_captcha().await
    }

    fn finish(&self) {
        self.clear_progress();
        let _ = self.window.location().replace(&self.destination);
    }

    fn with_terms(&self, mut body: Value) -> Value {
        if let Some(version) = &self.state.borrow().terms_version {
            body["terms"] = json!(self.input("accept-terms").checked());
            body["termsVersion"] = json!(version);
        }
        body
    }

    fn require_terms(&self) -> bool {
        let terms = self.input("accept-terms");
        if self.state.borrow().terms_version.is_none() || terms.checked() {
            return true;
        }
        self.invalid("请先阅读并同意使用条款与隐私说明。", &terms);
        false
    }

    async fn post(&self, path: &str, body: Value) -> Result<(), Failure> {
        self.request::<Value>(path, "POST", Some(body)).await?;
        Ok(())
    }

    async fn send_code(&self) {
        let button = self.button("send-code");
        if button.disabled() {
            return;
        }
        let email = self.input("login-email");
        let requested = normalized(&email.value());
        if !email.check_validity() || requested.is_empty() {
            self.invalid("请输入有效的邮箱地址。", &email);
            return;
        }
        let captcha = self.input("login-captcha");
        let answer = captcha.value().trim().to_owned();
        if !digits(&answer, 5) {
            self.invalid("请输入图中的 5 位数字。", &captcha);
            return;
        }
        if !self.require_terms() {
            return;
        }
        button.set_disabled(true);
        let (revision, captcha_id) = {
            let state = self.state.borrow();
            (state.revision, state.captcha_id.clone())
        };
        self.guard(async {
            let sent: SentCode = match self
                .request(
                    "/api/auth/code",
                    "POST",
                    Some(json!({"email": requested, "captchaId": captcha_id, "captcha": answer})),
                )
                .await
            {
                Ok(sent) => sent,
                Err(error) => {
                    // Each submission consumes its captcha, including a rejected submission.
                    let _ = self.load_captcha().await;
                    return Err(error);
                }
            };
            let now = Date::now();
            let same_step = {
                let mut state = self.state.borrow_mut();
                state.challenge = Some(Challenge {
                    email: sent.email,
                    expires_at: now + f64::from(sent.expires_in_seconds) * 1000.,
                    resend_at: now + f64::from(sent.resend_after_seconds) * 1000.,
                });
                state.step == Step::Email && state.revision == revision
            };
            if !same_step || normalized(&email.value()) != requested || !self.show_code_step() {
                self.remember();
            }
            button.set_disabled(false);
            Ok(())
        })
        .await;
    }

    async fn verify_code(&self) {
        let button = self.button("verify-code");
        if button.disabled() {
            return;
        }
        let input = self.input("login-code");
        let code = input.value().trim().to_owned();
        if !digits(&code, 6) {
            self.invalid("请输入邮件中的 6 位验证码。", &input);
            return;
        }
        let Some(email) = self
            .state
            .borrow()
            .challenge
            .as_ref()
            .map(|pending| pending.email.clone())
        else {
            return;
        };
        let body = self.with_terms(json!({ "email": email, "code": code }));
        self.submit(button, async {
            self.post("/api/auth/verify", body).await?;
            self.finish();
            Ok(())
        })
        .await;
    }

    async fn password_login(&self) {
        let button = self.button("password-submit");
        if button.disabled() {
            return;
        }
        let login = self.input("password-email");
        let username = login.value().trim().to_owned();
        if !login.check_validity() || username.is_empty() {
            self.invalid("请输入用户名或邮箱。", &login);
            return;
        }
        let input = self.input("login-password");
        let password = input.value();
        if password.is_empty() {
            self.invalid("请输入密码。", &input);
            return;
        }
        if !self.require_terms() {
            return;
        }
        let body = self.with_terms(json!({ "login": username, "password": password }));
        self.submit(button, async {
            self.post("/api/auth/password/login", body).await?;
            input.set_value("");
            self.finish();
            Ok(())
        })
        .await;
    }

    async fn confirm_terms(&self) {
        let button = self.button("confirm-terms");
        if button.disabled() || !self.require_terms() {
            return;
        }
        let body = self.with_terms(json!({}));
        self.submit(button, async {
            self.post("/api/auth/terms", body).await?;
            self.finish();
            Ok(())
        })
        .await;
    }

    async fn submit(
        &self,
        button: HtmlButtonElement,
        action: impl Future<Output = Result<(), Failure>>,
    ) {
        button.set_disabled(true);
        self.guard(action).await;
        button.set_disabled(false);
    }

    fn leave_account(&self) {
        self.clear_progress();
        if let (Ok(Some(storage)), Ok(crypto)) = (self.window.local_storage(), self.window.crypto())
        {
            let mut event = json!({ "nonce": crypto.random_uuid() });
            if let Some(owner) = &self.state.borrow().terms_owner {
                event["owner"] = owner.as_str().into();
            }
            let _ = storage.set_item("theorem-os.web-account-left.v1", &event.to_string());
        }
        if let Ok(Some(storage)) = self.window.session_storage() {
            for key in [
                "theorem-os.web-draft-owner.v1",
                "theorem-os.web-draft.v1",
                "theorem-os.web-draft-recovery.v1",
                "theorem-os.web-submission.v1",
                "theoremos.research.selection",
                "theoremos.research.selection.environment",
                "theorem-os.research-entry.v1",
                "theorem-os.web-api-key.v1",
            ] {
                let _ = storage.remove_item(key);
            }
            // Work backward because removing a draft changes the index of later entries.
            for index in (0..storage.length().unwrap_or_default()).rev() {
                if let Ok(Some(key)) = storage.key(index)
                    && (key.starts_with("theorem-os.natural-research-draft.v1:")
                        || key.starts_with("theorem-os.chat-draft."))
                {
                    let _ = storage.remove_item(&key);
                }
            }
        }
        self.input("accept-terms").set_checked(false);
    }

    async fn logout(&self) {
        let button = self.button("terms-logout");
        if button.disabled() {
            return;
        }
        self.submit(button, async {
            self.post("/api/auth/logout", json!({})).await?;
            self.leave_account();
            self.start().await
        })
        .await;
    }

    async fn delete_account(&self) {
        let button = self.button("terms-delete-account");
        if button.disabled() {
            return;
        }
        let confirmation = self.input("terms-delete-email");
        let login = normalized(&confirmation.value());
        if self.state.borrow().terms_account.as_deref() != Some(&login) {
            self.invalid("请输入当前账号的用户名或邮箱以确认删除。", &confirmation);
            return;
        }
        self.submit(button, async {
            self.request::<Value>("/api/auth/account", "DELETE", Some(json!({"login": login})))
                .await?;
            self.leave_account();
            confirmation.set_value("");
            self.start().await
        })
        .await;
    }

    async fn show_email_step(&self, focus: &str) {
        self.set_step(Step::Email);
        self.stop_resend_timer();
        let revision = self.state.borrow().revision;
        self.guard(self.load_captcha()).await;
        if self.state.borrow().revision == revision {
            let _ = self.input(focus).focus();
        }
    }

    fn show_password_step(&self) {
        let email = self.input("login-email").value();
        let login = self.input("password-email");
        if !email.is_empty() {
            login.set_value(&email);
        } else if let Some(challenge) = &self.state.borrow().challenge {
            login.set_value(&challenge.email);
        }
        self.set_step(Step::Password);
        self.show_error("");
        let _ = login.focus();
    }
}

impl Drop for Login {
    fn drop(&mut self) {
        self.stop_resend_timer();
    }
}

fn normalized(address: &str) -> String {
    address.trim().to_lowercase()
}

fn digits(text: &str, count: usize) -> bool {
    text.len() == count && text.bytes().all(|byte| byte.is_ascii_digit())
}

#[wasm_bindgen]
pub struct LoginPage {
    view: Rc<Login>,
    listeners: Vec<Listener>,
}

impl LoginPage {
    fn listen(
        &mut self,
        id: &str,
        event: &'static str,
        mut handler: impl FnMut(Rc<Login>) + 'static,
    ) -> Result<(), JsValue> {
        let view = self.view.clone();
        let target = view.element::<HtmlElement>(id);
        self.listeners
            .push(Listener::new(target.into(), event, move |e: Event| {
                if event == "submit" {
                    e.prevent_default();
                }
                handler(view.clone());
            })?);
        Ok(())
    }
}

#[wasm_bindgen]
pub fn mount_login() -> Result<LoginPage, JsValue> {
    let window = web_sys::window().ok_or(JsValue::UNDEFINED)?;
    let document = window.document().ok_or(JsValue::UNDEFINED)?;
    let search = window.location().search()?;
    let destination = crate::share_continuation::share_login_destination(&search)
        .unwrap_or_else(|| login_return::destination(&search));
    let presentation = Presentation::new(&window, &document, &search)?;
    let view = Rc::new_cyclic(|weak: &std::rc::Weak<Login>| {
        let weak = weak.clone();
        Login {
            window,
            document,
            destination,
            presentation,
            state: RefCell::new(State {
                csrf: String::new(),
                captcha_id: String::new(),
                step: Step::Email,
                revision: 0,
                owner: String::new(),
                challenge: None,
                terms_version: None,
                terms_account: None,
                terms_owner: None,
            }),
            resend_timer: Cell::default(),
            resend_tick: Closure::new(move || {
                if let Some(view) = weak.upgrade() {
                    view.draw_resend();
                }
            }),
        }
    });
    let mut page = LoginPage {
        view: view.clone(),
        listeners: Vec::new(),
    };
    page.listen("locale-switch", "click", |view| {
        view.remember();
        let _ = view.presentation.switch_locale(&view.window);
    })?;
    let feedback = view.clone();
    page.listen("login-feedback", "click", move |_| {
        let _ = feedback
            .presentation
            .update_feedback(&feedback.window, &feedback.document);
    })?;
    page.listen("email-step", "submit", |view| {
        spawn_local(async move { view.send_code().await })
    })?;
    page.listen("code-step", "submit", |view| {
        spawn_local(async move { view.verify_code().await })
    })?;
    page.listen("password-step", "submit", |view| {
        spawn_local(async move { view.password_login().await })
    })?;
    page.listen("terms-step", "submit", |view| {
        spawn_local(async move { view.confirm_terms().await })
    })?;
    page.listen("terms-logout", "click", |view| {
        spawn_local(async move { view.logout().await })
    })?;
    page.listen("terms-delete-account", "click", |view| {
        spawn_local(async move { view.delete_account().await })
    })?;
    for (id, count) in [("login-code", 6), ("login-captcha", 5)] {
        page.listen(id, "input", move |view| {
            let input = view.input(id);
            let previous = input.value();
            let filtered: String = previous
                .chars()
                .filter(char::is_ascii_digit)
                .take(count)
                .collect();
            if filtered != previous {
                input.set_value(&filtered);
            }
        })?;
    }
    page.listen("refresh-captcha", "click", |view| {
        spawn_local(async move {
            view.guard(view.load_captcha()).await;
            let _ = view.input("login-captcha").focus();
        })
    })?;
    page.listen("change-email", "click", |view| {
        spawn_local(async move { view.show_email_step("login-email").await })
    })?;
    page.listen("resend-code", "click", |view| {
        spawn_local(async move { view.show_email_step("login-captcha").await })
    })?;
    page.listen("use-password", "click", |view| view.show_password_step())?;
    page.listen("use-code", "click", |view| {
        let login = view.input("password-email").value();
        let email = view.input("login-email");
        if login.contains('@') {
            email.set_value(&login);
        }
        view.show_error("");
        let pending = view
            .state
            .borrow()
            .challenge
            .as_ref()
            .is_some_and(|c| c.email == normalized(&email.value()));
        if !pending || !view.show_code_step() {
            spawn_local(async move { view.show_email_step("login-email").await });
        }
    })?;
    view.button("use-password").set_disabled(false);
    spawn_local(async move { view.guard(view.start()).await });
    Ok(page)
}
