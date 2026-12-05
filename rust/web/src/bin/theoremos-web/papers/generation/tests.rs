use super::*;
use http_body_util::BodyExt;
use hyper::{Request, Response, body::Incoming, service::service_fn};
use hyper_util::rt::TokioIo;
use std::convert::Infallible;
use tokio::net::TcpListener;

fn completed(text: &str) -> String {
    let delta = json!({"type":"response.output_text.delta","delta":text});
    format!(": ready\r\ndata: {delta}\r\n\r\ndata: {{\"type\":\"response.completed\"}}\n\n")
}

fn fixture_source() -> Source {
    Source {
        target: "Demo.refl".into(),
        statement: "For a natural number n, n = n.".into(),
        proof: "theorem Demo.refl (n : Nat) : n = n := rfl".into(),
        language: "zh".into(),
    }
}

async fn fixture(
    replies: Vec<(&'static str, String, u16)>,
    check: impl Fn(usize, &Value, &Value) + Send + Sync + 'static,
) -> (Provider, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base_url = format!("http://{}/v1", listener.local_addr().unwrap());
    let task = tokio::spawn(async move {
        for (i, (mime, payload, status)) in replies.into_iter().enumerate() {
            let (stream, _) = listener.accept().await.unwrap();
            let check = &check;
            hyper::server::conn::http1::Builder::new()
                .serve_connection(
                    TokioIo::new(stream),
                    service_fn(move |request: Request<Incoming>| {
                        let payload = payload.clone();
                        async move {
                            assert_eq!(request.method(), "POST");
                            assert_eq!(request.uri().path(), "/v1/responses");
                            assert_eq!(request.headers()["authorization"], "Bearer fixture-key");
                            assert_eq!(request.headers()["accept"], "text/event-stream");
                            let body = request.collect().await.unwrap().to_bytes();
                            let request: Value = serde_json::from_slice(&body).unwrap();
                            let material: Value = serde_json::from_str(
                                request["input"][0]["content"].as_str().unwrap(),
                            )
                            .unwrap();
                            assert_eq!(request["store"], false);
                            assert_eq!(request["stream"], true);
                            assert_eq!(material["target"], "Demo.refl");
                            assert_eq!(material["language"], "Chinese");
                            assert_eq!(material["template"]["source"], TEMPLATE);
                            check(i, &request, &material);
                            Ok::<_, Infallible>(
                                Response::builder()
                                    .status(status)
                                    .header("content-type", mime)
                                    .header("connection", "close")
                                    .body(crate::full(payload))
                                    .unwrap(),
                            )
                        }
                    }),
                )
                .await
                .unwrap();
        }
    });
    (
        Provider {
            base_url,
            api_key: "fixture-key".into(),
            model: "fixture-model".into(),
            effort: Some("high".into()),
        },
        task,
    )
}

#[tokio::test]
async fn paper_generation_revises_review_findings_using_the_frozen_lean_source() {
    let main = r"\begin{proof}由自反性。\end{proof}";
    let revised = r"\begin{proof}等式由自反性得到。\end{proof}";
    let review = json!({"output":[{"content":[{"type":"output_text","text":"\x60\x60\x60json\n{\"findings\":[{\"message\":\"  Explain reflexivity.  \",\"line\":99}]}\n\x60\x60\x60"}]}]});
    let (provider, server) = fixture(
        vec![
            ("text/event-stream", completed(main), 200),
            ("application/json", review.to_string(), 200),
            ("text/event-stream", completed(revised), 200),
            ("text/event-stream", completed(r#"{"findings":[]}"#), 200),
        ],
        move |i, request, material| {
            assert_eq!(request["reasoning"]["effort"], "high");
            assert_eq!(
                request["instructions"],
                if i % 2 == 0 { WRITING } else { REVIEW }
            );
            assert_eq!(material["proof"], fixture_source().proof);
            match i {
                0 => assert!(material.get("main").is_none()),
                1 => assert_eq!(material["main"], format!("{main}\n")),
                2 => assert_eq!(
                    material["findings"],
                    json!([{"message":"Explain reflexivity."}])
                ),
                3 => assert_eq!(material["main"], format!("{revised}\n")),
                _ => unreachable!(),
            }
        },
    )
    .await;
    let mut updates = Vec::new();
    let final_draft = generate(fixture_source(), provider, |phase, draft| {
        updates.push((phase.to_owned(), draft.unwrap()));
        true
    })
    .await
    .unwrap();
    server.await.unwrap();
    assert_eq!(
        updates
            .iter()
            .map(|(phase, _)| phase.as_str())
            .collect::<Vec<_>>(),
        ["reviewing", "revising", "reviewing"]
    );
    assert_eq!(
        updates[1].1["findings"],
        json!([{"message":"Explain reflexivity."}])
    );
    assert_eq!(
        final_draft,
        json!({"main":format!("{revised}\n"),"review":"reviewed","findings":[],"template":TEMPLATE,"templateVersion":TEMPLATE_VERSION})
    );
}

#[tokio::test]
async fn paper_generation_rejects_disallowed_latex_after_one_revision() {
    let code = r"\input{another-file}";
    let (mut provider, server) = fixture(
        vec![
            ("text/event-stream", completed(code), 200),
            ("text/event-stream", completed(code), 200),
        ],
        |step, request, material| {
            assert!(request.get("reasoning").is_none());
            assert_eq!(request["instructions"], WRITING);
            if step == 1 {
                assert_eq!(
                    material["findings"],
                    json!([{"line":1,"message":"Remove \\input from the document body."}])
                );
            }
        },
    )
    .await;
    provider.effort = None;
    let mut updates = Vec::new();
    let error = generate(fixture_source(), provider, |phase, draft| {
        updates.push(phase.to_owned());
        assert!(draft.is_none());
        true
    })
    .await
    .unwrap_err();
    server.await.unwrap();
    assert_eq!(updates, ["revising"]);
    assert_eq!(error, "invalid_structure");
}
