use super::{Result, TIMEOUT, worker_image};
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::time::Duration;
use theoremos_library::module_plan::valid_plan;
use tokio::time::Instant;
use url::Url;

#[derive(Deserialize)]
pub(super) struct Request {
    pub image: String,
    pub request: Value,
    #[serde(default)]
    pub require_native: bool,
}

pub(super) struct Launch {
    pub image: String,
    pub worker_control: bool,
    pub native_proof: bool,
    pub request: Value,
}

impl Request {
    pub async fn select(mut self) -> Result<Launch> {
        let team = !self.request["input"]["nativeTeamCapacity"].is_null();
        let prefer_rust = std::env::var("THEOREMOS_WEB_RUST_PROOF").as_deref() != Ok("0")
            && supported(&self.request, team);
        let caps = worker_image::probe(&self.image).await;
        if team && caps.result["nativeTeam"] != true {
            return Err("当前运行镜像未安装支持原生团队与路线审批的 worker，请更新运行镜像。");
        }
        let native_proof = prefer_rust
            && caps.rust_proof_inputs
            && (self.request["input"]["modulePlan"].is_null() || caps.rust_proof_module_plans)
            && (self.request["knowledgeCatalog"].is_null() || caps.rust_proof_knowledge);
        if self.require_native && !native_proof {
            return Err("当前运行镜像或求解配置不支持 Rust 求解。");
        }
        let image = if team || native_proof {
            caps.image_id.unwrap_or(self.image)
        } else {
            self.image
        };
        if native_proof && let Some(source) = self.request["continuation"]["source"].as_str() {
            self.request["continuationSourceSha256"] =
                format!("{:x}", Sha256::digest(source.as_bytes())).into();
        }
        self.request["observationSourceRefs"] = true.into();
        Ok(Launch {
            image,
            worker_control: caps.worker_control,
            native_proof,
            request: self.request,
        })
    }
}

fn supported(request: &Value, team: bool) -> bool {
    let input = &request["input"];
    let provider = &request["provider"];
    let Some(endpoint) = provider["baseUrl"]
        .as_str()
        .and_then(|url| Url::parse(url).ok())
    else {
        return false;
    };
    let supported_endpoint = if provider["id"] == "sub2api" {
        endpoint.scheme() == "http"
            && matches!(endpoint.path(), "/v1" | "/v1/")
            && input["model"] == "deepseek-flash"
            && input["effort"] != "medium"
    } else {
        endpoint.scheme() == "https"
    };
    let no_items = |value: &Value| value.as_array().is_none_or(Vec::is_empty);
    supported_endpoint
        && provider["harness"].as_str().unwrap_or("codex") == "codex"
        && matches!(
            input["effort"].as_str(),
            Some("low" | "medium" | "high" | "max")
        )
        && input["workers"] == 1
        && input["coordination"] == "independent"
        && input["portfolioExploration"] != true
        && input["portfolioSeconds"].as_u64().unwrap_or(0) == 0
        && (input["modulePlan"].is_null() || (!team && valid_plan(&input["modulePlan"])))
        && if request["knowledgeCatalog"].is_null() {
            input["knowledgeDigest"].is_null()
        } else {
            request["knowledgeCatalog"].is_object()
                && input["knowledgeDigest"].as_str().is_some_and(|pin| {
                    pin.len() == 64
                        && pin
                            .bytes()
                            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                })
        }
        && request["continuation"].is_null() == input["continueFrom"].is_null()
        && if team {
            input["researchMode"] != "legacy"
        } else {
            input["planApproval"] != true
                && (input["researchMode"] == "skill" || input["skillLoading"].is_null())
                && no_items(&input["nativeTeamPreferredProfiles"])
                && no_items(&request["researchConfiguration"]["personalExperts"])
        }
}

pub(super) enum Deadline {
    Unlimited,
    Active(Instant),
    Waiting(Duration),
}

impl Deadline {
    pub fn for_request(request: &Value, now: Instant) -> Self {
        let input = &request["input"];
        let seconds = input["maxRunSeconds"].as_u64().unwrap_or(0);
        if seconds == 0 {
            return Self::Unlimited;
        }
        let extra = if input["environment"] == "mathlib" {
            840
        } else {
            240
        };
        now.checked_add(Duration::from_secs(seconds.saturating_add(extra)))
            .map_or(Self::Unlimited, Self::Active)
    }

    pub fn at(&self) -> Option<Instant> {
        match self {
            Self::Active(at) => Some(*at),
            _ => None,
        }
    }

    pub fn set_waiting(&mut self, waiting: bool, now: Instant) -> Result<()> {
        match (waiting, &*self) {
            (true, Self::Active(at)) => {
                let remaining = at.saturating_duration_since(now);
                if remaining.is_zero() {
                    return Err(TIMEOUT);
                }
                *self = Self::Waiting(remaining);
            }
            (false, Self::Waiting(remaining)) => *self = Self::Active(now + *remaining),
            _ => {}
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn approval_wait_preserves_the_remaining_execution_budget() {
        let start = Instant::now();
        let mut deadline = Deadline::for_request(
            &json!({"input":{"maxRunSeconds":30,"environment":"standard"}}),
            start,
        );
        let after = |seconds| start + Duration::from_secs(seconds);
        assert_eq!(deadline.at(), Some(after(270)));
        assert!(deadline.set_waiting(true, after(40)).is_ok());
        assert!(deadline.set_waiting(true, after(400)).is_ok());
        assert_eq!(deadline.at(), None);
        assert!(deadline.set_waiting(false, after(1000)).is_ok());
        assert_eq!(deadline.at(), Some(after(1230)));
        assert_eq!(deadline.set_waiting(true, after(1230)), Err(TIMEOUT));
    }
}
