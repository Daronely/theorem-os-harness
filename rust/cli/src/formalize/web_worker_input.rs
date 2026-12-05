//! Decode the private stdin packets from the Web workbench.
use super::Result;
use regex::Regex;
use serde::{Deserialize, Deserializer};
use serde_json::{Number, Value, value::RawValue};
use std::sync::LazyLock;
use theoremos_library::formalization;
use url::Url;

pub(crate) const MAX_INPUT_BYTES: usize = 16_000_000;
const INVALID: &str = "formalization_input_invalid";
const MAX_TOKENS: u64 = 2_000_000;
const GATEWAY_ID: &str = "sub2api";
const GATEWAY_MODEL: &str = "deepseek-flash";

pub(crate) enum Input {
    Generate(Generate),
    Audit(Audit),
}

pub(crate) struct Common {
    pub id: String,
    pub original: String,
    pub environment: String,
    pub model: String,
    pub effort: String,
    pub api_key: String,
    pub provider: Provider,
    pub max_run_seconds: u64,
    pub max_total_tokens: u64,
}

pub(crate) struct Generate {
    pub common: Common,
    pub max_rounds: u64,
    pub max_planning_rounds: u64,
    pub reviewers: u64,
    pub context_protocol: Option<String>,
    pub review_mode: Option<String>,
    pub output_delivery: Option<String>,
}

pub(crate) struct Audit {
    pub common: Common,
    pub evidence: Value,
}

