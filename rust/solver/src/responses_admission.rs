//! Admission for the inline, stateless Codex Responses dialect. Keep the original
//! request bytes for forwarding; borrow opaque tool parameters, text and schemas.
use serde::{Deserialize, Deserializer, de::Visitor};
use serde_json::value::RawValue;
use std::{borrow::Borrow, collections::HashMap, fmt, ops::Index};

// JSON can carry escaped lone UTF-16 surrogates in names or free text. serde_json's
// byte visitor preserves their WTF-8 spelling, matching JavaScript string identity.
#[derive(Eq, Hash, PartialEq)]
struct JsonString(Vec<u8>);

impl Borrow<[u8]> for JsonString {
    fn borrow(&self) -> &[u8] {
        &self.0
    }
}
impl<'de> Deserialize<'de> for JsonString {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Bytes;
        impl Visitor<'_> for Bytes {
            type Value = JsonString;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("JSON string")
            }
            fn visit_bytes<E>(self, v: &[u8]) -> Result<JsonString, E> {
                Ok(JsonString(v.to_vec()))
            }
        }
        deserializer.deserialize_bytes(Bytes)
    }
}

#[derive(Deserialize)]
struct Fields<'a>(#[serde(borrow)] HashMap<JsonString, &'a RawValue>);
impl<'a> Fields<'a> {
    fn get(&self, name: &str) -> Option<&&'a RawValue> {
        self.0.get(name.as_bytes())
    }
    fn len(&self) -> usize {
        self.0.len()
    }
}
impl<'a> Index<&str> for Fields<'a> {
    type Output = &'a RawValue;
    fn index(&self, name: &str) -> &Self::Output {
        &self.0[name.as_bytes()]
    }
}

type Rule = fn(&RawValue) -> bool;
const UNSUPPORTED: &str = "unsupported_responses_request";

fn fields(raw: &RawValue) -> Option<Fields<'_>> {
    serde_json::from_str(raw.get()).ok()
}
fn list(raw: &RawValue) -> Option<Vec<&RawValue>> {
    serde_json::from_str(raw.get()).ok()
}
fn all(raw: &RawValue, check: Rule) -> bool {
    list(raw).is_some_and(|items| items.into_iter().all(check))
}
fn string(raw: &RawValue) -> bool {
    raw.get().starts_with('"')
}
fn nonempty(raw: &RawValue) -> bool {
    string(raw) && raw.get() != "\"\""
}
fn text(raw: &RawValue) -> Option<String> {
    serde_json::from_str(raw.get()).ok()
}
fn field_text(fields: &Fields<'_>, key: &str) -> Option<String> {
    fields.get(key).and_then(|v| text(v))
}
fn one_of(raw: &RawValue, allowed: &[&str]) -> bool {
    text(raw).is_some_and(|s| allowed.contains(&s.as_str()))
}
fn boolean(raw: &RawValue) -> bool {
    matches!(raw.get(), "true" | "false")
}
fn nullable(raw: &RawValue, check: Rule) -> bool {
    raw.get() == "null" || check(raw)
}
fn object(raw: &RawValue) -> bool {
    raw.get().starts_with('{')
}
fn empty_list(raw: &RawValue) -> bool {
    list(raw).is_some_and(|v| v.is_empty())
}
fn tool_name(raw: &RawValue) -> bool {
    text(raw).is_some_and(|s| {
        !s.is_empty()
            && s.len() <= 128
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
    })
}
fn bounded_number(raw: &RawValue, min: f64, max: f64, integer: bool) -> bool {
    raw.get()
        .parse::<f64>()
        .is_ok_and(|n| (min..=max).contains(&n) && (!integer || n.fract() == 0.))
}

