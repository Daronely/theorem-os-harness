//! Research asset drafts and releases in the workbench's shared record directory.
#[path = "research_assets/mutations.rs"]
pub(super) mod mutations;
#[path = "research_assets/publication_content.rs"]
pub(super) mod publication_content;
#[path = "research_assets/reads.rs"]
pub(super) mod reads;
#[path = "research_assets/withdraw.rs"]
pub(super) mod withdraw;
use crate::{community::ReadError, record_file::read_record};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};
use theoremos_lean::{configuration::canonical_json, declarations::whitespace, image::hash};
use theoremos_library::{
    author::{LibraryPack, validate_pack},
    auto::build::PACK_SCHEMA,
    lean_task::environment_digest,
    module_plan::valid_plan,
};

type Result<T> = std::result::Result<T, ReadError>;
const INVALID: ReadError = ReadError::Http(400, "研究资产内容无效。");
const MISSING: ReadError = ReadError::Http(404, "发布版本不存在或不可访问。");
const DIGEST: ReadError = ReadError::Http(409, "资产版本摘要不匹配。");
const LIBRARY_INVALID: ReadError = ReadError::Http(409, "数学库的固定源码包无效。");
const PREFERENCES: &[&str] = &["providerId", "model", "effort", "workers", "coordination"];
const SKILL_FIELDS: &[&str] = &[
    "instructions",
    "steps",
    "inputs",
    "outputs",
    "slots",
    "roles",
    "mode",
    "dependencies",
    "examples",
];

fn text(value: &Value) -> Result<&str> {
    value.as_str().ok_or(INVALID)
}

fn trim(text: &str) -> &str {
    text.trim_matches(whitespace)
}

fn digest(value: &Value) -> String {
    hash(canonical_json(value))
}

fn is_digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
}

pub(crate) fn segment(value: &str, version: bool) -> bool {
    let limit = if version { 64 } else { 128 };
    value.len() <= limit
        && value
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
        && value.bytes().all(|c| {
            c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_') || (version && c == b'.')
        })
}

fn object(value: &Value, allowed: &[&str]) -> Result<()> {
    if value
        .as_object()
        .is_some_and(|fields| fields.keys().all(|key| allowed.contains(&key.as_str())))
    {
        Ok(())
    } else {
        Err(INVALID)
    }
}

#[derive(Clone, Copy)]
struct Reference<'a> {
    id: &'a str,
    version: &'a str,
    digest: Option<&'a str>,
}

impl<'a> Reference<'a> {
    fn parse(value: &'a Value) -> Result<Self> {
        object(value, &["assetId", "version", "digest"])?;
        let id = text(&value["assetId"])?;
        let version = text(&value["version"])?;
        let digest = value.get("digest").map(text).transpose()?;
        if !segment(id, false) || !segment(version, true) || digest.is_some_and(|v| !is_digest(v)) {
            return Err(INVALID);
        }
        Ok(Self {
            id,
            version,
            digest,
        })
    }
}

struct Selection<'a> {
    agent: Option<Reference<'a>>,
    skills: Vec<Reference<'a>>,
    libraries: Vec<Reference<'a>>,
}

impl<'a> Selection<'a> {
    fn parse(value: &'a Value) -> Result<Self> {
        object(value, &["agent", "skills", "libraries"])?;
        Ok(Self {
            agent: value.get("agent").map(Reference::parse).transpose()?,
            skills: references(value, "skills")?,
            libraries: references(value, "libraries")?,
        })
    }
}

fn references<'a>(body: &'a Value, key: &str) -> Result<Vec<Reference<'a>>> {
    match body.get(key) {
        Some(refs) => refs
            .as_array()
            .filter(|items| items.len() <= 32)
            .ok_or(INVALID)?
            .iter()
            .map(Reference::parse)
            .collect(),
        None => Ok(vec![]),
    }
}

struct Releases<'a> {
    root: &'a Path,
    owner: &'a str,
}

