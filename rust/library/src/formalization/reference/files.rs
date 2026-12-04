//! Recreate the exact, ordered source tree given to Lean by each archived correspondence method.
use super::{INVALID, Result, array, text};
use crate::{author::pack, terms::re};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    sync::LazyLock,
};
use theoremos_lean::{
    declarations::{Mode, masked, scan, whitespace},
    formalization_source::{erase, targets},
};

pub(super) const QUERY: &str = "ReferenceComparison.lean";
const MAPPING: &str = "reference_target_mapping_incomplete";
static PROGRAMS: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(include_str!("programs.json")).unwrap());

fn carrier(raw: &str, namespace: &str) -> Result<String> {
    let source = erase(raw)?;
    let clean = masked(&source);
    let regions = scan(&source, Mode::Named);
    let exterior = |index| !regions.iter().any(|r| r.start <= index && index < r.end);
    if re!(r"(?-u:\b)(?:TheoremOSCandidate|TheoremOSReference|ReferenceCandidate|ReferenceGold|ReferenceComparison)(?-u:\b)").is_match(&clean)
        || regions.iter().any(|r| r.name.starts_with("_root_."))
    {
        return Err("reference_source_namespace_unsupported".into());
    }
    if re!(r"(?m)^[ \t]*(?:variables?|include|omit)(?-u:\b)")
        .find_iter(&clean)
        .any(|m| exterior(m.start()))
    {
        return Err("reference_source_section_variables_unsupported".into());
    }
    let mut frames = Vec::new();
    for scope in re!(r"(?m)^[ \t]*(?:(?:noncomputable|public|private|meta)[ \t]+)*(namespace|section|end)(?:[ \t]+([^\n]*))?[ \t]*\r?$").captures_iter(&clean) {
        if !exterior(scope.get(0).unwrap().start()) { continue; }
        let name = scope.get(2).map_or("", |m| m.as_str().trim_matches(whitespace));
        if &scope[1] == "end" {
            if frames.pop().is_none_or(|old| !name.is_empty() && name != old) {
                return Err("reference_source_scope_unsupported".into());
            }
        } else {
            if name.split('.').any(|s| s == "_root_") { return Err("reference_source_namespace_unsupported".into()); }
            frames.push(name);
        }
    }
    if !frames.is_empty() {
        return Err("reference_source_scope_unsupported".into());
    }
    let mut out = source.clone();
    for region in regions.iter().rev().filter(|r| r.kind == "theorem") {
        let header_error = "reference_source_header_unsupported";
        let rest = region
            .declaration_type
            .strip_prefix(region.name)
            .ok_or(header_error)?;
        let mut scanned = masked(rest).into_bytes();
        for m in re!(r"'(?:\\.|[^'\\\r\n])'")
            .find_iter(std::str::from_utf8(&scanned).unwrap())
            .map(|m| m.range())
            .collect::<Vec<_>>()
        {
            scanned[m].fill(b' ');
        }
        let mut stack = Vec::new();
        let mut colon = None;
        for (i, c) in std::str::from_utf8(&scanned).unwrap().char_indices() {
            match c {
                '(' => stack.push(')'),
                '[' => stack.push(']'),
                '{' => stack.push('}'),
                '⦃' => stack.push('⦄'),
                ')' | ']' | '}' | '⦄' if stack.pop() != Some(c) => {
                    return Err(header_error.into());
                }
                ':' if stack.is_empty() => {
                    colon = Some(i);
                    break;
                }
                _ => (),
            }
        }
        let colon = colon.ok_or(header_error)?;
        let body = rest[colon + 1..].trim_matches(whitespace);
        if body.is_empty() {
            return Err(header_error.into());
        }
        let hole = re!(r"^[\p{Zs}\t\n\x0b\x0c\r\x{2028}\x{2029}\x{feff}]*by sorry[\p{Zs}\t\n\x0b\x0c\r\x{2028}\x{2029}\x{feff}]*\n").find(&out[region.body..]).ok_or(header_error)?;
        out.replace_range(
            region.start..region.body + hole.end(),
            &format!("def {}{}: Prop := {body}\n", region.name, &rest[..colon]),
        );
    }
    let mut imports = Vec::new();
    let remaining =
        re!(r"(?m)^[ \t]*import[ \t]+[^\n]+\r?$").replace_all(&out, |m: &regex::Captures<'_>| {
            imports.push(m[0].trim_matches(whitespace).to_owned());
            ""
        });
    if re!(r"(?-u:\b)(?:sorry|sorryAx|admit|axiom|constant)(?-u:\b)").is_match(&masked(&remaining))
    {
        return Err("reference_source_admission_unsupported".into());
    }
    imports.extend([
        format!("namespace {namespace}"),
        remaining.into_owned(),
        format!("end {namespace}"),
        String::new(),
    ]);
    Ok(imports.join("\n"))
}

