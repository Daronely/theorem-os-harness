//! Read one non-stored Responses API answer, keeping provider errors private.
use super::{GENERATION_FAILED, Provider, whitespace};
use serde_json::{Value, json};
use std::{sync::OnceLock, time::Duration};

const MAX_FRAME_BYTES: usize = 8 * 1024 * 1024;
const UNREADABLE: &str = "没能连上模型服务，或它的回答无法读取。";

#[derive(Debug, PartialEq)]
struct Answer {
    text: String,
    truncated: bool,
    usage: Option<Value>,
}

#[derive(Clone, Copy)]
enum Purpose {
    Paper,
    Chat,
}

impl Purpose {
    fn limit(self) -> usize {
        match self {
            Self::Paper => 64_000,
            Self::Chat => 6_000,
        }
    }
}

fn transport(error: reqwest::Error) -> String {
    if error.is_timeout() {
        "模型服务太久没有回答，请稍后再问。".into()
    } else {
        UNREADABLE.into()
    }
}

fn prefix(text: &str, limit: usize) -> &str {
    let mut units = 0;
    for (index, ch) in text.char_indices() {
        units += ch.len_utf16();
        if units > limit {
            return &text[..index];
        }
    }
    text
}

fn usage(value: &Value) -> Option<Value> {
    const MAX_SAFE_INTEGER: f64 = ((1u64 << 53) - 1) as f64;
    let mut counts = serde_json::Map::new();
    for (upstream, public) in [
        ("input_tokens", "inputTokens"),
        ("output_tokens", "outputTokens"),
        ("total_tokens", "totalTokens"),
    ] {
        // JSON numbers are parsed as doubles by the compatibility host.
        if let Some(n) = value[upstream].as_f64()
            && (0.0..=MAX_SAFE_INTEGER).contains(&n)
            && n.fract() == 0.0
        {
            counts.insert(public.into(), (n as u64).into());
        }
    }
    (!counts.is_empty()).then_some(Value::Object(counts))
}

fn answer(text: &str, completed: bool, purpose: Purpose, counts: &Value) -> Result<Answer, String> {
    let text = text.trim_matches(whitespace);
    if text.is_empty() {
        return Err("模型服务没有给出回答。".into());
    }
    let shown = prefix(text, purpose.limit());
    let truncated = !completed || shown.len() != text.len();
    if truncated && matches!(purpose, Purpose::Paper) {
        Err(GENERATION_FAILED.into())
    } else {
        Ok(Answer {
            text: shown.into(),
            truncated,
            usage: usage(counts),
        })
    }
}

fn output_text(value: &Value) -> String {
    value
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|item| item["content"].as_array().into_iter().flatten())
        .filter(|part| part["type"] == "output_text")
        .filter_map(|part| part["text"].as_str())
        .collect()
}

async fn json_answer(mut response: reqwest::Response, purpose: Purpose) -> Result<Answer, String> {
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(transport)? {
        if bytes.len().saturating_add(chunk.len()) > MAX_FRAME_BYTES {
            return Err(UNREADABLE.into());
        }
        bytes.extend_from_slice(&chunk);
    }
    let value: Value = serde_json::from_slice(&bytes).map_err(|_| UNREADABLE)?;
    let completed = value.get("status").is_none() || value["status"] == "completed";
    answer(
        &output_text(&value["output"]),
        completed,
        purpose,
        &value["usage"],
    )
}

struct Events {
    purpose: Purpose,
    data: String,
    text: String,
    buffer: Vec<u8>,
    scanned: usize,
}

impl Events {
    fn new(purpose: Purpose) -> Self {
        Self {
            purpose,
            data: String::new(),
            text: String::new(),
            buffer: Vec::new(),
            scanned: 0,
        }
    }

    fn event(&mut self, on_text: &mut impl FnMut(&str)) -> Result<Option<Answer>, String> {
        if self.data.is_empty() || self.data == "[DONE]" {
            self.data.clear();
            return Ok(None);
        }
        let event: Value =
            serde_json::from_str(&std::mem::take(&mut self.data)).map_err(|_| UNREADABLE)?;
        match event["type"].as_str() {
            Some("response.output_text.delta") => {
                if let Some(delta) = event["delta"].as_str() {
                    self.text.push_str(delta);
                    if matches!(self.purpose, Purpose::Chat) {
                        on_text(prefix(
                            self.text.trim_start_matches(whitespace),
                            self.purpose.limit(),
                        ));
                    }
                }
                Ok(None)
            }
            Some(kind @ ("response.completed" | "response.incomplete")) => {
                let response = &event["response"];
                if self.text.is_empty() {
                    self.text = output_text(&response["output"]);
                }
                answer(
                    &self.text,
                    kind == "response.completed",
                    self.purpose,
                    &response["usage"],
                )
                .map(Some)
            }
            Some("response.failed" | "error") => Err("模型服务没能完成回答。".into()),
            _ => Ok(None),
        }
    }