impl Releases<'_> {
    fn read(&self, reference: Reference, kind: &str) -> Result<(Value, Value)> {
        let path = self.root.join("research/assets").join(reference.id);
        let asset = read_record(&path.join("asset.json"))?
            .filter(|asset| asset["id"] == reference.id)
            .ok_or(ReadError::Http(404, "研究资产不存在或不可访问。"))?;
        let release = read_record(
            &path
                .join("releases")
                .join(format!("{}.json", reference.version)),
        )?
        .filter(|release| asset["owner"] == self.owner || release["visibility"] == "public")
        .ok_or(MISSING)?;
        if asset["withdrawn"]
            .as_array()
            .is_some_and(|versions| versions.iter().any(|v| v == reference.version))
        {
            return Err(ReadError::Http(409, "所选版本已经撤回，请选择其他版本。"));
        }
        // Publishing writes immutable bytes before registering the version on its asset.
        if !asset["versions"]
            .as_array()
            .is_some_and(|versions| versions.iter().any(|v| v == reference.version))
        {
            return Err(MISSING);
        }
        if asset["type"] != release["type"]
            || release["schema"] != "theorem-os.research-asset-release.v1"
            || release["assetId"] != reference.id
            || release["version"] != reference.version
        {
            return Err(DIGEST);
        }
        let mut release = release;
        let recorded_digest = release
            .as_object_mut()
            .ok_or(DIGEST)?
            .shift_remove("digest");
        let actual_digest = digest(&release);
        if recorded_digest.as_ref().and_then(Value::as_str) != Some(&actual_digest)
            || reference
                .digest
                .is_some_and(|expected| expected != actual_digest)
        {
            return Err(DIGEST);
        }
        if release["type"] != kind {
            let message = match kind {
                "agent" => "此位置需要 agent 类型的资产。",
                "skill" => "此位置需要 skill 类型的资产。",
                _ => "此位置需要 mathematics 类型的资产。",
            };
            return Err(ReadError::Http(400, message));
        }
        let content = &release["content"];
        if kind == "skill" {
            object(content, SKILL_FIELDS)?;
        } else if kind == "agent"
            && !content.as_object().is_some_and(|fields| {
                fields.keys().all(|key| {
                    PREFERENCES.contains(&key.as_str())
                        || matches!(
                            key.as_str(),
                            "environment" | "modulePlan" | "skills" | "libraries"
                        )
                })
            })
        {
            return Err(INVALID);
        }
        let pinned =
            json!({"assetId":reference.id,"version":reference.version,"digest":actual_digest});
        release["digest"] = actual_digest.into();
        Ok((pinned, release))
    }
}

fn pack(value: &Value) -> Result<LibraryPack> {
    let pack: LibraryPack = serde_json::from_value(value.clone()).map_err(|_| LIBRARY_INVALID)?;
    validate_pack(&pack).map_err(|_| LIBRARY_INVALID)?;
    if pack
        .requires
        .as_ref()
        .is_some_and(|requirements| !requirements.is_empty())
    {
        return Err(LIBRARY_INVALID);
    }
    Ok(pack)
}

fn libraries<'a>(
    store: &Releases,
    selected: impl IntoIterator<Item = Reference<'a>>,
    environment: &str,
    dependency_digest: &str,
) -> Result<(Vec<Value>, Option<LibraryPack>)> {
    let mut libraries = vec![];
    let mut releases = HashSet::new();
    let mut declarations = HashMap::new();
    let mut module_index: HashMap<String, usize> = HashMap::new();
    let mut merged = LibraryPack {
        schema: PACK_SCHEMA.into(),
        modules: vec![],
        requires: None,
    };
    for reference in selected {
        let (pinned, mut release) = store.read(reference, "mathematics")?;
        if !releases.insert((reference.id.to_owned(), reference.version.to_owned())) {
            continue;
        }
        let mathematics = release["mathematics"].take();
        if mathematics["environment"] != environment
            || mathematics["environmentDigest"] != dependency_digest
        {
            return Err(ReadError::Http(409, "数学库环境与当前运行不匹配。"));
        }
        if mathematics["packDigest"] != digest(&mathematics["pack"]) {
            return Err(ReadError::Http(409, "数学库的固定源码摘要不匹配。"));
        }
        let selected_pack = pack(&mathematics["pack"])?;
        let exported = mathematics["declarations"]
            .as_array()
            .filter(|items| !items.is_empty())
            .ok_or(LIBRARY_INVALID)?;
        if !mathematics["receiptRefs"].as_array().is_some_and(|items| {
            !items.is_empty()
                && items
                    .iter()
                    .all(|item| item.as_str().is_some_and(|value| !trim(value).is_empty()))
        }) {
            return Err(LIBRARY_INVALID);
        }
        for declaration in exported {
            let name = declaration["name"]
                .as_str()
                .filter(|name| !name.is_empty())
                .ok_or(LIBRARY_INVALID)?;
            let file = declaration["file"].as_str().ok_or(LIBRARY_INVALID)?;
            if !selected_pack
                .modules
                .iter()
                .any(|module| module.file == file)
            {
                return Err(LIBRARY_INVALID);
            }
            if let Some(previous) = declarations.insert(name.to_owned(), file.to_owned())
                && previous != file
            {
                return Err(ReadError::Http(409, "数学库公开声明冲突。"));
            }
        }
        for module in selected_pack.modules {
            if let Some(&index) = module_index.get(&module.file) {
                if merged.modules[index].source != module.source {
                    return Err(ReadError::Http(409, "数学库模块内容冲突。"));
                }
            } else {
                module_index.insert(module.file.clone(), merged.modules.len());
                merged.modules.push(module);
            }
        }
        libraries.push(json!({"ref":pinned,"mathematics":mathematics}));
    }
    if merged.modules.is_empty() {
        Ok((libraries, None))
    } else {
        validate_pack(&merged).map_err(|_| LIBRARY_INVALID)?;
        Ok((libraries, Some(merged)))
    }
}

