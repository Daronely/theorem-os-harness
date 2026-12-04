//! Historical kernel expressions can exceed serde_json's default nesting depth.
use super::Result;
use serde::Deserialize;
use serde_json::Value;

pub fn read<T: Send>(raw: &str, consume: impl FnOnce(Value) -> Result<T> + Send) -> Result<T> {
    match serde_json::from_str::<Value>(raw) {
        Ok(v) => return consume(v),
        Err(error) if !error.to_string().starts_with("recursion limit exceeded") => {
            return Err(error.to_string());
        }
        Err(_) => (),
    }
    // Check the complete grammar with serde_json's heap-based RawValue scanner before
    // reserving stack for deserialization. Count delimiters outside of JSON strings only.
    serde_json::from_str::<&serde_json::value::RawValue>(raw).map_err(|e| e.to_string())?;
    let mut depth = 0usize;
    let mut maximum = 0;
    let mut string = false;
    let mut escaped = false;
    for byte in raw.bytes() {
        if escaped {
            escaped = false;
            continue;
        }
        match byte {
            b'\\' if string => escaped = true,
            b'"' => string = !string,
            b'[' | b'{' if !string => {
                depth += 1;
                maximum = maximum.max(depth);
            }
            b']' | b'}' if !string => depth -= 1,
            _ => (),
        }
    }
    // The legacy Bun writer exhausts its own stack before 32K nested arrays. Limit the
    // reservation for malformed data while admitting the long spines written by that host.
    if maximum > 32 * 1024 {
        return Err("formalization_archive_nesting_exceeded".into());
    }
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .stack_size(2 * 1024 * 1024 + 16 * 1024 * maximum)
            .spawn_scoped(scope, move || {
                let mut de = serde_json::Deserializer::from_str(raw);
                de.disable_recursion_limit();
                let value = Value::deserialize(&mut de).map_err(|e| e.to_string())?;
                consume(value)
            })
            .map_err(|e| e.to_string())?
            .join()
            .map_err(|_| "formalization_archive_read_failed".to_owned())?
    })
}