// A leading ? marks a field that can be absent. Present null is checked by its rule.
fn shape(fields: &Fields<'_>, rules: &[(&str, Rule)]) -> bool {
    let mut present = 0;
    for &(name, check) in rules {
        let optional = name.strip_prefix('?');
        if let Some(value) = fields.get(optional.unwrap_or(name)) {
            if !check(value) {
                return false;
            }
            present += 1;
        } else if optional.is_none() {
            return false;
        }
    }
    present == fields.len()
}
fn record(raw: &RawValue, rules: &[(&str, Rule)]) -> bool {
    fields(raw).is_some_and(|v| shape(&v, rules))
}
fn tagged_text(raw: &RawValue, tag: &str) -> bool {
    fields(raw).is_some_and(|v| {
        field_text(&v, "type").as_deref() == Some(tag)
            && shape(&v, &[("type", string), ("text", string)])
    })
}
fn content_part(raw: &RawValue) -> bool {
    let Some(v) = fields(raw) else {
        return false;
    };
    match field_text(&v, "type").as_deref() {
        Some("input_text") => shape(&v, &[("type", string), ("text", string)]),
        Some("output_text") => shape(
            &v,
            &[
                ("type", string),
                ("text", string),
                ("?annotations", empty_list),
                ("?logprobs", empty_list),
            ],
        ),
        _ => false,
    }
}
fn content(raw: &RawValue) -> bool {
    string(raw) || all(raw, content_part)
}
fn tool_format(raw: &RawValue) -> bool {
    let Some(v) = fields(raw) else {
        return false;
    };
    match field_text(&v, "type").as_deref() {
        Some("text") => v.len() == 1,
        Some("grammar") => shape(
            &v,
            &[
                ("type", string),
                ("syntax", |v| one_of(v, &["lark"])),
                ("definition", string),
            ],
        ),
        _ => false,
    }
}
fn client_tool(raw: &RawValue) -> bool {
    let Some(v) = fields(raw) else {
        return false;
    };
    match field_text(&v, "type").as_deref() {
        Some("function") => shape(
            &v,
            &[
                ("type", string),
                ("name", tool_name),
                ("?description", string),
                ("parameters", object),
                ("?strict", |v| nullable(v, boolean)),
            ],
        ),
        Some("custom") => shape(
            &v,
            &[
                ("type", string),
                ("name", tool_name),
                ("?description", string),
                ("?format", tool_format),
            ],
        ),
        _ => false,
    }
}
fn namespace(raw: &RawValue) -> bool {
    record(
        raw,
        &[
            ("type", |v| one_of(v, &["namespace"])),
            ("name", tool_name),
            ("?description", string),
            ("tools", |v| all(v, client_tool)),
        ],
    )
}
fn id(raw: &RawValue) -> bool {
    nullable(raw, nonempty)
}
fn status(raw: &RawValue) -> bool {
    nullable(raw, |v| {
        one_of(v, &["in_progress", "completed", "incomplete"])
    })
}

