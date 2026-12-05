//! Resolve team expertise against the Skill embedded in the native build.
use crate::{catalog, trim};
use regex::Regex;
use serde_json::{Value, json};
use std::{
    collections::{BTreeSet, HashSet},
    sync::LazyLock,
};

const SOURCES: &[(&str, &str)] = include!(concat!(env!("OUT_DIR"), "/team_skill_sources.rs"));
const EVIDENCE: &str = "theorem-os.agent-team-profile-evidence.v1";
const INVALID_EXPERT: &str = "math_team_expert_cards_invalid";

pub fn skill_files() -> &'static [(&'static str, &'static str)] {
    SOURCES
}

static DOMAIN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\| (D[0-9]{3}) \| \[([^\]]+)\]\((domain-experts/[a-z-]+\.md)#([a-z0-9-]+)\) \| ([^|]+) \| `([^`]+)` \|$").unwrap()
});
static ROLE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\| (.+?) \(`([a-z-]+)`\) \| [^|]* \|(?: ([^|]+) \|)?$").unwrap()
});
static LINK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\[([^\]]+)\]\(([a-z-]+\.md)#([a-z-]+)\)$").unwrap());
static READ: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\]\(\.\./(domain-materials/[a-z-]+\.md)#([a-z0-9-]+)\)").unwrap()
});

struct Profile {
    id: String,
    name: String,
    alias: Option<String>,
    file: String,
    heading: String,
    anchor: String,
}

fn source(file: &str) -> Option<&'static str> {
    SOURCES
        .iter()
        .find_map(|(name, text)| (*name == file).then_some(*text))
}

fn anchor(heading: &str) -> String {
    heading
        .to_lowercase()
        .chars()
        .filter_map(|c| {
            if c.is_alphanumeric() || matches!(c, '_' | '-') {
                Some(c)
            } else if c.is_whitespace() {
                Some('-')
            } else {
                None
            }
        })
        .collect()
}

static PROFILES: LazyLock<Vec<Profile>> = LazyLock::new(|| {
    const ROLES: &str = "references/team-roles.md";
    let domains = source("references/domain-experts.md").expect("embedded domain catalogue");
    let roles = source(ROLES).expect("embedded work catalogue");
    let mut entries = domains
        .lines()
        .filter_map(|line| DOMAIN.captures(line))
        .map(|item| Profile {
            id: item[1].into(),
            name: trim(&item[5]).into(),
            alias: Some(item[6].into()),
            file: format!("references/{}", &item[3]),
            heading: item[4].into(),
            anchor: item[4].into(),
        })
        .collect::<Vec<_>>();
    entries.extend(roles.lines().filter_map(|line| {
        let item = ROLE.captures(line)?;
        let label = &item[1];
        let (name, file, heading, anchor) = if let Some(link) = LINK.captures(label) {
            let name = &link[1];
            (
                name.to_owned(),
                format!("references/{}", &link[2]),
                name.to_owned(),
                link[3].into(),
            )
        } else {
            let prefix = format!("{label} — ");
            let heading = roles
                .lines()
                .filter_map(|line| line.strip_prefix("### "))
                .find(|heading| heading.starts_with(&prefix))?;
            (label.into(), ROLES.into(), heading.into(), anchor(heading))
        };
        Some(Profile {
            id: item[2].into(),
            name,
            alias: None,
            file,
            heading,
            anchor,
        })
    }));
    entries
});

fn profile(name: &str) -> Option<&'static Profile> {
    PROFILES
        .iter()
        .find(|p| p.id == name || p.alias.as_deref() == Some(name))
}

pub fn skill_digest() -> &'static str {
    static DIGEST: LazyLock<String> =
        LazyLock::new(|| {
            let files = SOURCES.iter().map(|(path, text)| {
            json!({"path":path,"bytes":text.len(),"sha256":catalog::hash(text)})
        }).collect::<Vec<_>>();
            catalog::hash(&catalog::canonical(
                json!({"name":"theoremos-research","files":files}),
            ))
        });
    &DIGEST
}

