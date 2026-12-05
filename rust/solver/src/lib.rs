//! Command configuration shared by the hosted solver and native entrypoints.
//! Frozen identities are supplied after the caller has acquired its run lease.
pub mod archive;
pub mod budget;
pub mod codex_child;
pub mod codex_dispatch;
pub mod codex_frames;
pub mod codex_session;
pub mod codex_stdio;
pub mod direct_context;
pub mod evaluation;
pub mod git;
pub mod plan;
pub mod problem;
pub mod projection;
pub mod proof;
pub mod receipts;
pub mod research;
pub mod response_usage;
pub mod responses_admission;
pub mod sub2api_auth;
pub mod sub2api_http;
pub use theoremos_lean::sandbox;
pub mod statement;
pub mod team;
pub mod team_control;

use serde_json::{Value, json};

const RETIRED: &str = "math_legacy_collaboration_retired: resume with the historical TheoremOS revision that created this run.";
const TEAM: &str = "math_native_team_required: use --agent-team N for collaboration or your pinned historical revision for host scheduling experiments.";
const FLAGS: &[&str] = &[
    "resume",
    "no-explanations",
    "no-original-tactics",
    "startup-only",
    "check-statement",
    "compiled-mathlib",
    "help",
    "plan-approval",
    "portfolio-exploration",
];
const STRINGS: &[&str] = &[
    "workspace",
    "receipt-file",
    "task-file",
    "output",
    "build-manifest",
    "model",
    "effort",
    "codex",
    "harness",
    "harness-executable",
    "harness-profile",
    "max-run-seconds",
    "max-turns",
    "max-total-tokens",
    "prepare-timeout-seconds",
    "max-turn-seconds",
    "evaluator-command",
    "evaluator-timeout-seconds",
    "proof-timeout-seconds",
    "explanation-language",
    "proof-environment-cache-dir",
    "knowledge-base",
    "continuation-manifest",
    "library-catalog",
    "library-catalog-sha256",
    "continuation-source-run",
    "method",
    "workers",
    "module-plan",
    "scheduler",
    "coordination",
    "research-mode",
    "skill-loading",
    "common-research-skill",
    "skill-delegation",
    "skill-max-agents",
    "agent-team",
    "skill-preferred-profiles",
    "skill-expert-cards-file",
    "portfolio-seconds",
];