fn input_item(raw: &RawValue) -> bool {
    let Some(v) = fields(raw) else {
        return false;
    };
    let tag = field_text(&v, "type");
    match tag.as_deref() {
        None | Some("message") => shape(
            &v,
            &[
                ("?type", |v| one_of(v, &["message"])),
                ("?id", id),
                ("role", |v| {
                    one_of(v, &["system", "developer", "user", "assistant"])
                }),
                ("content", content),
                ("?status", status),
                ("?phase", |v| {
                    nullable(v, |v| one_of(v, &["commentary", "final_answer"]))
                }),
            ],
        ),
        Some("reasoning") => shape(
            &v,
            &[
                ("type", string),
                ("?id", id),
                ("?status", status),
                ("summary", |v| all(v, |v| tagged_text(v, "summary_text"))),
                ("?content", |v| {
                    nullable(v, |v| all(v, |v| tagged_text(v, "reasoning_text")))
                }),
                ("?encrypted_content", |v| nullable(v, string)),
            ],
        ),
        Some("function_call" | "custom_tool_call") => shape(
            &v,
            &[
                ("type", string),
                ("?id", id),
                ("?status", status),
                ("call_id", nonempty),
                ("name", tool_name),
                ("?namespace", tool_name),
                (
                    if tag.as_deref() == Some("function_call") {
                        "arguments"
                    } else {
                        "input"
                    },
                    string,
                ),
            ],
        ),
        Some("function_call_output" | "custom_tool_call_output") => shape(
            &v,
            &[
                ("type", string),
                ("?id", id),
                ("?status", status),
                ("call_id", nonempty),
                ("output", content),
            ],
        ),
        Some("agent_message") => shape(
            &v,
            &[
                ("type", string),
                ("?id", id),
                ("author", nonempty),
                ("recipient", nonempty),
                ("content", |v| {
                    all(v, |v| {
                        tagged_text(v, "input_text")
                            || record(
                                v,
                                &[
                                    ("type", |v| one_of(v, &["encrypted_content"])),
                                    ("encrypted_content", string),
                                ],
                            )
                    })
                }),
            ],
        ),
        Some("additional_tools") => shape(
            &v,
            &[
                ("type", string),
                ("?id", id),
                ("role", |v| one_of(v, &["developer"])),
                ("tools", |v| all(v, namespace)),
            ],
        ),
        _ => false,
    }
}
fn reasoning(raw: &RawValue) -> bool {
    record(
        raw,
        &[
            ("effort", |v| {
                one_of(v, &["low", "medium", "high", "xhigh", "max"])
            }),
            ("?summary", |v| {
                nullable(v, |v| one_of(v, &["auto", "concise", "detailed", "none"]))
            }),
            ("?context", |v| one_of(v, &["all_turns"])),
        ],
    )
}
fn output_format(raw: &RawValue) -> bool {
    let Some(v) = fields(raw) else {
        return false;
    };
    match field_text(&v, "type").as_deref() {
        Some("text") => v.len() == 1,
        Some("json_schema") => shape(
            &v,
            &[
                ("type", string),
                ("name", string),
                ("strict", boolean),
                ("schema", object),
            ],
        ),
        _ => false,
    }
}
fn metadata(raw: &RawValue) -> bool {
    fields(raw).is_some_and(|v| v.0.values().all(|item| string(item)))
}
fn request_shape(v: &Fields<'_>) -> bool {
    shape(
        v,
        &[
            ("model", string),
            ("input", |v| string(v) || all(v, input_item)),
            ("?instructions", |v| nullable(v, string)),
            ("?stream", boolean),
            ("store", |v| v.get() == "false"),
            ("reasoning", reasoning),
            ("?tools", |v| all(v, |v| client_tool(v) || namespace(v))),
            ("?tool_choice", |v| {
                one_of(v, &["auto", "none", "required"])
                    || record(
                        v,
                        &[
                            ("type", |v| one_of(v, &["function", "custom"])),
                            ("name", tool_name),
                        ],
                    )
            }),
            ("?parallel_tool_calls", boolean),
            ("?text", |v| {
                record(
                    v,
                    &[
                        ("?verbosity", |v| one_of(v, &["low", "medium", "high"])),
                        ("?format", output_format),
                    ],
                )
            }),
            ("?include", |v| {
                all(v, |v| one_of(v, &["reasoning.encrypted_content"]))
            }),
            ("?previous_response_id", |v| v.get() == "null"),
            ("?conversation", |v| v.get() == "null"),
            ("?max_output_tokens", |v| {
                bounded_number(v, 1., 9_007_199_254_740_991., true)
            }),
            ("?temperature", |v| bounded_number(v, 0., 2., false)),
            ("?top_p", |v| bounded_number(v, 0., 1., false)),
            ("?truncation", |v| one_of(v, &["disabled"])),
            ("?prompt_cache_key", string),
            ("?service_tier", |v| {
                one_of(v, &["auto", "default", "flex", "priority"])
            }),
            ("?metadata", metadata),
            ("?client_metadata", metadata),
        ],
    )
}

