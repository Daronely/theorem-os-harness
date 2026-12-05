//! Construct the preview and frozen release from a saved publication snapshot.
use super::{
    INVALID, LegacySkills, ReadError, Reference, Releases, Result, Value, append_rules,
    default_plan, digest, environment_digest, is_digest, json, libraries,
    mutations::{content, expected_revision, normalize_text, request_id},
    object, references, segment, text, text_list, trim, valid_plan,
};
use std::path::Path;

const MATH_UNAVAILABLE: ReadError = ReadError::Http(503, "数学成果验证能力不可用。");
const LIMIT: ReadError = ReadError::Http(400, "Agent 与 Skill 组合超出研究配置限制。");

pub(crate) fn parse_request(mut input: Value) -> Result<Value> {
    object(
        &input,
        &[
            "requestId",
            "expectedRevision",
            "version",
            "license",
            "visibility",
            "previewDigest",
            "releaseNotes",
        ],
    )?;
    request_id(&input["requestId"])?;
    let revision = expected_revision(&input["expectedRevision"])?;
    input["expectedRevision"] = revision.into();
    normalize_text(&mut input, "license", 1, 120, true)?;
    if !matches!(text(&input["visibility"])?, "public" | "private") {
        return Err(INVALID);
    }
    if let Some(version) = input.get("version")
        && !segment(text(version)?, true)
    {
        return Err(INVALID);
    }
    if let Some(digest) = input.get("previewDigest")
        && !is_digest(text(digest)?)
    {
        return Err(INVALID);
    }
    if input.get("releaseNotes").is_some() {
        normalize_text(&mut input, "releaseNotes", 0, 4000, true)?;
    }
    Ok(input)
}

pub(crate) fn preview(snapshot: &Value, mathematics: Option<Value>) -> Result<Value> {
    let draft = &snapshot["draft"];
    let mut preview = json!({
        "type":snapshot["type"],
        "name":snapshot["name"],
        "description":snapshot["description"],
        "revision":snapshot["revision"],
        "validation":"not-run",
    });
    if snapshot["type"] == "mathematics" {
        content("mathematics", draft)?;
        let math = mathematics.ok_or(MATH_UNAVAILABLE)?;
        let mut published = json!({
            "pack":math["pack"],
            "environment":math["environment"],
            "environmentDigest":math["environmentDigest"],
            "declarations":math["declarations"],
        });
        if let Some(receipts) = math["sourceReceiptRefs"]
            .as_array()
            .filter(|rows| !rows.is_empty())
        {
            published["sourceReceiptRefs"] = json!(receipts);
        }
        preview["mathematics"] = published;
        if let Some(usage) = draft.get("usage") {
            preview["mathematicsUsage"] = usage.clone();
        }
    } else {
        preview["content"] = draft.clone();
    }
    let mut reviewed = preview.clone();
    reviewed["assetId"] = snapshot["id"].clone();
    reviewed["area"] = snapshot["area"].clone();
    reviewed["draft"] = draft.clone();
    preview["previewDigest"] = digest(&reviewed).into();
    Ok(preview)
}

fn composed_plan<'a>(
    store: &Releases,
    skills: impl IntoIterator<Item = Reference<'a>>,
    base: Value,
) -> Result<Value> {
    let mut plan = LegacySkills {
        store,
        plan: base,
        skills: vec![],
        visiting: Default::default(),
        seen: Default::default(),
    };
    for reference in skills {
        plan.load(reference)?;
    }
    if !valid_plan(&plan.plan) {
        return Err(LIMIT);
    }
    Ok(plan.plan)
}

fn enforce_public(
    store: &Releases,
    references: &[Value],
    kind: &str,
    visibility: &Value,
) -> Result<()> {
    if visibility == "public" {
        let public = Releases {
            root: store.root,
            owner: "public",
        };
        for reference in references {
            public.read(Reference::parse(reference)?, kind)?;
        }
    }
    Ok(())
}

fn skill_release(
    store: &Releases,
    record: &Value,
    mut draft: Value,
) -> Result<(Value, Vec<Value>)> {
    if trim(text(&draft["instructions"])?).is_empty()
        && !text_list(&draft, "steps")?
            .iter()
            .any(|step| !trim(step).is_empty())
    {
        return Err(ReadError::Http(400, "Skill 至少需要一项研究步骤或指令。"));
    }
    let required = references(&draft, "dependencies")?;
    let dependencies = required
        .iter()
        .map(|reference| store.read(*reference, "skill").map(|(pinned, _)| pinned))
        .collect::<Result<Vec<_>>>()?;
    let mut plan = composed_plan(store, required, default_plan())?;
    let own = json!({"assetId":record["snapshot"]["id"], "version":record["view"]["version"]});
    append_rules(&mut plan, Reference::parse(&own)?, &draft)?;
    if !valid_plan(&plan) {
        return Err(LIMIT);
    }
    enforce_public(store, &dependencies, "skill", &record["visibility"])?;
    draft["dependencies"] = json!(dependencies);
    Ok((draft, dependencies))
}