impl Audit {
    pub(crate) fn check_binding(&self) -> Result<()> {
        let request = &self.evidence["request"];
        if request["problemId"] != self.common.id
            || request["statement"] != self.common.original
            || request["environment"] != self.common.environment
            || request["model"] != self.common.model
            || request["effort"] != self.common.effort
            || request["execution"] != "model"
        {
            return Err("formalization_audit_binding_mismatch".into());
        }
        Ok(())
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Provider {
    pub id: String,
    pub name: String,
    pub base_url: String,
    #[serde(default, deserialize_with = "present")]
    pub harness: Option<String>,
    #[serde(default, deserialize_with = "present")]
    pub execution: Option<Execution>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Execution {
    #[serde(default, deserialize_with = "present")]
    pub executable: Option<String>,
}

impl Provider {
    pub(crate) fn executable(&self) -> Option<&str> {
        self.execution.as_ref()?.executable.as_deref()
    }

    pub(crate) fn url(&self) -> Result<Url> {
        let mut url = Url::parse(&self.base_url).map_err(|_| INVALID)?;
        if url.host().is_none()
            || !url.username().is_empty()
            || url.password().is_some_and(|password| !password.is_empty())
            || url.query().is_some_and(|query| !query.is_empty())
            || url.fragment().is_some_and(|fragment| !fragment.is_empty())
            || if self.id == GATEWAY_ID {
                url.scheme() != "http" || !matches!(url.path(), "/v1" | "/v1/")
            } else {
                url.scheme() != "https"
            }
        {
            return Err(INVALID.into());
        }
        // URL.search and URL.hash accept empty delimiters in the Web input contract.
        url.set_query(None);
        url.set_fragment(None);
        Ok(url)
    }
}

/// Zod distinguishes optional fields from explicit null.
fn present<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    deserializer: D,
) -> std::result::Result<Option<T>, D::Error> {
    T::deserialize(deserializer).map(Some)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RawInput {
    id: String,
    original: String,
    environment: String,
    model: String,
    effort: String,
    api_key: String,
    provider: Provider,
    #[serde(default, deserialize_with = "present")]
    max_run_seconds: Option<Number>,
    #[serde(default, deserialize_with = "present")]
    max_total_tokens: Option<Number>,
    #[serde(default, deserialize_with = "present")]
    max_rounds: Option<Number>,
    #[serde(default, deserialize_with = "present")]
    max_planning_rounds: Option<Number>,
    #[serde(default, deserialize_with = "present")]
    reviewers: Option<Number>,
    #[serde(default, deserialize_with = "present")]
    context_protocol: Option<String>,
    #[serde(default, deserialize_with = "present")]
    review_mode: Option<String>,
    #[serde(default, deserialize_with = "present")]
    output_delivery: Option<String>,
    #[serde(default, deserialize_with = "present")]
    operation: Option<String>,
    #[serde(default, deserialize_with = "present")]
    evidence: Option<Box<RawValue>>,
}

fn count(value: Option<Number>, limit: u64) -> Result<u64> {
    match value {
        None => Ok(0),
        Some(value) => value
            .as_f64()
            .filter(|n| n.fract() == 0. && (0.0..=limit as f64).contains(n))
            .map(|n| n as u64)
            .ok_or_else(|| INVALID.into()),
    }
}

pub(crate) fn parse(bytes: &[u8]) -> Result<Input> {
    if bytes.len() > MAX_INPUT_BYTES {
        return Err("formalization_input_too_large".into());
    }
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    let utf8 = std::str::from_utf8(bytes).map_err(|_| INVALID)?;
    let raw: RawInput = serde_json::from_str(utf8).map_err(|_| INVALID)?;

    static UUID: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)^[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}$").unwrap());
    static MODEL: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^[A-Za-z0-9][A-Za-z0-9._:/-]{0,127}$").unwrap());
    static PROVIDER: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^[a-z][a-z0-9-]{0,39}$").unwrap());

    if !UUID.is_match(&raw.id)
        || raw.original.len() > 32_768
        || raw
            .original
            .trim_matches(theoremos_lean::declarations::whitespace)
            .is_empty()
        || !matches!(raw.environment.as_str(), "standard" | "mathlib")
        || !MODEL.is_match(&raw.model)
        || !matches!(raw.effort.as_str(), "low" | "high" | "max")
        || !(8..=4096).contains(&raw.api_key.len())
        || !raw
            .api_key
            .bytes()
            .all(|byte| (0x21..=0x7e).contains(&byte))
        || !PROVIDER.is_match(&raw.provider.id)
        || raw.provider.name.encode_utf16().count() > 200
        || raw.provider.base_url.encode_utf16().count() > 512
        || raw
            .provider
            .harness
            .as_deref()
            .is_some_and(|h| h != "codex")
        || raw
            .provider
            .executable()
            .is_some_and(|e| e.is_empty() || e.encode_utf16().count() > 4096)
        || (raw.provider.id == GATEWAY_ID && raw.model != GATEWAY_MODEL)
    {
        return Err(INVALID.into());
    }
    raw.provider.url()?;

    if raw.operation.as_deref() == Some("audit") && raw.max_total_tokens.is_none() {
        return Err(INVALID.into());
    }
    let common = Common {
        id: raw.id,
        original: raw.original,
        environment: raw.environment,
        model: raw.model,
        effort: raw.effort,
        api_key: raw.api_key,
        provider: raw.provider,
        max_run_seconds: count(raw.max_run_seconds, 1800)?,
        max_total_tokens: count(raw.max_total_tokens, MAX_TOKENS)?,
    };
    match raw.operation.as_deref() {
        Some("audit") => {
            if raw.max_rounds.is_some()
                || raw.max_planning_rounds.is_some()
                || raw.reviewers.is_some()
                || raw.context_protocol.is_some()
                || raw.review_mode.is_some()
                || raw.output_delivery.is_some()
            {
                return Err(INVALID.into());
            }
            let raw_evidence = raw.evidence.ok_or(INVALID)?;
            let evidence = formalization::with_archive_json(raw_evidence.get(), |value| {
                if value["schema"] != "theorem-os.formalization-evidence.v4" {
                    return Err(INVALID.into());
                }
                formalization::parse(&value)
            })
            .map_err(|_| INVALID)?;
            Ok(Input::Audit(Audit { common, evidence }))
        }
        None => {
            if raw.evidence.is_some()
                || (1..10_000).contains(&common.max_total_tokens)
                || count(raw.reviewers, 2)? != 2
                || raw
                    .context_protocol
                    .as_deref()
                    .is_some_and(|p| p != "kernel-v3")
                || raw.review_mode.as_deref().is_some_and(|m| m != "direct")
                || raw
                    .output_delivery
                    .as_deref()
                    .is_some_and(|d| !matches!(d, "native-schema" | "file"))
            {
                return Err(INVALID.into());
            }
            Ok(Input::Generate(Generate {
                common,
                max_rounds: count(raw.max_rounds, 3)?,
                max_planning_rounds: count(raw.max_planning_rounds, 2)?,
                reviewers: 2,
                context_protocol: raw.context_protocol,
                review_mode: raw.review_mode,
                output_delivery: raw.output_delivery,
            }))
        }
        Some(_) => Err(INVALID.into()),
    }
}
