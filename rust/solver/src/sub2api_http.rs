//! One admitted request to a Responses endpoint selected by the host.
use reqwest::{Client, Response, header, redirect, retry};
use std::sync::{LazyLock, Mutex};
use tokio::sync::watch;

type Result<T> = std::result::Result<T, &'static str>;

static CLIENT: LazyLock<Result<Client>> = LazyLock::new(|| {
    Client::builder()
        .no_proxy()
        .redirect(redirect::Policy::none())
        .retry(retry::never())
        .build()
        .map_err(|_| "upstream_client_failed")
});

pub struct Exchange {
    stopped: watch::Sender<bool>,
    response: Mutex<Option<Response>>,
}

impl Default for Exchange {
    fn default() -> Self {
        Self {
            stopped: watch::channel(false).0,
            response: Mutex::default(),
        }
    }
}

impl Exchange {
    pub fn cancel(&self) {
        self.stopped.send_replace(true);
        self.response.lock().unwrap().take();
    }

    fn retain(&self, response: Response) -> Result<()> {
        let mut slot = self.response.lock().unwrap();
        if *self.stopped.borrow() {
            return Err("upstream_cancelled");
        }
        *slot = Some(response);
        Ok(())
    }

    pub async fn start(
        &self,
        port: u16,
        bearer: String,
        streaming: bool,
        body: String,
    ) -> Result<(u16, String)> {
        self.send(
            format!("http://127.0.0.1:{port}/v1/responses"),
            bearer,
            streaming,
            body,
        )
        .await
    }

    pub async fn start_https(
        &self,
        endpoint: &reqwest::Url,
        bearer: String,
        streaming: bool,
        body: String,
    ) -> Result<(u16, String)> {
        if endpoint.scheme() != "https" {
            return Err("upstream_endpoint_invalid");
        }
        self.send(endpoint.clone(), bearer, streaming, body).await
    }

    pub async fn start_gateway(
        &self,
        endpoint: &reqwest::Url,
        bearer: String,
        streaming: bool,
        body: String,
    ) -> Result<(u16, String)> {
        if endpoint.scheme() != "http" || endpoint.path() != "/v1/responses" {
            return Err("upstream_endpoint_invalid");
        }
        self.send(endpoint.clone(), bearer, streaming, body).await
    }

    /// The configured sealed-role endpoint may also be an explicit loopback service.
    pub async fn start_sealed(
        &self,
        endpoint: &reqwest::Url,
        bearer: String,
        streaming: bool,
        body: String,
    ) -> Result<(u16, String)> {
        if endpoint.scheme() != "https"
            && !(endpoint.scheme() == "http"
                && matches!(
                    endpoint.host_str(),
                    Some("localhost" | "127.0.0.1" | "[::1]")
                ))
        {
            return Err("upstream_endpoint_invalid");
        }
        self.send(endpoint.clone(), bearer, streaming, body).await
    }

    async fn send(
        &self,
        endpoint: impl reqwest::IntoUrl,
        bearer: String,
        streaming: bool,
        body: String,
    ) -> Result<(u16, String)> {
        let request = CLIENT
            .as_ref()
            .map_err(|e| *e)?
            .post(endpoint)
            .bearer_auth(bearer)
            .header(header::CONTENT_TYPE, "application/json")
            .header(
                header::ACCEPT,
                if streaming {
                    "text/event-stream"
                } else {
                    "application/json"
                },
            )
            .body(body);
        let mut stopped = self.stopped.subscribe();
        let response = tokio::select! {
            biased;
            _ = stopped.wait_for(|v| *v) => return Err("upstream_cancelled"),
            result = request.send() => result.map_err(|_| "upstream_connect_failed")?,
        };
        let status = response.status().as_u16();
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            return Err("upstream_redirect");
        }
        if response.status().is_success()
            && response
                .headers()
                .get(header::CONTENT_ENCODING)
                .is_some_and(|v| !v.as_bytes().eq_ignore_ascii_case(b"identity"))
        {
            // A coding left after transparent decompression cannot be inspected or redacted.
            return Err("upstream_content_encoding");
        }
        let content_type = response
            .headers()
            .get_all(header::CONTENT_TYPE)
            .iter()
            .map(|v| v.to_str().unwrap_or(""))
            .collect::<Vec<_>>()
            .join(", ");
        self.retain(response)?;
        Ok((status, content_type))
    }

    pub async fn read(&self) -> Result<Option<Vec<u8>>> {
        let mut stopped = self.stopped.subscribe();
        let Some(mut response) = self.response.lock().unwrap().take() else {
            return Ok(None);
        };
        let chunk = tokio::select! {
            biased;
            _ = stopped.wait_for(|v| *v) => return Err("upstream_cancelled"),
            result = response.chunk() => result.map_err(|_| "upstream_read_failed")?,
        };
        if chunk.is_some() {
            self.retain(response)?;
        }
        Ok(chunk.map(|bytes| bytes.to_vec()))
    }
}
