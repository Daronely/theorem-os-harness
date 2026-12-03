//! Check the assigned declaration before constructing the independent Lean proof source.
use serde_json::Value;
use sha2::{Digest, Sha256};
use theoremos_lean::declarations::{self, Mode, whitespace};

fn kind(text: &str) -> &str {
    text.split_once(whitespace).map_or("", |(head, _)| head)
}
fn definition(text: &str) -> Option<&str> {
    let head = kind(text);
    matches!(head, "def" | "abbrev").then_some(head)
}
pub fn location(project: &str, file: &str, name: &str, count: usize) -> Result<(), String> {
    let (code, reason) = match count {
        0 => (
            "math_task_missing_declaration",
            "The assigned theorem is absent. Save it with the requested name and type, or report supporting results and the remaining gap as progress. No Lean proof check has started.",
        ),
        1 => return Ok(()),
        _ => (
            "math_task_ambiguous_declaration",
            "Multiple declarations share this target name. Give supporting helpers distinct names and preserve one exact assigned theorem.",
        ),
    };
    Err(format!(
        "{code}\nFile: {project}/{file}\nTarget: {name}\n{reason}"
    ))
}
fn named(source: &str, name: &str) -> Option<(usize, String)> {
    let regions = declarations::scan(source, Mode::Named);
    let qualified = declarations::qualified_names(source, &regions);
    regions
        .into_iter()
        .zip(qualified)
        .find(|(_, q)| q == name)
        .map(|(r, _)| (r.start, r.declaration_type))
}

pub struct Assignment<'a> {
    pub task: &'a Value,
    pub project: &'a str,
    pub original_target: Option<&'a Value>,
    pub originals: &'a [Value],
    pub original_source: Option<&'a str>,
}
impl Assignment<'_> {
    pub fn check(
        &self,
        source: &str,
        written: &str,
        declaration_type: &str,
        qualified: &str,
    ) -> Result<bool, String> {
        let task = self.task;
        let file = task["proofPath"].as_str().unwrap_or("");
        let name = task["theoremName"].as_str().unwrap_or("");
        let new_definition = task["kind"] == "lemma" && task["declaration"] == "definition";
        let original = self.original_source.and_then(|s| {
            let (offset, ty) = named(s, name)?;
            Some((definition(&s[offset..])?, ty))
        });
        let allowed = if new_definition {
            definition(source).is_some()
        } else if let Some((head, ty)) = &original {
            definition(source) == Some(*head)
                && qualified == name
                && declaration_type == ty
                && self
                    .original_target
                    .and_then(|t| t["declarationHash"].as_str())
                    .is_some_and(|hash| {
                        let digest = format!("{:x}", Sha256::digest(declaration_type.as_bytes()));
                        hash == digest
                    })
        } else {
            matches!(kind(source), "theorem" | "lemma")
        };
        if !allowed {
            let (code, reason) = if new_definition {
                (
                    "math_task_requires_definition",
                    "This task introduces a definition. Save one def with the requested name and type and a complete body, without sorry.",
                )
            } else {
                (
                    "math_task_requires_theorem",
                    "Helper targets must be theorems or lemmas. A goal may fill its exact frozen original def or abbrev, preserving its declaration kind, name, parameters and type.",
                )
            };
            return Err(format!(
                "{code}\nFile: {}/{file}\nTarget: {name}\n{reason}",
                self.project
            ));
        }
        if task["kind"] == "lemma"
            && self.originals.iter().any(|r| {
                r["name"] == written
                    && (r.get("qualifiedName").is_none() || r["qualifiedName"] == qualified)
            })
        {
            return Err("math_task_helper_is_original_declaration".into());
        }
        Ok(original.is_some())
    }
}