pub fn options(argv: &[String], entry: &str) -> Result<Value, String> {
    let mut values = json!({"model":"deepseek-flash","effort":"high","method":"direct","scheduler":"plan",
        "max-run-seconds":"0","max-turns":"0","max-total-tokens":"0","prepare-timeout-seconds":"0","max-turn-seconds":"0","evaluator-timeout-seconds":"0","proof-timeout-seconds":"0"});
    let mut args = argv.iter().map(String::as_str);
    while let Some(arg) = args.next() {
        let positional = |s: &str| {
            format!("Unexpected argument '{s}'. This command does not take positional arguments")
        };
        if arg == "--" {
            if let Some(s) = args.next() {
                return Err(positional(s));
            }
            break;
        }
        let Some(raw) = arg.strip_prefix("--") else {
            if let Some(short) = arg.strip_prefix('-').filter(|s| !s.is_empty()) {
                let mut chars = short.chars();
                let c = chars.next().unwrap();
                return Err(if chars.next().is_some() {
                    format!("Unknown option '{c}'")
                } else {
                    format!("Unknown option '-{c}'")
                });
            }
            return Err(positional(arg));
        };
        let (key, inline) = raw
            .split_once('=')
            .map_or((raw, None), |(k, v)| (k, Some(v)));
        if FLAGS.contains(&key) {
            if inline.is_some() {
                return Err(format!("Option '--{key}' does not take an argument"));
            }
            values[key] = true.into();
        } else if STRINGS.contains(&key) {
            let v = match inline {
                Some(v) => v,
                None => {
                    let v = args
                        .next()
                        .ok_or_else(|| format!("Option '--{key} <value>' argument missing"))?;
                    if v.starts_with('-') && v != "-" {
                        return Err(format!(
                            "Option '--{key}' argument is ambiguous.\nDid you forget to specify the option argument for '--{key}'?\nTo specify an option argument starting with a dash use '--{key}=-XYZ'."
                        ));
                    }
                    v
                }
            };
            values[key] = v.into();
        } else {
            return Err(format!("Unknown option '--{key}'"));
        }
    }
    if values["help"] == true {
        return Ok(values);
    }
    if entry == "historical-component"
        || values["portfolio-exploration"] == true
        || !values["portfolio-seconds"].is_null()
    {
        return Err(RETIRED.into());
    }
    if entry != "internal" && values["resume"] != true {
        if different(&values, "workers", "1")
            || values["skill-delegation"] == "read-only"
            || different(&values, "coordination", "independent")
            || (nonempty(&values, "module-plan")
                && !(entry == "native-cli" && values["workers"] == "1"))
            || values["scheduler"] != "plan"
            || (nonempty(&values, "common-research-skill") && values["workers"] != "1")
        {
            return Err(TEAM.into());
        }
        if !different(&values, "harness", "codex")
            && values["workers"].is_null()
            && values["research-mode"] != "legacy"
            && !nonempty(&values, "skill-delegation")
            && values["agent-team"].is_null()
        {
            values["agent-team"] = values["skill-max-agents"].as_str().unwrap_or("4").into();
        }
    }
    if let Some(team) = values["agent-team"].as_str().map(str::to_owned) {
        if different(&values, "research-mode", "skill")
            || different(&values, "skill-delegation", "team")
            || different(&values, "skill-max-agents", &team)
        {
            return Err("conflicting --agent-team and Skill research options".into());
        }
        values["research-mode"] = "skill".into();
        values["skill-delegation"] = "team".into();
        values["skill-max-agents"] = team.into();
    }
    Ok(values)
}
fn different(v: &Value, k: &str, s: &str) -> bool {
    v[k].as_str().is_some_and(|val| val != s)
}
fn nonempty(v: &Value, k: &str) -> bool {
    v[k].as_str().is_some_and(|s| !s.is_empty())
}
fn trim(s: &str) -> &str {
    s.trim_matches(|c: char| c == '\u{feff}' || (c != '\u{85}' && c.is_whitespace()))
}
fn number(s: &str) -> f64 {
    let s = trim(s);
    if s.is_empty() {
        return 0.;
    }
    for (prefix, radix) in [("0x", 16), ("0o", 8), ("0b", 2)] {
        if s.get(..2).is_some_and(|p| p.eq_ignore_ascii_case(prefix)) {
            let ds = &s[2..];
            if ds.is_empty() || !ds.chars().all(|c| c.is_digit(radix)) {
                return f64::NAN;
            }
            return ds.chars().fold(0., |n, c| {
                n * radix as f64 + c.to_digit(radix).unwrap() as f64
            });
        }
    }
    if s.eq_ignore_ascii_case("inf")
        || s.eq_ignore_ascii_case("+inf")
        || s.eq_ignore_ascii_case("-inf")
    {
        return f64::NAN;
    }
    s.parse::<f64>().unwrap_or(f64::NAN)
}
pub fn limits(values: &Value, strategy: &Value, saved_approval: bool) -> Result<Value, String> {
    let mut result = json!({});
    for (key, name, multiplier) in [
        ("max-run-seconds", "maxRunMs", 1000.),
        ("proof-timeout-seconds", "proofTimeoutMs", 1000.),
        ("prepare-timeout-seconds", "preparationMs", 1000.),
        ("max-turn-seconds", "maxTurnMs", 1000.),
        ("max-turns", "maxTurns", 1.),
        ("max-total-tokens", "tokenLimit", 1.),
        ("evaluator-timeout-seconds", "evaluatorMs", 1000.),
    ] {
        let literal = values[key].as_str().unwrap_or("");
        if key != "max-total-tokens" && trim(literal).is_empty() {
            return Err(format!("--{key} is required"));
        }
        let n = number(literal);
        if !(0.0..=9_007_199_254_740_991.).contains(&n) || n.fract() != 0. {
            return Err(format!("invalid --{key}"));
        }
        // Zero carries the CLI's unlimited sentinel through JSON.
        result[name] = json!(n * multiplier);
    }
    if values.get("explanation-language").is_some()
        && !matches!(values["explanation-language"].as_str(), Some("zh" | "en"))
    {
        return Err("invalid --explanation-language".into());
    }
    if nonempty(values, "continuation-source-run") && strategy["researchMode"] != "skill" {
        return Err("--continuation-source-run requires Skill research".into());
    }
    let approval = values["plan-approval"].as_bool().unwrap_or(saved_approval);
    if approval && strategy["delegationMode"] != "team" {
        return Err("--plan-approval requires a native team".into());
    }
    if nonempty(values, "continuation-source-run") && nonempty(values, "continuation-manifest") {
        return Err("--continuation-source-run cannot combine with --continuation-manifest".into());
    }
    result["planApproval"] = approval.into();
    Ok(result)
}

