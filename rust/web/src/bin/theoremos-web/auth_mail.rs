//! The URL is supplied by the workbench's validated mail configuration.
//! Transport diagnostics are never returned or logged with credentials.
use lettre::{Message, SmtpTransport, Transport, message::header::ContentType};
use url::Url;
// Extended Nodemailer connection options continue through the hosted transport.
fn supported(raw: &str) -> bool {
    raw == "log:"
        || Url::parse(raw).is_ok_and(|u| {
            matches!(u.scheme(), "smtp" | "smtps")
                && u.path().trim_matches('/').is_empty()
                && u.query_pairs().all(|(k, v)| {
                    matches!(k.as_ref(), "ignoreTLS" | "requireTLS")
                        && matches!(v.as_ref(), "true" | "false")
                })
        })
}
pub(super) fn send(
    url: &str,
    from: &str,
    email: &str,
    code: &str,
    socket: &std::path::Path,
) -> Result<(), ()> {
    if !supported(url) {
        // Only delivery crosses the private socket. The listener owns the code and can revoke it during delivery.
        let body = serde_json::json!({"email":email, "code":code});
        let (status, _) = tokio::runtime::Handle::current()
            .block_on(crate::run_write::dispatch(socket, "/mail/code", body))
            .map_err(|_| ())?;
        return (status == 200).then_some(()).ok_or(());
    }
    if url == "log:" {
        eprintln!("[login code] {email}: {code}");
        return Ok(());
    }
    let mut endpoint = Url::parse(url).map_err(|_| ())?;
    if endpoint.scheme() == "smtp" {
        let options = endpoint
            .query_pairs()
            .collect::<std::collections::HashMap<_, _>>();
        let tls = if options.get("requireTLS").is_some_and(|v| *v == "true") {
            Some("required")
        } else if options.get("ignoreTLS").is_some_and(|v| *v == "true") {
            None
        } else {
            Some("opportunistic")
        };
        let port = endpoint.port().unwrap_or(587);
        endpoint.set_query(None);
        endpoint.set_port(Some(port)).map_err(|_| ())?;
        if let Some(tls) = tls {
            endpoint.query_pairs_mut().append_pair("tls", tls);
        }
    }
    let text = format!(
        "你的 TheoremOS 登录验证码是 {code}，10 分钟内有效。\n如果不是你本人操作，请忽略这封邮件。\n\nYour TheoremOS login code is {code}. It expires in 10 minutes.\n"
    );
    let message = Message::builder()
        .from(from.parse().map_err(|_| ())?)
        .to(email.parse().map_err(|_| ())?)
        .subject(format!("TheoremOS 登录验证码 {code}"))
        .header(ContentType::TEXT_PLAIN)
        .body(text)
        .map_err(|_| ())?;
    SmtpTransport::from_url(endpoint.as_str())
        .map_err(|_| ())?
        .build()
        .send(&message)
        .map(|_| ())
        .map_err(|_| ())
}
