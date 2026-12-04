//! Project a verified explanation onto the root Lean file shown in the offline report.
mod locations;
use super::{
    Result,
    alignment::{self, Quoted, Span, cp_byte, goals, u},
    evidence::incidental,
    text,
};
use crate::{formalization::report::problem, knowledge::archive::arr, terms::re};
use locations::{Location, line_range};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use theoremos_lean::{configuration::canonical_json, declarations::whitespace, image::hash};

struct Coverage {
    proof: usize,
    explained: usize,
    ambiguous: usize,
}

fn reviews<'a>(audits: &[&'a Value], select: impl Fn(&'a Value) -> &'a Value) -> Vec<&'a str> {
    audits
        .iter()
        .map(|a| text(select(a)).trim_matches(whitespace))
        .filter(|s| !s.is_empty())
        .collect()
}

fn section_document(
    unit: &Value,
    section: &Value,
    batch: &Value,
    column: usize,
    target: bool,
    alignment: &Value,
    coverage: &mut Coverage,
) -> Value {
    let source = text(&unit["source"]).replace("\r\n", "\n");
    let code = alignment::masked(&source);
    let (first, last) = line_range(unit);
    let loc = Location {
        source: &source,
        line: first,
        column,
    };
    let quoted = Quoted::new(&source);
    let (places, ambiguous) = quoted.place(&section["proof"]);
    coverage.ambiguous += ambiguous;
    let audits: Vec<_> = arr(&batch["audits"])
        .iter()
        .filter_map(|a| {
            arr(&a["output"]["sections"])
                .iter()
                .find(|r| r["declaration"] == unit["name"])
        })
        .collect();
    let mut explained = HashSet::new();
    let steps = arr(&section["proof"])
        .iter()
        .zip(&places)
        .enumerate()
        .map(|(index, (step, p))| {
            let lines = loc.lines(p);
            for range in &lines {
                explained.extend(u(&range["start"])..=u(&range["end"]));
            }
            let uses = arr(&step["uses"])
                .iter()
                .map(|n| loc.used(&code, text(n), p))
                .collect::<Vec<_>>();
            let mut out = json!({"text":step["text"],"lines":lines,"uses":uses,
            "reviews":reviews(&audits,|a| &a["steps"][index]["explanation"])});
            let links = loc.links(&quoted, &step["text"], &step["links"], p);
            if !links.is_empty() {
                out["links"] = json!(links);
            }
            let current = goals(unit, &source, p, true);
            if !current.is_null() {
                if !alignment.is_null()
                    && (alignment != "lean-phrase-alignment-v1"
                        || goals(unit, &source, p, false) == current)
                {
                    let checked = audits
                        .iter()
                        .filter(|a| a["steps"][index]["goals"] == "consistent")
                        .count();
                    if checked > 0 {
                        out["goalsChecked"] = json!(checked);
                    }
                }
                out["goals"] = current;
            }
            out
        })
        .collect::<Vec<_>>();
    let theorem = unit["kind"] == "theorem";
    let split = if theorem {
        alignment::signature(&code)
    } else {
        source.len()
    };
    let mut sig_end = last;
    let mut unexplained = Vec::new();
    if split < source.len() {
        sig_end = first + alignment::count(&source, split);
        for (index, line) in code[split..].split('\n').enumerate() {
            let line_no = sig_end + index;
            if line_no > last {
                break;
            }
            if crate::trim(
                &re!(r"(?-u:\b(?:by|calc|do|fun|show|from|where)\b)|:=|[()\[\]{}⟨⟩·.,;|=>]")
                    .replace_all(line, ""),
            )
            .is_empty()
            {
                continue;
            }
            coverage.proof += 1;
            if explained.contains(&line_no) {
                coverage.explained += 1;
            } else {
                unexplained.push(line_no);
            }
        }
    }
    let mut out = json!({"name":unit["name"],"kind":unit["kind"],"target":target,"title":section["title"],
        "statement":section["statement"],"lines":{"start":first,"end":last},"signature":{"start":first,"end":sig_end},
        "unexplained":unexplained,"statementReviews":reviews(&audits,|a|&a["statement"]["explanation"]),"steps":steps});
    let region: Span = 0..split;
    let links = loc.links(
        &quoted,
        &section["statement"],
        &section["statementLinks"],
        std::slice::from_ref(&region),
    );
    if !links.is_empty() {
        out["statementLinks"] = json!(links);
    }
    if let Some(summary) = section.get("summary").filter(|s| !text(s).is_empty()) {
        out["summary"] = summary.clone();
    }
    if theorem {
        let external = arr(&unit["external"]);
        if external.iter().any(|n| {
            matches!(
                text(n),
                "Lean.ofReduceBool"
                    | "Lean.ofReduceNat"
                    | "Lean.trustCompiler"
                    | "Lean.reduceBool"
                    | "Lean.reduceNat"
            )
        }) {
            out["computed"] = "compiled".into();
        } else if external.iter().any(|n| n == "of_decide_eq_true") {
            out["computed"] = "kernel".into();
        }
    }
    out
}