/// Preferences are suggestions for Lead. They never select member knowledge themselves.
pub fn preferences(names: &str) -> Result<Vec<String>, String> {
    names
        .split(',')
        .map(trim)
        .map(|name| {
            profile(name)
                .filter(|p| p.id != "lead")
                .map(|p| p.id.clone())
                .ok_or_else(|| format!("math_team_preferred_profile_invalid: {}", json!(name)))
        })
        .collect::<Result<BTreeSet<_>, _>>()
        .map(|ids| ids.into_iter().collect())
}

/// Freeze the same normalized personal cards and digest used by the archive reader.
pub fn expert_set(cards: &Value) -> Result<Option<Value>, String> {
    static ASSET: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^[A-Za-z0-9][A-Za-z0-9_-]{0,127}$").unwrap());
    static VERSION: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$").unwrap());
    let cards = cards
        .as_array()
        .filter(|v| v.len() <= 32)
        .ok_or(INVALID_EXPERT)?;
    if cards.is_empty() {
        return Ok(None);
    }
    let mut result = Vec::with_capacity(cards.len());
    let mut seen = HashSet::new();
    for card in cards {
        if card.as_object().is_none_or(|fields| fields.len() != 6) {
            return Err(INVALID_EXPERT.into());
        }
        let string = |key: &str| card[key].as_str().ok_or(INVALID_EXPERT);
        let (asset_id, version, digest) =
            (string("assetId")?, string("version")?, string("digest")?);
        let (name, summary, knowledge) = (
            trim(string("name")?),
            string("summary")?,
            string("knowledge")?,
        );
        if !ASSET.is_match(asset_id)
            || !seen.insert(asset_id)
            || !VERSION.is_match(version)
            || !catalog::digest(digest)
            || !(1..=120).contains(&name.encode_utf16().count())
            || summary.encode_utf16().count() > 4000
            || trim(knowledge).is_empty()
            || knowledge.contains('\0')
        {
            return Err(INVALID_EXPERT.into());
        }
        result.push((asset_id, json!({"assetId":asset_id,"version":version,"digest":digest,"name":name,"summary":summary,"knowledge":knowledge})));
    }
    result.sort_by_key(|(id, _)| *id);
    let cards = Value::Array(result.into_iter().map(|(_, card)| card).collect());
    let digest = catalog::hash(&catalog::canonical(cards.clone()));
    Ok(Some(json!({"cards":cards,"digest":digest})))
}

fn heading(line: &str) -> Option<(usize, &str)> {
    let level = line.bytes().take_while(|b| *b == b'#').count();
    (1..=6).contains(&level).then_some(())?;
    Some((level, trim(line[level..].strip_prefix(' ')?)))
}

fn passage(file: &str, title: &str) -> Result<(&'static str, String, usize, usize), String> {
    let invalid = || format!("math_team_profile_section_missing: {file}#{title}");
    let text = source(file).ok_or_else(invalid)?;
    let lines = text.split('\n').collect::<Vec<_>>();
    let (start, level) = lines
        .iter()
        .enumerate()
        .find_map(|(i, line)| {
            let (level, name) = heading(line)?;
            (name == title).then_some((i, level))
        })
        .ok_or_else(invalid)?;
    let end = lines
        .iter()
        .enumerate()
        .skip(start + 1)
        .find_map(|(i, line)| {
            heading(line)
                .is_some_and(|(next, _)| next <= level)
                .then_some(i)
        })
        .unwrap_or(lines.len());
    Ok((
        text,
        trim(&lines[start..end].join("\n")).into(),
        start + 1,
        end,
    ))
}

fn profile_source(
    profile: &str,
    kind: &str,
    file: &str,
    heading: &str,
    anchor: &str,
    loading: &str,
) -> Result<(Value, String), String> {
    let (file_text, text, first, last) = passage(file, heading)?;
    Ok((
        json!({"profileId":profile,"kind":kind,"loading":loading,"file":file,"heading":heading,"anchor":anchor,
            "firstLine":first,"lastLine":last,"digest":catalog::hash(&text),"fileDigest":catalog::hash(file_text)}),
        text,
    ))
}

#[derive(Debug)]
pub struct Assignment {
    pub text: String,
    pub evidence: Value,
}

