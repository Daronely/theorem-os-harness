use napi::bindgen_prelude::Uint8Array;
use napi_derive::napi;
use serde_json::Value;

#[napi]
pub struct ResponseUsageObserver(theoremos_solver::response_usage::Observer);

#[napi]
impl ResponseUsageObserver {
    #[napi(constructor)]
    pub fn new(streaming: bool) -> Self {
        Self(theoremos_solver::response_usage::Observer::new(streaming))
    }
    #[napi]
    pub fn accept(&mut self, chunk: Uint8Array) -> u32 {
        self.0.accept(&chunk)
    }
    #[napi(getter)]
    pub fn terminal(&self) -> bool {
        self.0.terminal()
    }
    #[napi]
    pub fn finish(&mut self, failure: Option<String>) -> Value {
        self.0.finish(failure.as_deref())
    }
}

#[napi]
pub fn responses_admission_error(
    body: String,
    model: String,
    effort: String,
    output_schema: Option<String>,
) -> Option<String> {
    theoremos_solver::responses_admission::admit(&body, &model, &effort, output_schema.as_deref())
        .err()
        .map(String::from)
}