pub fn strategy(
    v: &Value,
    s: &Value,
    model_specified: bool,
    custom_modules: bool,
) -> Result<Value, String> {
    let value = |k: &str| v[k].as_str();
    if value("skill-delegation") == Some("read-only")
        || value("workers").is_some_and(|n| number(n) > 1.)
        || (v["resume"] != true
            && v["coordination"] == "cooperative"
            && !nonempty(v, "skill-delegation"))
    {
        return Err(RETIRED.into());
    }
    if different(v, "workers", "1") {
        return Err("invalid --workers".into());
    }
    let coordination = value("coordination")
        .or(s["coordination"].as_str())
        .unwrap_or(if s.is_null() {
            "independent"
        } else {
            "cooperative"
        });
    let harness = value("harness")
        .or(s["agentHarness"]["id"].as_str())
        .unwrap_or("codex");
    if !matches!(harness, "codex" | "cli" | "claude-code" | "opencode") {
        return Err("invalid --harness".into());
    }
    let codex = harness == "codex";
    if !codex && nonempty(v, "codex") {
        return Err("--codex requires --harness codex".into());
    }
    if nonempty(v, "codex")
        && nonempty(v, "harness-executable")
        && v["codex"] != v["harness-executable"]
    {
        return Err("conflicting --codex and --harness-executable".into());
    }
    if !codex && !model_specified && s.is_null() {
        return Err(format!("--model is required for --harness {harness}"));
    }
    let model = if !s.is_null() && !model_specified {
        &s["model"]
    } else {
        &v["model"]
    };
    let mode = value("research-mode")
        .or(s["researchMode"].as_str())
        .unwrap_or(if codex { "legacy" } else { "skill" });
    if !matches!(mode, "legacy" | "skill") {
        return Err("invalid --research-mode".into());
    }
    let skill = mode == "skill";
    let loading = value("skill-loading")
        .or(s["researchSkill"]["loading"].as_str())
        .unwrap_or(if codex { "native" } else { "file" });
    if !matches!(loading, "native" | "file") || (!skill && nonempty(v, "skill-loading")) {
        return Err("invalid --skill-loading".into());
    }
    if !codex && loading == "native" {
        return Err("math_harness_native_skill_loading_unsupported".into());
    }
    let common = value("common-research-skill").or(s["commonResearchSkill"]["loading"].as_str());
    if common.is_some_and(|c| {
        !c.is_empty() && (!matches!(c, "native" | "file") || (skill && c != loading))
    }) {
        return Err("invalid --common-research-skill".into());
    }
    let delegation = value("skill-delegation").or(s["researchDelegation"]["mode"].as_str());
    let delegated = delegation.is_some_and(|d| !d.is_empty());
    if (delegated && (!skill || delegation != Some("team")))
        || (nonempty(v, "skill-max-agents") && !delegated)
    {
        return Err("invalid --skill-delegation".into());
    }
    let agents = value("skill-max-agents")
        .map(number)
        .or(s["researchDelegation"]["maxAgents"].as_f64())
        .unwrap_or(4.);
    if delegated && (!(2.0..=8.0).contains(&agents) || agents.fract() != 0.) {
        return Err("invalid --skill-max-agents".into());
    }
    if delegated && !codex {
        return Err("math_team_requires_codex_dynamic_tools".into());
    }
    for key in ["skill-preferred-profiles", "skill-expert-cards-file"] {
        if !v[key].is_null() && !delegated {
            return Err(format!("invalid --{key}: requires --skill-delegation team"));
        }
    }
    if skill
        && !s.is_null()
        && s["researchSkillWorkflow"].is_null()
        && (coordination != "independent"
            || v["method"] != "direct"
            || v["scheduler"] != "plan"
            || (nonempty(v, "module-plan") && !s["researchModulePlan"].is_object())
            || (v["plan-approval"] == true && !delegated))
    {
        return Err("math_skill_research_requires_single_independent_direct".into());
    }
    if delegated && (coordination != "independent" || nonempty(v, "module-plan")) {
        return Err("math_team_requires_single_lead".into());
    }
    if v["method"] != "direct" {
        return Err("invalid --method".into());
    }
    if !matches!(
        v["scheduler"].as_str(),
        Some("plan" | "critical-path" | "continuation")
    ) {
        return Err("invalid --scheduler".into());
    }
    if custom_modules && v["scheduler"] != "plan" {
        return Err("custom modules cannot combine with --scheduler".into());
    }
    if !matches!(coordination, "independent" | "cooperative") {
        return Err("invalid --coordination".into());
    }
    if nonempty(v, "module-plan") && (custom_modules || v["scheduler"] != "plan") {
        return Err("--module-plan requires --scheduler plan and no injected modules".into());
    }
    let mut result = json!({"coordination":coordination,"harness":harness,"model":model,"researchMode":mode,"skillLoading":loading,"maxAgents":agents});
    if let Some(c) = common {
        result["commonLoading"] = c.into();
    }
    if let Some(d) = delegation {
        result["delegationMode"] = d.into();
    }
    Ok(result)
}

