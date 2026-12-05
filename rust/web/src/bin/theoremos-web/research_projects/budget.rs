use super::{ReadError, Value, brief, digest, json, record, rows, view::Viewer, write};
use crate::{conversations, record_file::write_record, research_rates, run_list};
use std::{collections::BTreeMap, path::PathBuf};
use theoremos_lean::{configuration::canonical_json, declarations::whitespace};
use url::Url;

const INVALID_BUDGET: ReadError = ReadError::Http(400, "请填写有效的题目预算。");
const INVALID_SOURCE: ReadError = ReadError::Http(400, "请选择要接续的有效预算。");
const STALE_SOURCE: ReadError = ReadError::Http(409, "预算来源已更新，请重新读取后核对。");
const TOKEN_LIMIT: u64 = 1_000_000_000_000;

pub(crate) enum Route {
    View,
    Save,
    Inherit,
    Unsupported,
}

impl Route {
    pub(super) fn writes(&self) -> bool {
        matches!(self, Self::Save | Self::Inherit)
    }
}

pub(super) fn route(method: &str, path: &str) -> Option<(String, Route)> {
    let (run, action) = path
        .strip_prefix("/api/research/workspace/problem/")?
        .split_once('/')?;
    if run.is_empty() {
        return None;
    }
    let route = match (method, action) {
        ("GET", "budget") => Route::View,
        ("PUT", "budget") => Route::Save,
        ("POST", "budget/inherit") => Route::Inherit,
        ("GET", "budget/inherit") => Route::Unsupported,
        _ => return None,
    };
    Some((run.into(), route))
}

fn owner_dir(viewer: &Viewer) -> PathBuf {
    viewer
        .root
        .join("owners")
        .join(digest(viewer.owner))
        .join("problem-budgets")
}

struct Located {
    path: PathBuf,
    stored: Value,
    brief: Value,
    current: bool,
    continuity: Option<Value>,
}

fn locate(
    viewer: &Viewer,
    conversations: &conversations::Store,
    url: &Url,
    run_id: &str,
) -> Result<Located, ReadError> {
    let (key, project, brief) = brief::budget_context(viewer, conversations, url, run_id)?;
    let directory = owner_dir(viewer);
    let path = directory.join(format!("{key}.json"));
    let current = record(&path)?;
    let has_current = current.is_some();
    let mut continuity = None;
    let mut inherited = None;
    if project && !has_current {
        let mut candidates = BTreeMap::<String, Value>::new();
        for attempt in rows(&brief["attempts"]) {
            let Some(attempt_id) = attempt["id"].as_str() else {
                continue;
            };
            // Shared proof runs never supply another account's private budget.
            let Some(owned) = run_list::read_owned(viewer.root, viewer.owner, attempt_id)? else {
                continue;
            };
            let source_key = brief::statement_key(&owned);
            if source_key == key {
                continue;
            }
            if let Some(source) = candidates.get_mut(&source_key) {
                source["runIds"]
                    .as_array_mut()
                    .unwrap()
                    .push(attempt_id.into());
            } else if let Some(previous) = record(&directory.join(format!("{source_key}.json")))? {
                candidates.insert(source_key.clone(), json!({
                    "key":source_key,"title":attempt["title"],"runIds":[attempt_id],"plan":previous["plan"],
                }));
            }
        }
        let sources = candidates.into_values().collect::<Vec<_>>();
        if let Some(first) = sources.first() {
            let conflict = sources.iter().skip(1).any(|source| {
                ["currency", "tokenLimit", "amountLimit"]
                    .into_iter()
                    .any(|field| {
                        canonical_json(&source["plan"][field])
                            != canonical_json(&first["plan"][field])
                    })
            });
            if !conflict {
                let mut latest = first;
                for source in &sources[1..] {
                    if source["plan"]["updatedAt"].as_str() > latest["plan"]["updatedAt"].as_str() {
                        latest = source;
                    }
                }
                let source_key = latest["key"].as_str().unwrap();
                inherited = record(&directory.join(format!("{source_key}.json")))?;
                if let Some(record) = &mut inherited {
                    record["plan"]["key"] = key.clone().into();
                }
            }
            let source_plans = sources
                .iter()
                .map(|source| json!({"key":source["key"],"plan":source["plan"]}))
                .collect::<Vec<_>>();
            continuity = Some(json!({
                "status":if conflict {"conflict"} else {"inherited"},
                "digest":digest(&canonical_json(&json!(source_plans))),"sources":sources,
            }));
        }
    }
    let stored = current.or(inherited).unwrap_or_else(|| {
        json!({
            "plan":{"key":key,"revision":0,"currency":"CNY","tokenLimit":null,"amountLimit":null},
            "requests":[],
        })
    });
    Ok(Located {
        path,
        stored,
        brief,
        current: has_current,
        continuity,
    })
}