fn library(units: &[&Value], outline: &Value) -> Vec<Value> {
    let theorems: HashSet<_> = arr(&outline["library"])
        .iter()
        .filter(|v| v["kind"] == "theorem")
        .map(|v| text(&v["name"]))
        .collect();
    let mut users: HashMap<&str, Vec<&Value>> = HashMap::new();
    for unit in units {
        for name in arr(&unit["external"]).iter().map(text) {
            if theorems.contains(name) && !incidental(name) && name != "of_decide_eq_true" {
                users.entry(name).or_default().push(&unit["name"]);
            }
        }
    }
    let mut users: Vec<_> = users.into_iter().collect();
    users.sort_by(|(a, left), (b, right)| {
        right
            .len()
            .cmp(&left.len())
            .then_with(|| a.encode_utf16().cmp(b.encode_utf16()))
    });
    users
        .into_iter()
        .take(200)
        .map(|(name, used_by)| json!({"name":name,"usedBy":used_by}))
        .collect()
}
/// Validate codepoint ranges against the frozen source before computing browser coordinates.
fn first_column(source: &str, lines: &[(usize, &str)], unit: &Value) -> Result<usize> {
    let invalid = "informalization_declaration_range_invalid";
    let r = &unit["range"];
    let point = |line: &Value, column: &Value| -> Result<(usize, usize)> {
        let (start, raw) = lines
            .get(u(line).checked_sub(1).ok_or(invalid)?)
            .ok_or(invalid)?;
        let col = u(column);
        if col > raw.chars().count() {
            return Err(invalid.into());
        }
        let at = cp_byte(raw, col);
        Ok((start + at, raw[..at].encode_utf16().count()))
    };
    let (start, column) = point(&r["line"], &r["column"])?;
    let (end, _) = point(&r["endLine"], &r["endColumn"])?;
    if source.get(start..end).ok_or(invalid)? != text(&unit["source"]).replace("\r\n", "\n") {
        return Err("informalization_artifact_changed".into());
    }
    Ok(column)
}
pub fn document(e: &Value, proof: &Value, formalization: Option<&Value>) -> Result<Value> {
    let binding = e.get("formalization");
    if binding.is_some() != formalization.is_some()
        || formalization
            .is_some_and(|f| e["formalization"]["evidenceSha256"] != hash(canonical_json(f)))
    {
        return Err("explanation_formalization_mismatch".into());
    }
    let source = text(&proof["text"]).replace("\r\n", "\n");
    let mut offset = 0;
    let lines = source
        .split('\n')
        .map(|line| {
            let start = offset;
            offset += line.len() + 1;
            (start, line)
        })
        .collect::<Vec<_>>();
    let outline = &e["outline"];
    let mut units = arr(&outline["units"]).iter().collect::<Vec<_>>();
    let target = &units.last().ok_or("informalization_evidence_invalid")?["name"];
    units.sort_by_key(|r| (u(&r["range"]["line"]), u(&r["range"]["column"])));
    let written: HashMap<_, _> = arr(&e["batches"])
        .iter()
        .flat_map(|b| {
            arr(&b["writer"]["sections"])
                .iter()
                .map(move |s| (text(&s["declaration"]), (s, b)))
        })
        .collect();
    let mut coverage = Coverage {
        proof: 0,
        explained: 0,
        ambiguous: 0,
    };
    let mut sections = Vec::new();
    for unit in &units {
        if unit["file"] != proof["file"] {
            return Err(format!(
                "informalization_report_multiple_files: {}",
                text(&unit["name"])
            ));
        }
        let column = first_column(&source, &lines, unit)?;
        let (s, b) = written
            .get(text(&unit["name"]))
            .ok_or("informalization_evidence_invalid")?;
        sections.push(section_document(
            unit,
            s,
            b,
            column,
            &unit["name"] == target,
            &e["alignment"],
            &mut coverage,
        ));
    }
    let batches = arr(&e["batches"]);
    let last = &batches.last().ok_or("informalization_evidence_invalid")?["writer"];
    let mut metrics = e["metrics"].clone();
    metrics["proofLines"] = coverage.proof.into();
    metrics["explainedLines"] = coverage.explained.into();
    metrics["ambiguousExcerpts"] = coverage.ambiguous.into();
    let total = arr(&e["sessions"])
        .iter()
        .filter_map(|v| crate::inspection::report::tokens(&v["usage"]))
        .reduce(|a, b| a + b);
    let mut out = json!({"schema":"theorem-os.web-explanation.v1","target":e["target"],"language":e["language"],
        "toolchain":e["toolchain"],"mathlibRevision":e["mathlibRevision"],"overview":last["overview"],"axioms":outline["axioms"],
        "sections":sections,"metrics":metrics,"model":e["writer"]["model"],"effort":e["writer"]["effort"],"auditors":arr(&e["auditors"]).len(),
        "rounds":batches.iter().map(|v|u(&v["rounds"])).sum::<usize>(),"tokens":total,"library":library(&units,outline)});
    if let Some(a) = e.get("alignment") {
        out["alignment"] = a.clone();
    }
    if let Some(f) = formalization {
        out["problem"] = problem(f, &source);
    }
    if let Some(route) = last.get("route").filter(|v| !v.is_null()) {
        out["route"] = route.clone();
    }
    Ok(out)
}
