//! Provider defaults and team policy for newly submitted proof runs.
use serde::Serialize;
use serde_json::Value;

const RETIRED: &str = "math_legacy_collaboration_retired";

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Policy {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) error: Option<Rejection>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) team_capacity: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) solo_research_mode: Option<&'static str>,
}

#[derive(Serialize)]
pub(super) struct Rejection {
    pub(super) message: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) code: Option<&'static str>,
}

pub(super) fn creation(input: &mut Value, provider: &Value) -> Policy {
    let harness = provider["harness"].as_str().unwrap_or("codex");
    let codex = harness == "codex";
    let skill_loading = if codex { "native" } else { "file" };
    if !codex && input["researchMode"].is_null() {
        input["researchMode"] = "skill".into();
    }
    if (!codex || input["researchMode"] == "skill") && input["skillLoading"].is_null() {
        input["skillLoading"] = skill_loading.into();
    }
    let explicit_team = input["nativeTeamCapacity"].as_u64();
    let mode = input["researchMode"].as_str();
    let module_plan = !input["modulePlan"].is_null();
    let team_eligible = codex && mode != Some("legacy") && !module_plan;
    let custom_solo = module_plan
        || !input["researchSelection"]["agent"].is_null()
        || has_items(&input["researchSelection"]["skills"]);
    let solo_research_mode = match mode {
        Some("legacy") => Some("legacy"),
        Some("skill") => Some("skill"),
        _ if custom_solo => None,
        _ => Some("skill"),
    };
    // Compute the new-run rejection now. A replay is allowed to return its saved run first.
    let error = rejection(input, provider, harness, team_eligible);
    Policy {
        error,
        team_capacity: team_eligible.then_some(explicit_team.unwrap_or(4)),
        solo_research_mode,
    }
}

fn has_items(value: &Value) -> bool {
    value.as_array().is_some_and(|items| !items.is_empty())
}

fn rejection(
    input: &Value,
    provider: &Value,
    harness: &str,
    team_eligible: bool,
) -> Option<Rejection> {
    let team = !input["nativeTeamCapacity"].is_null();
    let mode = input["researchMode"].as_str();
    let loading = input["skillLoading"].as_str();
    let effort_allowed = if harness == "cli" {
        provider["execution"]["cli"]["efforts"]
            .as_array()
            .is_some_and(|efforts| efforts.contains(&input["effort"]))
    } else {
        input["effort"] != "none"
    };
    let (message, code) = if input["workers"].as_u64().unwrap_or(1) > 1 {
        (
            "旧协作任务请使用对应的历史版本继续。新建多人研究使用 Codex 原生团队。",
            Some(RETIRED),
        )
    } else if input["portfolioExploration"] == true || !input["portfolioSeconds"].is_null() {
        (
            "旧版独立路线探索已停用；新研究可由 Codex 原生团队探索路线。",
            Some(RETIRED),
        )
    } else if harness != "codex" && (mode != Some("skill") || loading == Some("native")) {
        ("当前执行器需要读取固定文件的 Skill 研究方式。", None)
    } else if !effort_allowed {
        ("当前执行器不支持所选推理强度。", None)
    } else if !team && has_items(&input["nativeTeamPreferredProfiles"]) {
        ("角色偏好仅适用于 Codex 原生团队。", None)
    } else if team && harness != "codex" {
        ("原生团队需要 Codex 执行器。", None)
    } else if team
        && (mode == Some("legacy")
            || input["workers"] != 1
            || input["coordination"] != "independent"
            || !input["modulePlan"].is_null())
    {
        (
            "原生团队由一名 Lead 自主派工，不能与宿主协作或自定义模块方案一起使用。",
            None,
        )
    } else if !team && mode != Some("skill") && loading.is_some() {
        ("技能加载选项需要 Skill 研究方式。", None)
    } else if input["planApproval"] == true && !team_eligible {
        ("先审计划需要 Codex 原生团队。", None)
    } else {
        return None;
    };
    Some(Rejection { message, code })
}