fn forecast_tokens(url: &Url) -> Result<u64, ReadError> {
    let value = super::view::query_param(url, "tokens").unwrap_or_default();
    let value = value.trim_matches(whitespace);
    if value.is_empty() {
        return Ok(0);
    }
    // Number() in the original reader accepts radix prefixes in addition to decimals.
    let parse_radix = |radix| {
        let digits = &value[2..];
        if digits.starts_with('+') {
            return None;
        }
        u64::from_str_radix(digits, radix).ok().map(|n| n as f64)
    };
    let number = match value.as_bytes() {
        [b'0', b'x' | b'X', ..] => parse_radix(16),
        [b'0', b'o' | b'O', ..] => parse_radix(8),
        [b'0', b'b' | b'B', ..] => parse_radix(2),
        _ => value.parse::<f64>().ok(),
    };
    number
        .filter(|n| (0.0..=TOKEN_LIMIT as f64).contains(n) && n.fract() == 0.0)
        .map(|n| n as u64)
        .ok_or(INVALID_BUDGET)
}

fn view(
    viewer: &Viewer,
    located: Located,
    run_id: &str,
    tokens: u64,
    model: Option<(String, String)>,
) -> Result<Value, ReadError> {
    let entries = rows(&located.brief["usage"]["entries"]);
    let known_tokens = entries
        .iter()
        .filter_map(|entry| entry["tokens"].as_f64())
        .fold(0.0, |total, value| total + value);
    let spent = |currency: &str| {
        entries
            .iter()
            .filter(|entry| entry["estimate"]["currency"] == currency)
            .filter_map(|entry| entry["estimate"]["amount"].as_f64())
            .fold(0.0, |total, value| total + value)
    };
    let cny = spent("CNY");
    let usd = spent("USD");
    let missing = entries
        .iter()
        .filter(|entry| entry["tokens"].is_null())
        .count();
    let unpriced = entries
        .iter()
        .filter(|entry| entry["estimate"].is_null())
        .count();
    let proof = format!("proof:{run_id}");
    let fallback = entries.iter().find(|entry| entry["id"] == proof);
    let provider = model
        .as_ref()
        .map(|(provider, _)| provider.as_str())
        .or_else(|| fallback.and_then(|entry| entry["providerId"].as_str()));
    let model = model
        .as_ref()
        .map(|(_, model)| model.as_str())
        .or_else(|| fallback.and_then(|entry| entry["model"].as_str()));
    let rates = research_rates::rates(&research_rates::file(viewer.root, &digest(viewer.owner)))?;
    let rate = provider.zip(model).and_then(|(provider, model)| {
        rates
            .iter()
            .find(|rate| rate["model"] == model && rate["providerId"] == provider)
    });
    let currency = rate.and_then(|rate| rate["currency"].as_str());
    let per_million = rate.and_then(|rate| rate["perMillion"].as_f64());
    let amount = per_million.map(|rate| tokens as f64 * rate / 1e6);
    let plan = &located.stored["plan"];
    let limit = plan["tokenLimit"].as_f64();
    let amount_limit = plan["amountLimit"].as_f64();
    let plan_currency = plan["currency"].as_str();
    let spent = if plan_currency == Some("USD") {
        usd
    } else {
        cny
    };
    let over_amount = currency == plan_currency
        && amount
            .zip(amount_limit)
            .is_some_and(|(amount, limit)| spent + amount > limit);
    let mut view = json!({
        "plan":plan,"title":located.brief["title"],"knownTokens":known_tokens,"missingUsage":missing,"unpricedEntries":unpriced,
        "spent":{"CNY":cny,"USD":usd},"remainingTokens":limit.map(|limit|limit-known_tokens),"remainingAmount":amount_limit.map(|limit|limit-spent),
        "forecast":{"tokens":tokens,"model":model.unwrap_or_default(),"currency":currency,"amount":amount,"perMillion":per_million,
            "overTokens":limit.is_some_and(|limit| known_tokens + tokens as f64 > limit),"overAmount":over_amount},
    });
    if let Some(continuity) = located.continuity {
        view["continuity"] = continuity;
    }
    Ok(view)
}

fn is_digest(value: &Value) -> bool {
    value.as_str().is_some_and(|text| {
        text.len() == 64 && text.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
    })
}

fn nonnegative_integer(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .filter(|number| *number >= 0.0 && number.fract() == 0.0)
}