    fn push(
        &mut self,
        chunk: &[u8],
        on_text: &mut impl FnMut(&str),
    ) -> Result<Option<Answer>, String> {
        if self.buffer.len().saturating_add(chunk.len()) > MAX_FRAME_BYTES {
            return Err(UNREADABLE.into());
        }
        self.buffer.extend_from_slice(chunk);
        let mut start = 0;
        while let Some(offset) = self.buffer[self.scanned..]
            .iter()
            .position(|byte| *byte == b'\n')
        {
            let end = self.scanned + offset;
            self.scanned = end + 1;
            let line = &self.buffer[start..end];
            let line = line.strip_suffix(b"\r").unwrap_or(line);
            if line.is_empty() {
                if let Some(answer) = self.event(on_text)? {
                    return Ok(Some(answer));
                }
            } else if let Some(payload) = line.strip_prefix(b"data:") {
                if !self.data.is_empty() {
                    self.data.push('\n');
                }
                self.data
                    .push_str(String::from_utf8_lossy(payload).trim_start_matches(whitespace));
                if self.data.len() > MAX_FRAME_BYTES {
                    return Err(UNREADABLE.into());
                }
            }
            start = self.scanned;
        }
        self.scanned = self.buffer.len() - start;
        self.buffer.drain(..start);
        let cutoff = 2 * self.purpose.limit();
        if self.text.len() > cutoff && self.text.encode_utf16().count() > cutoff {
            return answer(&self.text, false, self.purpose, &Value::Null).map(Some);
        }
        Ok(None)
    }
}

pub(super) async fn ask(
    provider: &Provider,
    instructions: &str,
    material: &Value,
) -> Result<String, String> {
    let request = request(
        &provider.model,
        instructions,
        json!([{"role":"user","content":material.to_string()}]),
        provider.effort.as_deref(),
    );
    send(
        &provider.base_url,
        &provider.api_key,
        request,
        Purpose::Paper,
        |_| {},
    )
    .await
    .map(|answer| answer.text)
}

pub(crate) async fn stream_chat(
    base_url: &str,
    api_key: &str,
    model: &str,
    instructions: &str,
    input: Vec<Value>,
    on_text: impl FnMut(&str) + Send,
) -> Result<(String, bool), String> {
    let request = request(model, instructions, Value::Array(input), Some("low"));
    send(base_url, api_key, request, Purpose::Chat, on_text)
        .await
        .map(|answer| (answer.text, answer.truncated))
}

pub(crate) async fn explain_check(
    base_url: &str,
    api_key: &str,
    model: &str,
    instructions: &str,
    input: Vec<Value>,
) -> Result<Value, String> {
    let request = request(model, instructions, Value::Array(input), Some("low"));
    let answer = send(base_url, api_key, request, Purpose::Chat, |_| {}).await?;
    let mut reply = json!({"answer":answer.text});
    if answer.truncated {
        reply["truncated"] = true.into();
    }
    if let Some(usage) = answer.usage {
        reply["usage"] = usage;
    }
    Ok(reply)
}

fn request(model: &str, instructions: &str, input: Value, effort: Option<&str>) -> Value {
    let mut request = json!({"model":model,"instructions":instructions,"stream":true,"store":false,"input":input});
    if let Some(effort) = effort {
        request["reasoning"] = json!({"effort":effort});
    }
    request
}

async fn send(
    base_url: &str,
    api_key: &str,
    request: Value,
    purpose: Purpose,
    mut on_text: impl FnMut(&str),
) -> Result<Answer, String> {
    static CLIENT: OnceLock<Option<reqwest::Client>> = OnceLock::new();
    let client = CLIENT
        .get_or_init(|| {
            reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .no_proxy()
                .build()
                .ok()
        })
        .as_ref()
        .ok_or(UNREADABLE)?;
    let call = client
        .post(format!("{base_url}/responses"))
        .bearer_auth(api_key)
        .header("content-type", "application/json")
        .header("accept", "text/event-stream")
        .body(request.to_string());
    let call = match purpose {
        Purpose::Paper => call.timeout(Duration::from_secs(300)),
        Purpose::Chat => call,
    };
    let mut response = call.send().await.map_err(transport)?;
    let status = response.status().as_u16();
    match status {
        200..=299 => (),
        301 | 302 | 303 | 307 | 308 => return Err(UNREADABLE.into()),
        401 | 403 => return Err("模型服务拒绝了这个 API Key。".into()),
        404 => return Err("模型服务不认识这个模型，或不支持 Responses API。".into()),
        429 => return Err("模型服务限流或额度不足，请稍后再问。".into()),
        _ => return Err(format!("模型服务返回错误（HTTP {status}）。")),
    }
    let sse = response
        .headers()
        .get("content-type")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.get(..17))
        .is_some_and(|value| value.eq_ignore_ascii_case("text/event-stream"));
    if !sse {
        return json_answer(response, purpose).await;
    }
    let mut events = Events::new(purpose);
    while let Some(chunk) = response.chunk().await.map_err(transport)? {
        if let Some(answer) = events.push(&chunk, &mut on_text)? {
            return Ok(answer);
        }
    }
    answer(&events.text, false, purpose, &Value::Null)
}

