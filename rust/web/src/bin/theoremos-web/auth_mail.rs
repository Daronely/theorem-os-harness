//! Native SMTP delivery. Transport diagnostics may contain secrets, so callers get a generic error.
use lettre::{
    Message, SmtpTransport, Transport,
    message::header::{ContentType, MIME_VERSION_1_0},
    transport::smtp::{
        SmtpTransportBuilder,
        authentication::{Credentials, Mechanism},
        client::{Certificate, CertificateStore, Tls, TlsParameters, TlsVersion},
        extension::ClientId,
    },
};
use percent_encoding::percent_decode_str;
use std::collections::HashMap;
use url::{Host, Url};

struct Smtp {
    endpoint: Url,
    hello: Option<String>,
    servername: Option<String>,
    credentials: Option<Credentials>,
    authentication: Option<Mechanism>,
    trust_root: Option<Certificate>,
    tls_version: TlsVersion,
    reject_unauthorized: bool,
    ignore_tls: bool,
    require_tls: bool,
}

fn host_literal(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 253
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b".-:[]".contains(&byte))
}

impl Smtp {
    fn parse(raw: &str) -> Result<Self, ()> {
        let endpoint = Url::parse(raw).map_err(|_| ())?;
        if !matches!(endpoint.scheme(), "smtp" | "smtps")
            || endpoint.host().is_none()
            || endpoint.port() == Some(0)
            || !endpoint.path().trim_matches('/').is_empty()
            || endpoint.fragment().is_some()
        {
            return Err(());
        }

        let mut options = HashMap::new();
        for (key, value) in endpoint.query_pairs() {
            if options.insert(key, value).is_some() {
                return Err(());
            }
        }
        let read_bool = |name, default| match options.get(name).map(|value| value.as_ref()) {
            None => Ok(default),
            Some("true") => Ok(true),
            Some("false") => Ok(false),
            _ => Err(()),
        };
        let read_host = |name| match options.get(name) {
            Some(value) if host_literal(value) => Ok(Some(value.to_string())),
            None => Ok(None),
            _ => Err(()),
        };
        let ignore_tls = read_bool("ignoreTLS", false)?;
        let require_tls = read_bool("requireTLS", false)?;
        if (ignore_tls && require_tls)
            || options.keys().any(|key| {
                !matches!(
                    key.as_ref(),
                    "ignoreTLS"
                        | "requireTLS"
                        | "name"
                        | "servername"
                        | "tls.servername"
                        | "tls.rejectUnauthorized"
                        | "tls.minVersion"
                        | "tls.ca"
                        | "authMethod"
                )
            })
        {
            return Err(());
        }
        let hello = read_host("name")?;
        let servername = read_host("tls.servername")?.or(read_host("servername")?);
        let authentication = match options
            .get("authMethod")
            .map(|value| value.trim().to_ascii_uppercase())
            .as_deref()
        {
            None => None,
            Some("PLAIN") => Some(Mechanism::Plain),
            Some("LOGIN") => Some(Mechanism::Login),
            _ => return Err(()),
        };
        let tls_version = match options.get("tls.minVersion").map(|value| value.as_ref()) {
            None | Some("TLSv1.2") => TlsVersion::Tlsv12,
            Some("TLSv1.3") => TlsVersion::Tlsv13,
            _ => return Err(()),
        };
        let reject_unauthorized = read_bool("tls.rejectUnauthorized", true)?;
        let trust_root = options
            .get("tls.ca")
            .map(|value| Certificate::from_pem(value.as_bytes()))
            .transpose()
            .map_err(|_| ())?;
        let credentials = match (endpoint.username(), endpoint.password()) {
            ("", None) => None,
            ("", _) | (_, Some("") | None) => return Err(()),
            (username, Some(password)) => {
                let decode = |value| {
                    percent_decode_str(value)
                        .decode_utf8()
                        .map(|value| value.into_owned())
                        .map_err(|_| ())
                };
                Some(Credentials::new(decode(username)?, decode(password)?))
            }
        };
        Ok(Self {
            endpoint,
            hello,
            servername,
            credentials,
            authentication,
            trust_root,
            tls_version,
            reject_unauthorized,
            ignore_tls,
            require_tls,
        })
    }

    fn transport(self) -> Result<SmtpTransportBuilder, ()> {
        let host = match self.endpoint.host().ok_or(())? {
            Host::Domain(domain) => domain.to_owned(),
            Host::Ipv4(address) => address.to_string(),
            Host::Ipv6(address) => address.to_string(),
        };
        let wrapper = self.endpoint.scheme() == "smtps";
        let port = self
            .endpoint
            .port()
            .unwrap_or(if wrapper { 465 } else { 587 });
        let tls = if !wrapper && self.ignore_tls {
            Tls::None
        } else {
            let mut parameters =
                TlsParameters::builder(self.servername.unwrap_or_else(|| host.clone()))
                    .set_min_tls_version(self.tls_version)
                    .dangerous_accept_invalid_certs(!self.reject_unauthorized)
                    .dangerous_accept_invalid_hostnames(!self.reject_unauthorized);
            if let Some(root) = self.trust_root {
                parameters = parameters
                    .certificate_store(CertificateStore::None)
                    .add_root_certificate(root);
            }
            let parameters = parameters.build().map_err(|_| ())?;
            if wrapper {
                Tls::Wrapper(parameters)
            } else if self.require_tls {
                Tls::Required(parameters)
            } else {
                Tls::Opportunistic(parameters)
            }
        };
        let mut builder = SmtpTransport::builder_dangerous(host).port(port).tls(tls);
        if let Some(hello) = self.hello {
            builder = builder.hello_name(ClientId::Domain(hello));
        }
        if let Some(credentials) = self.credentials {
            builder = builder.credentials(credentials);
        }
        if let Some(authentication) = self.authentication {
            builder = builder.authentication(vec![authentication]);
        }
        Ok(builder)
    }
}

pub(super) fn supported(raw: &str) -> bool {
    raw == "log:" || Smtp::parse(raw).is_ok()
}

pub(super) fn send(url: &str, from: &str, email: &str, code: &str) -> Result<(), ()> {
    if url == "log:" {
        eprintln!("[login code] {email}: {code}");
        return Ok(());
    }
    let text = format!(
        "你的 TheoremOS 登录验证码是 {code}，10 分钟内有效。\n如果不是你本人操作，请忽略这封邮件。\n\nYour TheoremOS login code is {code}. It expires in 10 minutes.\n"
    );
    deliver(
        url,
        from,
        email,
        &format!("TheoremOS 登录验证码 {code}"),
        text,
    )
}

pub(super) fn notice(
    url: &str,
    from: &str,
    email: &str,
    subject: &str,
    text: String,
) -> Result<(), ()> {
    if url == "log:" {
        eprintln!("[run notification] {email}: {subject}");
        return Ok(());
    }
    deliver(url, from, email, subject, text)
}

fn deliver(url: &str, from: &str, email: &str, subject: &str, text: String) -> Result<(), ()> {
    let message = Message::builder()
        .from(from.parse().map_err(|_| ())?)
        .to(email.parse().map_err(|_| ())?)
        .subject(subject)
        .message_id(None)
        .header(MIME_VERSION_1_0)
        .header(ContentType::TEXT_PLAIN)
        .body(text)
        .map_err(|_| ())?;
    Smtp::parse(url)?
        .transport()?
        .build()
        .send(&message)
        .map(|_| ())
        .map_err(|_| ())
}