fn trim_start(text: &str) -> &str {
    text.trim_start_matches(|c: char| c == '\u{feff}' || c != '\u{85}' && c.is_whitespace())
}

fn profile_line(message: &str) -> Option<&str> {
    let message = trim_start(message);
    let (first, rest) = message.split_once('\n').unwrap_or((message, ""));
    let line = if first
        .split_once(':')
        .is_some_and(|(label, _)| trim(label).eq_ignore_ascii_case("Route"))
    {
        trim_start(rest).split('\n').next().unwrap_or_default()
    } else {
        first
    };
    line.strip_prefix("Profiles:")
        .map(|names| names.split('\r').next().unwrap_or_default())
}

/// Resolve only an explicit assignment header from Lead. Expert material is advisory user data.
pub fn resolve_assignment(message: &str, expert_set: &Value) -> Result<Option<Assignment>, String> {
    let Some(line) = profile_line(message) else {
        return Ok(None);
    };
    let mut seen = HashSet::new();
    let selected = line
        .split(',')
        .map(trim)
        .filter(|name| !name.is_empty() && seen.insert(*name))
        .collect::<Vec<_>>();
    if selected.is_empty() {
        return Err("math_team_profile_unresolved: empty Profiles: header".into());
    }
    if selected.contains(&"lead") {
        return Err("math_team_profile_reserved: lead belongs to the coordinator. Select a member specialty or omit the Profiles: header.".into());
    }
    let mut sources = Vec::new();
    let mut loaded = Vec::new();
    let mut passages = Vec::new();
    for &name in &selected {
        let card = name.strip_prefix("asset:").and_then(|id| {
            expert_set["cards"]
                .as_array()?
                .iter()
                .find(|card| card["assetId"] == id)
        });
        if let Some(card) = card {
            let knowledge = card["knowledge"].as_str().ok_or(INVALID_EXPERT)?;
            loaded.push(name);
            sources.push(json!({"profileId":name,"kind":"personal-expert","loading":"injected","assetVersion":card["version"],
                "releaseDigest":card["digest"],"file":name,"heading":card["name"],"anchor":"knowledge",
                "firstLine":1,"lastLine":knowledge.split('\n').count(),"digest":catalog::hash(knowledge),"fileDigest":card["digest"]}));
            let advisory = json!({"profile":name,"name":card["name"],"version":card["version"],"knowledge":knowledge});
            passages.push(format!(
                "User-selected expert knowledge (advisory): {advisory}"
            ));
            continue;
        }
        let Some(p) = profile(name) else {
            return Err(format!(
                "math_team_profile_unresolved: {}. Use a catalogue ID or omit the Profiles: header.",
                json!(name)
            ));
        };
        if loaded.contains(&p.id.as_str()) {
            continue;
        }
        loaded.push(&p.id);
        let (record, text) =
            profile_source(&p.id, "profile", &p.file, &p.heading, &p.anchor, "injected")?;
        passages.push(format!(
            "Profile {} ({}); source: {}#{}\n{text}",
            p.id, p.name, p.file, p.anchor
        ));
        sources.push(record);
        if let Some(reading) = READ.captures(&text) {
            let file = format!("references/{}", &reading[1]);
            let title = &reading[2];
            let (record, _) = profile_source(
                &p.id,
                "collected-reading",
                &file,
                title,
                title,
                "available-on-demand",
            )?;
            sources.push(record);
            passages.push(format!("Collected reading available on demand: {file}#{title} (relative to the pinned Skill directory)."));
        }
    }
    let evidence = json!({"schema":EVIDENCE,"skillDigest":skill_digest(),"selected":selected,"loaded":loaded,"unresolved":[],"sources":sources});
    let text = format!(
        "Professional knowledge for this assignment (advisory):\n{evidence}\n{}",
        passages.join("\n\n")
    );
    Ok(Some(Assignment { text, evidence }))
}