fn query(input: &Value, version: u8) -> Result<String> {
    let key = format!(
        "{version}/{}/{}",
        text(&input["environment"]),
        input["purpose"].as_str().unwrap_or("direct")
    );
    let parts = PROGRAMS["programs"][key].as_array().ok_or(INVALID)?;
    let lines = |part: usize| {
        array(&parts[part]).unwrap().iter().map(|i| {
            PROGRAMS["texts"][i.as_u64().unwrap() as usize]
                .as_str()
                .unwrap()
        })
    };
    let mut output: Vec<String> = lines(0).map(str::to_owned).collect();
    for (index, pair) in array(&input["pairs"])?.iter().enumerate() {
        for line in lines(1) {
            output.push(
                line.replace("@I@", &index.to_string())
                    .replace("@C@", text(&pair["candidateTarget"]))
                    .replace("@R@", text(&pair["referenceTarget"])),
            );
        }
    }
    output.extend(lines(2).map(str::to_owned));
    Ok(output.join("\n"))
}
// The archived file generator strips Lean quote marks before resolving a module.
// The request's release check instead resolves the quoted name as written.
pub(super) fn imports(source: &str, strip_quotes: bool) -> Result<Vec<String>> {
    pack::imports(source)?
        .into_iter()
        .filter_map(|name| {
            let plain = name.replace(['«', '»'], "");
            plain.starts_with("Submission.Library.").then(|| {
                theoremos_lean::sources::module_file(if strip_quotes { &plain } else { &name })
            })
        })
        .collect()
}
pub(super) fn build(input: &Value, version: u8, digest: &str) -> Result<Vec<(String, String)>> {
    for (source_key, target_key) in [
        ("candidateSource", "candidateTarget"),
        ("referenceSource", "referenceTarget"),
    ] {
        let known = targets(text(&input[source_key]))?;
        let names: HashSet<_> = array(&known)?.iter().map(|i| text(&i["name"])).collect();
        let pairs = array(&input["pairs"])?;
        if pairs.len() != array(&known)?.len()
            || pairs.iter().any(|p| !names.contains(text(&p[target_key])))
        {
            return Err(MAPPING.into());
        }
    }
    let mut files: Vec<_> = array(&PROGRAMS["configs"][digest])?
        .iter()
        .map(|r| (text(&r[0]).to_owned(), text(&r[1]).to_owned()))
        .collect();
    if let Some(pack) = input.get("libraryPack") {
        let modules: HashMap<_, _> = array(&pack["modules"])?
            .iter()
            .map(|m| (text(&m["file"]), text(&m["source"])))
            .collect();
        let mut pending = imports(text(&input["candidateSource"]), true)?;
        pending.extend(imports(text(&input["referenceSource"]), true)?);
        let mut selected = HashSet::new();
        while let Some(file) = pending.pop() {
            if !selected.insert(file.clone()) {
                continue;
            }
            let source = modules
                .get(file.as_str())
                .ok_or_else(|| format!("reference_library_module_missing:{file}"))?;
            pending.extend(imports(source, true)?);
        }
        let mut selected: Vec<_> = selected.into_iter().collect();
        selected.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
        files.extend(selected.into_iter().map(|file| {
            let source = modules[file.as_str()].to_owned();
            (file, source)
        }));
    }
    files.extend([
        (
            "ReferenceCandidate.lean".into(),
            carrier(text(&input["candidateSource"]), "TheoremOSCandidate")?,
        ),
        (
            "ReferenceGold.lean".into(),
            carrier(text(&input["referenceSource"]), "TheoremOSReference")?,
        ),
        (QUERY.into(), query(input, version)?),
    ]);
    Ok(files)
}
