//! Observe provider-reported Responses usage without modifying bytes forwarded to the role.
use serde_json::{Value, json, value::RawValue};
use std::collections::HashMap;
const LIMIT: usize = 2 * 1024 * 1024;
type Fields<'a> = HashMap<String, &'a RawValue>;

fn string(fields: &Fields<'_>, key: &str) -> Option<String> {
    serde_json::from_str(fields.get(key)?.get()).ok()
}
fn count(raw: &RawValue) -> Option<u64> {
    let n: f64 = serde_json::from_str(raw.get()).ok()?;
    (n.fract() == 0. && (0. ..=9_007_199_254_740_991.).contains(&n)).then_some(n as u64)
}
fn usage(raw: &RawValue) -> Option<Value> {
    let fields: Fields = serde_json::from_str(raw.get()).ok()?;
    let input = count(fields.get("input_tokens")?)?;
    let output = count(fields.get("output_tokens")?)?;
    let total = count(fields.get("total_tokens")?)?;
    if input + output != total {
        return None;
    }
    let mut usage = json!({"inputTokens":input,"outputTokens":output,"totalTokens":total});
    for (details, field, key, max) in [
        (
            "input_tokens_details",
            "cached_tokens",
            "cachedInputTokens",
            input,
        ),
        (
            "output_tokens_details",
            "reasoning_tokens",
            "reasoningOutputTokens",
            output,
        ),
    ] {
        if let Some(fields) = fields
            .get(details)
            .and_then(|v| serde_json::from_str::<Fields>(v.get()).ok())
            && let Some(raw) = fields.get(field)
        {
            usage[key] = count(raw).filter(|n| *n <= max)?.into();
        }
    }
    Some(usage)
}