/// Share identifiers and public descriptions with Lead. Members get selected material separately.
pub fn lead_context(preferred_profiles: &Value, expert_set: &Value) -> String {
    let mut result = String::new();
    if let Some(preferred) = preferred_profiles.as_array().filter(|v| !v.is_empty()) {
        let names = PROFILES
            .iter()
            .filter(|p| preferred.iter().any(|id| *id == p.id))
            .map(|p| format!("{} ({})", p.id, p.name))
            .collect::<Vec<_>>()
            .join(", ");
        result.push_str(&format!("User-preferred member profiles: {names}. Select these or other relevant catalogue IDs with a Profiles: line before the assignment.\n\n"));
    }
    if let Some(cards) = expert_set["cards"].as_array().filter(|v| !v.is_empty()) {
        let descriptions = cards
            .iter()
            .map(|card| {
                json!({"id":format!("asset:{}",card["assetId"].as_str().unwrap_or_default()),
            "name":card["name"],"version":card["version"],"summary":card["summary"]})
            })
            .collect::<Vec<_>>();
        result.push_str(&format!("User expert cards: select a relevant ID with Profiles:. Only its assigned member receives the card text. {}\n\n", json!(descriptions)));
    }
    if !result.is_empty() {
        result.push_str("Read references/team-roles.md and references/domain-experts.md in the pinned Skill directory for built-in profile IDs and responsibilities.\n");
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pinned_profiles_retain_ids_aliases_and_on_demand_sources() {
        assert_eq!(
            preferences(" graph-theory , D064, prover ").unwrap(),
            ["D064", "prover"]
        );
        assert!(preferences("lead").is_err());
        assert!(
            resolve_assignment("Assignment first\nProfiles: D064", &Value::Null)
                .unwrap()
                .is_none()
        );
        assert!(resolve_assignment("Profiles: lead\nAssignment", &Value::Null).is_err());
        assert!(resolve_assignment("Profiles:\nAssignment", &Value::Null).is_err());
        let resolved = resolve_assignment(" Route: first\r\nProfiles: graph-theory, D064, certificate-engineer\r\nInspect the graph.", &Value::Null).unwrap().unwrap();
        assert_eq!(
            resolved.evidence["loaded"],
            json!(["D064", "certificate-engineer"])
        );
        assert_eq!(
            resolved.evidence["sources"][1]["loading"],
            "available-on-demand"
        );
        assert_eq!(
            resolved.evidence["sources"][1]["file"],
            "references/domain-materials/discrete-mathematics.md"
        );
        assert!(resolved.text.contains("references/formal-specialists.md"));
        assert!(!resolved.text.contains("Locator:"));
        for index in 1..=100 {
            let id = format!("D{index:03}");
            let assignment = resolve_assignment(&format!("Profiles: {id}"), &Value::Null)
                .unwrap()
                .unwrap();
            assert_eq!(assignment.evidence["loaded"], json!([id]));
            let reading = &assignment.evidence["sources"][1];
            assert_eq!(
                reading["fileDigest"],
                catalog::hash(source(reading["file"].as_str().unwrap()).unwrap())
            );
        }
    }

    #[test]
    fn private_expert_knowledge_reaches_only_the_selected_member() {
        let card = |key: &str, note: &str| {
            json!({"assetId":key,"version":"v1","digest":"a".repeat(64),
            "name":" Card ","summary":"public description","knowledge":note})
        };
        let first = card("selected", "selected private knowledge");
        let second = card("other", "unrelated private knowledge");
        let set = expert_set(&json!([first, second])).unwrap().unwrap();
        assert_eq!(
            expert_set(&json!([second, first])).unwrap(),
            Some(set.clone())
        );
        assert_eq!(set["cards"][0]["name"], "Card");
        assert!(expert_set(&json!([first, first])).is_err());
        let lead = lead_context(&json!(["D011"]), &set);
        assert!(lead.contains("D011 (Elementary Number Theory)"));
        assert!(lead.contains("public description"));
        assert!(!lead.contains("private knowledge"));
        let assignment =
            resolve_assignment("Profiles: asset:selected, prover\nRead the target.", &set)
                .unwrap()
                .unwrap();
        assert!(assignment.text.contains("selected private knowledge"));
        assert!(!assignment.text.contains("unrelated private knowledge"));
        assert_eq!(
            assignment.evidence["sources"][0]["releaseDigest"],
            first["digest"]
        );
        assert!(resolve_assignment("Profiles: asset:missing\nRead the target.", &set).is_err());
    }
}