fn text_list(body: &Value, key: &str) -> Result<Vec<String>> {
    match body.get(key) {
        Some(values) => values
            .as_array()
            .filter(|values| values.len() <= 32)
            .ok_or(INVALID)?
            .iter()
            .map(|value| {
                text(value)
                    .ok()
                    .filter(|text| text.encode_utf16().count() <= 4000 && !text.contains('\0'))
                    .map(str::to_owned)
                    .ok_or(INVALID)
            })
            .collect(),
        None => Ok(vec![]),
    }
}

fn default_plan() -> Value {
    json!({"scheduler":"plan","context":"full","custom":[]})
}

struct LegacySkills<'a> {
    store: &'a Releases<'a>,
    plan: Value,
    skills: Vec<Value>,
    visiting: HashSet<(String, String)>,
    seen: HashSet<(String, String)>,
}

impl LegacySkills<'_> {
    fn load(&mut self, reference: Reference) -> Result<()> {
        let (pinned, mut release) = self.store.read(reference, "skill")?;
        let identity = (reference.id.to_owned(), reference.version.to_owned());
        if self.visiting.contains(&identity) {
            return Err(ReadError::Http(409, "Skill 依赖形成循环。"));
        }
        if self.seen.contains(&identity) {
            return Ok(());
        }
        if self.visiting.len() + self.seen.len() >= 32 {
            return Err(ReadError::Http(400, "Skill 依赖超过 32 项限制。"));
        }
        self.visiting.insert(identity.clone());
        let body = release["content"].take();
        for required in references(&body, "dependencies")? {
            self.load(required)?;
        }
        self.visiting.remove(&identity);
        self.seen.insert(identity);
        append_rules(&mut self.plan, reference, &body)?;
        self.skills.push(json!({"ref":pinned,"content":body}));
        Ok(())
    }
}

fn append_rules(plan: &mut Value, reference: Reference, skill: &Value) -> Result<()> {
    let mut passages = vec![];
    let roles = text_list(skill, "roles")?;
    if !roles.is_empty() {
        passages.push(format!("Applicable research roles: {}.", roles.join(", ")));
    }
    passages.push(
        skill
            .get("instructions")
            .map(text)
            .transpose()?
            .unwrap_or("")
            .to_owned(),
    );
    passages.extend(
        text_list(skill, "steps")?
            .into_iter()
            .enumerate()
            .map(|(i, step)| format!("{}. {step}", i + 1)),
    );
    for (key, header) in [
        ("inputs", "Required inputs"),
        ("outputs", "Expected outputs"),
    ] {
        let lines = text_list(skill, key)?;
        if !lines.is_empty() {
            passages.push(format!("{header}:\n{}", lines.join("\n")));
        }
    }
    let instructions = passages
        .into_iter()
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n");
    let slots = if skill.get("slots").is_some() {
        text_list(skill, "slots")?
    } else {
        vec!["M1".into()]
    };
    let mode = skill.get("mode").map(text).transpose()?.unwrap_or("append");
    let custom = plan["custom"].as_array_mut().ok_or(INVALID)?;
    let mut unique = HashSet::new();
    let tail = &reference.id[reference.id.len().saturating_sub(12)..];
    for slot in slots.iter().filter(|slot| unique.insert(slot.as_str())) {
        let id = hash(format!("{}\0{}\0{slot}", reference.id, reference.version));
        custom.push(json!({
            "id":format!("skill_{}", &id[..24]),
            "name":format!("Skill {tail} {slot}"),
            "slot":slot,
            "mode":mode,
            "enabled":true,
            "instructions":instructions
        }));
    }
    Ok(())
}