#[cfg(test)]
mod tests {
    use super::*;
    use http_body_util::BodyExt;
    use hyper::{Request, Response, body::Incoming, service::service_fn};
    use hyper_util::rt::TokioIo;
    use std::convert::Infallible;
    use tokio::net::TcpListener;

    fn question() -> Vec<Value> {
        vec![json!({"role":"user","content":[{"type":"input_text","text":"Question"}]})]
    }

    async fn provider_fixture(
        content_type: &'static str,
        payload: String,
    ) -> (String, tokio::task::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base_url = format!("http://{}/v1", listener.local_addr().unwrap());
        let task = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            hyper::server::conn::http1::Builder::new()
                .serve_connection(
                    TokioIo::new(stream),
                    service_fn(move |request: Request<Incoming>| {
                        let payload = payload.clone();
                        async move {
                            assert_eq!(request.method(), "POST");
                            assert_eq!(request.uri().path(), "/v1/responses");
                            assert_eq!(request.headers()["authorization"], "Bearer test-fixture-key");
                            assert_eq!(request.headers()["accept"], "text/event-stream");
                            let request: Value = serde_json::from_slice(
                                &request.collect().await.unwrap().to_bytes(),
                            ).unwrap();
                            assert_eq!(request, json!({
                                "model":"fixture", "instructions":"Discuss it.", "input":question(),
                                "reasoning":{"effort":"low"}, "stream":true, "store":false,
                            }));
                            Ok::<_, Infallible>(Response::builder()
                                .header("content-type", content_type)
                                .header("connection", "close")
                                .body(crate::full(payload))
                                .unwrap())
                        }
                    }),
                )
                .await
                .unwrap();
        });
        (base_url, task)
    }

    #[tokio::test]
    async fn chat_delivers_cumulative_text_and_reports_an_incomplete_answer() {
        let events = concat!(
            ": keepalive\r\n\r\n",
            "data: {\"type\":\"response.output_text.delta\",\"delta\":\"  令\"}\r\n\r\n",
            "data: {\"type\":\"response.output_text.delta\",\"delta\":\" x。  \"}\n\n",
            "data: {\"type\":\"response.incomplete\"}\n\n",
        );
        let (base_url, task) =
            provider_fixture("text/event-stream; charset=utf-8", events.into()).await;
        let mut partial = Vec::new();
        let result = stream_chat(
            &base_url,
            "test-fixture-key",
            "fixture",
            "Discuss it.",
            question(),
            |text| {
                partial.push(text.to_owned());
            },
        )
        .await
        .unwrap();
        task.await.unwrap();
        assert_eq!(partial, ["令", "令 x。  "]);
        assert_eq!(result, ("令 x。".to_owned(), true));
    }

    #[tokio::test]
    async fn failed_check_explanation_keeps_only_safe_usage_counts_from_sse_and_json() {
        let output = json!([{"content":[{"type":"output_text","text":"  Try induction.  "}]}]);
        let event = json!({"type":"response.incomplete","response":{
            "output":output,"usage":{"input_tokens":0.0,"output_tokens":1.5,"total_tokens":9_007_199_254_740_991u64}
        }});
        let cases = [
            (
                "text/event-stream",
                format!("data: {event}\n\n"),
                json!({"answer":"Try induction.", "truncated":true,
                    "usage":{"inputTokens":0,"totalTokens":9_007_199_254_740_991u64}}),
            ),
            (
                "application/json",
                json!({"status":"completed","output":output,
                    "usage":{"input_tokens":-1,"output_tokens":7.0,"total_tokens":9_007_199_254_740_992u64}}).to_string(),
                json!({"answer":"Try induction.", "usage":{"outputTokens":7}}),
            ),
            (
                "application/json",
                json!({"output":output,"usage":{"input_tokens":"12","output_tokens":true}}).to_string(),
                json!({"answer":"Try induction."}),
            ),
        ];
        for (mime, response, expected) in cases {
            let (base_url, task) = provider_fixture(mime, response).await;
            let result = explain_check(
                &base_url,
                "test-fixture-key",
                "fixture",
                "Discuss it.",
                question(),
            )
            .await
            .unwrap();
            task.await.unwrap();
            assert_eq!(result, expected);
        }
    }

    #[test]
    fn chat_truncates_utf16_text_without_splitting_characters_and_paper_rejects_incomplete_text() {
        let expected = "😀".repeat(2_999) + "a";
        let packet = json!({"type":"response.output_text.delta","delta":format!("{expected}😀")});
        let stream = format!("data: {packet}\n\ndata: {{\"type\":\"response.completed\"}}\n\n");
        let mut responses = Events::new(Purpose::Chat);
        let mut partial = Vec::new();
        let mut final_answer = None;
        for chunk in stream.as_bytes().chunks(101) {
            final_answer = responses
                .push(chunk, &mut |text| partial.push(text.to_owned()))
                .unwrap();
        }
        assert_eq!(partial, std::slice::from_ref(&expected));
        assert_eq!(
            final_answer,
            Some(Answer {
                text: expected,
                truncated: true,
                usage: None
            })
        );
        assert_eq!(
            answer("partial", false, Purpose::Paper, &Value::Null),
            Err(GENERATION_FAILED.into())
        );
    }
}