fn validate(input: &Value, inherit: bool) -> Result<f64, ReadError> {
    let invalid = || {
        if inherit {
            INVALID_SOURCE
        } else {
            INVALID_BUDGET
        }
    };
    let object = input
        .as_object()
        .filter(|object| object.len() == 5)
        .ok_or_else(invalid)?;
    if !input["requestId"]
        .as_str()
        .is_some_and(|id| (1..=200).contains(&id.encode_utf16().count()))
    {
        return Err(invalid());
    }
    let expected = nonnegative_integer(&input["expectedRevision"]).ok_or_else(invalid)?;
    let nullable = |field, check: &dyn Fn(&Value) -> bool| {
        object
            .get(field)
            .is_some_and(|value| value.is_null() || check(value))
    };
    let valid = if inherit {
        nullable("sourceKey", &is_digest)
            && nullable("sourceRevision", &|value| {
                nonnegative_integer(value).is_some()
            })
            && is_digest(&input["sourcesDigest"])
    } else {
        matches!(input["currency"].as_str(), Some("CNY" | "USD"))
            && nullable("tokenLimit", &|value| {
                nonnegative_integer(value).is_some_and(|tokens| tokens <= TOKEN_LIMIT as f64)
            })
            && nullable("amountLimit", &|value| {
                value
                    .as_f64()
                    .is_some_and(|amount| (0.0..=1e9).contains(&amount))
            })
    };
    if valid { Ok(expected) } else { Err(invalid()) }
}

fn update(
    located: &mut Located,
    input: &Value,
    expected: f64,
    inherit: bool,
) -> Result<(), ReadError> {
    let conflict = located
        .continuity
        .as_ref()
        .filter(|record| record["status"] == "conflict");
    if !inherit && conflict.is_some() {
        return Err(ReadError::Http(
            409,
            "这个项目有多份不同的个人预算，请先核对接续哪一份。",
        ));
    }
    let fingerprint = digest(&canonical_json(input));
    let mut requests = rows(&located.stored["requests"]).to_vec();
    if let Some(previous) = requests
        .iter()
        .find(|receipt| receipt["id"] == input["requestId"])
    {
        return if previous["digest"] == fingerprint {
            Ok(())
        } else {
            Err(ReadError::Http(409, "同一请求不能保存不同的预算。"))
        };
    }
    let plan = &located.stored["plan"];
    let revision = nonnegative_integer(&plan["revision"]);
    let mut next = if inherit {
        let continuity = conflict
            .filter(|record| {
                !located.current
                    && revision == Some(expected)
                    && record["digest"] == input["sourcesDigest"]
            })
            .ok_or(STALE_SOURCE)?;
        let source = if input["sourceKey"].is_null() {
            if !input["sourceRevision"].is_null() {
                return Err(STALE_SOURCE);
            }
            plan
        } else {
            &rows(&continuity["sources"])
                .iter()
                .find(|source| {
                    source["key"] == input["sourceKey"]
                        && nonnegative_integer(&source["plan"]["revision"])
                            == nonnegative_integer(&input["sourceRevision"])
                })
                .ok_or(STALE_SOURCE)?["plan"]
        };
        requests.clear();
        source.clone()
    } else {
        if revision != Some(expected) {
            return Err(ReadError::Http(
                409,
                "预算已在另一处更新，请重新读取后保存。",
            ));
        }
        let limit = |field: &str| {
            if input[field].as_f64() == Some(0.0) {
                json!(0)
            } else {
                input[field].clone()
            }
        };
        json!({"currency":input["currency"],"tokenLimit":limit("tokenLimit"),"amountLimit":limit("amountLimit")})
    };
    next["key"] = plan["key"].clone();
    next["revision"] = (expected + 1.0).into();
    next["updatedAt"] = write::now().into();
    requests.push(json!({"id":input["requestId"],"digest":fingerprint}));
    let stored = json!({"plan":next,"requests":requests});
    write_record(&located.path, &stored)?;
    located.stored = stored;
    located.continuity = None;
    Ok(())
}

pub(super) fn handle(
    viewer: &Viewer,
    conversations: &conversations::Store,
    url: &Url,
    run_id: &str,
    route: Route,
    input: Value,
) -> Result<(u16, Value), ReadError> {
    if matches!(route, Route::Unsupported) {
        return Err(ReadError::Http(405, "此预算接续操作不支持该请求方式。"));
    }
    let mutation = match route {
        Route::Save => Some((false, validate(&input, false)?)),
        Route::Inherit => Some((true, validate(&input, true)?)),
        _ => None,
    };
    let tokens = if mutation.is_none() {
        forecast_tokens(url)?
    } else {
        0
    };
    let model = mutation
        .is_none()
        .then(|| {
            let provider =
                super::view::query_param(url, "provider").filter(|value| !value.is_empty());
            let model = super::view::query_param(url, "model").filter(|value| !value.is_empty());
            provider.zip(model)
        })
        .flatten();
    let mut located = locate(viewer, conversations, url, run_id)?;
    if let Some((inherit, expected)) = mutation {
        update(&mut located, &input, expected, inherit)?;
    }
    Ok((
        200,
        json!({"item":view(viewer, located, run_id, tokens, model)?}),
    ))
}
