//! Generate the Lean program that checks the requested declarations in their original scope.
use super::exports::reference_commands;
use regex::Regex;
use serde_json::{Value, json};
use std::sync::LazyLock;
use theoremos_lean::{
    declaration_type,
    declarations::{self, Mode},
    type_query,
};

const INVALID: &str = "math_lean_declaration_query_invalid";
static SLOT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"__[A-Z]+__").unwrap());
static CANDIDATE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z_][a-zA-Z0-9_'.]*$").unwrap());

/// Replace only placeholders present in the template. A user-supplied string may contain another placeholder.
fn render(template: &str, values: &[(&str, String)]) -> String {
    SLOT.replace_all(
        template.trim_end_matches('\n'),
        |m: &regex::Captures<'_>| {
            values
                .iter()
                .find(|(k, _)| k == &m.get(0).unwrap().as_str())
                .unwrap()
                .1
                .as_str()
        },
    )
    .into_owned()
}
fn expected(source: &str, name: &str, raw: &str) -> Result<Vec<String>, String> {
    let regions = declarations::scan(source, Mode::Named);
    let qualified = declarations::qualified_names(source, &regions);
    let clean = name.strip_prefix("_root_.").unwrap_or(name);
    let index = qualified
        .iter()
        .position(|q| q == clean)
        .or_else(|| {
            (name == clean)
                .then(|| regions.iter().position(|r| r.name == name))
                .flatten()
        })
        .ok_or("Lean type query declaration was not found.")?;
    let parsed = declaration_type::parse(raw, &[name, regions[index].name, &qualified[index]]);
    let (mut before, after) = type_query::context(source, name)?;
    let mut template = include_str!("query/expected.lean.in").to_owned();
    let mut slots = vec![
        ("__TYPE__", parsed["type"].to_string()),
        ("__NAME__", json!(clean).to_string()),
    ];
    if let Some(universes) = parsed.get("universes") {
        slots.push(("__UNIVERSES__",format!("  let info <- Lean.getConstInfo name\n  let levels : List Lean.Name := ({universes} : List String).map String.toName\n  unless levels.length == info.levelParams.length && levels.eraseDups.length == levels.length do\n    throwError \"Helper declaration has different universe parameters\"\n  Lean.Elab.Term.setLevelNames levels")));
        slots.push((
            "__CONST__",
            "  let declaration := Lean.mkConst name (levels.map Lean.Level.param)".into(),
        ));
    } else {
        template = template.replace("__UNIVERSES__\n", "");
        slots.push((
            "__CONST__",
            "  let declaration <- Lean.Meta.mkConstWithFreshMVarLevels name".into(),
        ));
    }
    before.push(render(&template, &slots));
    before.extend(after);
    Ok(before)
}
pub fn program(source: &str, queries: &[Value], options: Option<&Value>) -> Result<String, String> {
    let mut lines = vec![];
    if let Some(opts) = options {
        lines.push("import Lean.Elab.BuiltinCommand\nimport Lean.Elab.SyntheticMVars".into());
        lines.push(
            opts["moduleName"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map_or_else(|| source.into(), |m| format!("import {m}")),
        );
        if opts["forbiddenImportModules"]
            .as_array()
            .is_some_and(|l| !l.is_empty())
        {
            lines.push(format!("run_cmd do\n  let forbidden : List String := {}\n  for moduleName in (<- Lean.getEnv).header.moduleNames do\n    if forbidden.contains moduleName.toString then throwError \"Forbidden helper dependency: {{moduleName}}\"",opts["forbiddenImportModules"]));
        }
        let mut overlong = false;
        for q in queries {
            let name = q["name"].as_str().ok_or(INVALID)?;
            if let Some(raw) = opts["expectedDeclarationTypes"]
                .get(name)
                .and_then(Value::as_str)
                .or_else(|| opts["expectedDeclarationType"].as_str())
            {
                lines.extend(expected(source, name, raw)?);
                overlong |= raw.is_empty() || raw.len() > 24000;
            }
        }
        if let Some(candidates) = opts["dependencyCandidates"].as_array()
            && (queries.len() > 32
                || candidates.len() > 32
                || candidates
                    .iter()
                    .any(|v| v.as_str().is_none_or(|s| !CANDIDATE.is_match(s))))
        {
            return Err(
                "Dependency attribution requires bounded theorem and declaration names.".into(),
            );
        }
        if (opts["expectedDeclarationType"]
            .as_str()
            .is_some_and(|s| !s.is_empty())
            && queries.len() != 1)
            || overlong
        {
            return Err("Helper expected type requires one bounded declaration.".into());
        }
        if let Some(candidates) = opts.get("dependencyCandidates").filter(|v| v.is_array()) {
            for q in queries {
                let name = q["name"].as_str().ok_or(INVALID)?;
                lines.push(render(
                    include_str!("query/dependencies.lean.in"),
                    &[
                        (
                            "__NAME__",
                            json!(name.strip_prefix("_root_.").unwrap_or(name)).to_string(),
                        ),
                        ("__CANDIDATES__", candidates.to_string()),
                        (
                            "__MARKER__",
                            q["dependencyMarker"].as_str().ok_or(INVALID)?.into(),
                        ),
                    ],
                ));
            }
        }
        if let Some(modules) = opts["referenceModules"].as_array() {
            for q in queries {
                let name = q["name"].as_str().ok_or(INVALID)?;
                lines.extend(reference_commands(
                    name.strip_prefix("_root_.").unwrap_or(name),
                    modules,
                    q["referenceMarker"].as_str().ok_or(INVALID)?,
                    None,
                )?);
            }
            if opts["directProof"] == true {
                let pairs = modules
                    .iter()
                    .map(|m| format!("({}, {})", m["module"], m["file"]))
                    .collect::<Vec<_>>()
                    .join(", ");
                for q in queries {
                    let name = q["name"].as_str().ok_or(INVALID)?;
                    lines.push(render(
                        include_str!("query/direct.lean.in"),
                        &[
                            (
                                "__NAME__",
                                json!(name.strip_prefix("_root_.").unwrap_or(name)).to_string(),
                            ),
                            ("__MODULES__", pairs.clone()),
                            (
                                "__MARKER__",
                                q["referenceMarker"].as_str().ok_or(INVALID)?.replacen(
                                    "DS_DECL_REFERENCES_",
                                    "DS_DIRECT_REFERENCES_",
                                    1,
                                ),
                            ),
                        ],
                    ));
                }
            }
        }
    } else {
        lines.push(source.into());
    }
    for q in queries {
        let name = q["name"].as_str().ok_or(INVALID)?;
        lines.push(format!("#eval IO.println {}\nset_option pp.deepTerms true in\n#check {name}\n#eval IO.println {}\n#eval IO.println {}\n#print axioms {name}\n#eval IO.println {}",q["declarationBegin"],q["declarationEnd"],q["axiomBegin"],q["axiomEnd"]));
    }
    Ok(lines.join("\n") + "\n")
}