fn tools(v: &Fields<'_>) -> Result<HashMap<String, String>, &'static str> {
    let mut declarations = v.get("tools").and_then(|v| list(v)).unwrap_or_default();
    for item in list(v["input"]).into_iter().flatten().filter_map(fields) {
        if field_text(&item, "type").as_deref() == Some("additional_tools") {
            declarations.extend(list(item["tools"]).unwrap());
        }
    }
    let mut tools = HashMap::new();
    for decl in declarations.into_iter().filter_map(fields) {
        let name = field_text(&decl, "name").unwrap();
        let kind = field_text(&decl, "type").unwrap();
        if kind == "namespace" {
            for member in list(decl["tools"]).unwrap().into_iter().filter_map(fields) {
                let qualified = format!("{name}.{}", field_text(&member, "name").unwrap());
                if tools
                    .insert(qualified, field_text(&member, "type").unwrap())
                    .is_some()
                {
                    return Err("duplicate_tool_name");
                }
            }
        } else if tools.insert(name, kind).is_some() {
            return Err("duplicate_tool_name");
        }
    }
    Ok(tools)
}

// Compare bound schemas structurally. Object key order is immaterial, array order
// is material, and JavaScript numbers use IEEE-754 equality. Use an explicit stack
// so an opaque nested schema does not acquire serde_json's generic Value depth cap.
fn schema_matches(actual: &RawValue, expected: &str) -> bool {
    let Ok(expected) = serde_json::from_str::<&RawValue>(expected) else {
        return false;
    };
    let mut pending = vec![(actual, expected)];
    while let Some((left, right)) = pending.pop() {
        if left.get() == right.get() {
            continue;
        }
        if object(left) && object(right) {
            let (Some(left), Some(right)) = (fields(left), fields(right)) else {
                return false;
            };
            if left.len() != right.len() {
                return false;
            }
            for (key, value) in left.0 {
                let Some(other) = right.0.get(&key) else {
                    return false;
                };
                pending.push((value, *other));
            }
        } else if let (Some(left), Some(right)) = (list(left), list(right)) {
            if left.len() != right.len() {
                return false;
            }
            pending.extend(left.into_iter().zip(right));
        } else if string(left) && string(right) {
            if serde_json::from_str::<JsonString>(left.get()).ok()
                != serde_json::from_str::<JsonString>(right.get()).ok()
            {
                return false;
            }
        } else if !matches!((left.get().parse::<f64>(),right.get().parse::<f64>()),(Ok(a),Ok(b)) if a==b)
        {
            return false;
        }
    }
    true
}

pub fn admit(
    body_json: &str,
    model: &str,
    effort: &str,
    output_schema_json: Option<&str>,
) -> Result<(), &'static str> {
    let v: Fields<'_> = serde_json::from_str(body_json).map_err(|_| "invalid_request_json")?;
    if field_text(&v, "model").as_deref() != Some(model) {
        return Err("relay_model_mismatch");
    }
    if v.get("reasoning")
        .and_then(|v| fields(v))
        .and_then(|r| field_text(&r, "effort"))
        .as_deref()
        != Some(effort)
    {
        return Err("relay_effort_mismatch");
    }
    if !request_shape(&v) {
        return Err(UNSUPPORTED);
    }
    let format = v
        .get("text")
        .and_then(|v| fields(v))
        .and_then(|v| v.get("format").and_then(|v| fields(v)));
    let format = format.filter(|f| field_text(f, "type").as_deref() == Some("json_schema"));
    if let Some(expected) = output_schema_json {
        if !format.is_some_and(|f| {
            field_text(&f, "name").as_deref() == Some("codex_output_schema")
                && f["strict"].get() == "true"
                && schema_matches(f["schema"], expected)
        }) {
            return Err("relay_output_schema_mismatch");
        }
    } else if format.is_some() {
        return Err(UNSUPPORTED);
    }
    let tools = tools(&v)?;
    if let Some(choice) = v.get("tool_choice") {
        if one_of(choice, &["required"]) && tools.is_empty() {
            return Err("unknown_tool_choice");
        }
        if let Some(choice) = fields(choice)
            && tools.get(&field_text(&choice, "name").unwrap())
                != field_text(&choice, "type").as_ref()
        {
            return Err("unknown_tool_choice");
        }
    }
    Ok(())
}
