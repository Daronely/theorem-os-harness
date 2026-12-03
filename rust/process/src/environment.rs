#[cfg(not(test))]
mod addon {
    use napi::{Error, Result};
    use napi_derive::napi;
    use serde_json::Value;
    use theoremos_lean::environment::{projected, resolve};
    #[napi]
    pub fn project_math_environment(source: Value) -> Value {
        Value::Object(projected(&source.as_object().cloned().unwrap_or_default()))
    }
    #[napi]
    pub fn resolve_math_environment(
        source: Value,
        file: String,
        homes: Vec<String>,
    ) -> Result<Value> {
        match source {
            Value::Object(env) => resolve(env, &file, &homes)
                .map(Value::Object)
                .map_err(Error::from_reason),
            _ => Err(Error::from_reason(
                "Invalid mathematics environment projection",
            )),
        }
    }
}