fn agent_release(
    store: &Releases,
    record: &Value,
    mut draft: Value,
) -> Result<(Value, Vec<Value>)> {
    let skill_refs = references(&draft, "skills")?;
    let library_refs = references(&draft, "libraries")?;
    let selected_skills = skill_refs
        .iter()
        .map(|reference| store.read(*reference, "skill").map(|(pinned, _)| pinned))
        .collect::<Result<Vec<_>>>()?;
    let mut selected_libraries = Vec::with_capacity(library_refs.len());
    let mut first_library_env = None;
    for reference in &library_refs {
        let (pinned, release) = store.read(*reference, "mathematics")?;
        if selected_libraries.is_empty() {
            first_library_env = release["mathematics"]["environment"]
                .as_str()
                .map(str::to_owned);
        }
        selected_libraries.push(pinned);
    }
    let environment = draft["environment"]
        .as_str()
        .or(first_library_env.as_deref())
        .unwrap_or("standard");
    composed_plan(store, skill_refs, draft["modulePlan"].clone())?;
    libraries(
        store,
        library_refs,
        environment,
        environment_digest(environment).ok_or(INVALID)?,
    )?;
    enforce_public(store, &selected_skills, "skill", &record["visibility"])?;
    enforce_public(
        store,
        &selected_libraries,
        "mathematics",
        &record["visibility"],
    )?;
    draft["skills"] = json!(selected_skills);
    draft["libraries"] = json!(selected_libraries);
    Ok((
        draft,
        selected_skills
            .into_iter()
            .chain(selected_libraries)
            .collect(),
    ))
}

pub(crate) fn release(data: &Path, record: &Value, mathematics: Option<Value>) -> Result<Value> {
    let snapshot = &record["snapshot"];
    let store = Releases {
        root: data,
        owner: text(&record["owner"])?,
    };
    let kind = text(&snapshot["type"])?;
    let draft = content(kind, &snapshot["draft"])?;
    let (content, dependencies) = match kind {
        "skill" => skill_release(&store, record, draft)?,
        "agent" => agent_release(&store, record, draft)?,
        "mathematics" => (snapshot["draft"].clone(), vec![]),
        _ => return Err(INVALID),
    };
    let mut release = json!({
        "schema":"theorem-os.research-asset-release.v1",
        "assetId":snapshot["id"],
        "type":kind,
        "authorId":snapshot["authorId"],
        "version":record["view"]["version"],
        "name":snapshot["name"],
        "description":snapshot["description"],
        "area":snapshot["area"],
        "license":record["license"],
        "visibility":record["visibility"],
        "content":content,
        "dependencies":dependencies,
        "createdAt":record["view"]["createdAt"],
    });
    if kind == "mathematics" {
        release["mathematics"] = mathematics.ok_or(MATH_UNAVAILABLE)?;
    }
    if let Some(notes) = record["releaseNotes"]
        .as_str()
        .filter(|notes| !notes.is_empty())
    {
        release["releaseNotes"] = notes.into();
    }
    if let Some(origin) = snapshot.get("derivedFrom") {
        release["derivedFrom"] = origin.clone();
    }
    release["digest"] = digest(&release).into();
    Ok(release)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::record_file::write_record;

    #[test]
    fn agent_release_pins_dependencies_and_matches_legacy_digest() {
        // The fixture values and release digests come from WebResearchAssets with a fixed clock.
        let temp = tempfile::tempdir().unwrap();
        let skill_id = "asset_f8a7e9bab141500343570e6da3474e06";
        let agent_id = "asset_18754b17ac121e65ce57a1aeeae5a593";
        let owner = "fixture-owner";
        let author = "researcher-example";
        let publication = |asset: Value| {
            json!({"owner":owner,"snapshot":asset,"visibility":"private","license":"MIT",
                "view":{"version":"v1","createdAt":"2026-12-05T12:30:00.000Z"}})
        };
        let skill = publication(json!({
            "id":skill_id,"type":"skill","authorId":author,"name":"解析工具",
            "description":"","area":"Lean","draft":{"instructions":"Check the hypothesis."},
        }));
        let skill_release = release(temp.path(), &skill, None).unwrap();
        let pinned = json!({
            "assetId":skill_id,"version":"v1",
            "digest":"3d248cb480cd9a4a8b7d154b33946962185aa15a4cef6124f6b9c575b0b6cb32"
        });
        assert_eq!(skill_release["digest"], pinned["digest"]);
        let skill_dir = temp.path().join("research/assets").join(skill_id);
        write_record(
            &skill_dir.join("asset.json"),
            &json!({"id":skill_id,"type":"skill","owner":owner,"versions":["v1"],"withdrawn":[]}),
        )
        .unwrap();
        write_record(&skill_dir.join("releases/v1.json"), &skill_release).unwrap();

        let mut agent = publication(json!({
            "id":agent_id,"type":"agent","authorId":author,"name":"Composed Agent",
            "description":"","area":"","draft":{"skills":[{"assetId":skill_id,"version":"v1"}]}
        }));
        let private = release(temp.path(), &agent, None).unwrap();
        assert_eq!(private["dependencies"], json!([pinned]));
        assert_eq!(private["content"]["skills"], private["dependencies"]);
        assert_eq!(
            private["digest"],
            "cde1f8caedf6be124f993cf472e6df4fe6a56da908a986625a2da04078a2907d",
        );
        agent["visibility"] = "public".into();
        assert!(matches!(
            release(temp.path(), &agent, None),
            Err(ReadError::Http(404, _))
        ));
    }
}
