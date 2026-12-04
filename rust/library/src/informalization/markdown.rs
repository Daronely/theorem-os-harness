//! Render the approved model text deterministically, preserving the published Markdown digest.
use super::{Result, array, text};
use serde_json::Value;
use std::{collections::HashMap, sync::LazyLock};
use theoremos_lean::declarations::whitespace;

static LABELS: LazyLock<Value> = LazyLock::new(|| {
    serde_json::from_str(include_str!(
        "../../../../src/math/informalizationLabels.json"
    ))
    .unwrap()
});
fn trim(s: &str) -> &str {
    s.trim_matches(whitespace)
}
fn line(s: &str) -> String {
    s.split(whitespace)
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}
fn fence(s: &str, min: usize) -> String {
    let mut longest = 0;
    let mut current = 0;
    for b in s.bytes() {
        if b == b'\x60' {
            current += 1;
            longest = longest.max(current)
        } else {
            current = 0
        }
    }
    "\x60".repeat(min.max(longest + 1))
}
fn code(s: &str) -> String {
    let f = fence(s, 1);
    if f.len() > 1 {
        format!("{f} {s} {f}")
    } else {
        format!("{f}{s}{f}")
    }
}
fn block(s: &str, indent: &str) -> String {
    let fence = fence(s, 3);
    let mut lines = vec![format!("{indent}{fence}lean")];
    lines.extend(s.split('\n').map(|line| {
        if line.is_empty() {
            String::new()
        } else {
            format!("{indent}{line}")
        }
    }));
    lines.push(format!("{indent}{fence}"));
    lines.join("\n")
}
struct Document<'a> {
    labels: &'a Value,
    target: &'a str,
    // Dependency order after placing definitions before the lemmas.
    numbers: HashMap<&'a str, (usize, &'a str)>,
}
impl Document<'_> {
    fn label(&self, name: &str) -> &str {
        text(&self.labels[name])
    }
    fn kind(&self, kind: &str) -> &str {
        text(&self.labels["kinds"][kind])
    }
    fn reference(&self, name: &str) -> String {
        if name == self.target {
            return format!("{} {}", self.label("main"), code(name));
        }
        self.numbers.get(name).map_or_else(
            || code(name),
            |(n, kind)| format!("{} {n} {}", self.kind(kind), code(name)),
        )
    }
    fn steps(&self, section: &Value) -> Result<String> {
        let mut output = Vec::new();
        for (index, step) in array(&section["proof"])?.iter().enumerate() {
            let prefix = format!("{}. ", index + 1);
            let indent = " ".repeat(prefix.len());
            let prose = trim(text(&step["text"]))
                .split('\n')
                .map(|s| {
                    if trim(s).is_empty() {
                        String::new()
                    } else {
                        format!("{indent}{s}")
                    }
                })
                .collect::<Vec<_>>()
                .join("\n");
            let mut parts = vec![format!("{prefix}{}", prose.trim_start_matches(whitespace))];
            let names = array(&step["uses"])?
                .iter()
                .map(|v| self.reference(text(v)))
                .collect::<Vec<_>>();
            if !names.is_empty() {
                parts.push(format!(
                    "{indent}*{}*{}{}",
                    self.label("basis"),
                    self.label("colon"),
                    names.join(self.label("separator"))
                ))
            }
            let (inline, blocks): (Vec<_>, Vec<_>) = array(&step["lean"])?
                .iter()
                .map(text)
                .partition(|s| !s.contains('\n') && s.encode_utf16().count() <= 120);
            if !inline.is_empty() {
                parts.push(format!(
                    "{indent}Lean{}{}",
                    self.label("colon"),
                    inline
                        .iter()
                        .map(|s| code(trim(s)))
                        .collect::<Vec<_>>()
                        .join(self.label("separator"))
                ))
            }
            parts.extend(
                blocks
                    .iter()
                    .map(|s| block(s.trim_end_matches(whitespace), &indent)),
            );
            output.push(parts.join("\n\n"));
        }
        Ok(output.join("\n\n"))
    }
}
pub fn render(input: &Value) -> Result<String> {
    let invalid = "informalization_render_sections_invalid";
    let outline = &input["outline"];
    let units = array(&outline["units"])?;
    let written = array(&input["sections"])?;
    let sections: HashMap<_, _> = written
        .iter()
        .map(|s| (text(&s["declaration"]), s))
        .collect();
    if sections.len() != written.len()
        || sections.len() != units.len()
        || units
            .iter()
            .any(|u| !sections.contains_key(text(&u["name"])))
    {
        return Err(invalid.into());
    }
    let (target, others) = units.split_last().ok_or(invalid)?;
    let ordered = others
        .iter()
        .filter(|u| u["kind"] != "theorem")
        .chain(others.iter().filter(|u| u["kind"] == "theorem"))
        .collect::<Vec<_>>();
    let name = text(&target["name"]);
    let doc = Document {
        labels: &LABELS[text(&input["language"])],
        target: name,
        numbers: ordered
            .iter()
            .enumerate()
            .map(|(i, u)| (text(&u["name"]), (i + 1, text(&u["kind"]))))
            .collect(),
    };
    let l = |key: &str| doc.label(key);
    let colon = l("colon");
    let sep = l("separator");
    let main = sections[name];
    let mut parts = vec![
        format!("# {}{name}", l("title")),
        format!("> {}", l("notice")),
        format!("## {}{colon}{}", l("main"), line(text(&main["title"]))),
        format!("{}{colon}{}", l("leanName"), code(name)),
        trim(text(&main["statement"])).into(),
        format!("## {}", l("overview")),
        trim(text(&input["overview"])).into(),
    ];
    if let Some(route) = input["route"].as_array().filter(|r| !r.is_empty()) {
        parts.push(format!("## {}", l("route")));
        let mut stages = Vec::new();
        for (i, step) in route.iter().enumerate() {
            let names = array(&step["declarations"])?
                .iter()
                .map(|v| code(text(v)))
                .collect::<Vec<_>>()
                .join(sep);
            stages.push(format!(
                "{}. {} ({names})",
                i + 1,
                line(text(&step["claim"]))
            ));
        }
        parts.push(stages.join("\n"))
    }
    if !ordered.is_empty() {
        parts.push(format!("## {}", l("definitions")))
    }
    for (i, unit) in ordered.iter().enumerate() {
        let name = text(&unit["name"]);
        let sec = sections[name];
        parts.push(format!(
            "### {} {}{colon}{}",
            doc.kind(text(&unit["kind"])),
            i + 1,
            line(text(&sec["title"]))
        ));
        parts.push(format!("{}{colon}{}", l("leanName"), code(name)));
        if let Some(summary) = sec["summary"].as_str().filter(|s| !s.is_empty()) {
            parts.push(format!("**{}**{colon}{}", l("summary"), line(summary)))
        }
        parts.push(format!(
            "**{}**{colon}{}",
            l("statement"),
            trim(text(&sec["statement"]))
        ));
        if !array(&sec["proof"])?.is_empty() {
            parts.push(format!(
                "**{}**",
                l(if unit["kind"] == "theorem" {
                    "proof"
                } else {
                    "notes"
                })
            ));
            parts.push(doc.steps(sec)?)
        }
    }
    parts.extend([
        format!("## {}", l("mainProof")),
        doc.steps(main)?,
        "---".into(),
    ]);
    let p = &input["provenance"];
    let files = array(&p["sources"])?
        .iter()
        .map(|s| {
            format!(
                "{} (sha256 {})",
                code(text(&s["origin"])),
                text(&s["sha256"])
            )
        })
        .collect::<Vec<_>>()
        .join(sep);
    let mathlib = p["mathlibRevision"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(|s| format!("{sep}Mathlib {s}"))
        .unwrap_or_default();
    let axioms = array(&outline["axioms"])?;
    parts.push(format!(
        "{}{colon}{files}{sep}Lean {}{mathlib}{}\n{}{colon}{}{}",
        l("source"),
        text(&p["toolchain"]),
        l("stop"),
        l("axioms"),
        if axioms.is_empty() {
            "—".into()
        } else {
            axioms
                .iter()
                .map(|v| code(text(v)))
                .collect::<Vec<_>>()
                .join(sep)
        },
        l("stop")
    ));
    Ok(parts.join("\n\n") + "\n")
}
