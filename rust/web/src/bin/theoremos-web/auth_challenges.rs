//! Short-lived challenges and sliding windows belong to the HTTP listener.
use super::{ReadError, digest};
use base64::{Engine, engine::general_purpose::STANDARD};
use hmac::{Hmac, Mac};
use rand::{Rng, RngCore, rngs::OsRng};
use serde_json::{Value, json};
use sha2::Sha256;
use std::{collections::HashMap, fs, path::Path};
use subtle::ConstantTimeEq;
pub(super) type Result<T> = std::result::Result<T, ReadError>;
pub(super) fn uuid() -> Result<String> {
    Ok(fs::read_to_string("/proc/sys/kernel/random/uuid")?
        .trim()
        .into())
}
pub(super) fn at(root: &Path, dir: &str, key: &str) -> std::path::PathBuf {
    root.join(dir).join(format!("{}.json", digest(key)))
}
pub(super) fn hmac(key: &[u8], value: &str) -> [u8; 32] {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("HMAC accepts arbitrary keys");
    mac.update(value.as_bytes());
    mac.finalize().into_bytes().into()
}
pub(super) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|c| format!("{c:02x}")).collect()
}
pub(super) fn unhex(value: &Value, len: usize) -> Option<Vec<u8>> {
    let s = value.as_str()?;
    if s.len() != len * 2
        || !s
            .bytes()
            .all(|c| c.is_ascii_digit() || matches!(c, b'a'..=b'f'))
    {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|n| u8::from_str_radix(&s[n..n + 2], 16).ok())
        .collect()
}
struct Code {
    digest: [u8; 32],
    sent: i64,
    attempts: u8,
}
#[derive(Default)]
pub(super) struct Challenges {
    key: Option<[u8; 32]>,
    limits: HashMap<String, Vec<i64>>,
    captchas: HashMap<String, (String, i64)>,
    codes: HashMap<String, Code>,
    sending: HashMap<String, String>,
    pub failed_mail: u64,
    pub last_failed_mail: Option<String>,
}
impl Challenges {
    pub fn invalidate(&mut self, login: &str) {
        self.codes.remove(login);
        self.sending.remove(login);
    }
    pub fn allow(&mut self, key: String, maximum: usize, window: i64, now: i64) -> bool {
        self.limits
            .retain(|_, v| v.last().is_some_and(|t| now - t <= 3_600_000));
        let times = self.limits.entry(key).or_default();
        times.retain(|t| now - t < window);
        if times.len() >= maximum {
            return false;
        }
        times.push(now);
        true
    }
    pub fn captcha(&mut self, ip: &str, now: i64) -> Result<Value> {
        self.captchas.retain(|_, (_, end)| *end > now);
        if !self.allow(format!("captcha:{ip}"), 30, 600_000, now) || self.captchas.len() >= 5000 {
            return Err(ReadError::Http(429, "请求过于频繁，请稍后重试。"));
        }
        let id = uuid()?;
        let answer = format!("{:05}", OsRng.gen_range(0..100_000));
        let image = svg(&answer);
        self.captchas.insert(id.clone(), (answer, now + 300_000));
        Ok(json!({"id":id,"image":format!("data:image/svg+xml;base64,{}",STANDARD.encode(image))}))
    }
    pub fn spend_captcha(&mut self, ip: &str, body: &Value, now: i64) -> Result<()> {
        if !self.allow(format!("code-ip:{ip}"), 10, 600_000, now) {
            return Err(ReadError::Http(429, "请求过于频繁，请稍后重试。"));
        }
        let value = code_text(&body["captcha"]);
        let entry = body["captchaId"]
            .as_str()
            .and_then(|k| self.captchas.remove(k));
        if !entry.is_some_and(|(answer, end)| now < end && value == answer) {
            return Err(ReadError::Http(
                400,
                "图形验证码不正确或已过期，请换一张重试。",
            ));
        }
        Ok(())
    }
    pub fn begin_send(&mut self, email: &str, now: i64) -> Result<String> {
        self.codes.retain(|_, c| now - c.sent < 600_000);
        if self.sending.contains_key(email)
            || self.codes.get(email).is_some_and(|c| now - c.sent < 60_000)
        {
            return Err(ReadError::Http(429, "验证码刚刚发送过，请稍后重试。"));
        }
        if !self.allow(format!("code-email:{email}"), 5, 3_600_000, now) {
            return Err(ReadError::Http(
                429,
                "这个邮箱的验证码请求过多，请一小时后再试。",
            ));
        }
        let request = uuid()?;
        self.sending.insert(email.into(), request.clone());
        Ok(request)
    }
    pub fn finish_send(&mut self, email: &str, id: &str) -> bool {
        if self.sending.get(email).is_some_and(|request| request == id) {
            self.sending.remove(email);
            true
        } else {
            false
        }
    }
    fn hash_code(&mut self, email: &str, code: &str) -> [u8; 32] {
        let key = self.key.get_or_insert_with(|| {
            let mut k = [0; 32];
            OsRng.fill_bytes(&mut k);
            k
        });
        hmac(key, &format!("{email}\n{code}"))
    }
    pub fn sent(&mut self, email: &str, code: &str, now: i64) {
        let digest = self.hash_code(email, code);
        self.codes.insert(
            email.into(),
            Code {
                digest,
                sent: now,
                attempts: 0,
            },
        );
    }
    pub fn verify(&mut self, email: &str, value: &Value, now: i64) -> Result<()> {
        let text = code_text(value);
        let digest = self.hash_code(email, &text);
        let c = self
            .codes
            .get_mut(email)
            .filter(|c| now - c.sent < 600_000)
            .ok_or(ReadError::Http(400, "验证码已过期，请重新获取。"))?;
        if text.len() != 6
            || !text.bytes().all(|c| c.is_ascii_digit())
            || !bool::from(digest.ct_eq(&c.digest))
        {
            c.attempts += 1;
            if c.attempts >= 5 {
                self.codes.remove(email);
                return Err(ReadError::Http(400, "验证码错误次数过多，请重新获取。"));
            }
            return Err(ReadError::Http(400, "验证码不正确。"));
        }
        self.codes.remove(email);
        Ok(())
    }
}
fn code_text(value: &Value) -> String {
    if let Some(s) = value.as_str() {
        s.trim().to_owned()
    } else {
        value.as_u64().map(|n| n.to_string()).unwrap_or_default()
    }
}
fn svg(answer: &str) -> String {
    use std::fmt::Write;
    let mut r = rand::thread_rng();
    let width = 36 + answer.len() * 30;
    let mut svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="56" viewBox="0 0 {width} 56"><rect width="100%" height="100%" fill="#f3f1ea"/>"##
    );
    for _ in 0..4 {
        let _ = write!(
            svg,
            r##"<path d="M{:.1} {:.1} Q{:.1} {:.1} {:.1} {:.1}" stroke="#a8a294" stroke-width="1.4" fill="none"/>"##,
            r.gen_range(0.0..20.0),
            r.gen_range(4.0..52.0),
            r.gen_range(30.0..width as f64 - 30.0),
            r.gen_range(0.0..56.0),
            r.gen_range(width as f64 - 20.0..width as f64),
            r.gen_range(4.0..52.0)
        );
    }
    const DIGITS: [&[usize]; 10] = [
        &[0, 1, 2, 3, 4, 5],
        &[1, 2],
        &[0, 1, 6, 4, 3],
        &[0, 1, 6, 2, 3],
        &[5, 6, 1, 2],
        &[0, 5, 6, 2, 3],
        &[0, 5, 6, 4, 3, 2],
        &[0, 1, 2],
        &[0, 1, 2, 3, 4, 5, 6],
        &[0, 1, 2, 3, 5, 6],
    ];
    const STROKES: [[f64; 4]; 7] = [
        [2., 2., 18., 2.],
        [18., 2., 18., 18.],
        [18., 18., 18., 34.],
        [2., 34., 18., 34.],
        [2., 18., 2., 34.],
        [2., 2., 2., 18.],
        [2., 18., 18., 18.],
    ];
    for (idx, digit) in answer.bytes().enumerate() {
        let mut path = String::new();
        for n in DIGITS[(digit - b'0') as usize] {
            let [a, b, c, d] = STROKES[*n].map(|p| p + r.gen_range(-1.6..1.6));
            let _ = write!(path, "M{a:.1} {b:.1}L{c:.1} {d:.1}");
        }
        let _ = write!(
            svg,
            r##"<path transform="translate({:.1} {:.1}) rotate({:.1} 10 18) skewX({:.1})" d="{path}" stroke="#292824" stroke-width="{:.1}" stroke-linecap="round" fill="none"/>"##,
            20. + idx as f64 * 30. + r.gen_range(-3.0..3.),
            10. + r.gen_range(-3.0..3.),
            r.gen_range(-14.0..14.),
            r.gen_range(-10.0..10.),
            r.gen_range(2.6..3.4)
        );
    }
    for _ in 0..24 {
        let _ = write!(
            svg,
            r##"<circle cx="{:.1}" cy="{:.1}" r="{:.1}" fill="#8f897b"/>"##,
            r.gen_range(0.0..width as f64),
            r.gen_range(0.0..56.0),
            r.gen_range(0.6..1.6)
        );
    }
    svg.push_str("</svg>");
    svg
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::identity::{
        auth::{Action, Gate},
        *,
    };
    use regex::Regex;
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpListener,
        sync::{Arc, Mutex},
    };

    // Capture the SMTP envelope on loopback, using exactly the same transport as a real mail server.
    fn mailbox() -> (String, std::thread::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!(
            "smtp://fixture%40example.org:p%3Aword@{}?name=fixture.example.org&authMethod=PLAIN",
            listener.local_addr().unwrap()
        );
        let thread = std::thread::spawn(move || {
            let (socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(std::time::Duration::from_secs(5)))
                .unwrap();
            let mut client = BufReader::new(socket);
            client
                .get_mut()
                .write_all(b"220 local.test SMTP ready\r\n")
                .unwrap();
            let mut data = false;
            let mut received = String::new();
            loop {
                let mut line = String::new();
                if client.read_line(&mut line).unwrap() == 0 {
                    break;
                }
                let reply = if data && line == ".\r\n" {
                    data = false;
                    "250 OK\r\n"
                } else if data {
                    received.push_str(&line);
                    continue;
                } else if line.starts_with("EHLO") {
                    assert_eq!(line, "EHLO fixture.example.org\r\n");
                    "250-local.test\r\n250-8BITMIME\r\n250 AUTH PLAIN LOGIN\r\n"
                } else if let Some(credentials) = line.strip_prefix("AUTH PLAIN ") {
                    assert_eq!(
                        STANDARD.decode(credentials.trim()).unwrap(),
                        b"\0fixture@example.org\0p:word"
                    );
                    "235 2.7.0 Authenticated\r\n"
                } else if line.starts_with("MAIL FROM:") {
                    assert_eq!(line.trim_end(), "MAIL FROM:<login@example.org>");
                    "250 OK\r\n"
                } else if line.starts_with("RCPT TO:") {
                    assert_eq!(line.trim_end(), "RCPT TO:<reader@example.org>");
                    "250 OK\r\n"
                } else if line.starts_with("DATA") {
                    data = true;
                    "354 Ready\r\n"
                } else if line.starts_with("QUIT") {
                    break;
                } else {
                    "250 OK\r\n"
                };
                client.get_mut().write_all(reply.as_bytes()).unwrap();
                if !received.is_empty() && !data {
                    break;
                }
            }
            assert!(received.contains("reader@example.org"));
            let (headers, body) = received.split_once("\r\n\r\n").unwrap();
            for header in [
                "From: Workbench <login@example.org>",
                "MIME-Version: 1.0",
                "Message-ID:",
                "Subject:",
            ] {
                assert!(headers.contains(header), "missing {header}");
            }
            let body = if headers
                .to_ascii_lowercase()
                .contains("content-transfer-encoding: base64")
            {
                String::from_utf8(
                    STANDARD
                        .decode(body.split_ascii_whitespace().collect::<String>())
                        .unwrap(),
                )
                .unwrap()
            } else {
                body.replace("=\r\n", "").replace("=20", " ")
            };
            Regex::new(r"Your TheoremOS login code is (\d{6})")
                .unwrap()
                .captures(&body)
                .unwrap()[1]
                .to_string()
        });
        (url, thread)
    }
    #[test]
    fn removing_then_readmitting_an_address_invalidates_issued_and_pending_codes() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path();
        let settings = serde_json::from_value(json!({
            "ttl":3600000,"locale":"en-US","context":{},"auth":{
                "signup":"open","admins":[],"allowlist":[],"allowlistFile":path.join("allowlist.txt")
            }
        })).unwrap();
        let mut s = Sessions::default();
        s.update(Update::Start {
            settings,
            sessions: vec![],
        });
        let email = "reader@example.org";
        let body = json!({"email":email});
        s.update_allowlist(path, &body, false).unwrap();
        s.challenges.sent(email, "123456", 0);
        // The previous code is still valid when a resend is in flight.
        let dispatch = s.challenges.begin_send(email, 60_001).unwrap();
        s.update_allowlist(path, &body, true).unwrap();
        s.update_allowlist(path, &body, false).unwrap();
        assert!(!s.challenges.finish_send(email, &dispatch));
        assert!(matches!(
            s.challenges.verify(email, &json!("123456"), 60_002),
            Err(ReadError::Http(400, _))
        ));
    }

    #[test]
    fn signup_from_one_time_captcha_through_smtp_and_password_reset() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path();
        let (url, received) = mailbox();
        let bootstrap = "1".repeat(64);
        let csrf = "2".repeat(64);
        let cookies = format!("theoremos_bootstrap={bootstrap}");
        let settings=serde_json::from_value(json!({"ttl":3600000,"locale":"en-US","auth":{"signup":"open","admins":[],"allowlist":[],"smtpUrl":url,"from":"Workbench <login@example.org>"},"context":{"dataRoot":path,"base":{"termsVersion":"v1"}}})).unwrap();
        let s = Arc::new(Mutex::new(Sessions::default()));
        s.lock().unwrap().update(Update::Start {
            settings,
            sessions: vec![Session {
                id: bootstrap.clone(),
                csrf: csrf.clone(),
                touched_at: chrono::Utc::now().timestamp_millis(),
                account: None,
                password_reset_until: None,
            }],
        });
        let run = |cookies: &str, csrf: &str, route: &str, body: Value| -> Result<Reply> {
            let Gate { id, mut reply } = s.lock().unwrap().auth_gate(path, cookies, csrf)?.unwrap();
            if reply.status == 200 {
                reply.body = Action {
                    sessions: &s,
                    root: path,
                    cookies,
                    secure: false,
                    id: &id,
                    route,
                    method: "POST",
                    ip: "127.0.0.1",
                    body: &body,
                }
                .execute(&mut reply)?;
            }
            Ok(reply)
        };
        let challenge = run(&cookies, &csrf, "/api/auth/captcha", Value::Null)
            .unwrap()
            .body;
        let id = challenge["id"].as_str().unwrap();
        let answer = s.lock().unwrap().challenges.captchas[id].0.clone();
        let body = json!({"captchaId":id,"captcha":answer,"email":"Reader@example.org"});
        assert_eq!(
            run(&cookies, &csrf, "/api/auth/code", body.clone())
                .unwrap()
                .body["expiresInSeconds"],
            600
        );
        assert!(matches!(
            run(&cookies, &csrf, "/api/auth/code", body),
            Err(ReadError::Http(400, _))
        ));
        let code = received.join().unwrap();
        let verified = run(
            &cookies,
            &csrf,
            "/api/auth/verify",
            json!({"email":"reader@example.org","code":code,"terms":true,"termsVersion":"v1"}),
        )
        .unwrap();
        assert_eq!(verified.body["account"]["email"], "reader@example.org");
        assert!(!s.lock().unwrap().active.contains_key(&bootstrap));
        let id = verified.cookies[0].split(';').next().unwrap();
        let csrf = verified.body["csrfToken"].as_str().unwrap();
        let stored = record(&at(path, "accounts", "reader@example.org"))
            .unwrap()
            .unwrap();
        assert_eq!(stored["termsVersion"], "v1");
        assert!(matches!(
            run(
                id,
                csrf,
                "/api/auth/verify",
                json!({"email":"reader@example.org","code":code})
            ),
            Err(ReadError::Http(400, _))
        ));
        assert_eq!(
            run(
                id,
                csrf,
                "/api/auth/password",
                json!({"password":"new local fixture password"})
            )
            .unwrap()
            .body["passwordSet"],
            true
        );
        assert!(matches!(
            run(
                id,
                csrf,
                "/api/auth/password",
                json!({"password":"second local fixture password"})
            ),
            Err(ReadError::Http(403, _))
        ));
        assert_eq!(
            run(
                id,
                csrf,
                "/api/auth/password/login",
                json!({"login":"reader@example.org","password":"new local fixture password"})
            )
            .unwrap()
            .status,
            200
        );
    }
}