struct NativeExperts<'a> {
    store: &'a Releases<'a>,
    versions: HashMap<String, String>,
    cards: Vec<Value>,
}

impl NativeExperts<'_> {
    fn resolve(&mut self, reference: Reference, kind: &str) -> Result<(Value, Value)> {
        let (pinned, release) = self.store.read(reference, kind)?;
        if let Some(existing) = self.versions.get(reference.id)
            && existing != reference.version
        {
            return Err(ReadError::Http(
                409,
                "每个个人专家在一次运行中只能选择一个发布版本。",
            ));
        }
        self.versions
            .insert(reference.id.to_owned(), reference.version.to_owned());
        Ok((pinned, release))
    }

    fn collect(
        &mut self,
        release: &Value,
        limit: usize,
        seen: &mut HashSet<String>,
        passages: &mut Vec<String>,
    ) -> Result<()> {
        let asset = text(&release["assetId"])?;
        if !seen.insert(asset.to_owned()) {
            return Ok(());
        }
        if seen.len() > limit {
            return Err(ReadError::Http(400, "Skill 依赖超过 32 项限制。"));
        }
        let skill = release["type"] == "skill";
        let description = trim(text(&release["description"])?);
        let area = trim(text(&release["area"])?);
        let body = &release["content"];
        let mut details = vec![];
        if !description.is_empty() {
            details.push(description.to_owned());
        }
        if !area.is_empty() {
            details.push(format!("Area: {area}"));
        }
        if skill {
            for (key, label) in [
                ("inputs", "Inputs"),
                ("outputs", "Outputs"),
                ("examples", "Examples"),
            ] {
                let lines = text_list(body, key)?;
                let lines = lines
                    .iter()
                    .map(|line| trim(line))
                    .filter(|line| !line.is_empty())
                    .collect::<Vec<_>>();
                if !lines.is_empty() {
                    details.push(format!("{label}:\n{}", lines.join("\n")));
                }
            }
        }
        if !details.is_empty() {
            passages.push(format!(
                "{} [{asset}@{}; sha256:{}]\n{}",
                text(&release["name"])?,
                text(&release["version"])?,
                text(&release["digest"])?,
                details.join("\n"),
            ));
        }
        let dependencies = references(body, if skill { "dependencies" } else { "skills" })?;
        for dependency in dependencies {
            let (_, release) = self.resolve(dependency, "skill")?;
            self.collect(&release, limit, seen, passages)?;
        }
        Ok(())
    }

    fn add(&mut self, reference: Reference, kind: &str) -> Result<Value> {
        let (pinned, release) = self.resolve(reference, kind)?;
        if self
            .cards
            .iter()
            .any(|card| card["assetId"] == reference.id)
        {
            return Ok(pinned);
        }
        if self.cards.len() >= 32 {
            return Err(ReadError::Http(400, "每次运行最多选择 32 个个人专家。"));
        }
        let mut passages = vec![];
        self.collect(
            &release,
            32 + usize::from(kind == "agent"),
            &mut HashSet::new(),
            &mut passages,
        )?;
        if passages.is_empty() {
            return Err(ReadError::Http(
                400,
                "所选专家没有可导入的知识。请补充描述、领域、输入输出或示例并发布新版本。",
            ));
        }
        let name = trim(text(&release["name"])?);
        let summary = text(&release["description"])?;
        let knowledge = passages.join("\n\n");
        if name.is_empty()
            || name.encode_utf16().count() > 120
            || summary.encode_utf16().count() > 4000
            || knowledge.contains('\0')
        {
            return Err(INVALID);
        }
        let mut card = pinned.clone();
        card["name"] = name.into();
        card["summary"] = summary.into();
        card["knowledge"] = knowledge.into();
        self.cards.push(card);
        Ok(pinned)
    }
}