#[derive(Default)]
pub struct Observer {
    streaming: bool,
    usage: Option<Value>,
    outcome: Option<&'static str>,
    provider_id: Option<String>,
    invalid: bool,
    limited: bool,
    pending_bytes: usize,
    // Non-streaming body, or the current SSE field line.
    buffer: Vec<u8>,
    data: Vec<u8>,
    pending_cr: bool,
    utf8_tail: Vec<u8>,
    started: bool,
}
impl Observer {
    pub fn new(streaming: bool) -> Self {
        Self {
            streaming,
            ..Default::default()
        }
    }
    pub fn terminal(&self) -> bool {
        self.outcome.is_some()
    }
    fn inspect(&mut self, raw: &[u8]) -> usize {
        // Skip arbitrary model output, including deeply nested tool JSON.
        let Ok(value) = serde_json::from_slice::<&RawValue>(raw) else {
            self.invalid = true;
            return 0;
        };
        let Ok(event) = serde_json::from_str::<Fields>(value.get()) else {
            return 0;
        };
        let kind =
            string(&event, if self.streaming { "type" } else { "status" }).unwrap_or_default();
        let status = if self.streaming {
            kind.strip_prefix("response.").unwrap_or("")
        } else {
            &kind
        };
        let progress = self.streaming
            && status.rsplit_once('.').is_some_and(|(item, action)| {
                !item.is_empty()
                    && !item.contains(['\r', '\n', '\u{2028}', '\u{2029}'])
                    && matches!(action, "delta" | "done" | "added")
            });
        self.outcome = Some(match status {
            "completed" | "incomplete" => "completed",
            "failed" => "failed",
            "cancelled" => "cancelled",
            _ => return usize::from(progress),
        });
        let response = if self.streaming {
            let raw = event.get("response").map(|v| v.get()).unwrap_or("null");
            // A JSON array is an object to the existing observer; it has no usage.
            if raw.starts_with('[') {
                return 0;
            }
            let Ok(response) = serde_json::from_str::<Fields>(raw) else {
                self.invalid = true;
                return 0;
            };
            response
        } else {
            event
        };
        if let Some(id) = string(&response, "id").filter(|s| s.encode_utf16().count() <= 1024) {
            self.provider_id = Some(id);
        }
        if let Some(raw) = response.get("usage").filter(|v| v.get() != "null") {
            match usage(raw) {
                Some(usage) if self.usage.as_ref().is_none_or(|prior| *prior == usage) => {
                    self.usage = Some(usage)
                }
                _ => self.invalid = true,
            }
        }
        0
    }
    fn line(&mut self) -> usize {
        let line = &self.buffer;
        if line.is_empty() {
            if self.data.is_empty() {
                return 0;
            }
            self.pending_bytes = 0;
            let mut event = std::mem::take(&mut self.data);
            event.pop();
            return if event == b"[DONE]" {
                0
            } else {
                self.inspect(&event)
            };
        }
        if !line.starts_with(b":") {
            let (field, value) = line
                .iter()
                .position(|&b| b == b':')
                .map_or((line.as_slice(), &[][..]), |at| {
                    (&line[..at], &line[at + 1..])
                });
            let value = value.strip_prefix(b" ").unwrap_or(value);
            match field {
                b"data" => {
                    self.data.extend_from_slice(value);
                    self.data.push(b'\n');
                }
                b"id" | b"event" => (),
                b"retry" if !value.is_empty() && value.iter().all(u8::is_ascii_digit) => (),
                _ => self.invalid = true,
            }
        }
        self.buffer.clear();
        0
    }
    fn feed(&mut self, bytes: &[u8]) -> usize {
        let mut progress = 0;
        let mut i = 0;
        while i < bytes.len() {
            if self.pending_cr {
                self.pending_cr = false;
                progress += self.line();
                if bytes[i] == b'\n' {
                    i += 1;
                    continue;
                }
            }
            let remaining = &bytes[i..];
            let end = remaining
                .iter()
                .position(|&b| matches!(b, b'\r' | b'\n'))
                .unwrap_or(remaining.len());
            self.buffer.extend_from_slice(&remaining[..end]);
            i += end;
            if let Some(end) = bytes.get(i) {
                if *end == b'\r' {
                    self.pending_cr = true;
                } else {
                    progress += self.line();
                }
                i += 1;
            }
        }
        progress
    }
    pub fn accept(&mut self, chunk: &[u8]) -> u32 {
        if self.limited {
            return 0;
        }
        if !self.streaming {
            self.pending_bytes += chunk.len();
            if self.pending_bytes > LIMIT {
                self.limited = true;
                self.buffer.clear();
            } else {
                self.buffer.extend_from_slice(chunk);
            }
            return 0;
        }
        let mut progress = 0;
        for slice in chunk.chunks(32 * 1024) {
            self.pending_bytes += slice.len();
            if self.pending_bytes > LIMIT {
                self.limited = true;
                break;
            }
            let combined;
            let bytes = if self.utf8_tail.is_empty() {
                slice
            } else {
                combined = [self.utf8_tail.as_slice(), slice].concat();
                self.utf8_tail.clear();
                &combined
            };
            let valid = match std::str::from_utf8(bytes) {
                Ok(_) => bytes,
                Err(e) if e.error_len().is_none() => {
                    self.utf8_tail.extend_from_slice(&bytes[e.valid_up_to()..]);
                    &bytes[..e.valid_up_to()]
                }
                Err(_) => {
                    self.invalid = true;
                    break;
                }
            };
            if !valid.is_empty() {
                let valid = if self.started {
                    valid
                } else {
                    self.started = true;
                    valid.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(valid)
                };
                progress += self.feed(valid);
            }
        }
        progress as u32
    }
    pub fn finish(&mut self, failure: Option<&str>) -> Value {
        if !self.limited {
            if self.streaming {
                self.invalid |= !self.utf8_tail.is_empty();
            } else {
                let body = std::mem::take(&mut self.buffer);
                self.inspect(String::from_utf8_lossy(&body).as_bytes());
                self.buffer = body;
            }
        }
        let complete = self.terminal() && self.usage.is_some() && !self.invalid && !self.limited;
        let mut receipt = json!({"complete":complete,"outcome":self.outcome.unwrap_or(if failure == Some("request-cancelled") {"cancelled"} else {"failed"})});
        if let Some(id) = &self.provider_id {
            receipt["providerRequestId"] = json!(id);
        }
        if let Some(usage) = &self.usage {
            receipt["usage"] = usage.clone();
        }
        if !complete {
            receipt["missingReason"] = json!(if self.limited {
                "unknown"
            } else if self.invalid {
                "provider-usage-invalid"
            } else {
                failure.unwrap_or(if self.terminal() {
                    "provider-usage-missing"
                } else {
                    "response-not-terminal"
                })
            });
        }
        receipt
    }
}
