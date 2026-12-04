#[cfg(not(test))]
#[napi_derive::napi]
pub fn parse_lean_diagnostic_output(output: String) -> serde_json::Value {
    theoremos_lean::diagnostics::parse_lean_diagnostic_output(output)
}