/// Freeze the releases and library modules selected by an authenticated workbench owner.
pub fn freeze(
    root: &Path,
    owner: &str,
    selection: &Value,
    environment: &str,
    native_team: bool,
) -> Result<Value> {
    freeze_with_plan(root, owner, selection, environment, native_team, None)
}

pub(super) fn freeze_with_plan(
    root: &Path,
    owner: &str,
    selection: &Value,
    environment: &str,
    native_team: bool,
    base_plan: Option<&Value>,
) -> Result<Value> {
    if owner.is_empty() || owner == "public" {
        return Err(ReadError::Http(401, "请先登录后管理研究资产。"));
    }
    if !matches!(environment, "standard" | "mathlib") {
        return Err(INVALID);
    }
    let dependency_digest = environment_digest(environment).ok_or(INVALID)?;
    let selected = Selection::parse(selection)?;
    let store = Releases { root, owner };
    let mut configuration = json!({
        "schema":"theorem-os.research-configuration.v1",
        "environment":environment,
        "modulePlan":default_plan(),
        "preferences":{},
        "skills":[],
        "libraries":[]
    });
    let agent = if native_team {
        None
    } else {
        selected
            .agent
            .map(|reference| store.read(reference, "agent"))
            .transpose()?
    };
    let mut agent_libraries = vec![];
    if !native_team {
        let agent_body = agent.as_ref().map(|(_, release)| &release["content"]);
        let mut legacy = LegacySkills {
            store: &store,
            plan: base_plan.cloned().unwrap_or_else(default_plan),
            skills: vec![],
            visiting: HashSet::new(),
            seen: HashSet::new(),
        };
        if let Some(body) = agent_body {
            if let Some(env) = body.get("environment")
                && env != environment
            {
                return Err(ReadError::Http(409, "Agent 的固定环境与本次运行不一致。"));
            }
            if let Some(plan) = body.get("modulePlan").filter(|_| base_plan.is_none()) {
                legacy.plan = plan.clone();
            }
            for &key in PREFERENCES {
                if let Some(preference) = body.get(key) {
                    configuration["preferences"][key] = preference.clone();
                }
            }
            for reference in references(body, "skills")? {
                legacy.load(reference)?;
            }
            agent_libraries = references(body, "libraries")?;
        }
        for reference in selected.skills.iter().copied() {
            legacy.load(reference)?;
        }
        if !valid_plan(&legacy.plan) {
            return Err(ReadError::Http(
                400,
                "Agent 与 Skill 组合超出研究配置限制。",
            ));
        }
        configuration["modulePlan"] = legacy.plan;
        configuration["skills"] = json!(legacy.skills);
        if let Some((pinned, release)) = &agent {
            configuration["agent"] = json!({"ref":pinned,"content":release["content"]});
        }
    }
    let (libraries, library_pack) = libraries(
        &store,
        agent_libraries.into_iter().chain(selected.libraries),
        environment,
        dependency_digest,
    )?;
    if let Some(pack) = library_pack {
        configuration["libraryPack"] = json!(pack);
    }
    if native_team && (selected.agent.is_some() || !selected.skills.is_empty()) {
        let mut experts = NativeExperts {
            store: &store,
            versions: HashMap::new(),
            cards: vec![],
        };
        let mut choices = json!({});
        if let Some(reference) = selected.agent {
            choices["agent"] = experts.add(reference, "agent")?;
        }
        let skills = selected
            .skills
            .into_iter()
            .map(|reference| experts.add(reference, "skill"))
            .collect::<Result<Vec<_>>>()?;
        if !skills.is_empty() {
            choices["skills"] = json!(skills);
        }
        if !libraries.is_empty() {
            choices["libraries"] = json!(
                libraries
                    .iter()
                    .map(|library| &library["ref"])
                    .collect::<Vec<_>>()
            );
        }
        configuration["personalExperts"] = json!(experts.cards);
        configuration["personalExpertSelection"] = choices;
    }
    configuration["libraries"] = json!(libraries);
    configuration["digest"] = digest(&configuration).into();
    Ok(configuration)
}