pub fn frozen(saved: &Value, now: &Value) -> Result<Value, String> {
    if saved["agentHarness"] != now["agentHarness"] {
        return Err("math_resume_harness_identity_changed".into());
    }
    if [
        "researchMode",
        "researchSkill",
        "commonResearchSkill",
        "researchDelegation",
    ]
    .iter()
    .any(|k| saved[k] != now[k])
    {
        return Err("math_resume_research_strategy_changed".into());
    }
    if !saved["plannedSession"].is_null() && saved["plannedSession"] != now["plannedSession"] {
        return Err("math_resume_session_plan_changed".into());
    }
    if now["hostLibrary"] == true && saved["continuation"] == true {
        return Err("library_knowledge_history_unauthorized".into());
    }
    if saved["writer"] == true {
        return Err(
            "math_writer_stop_unconfirmed: recover into a new isolated workspace before resuming."
                .into(),
        );
    }
    if saved["coordination"] != now["coordination"] {
        return Err("math_resume_coordination_changed".into());
    }
    if saved["planApproval"] != now["planApproval"] {
        return Err("math_resume_plan_approval_changed".into());
    }
    let mut identity = saved["identity"].clone();
    let restore_method = now["legacyMethod"] == true && !nonempty(&identity, "methodDigest");
    if restore_method {
        identity["methodDigest"] = now["identity"]["methodDigest"].clone();
    }
    if identity != now["identity"]
        || saved["schema"] != "deepscientist.math.solver.v1"
        || ["workspace", "receiptDigest", "worktree"]
            .iter()
            .any(|k| saved[k] != now[k])
    {
        return Err("math_resume_identity_changed".into());
    }
    Ok(json!({"restoreMethod":restore_method,"tokenLimit":saved["tokenLimit"]}))
}
