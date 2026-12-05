use regex::Regex;
use std::{
    collections::{HashMap, HashSet},
    ops::Range,
    sync::LazyLock,
};
use theoremos_lean::{
    constraints::{normalize_comments, source_context},
    declarations::{self, Mode, Region, whitespace},
    header::{Header, header},
    offsets::Offsets,
};
use theoremos_library::author::forbidden_library_token;

static MATHLIB: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^Mathlib(?:\.[A-Za-z_][A-Za-z0-9_']*)*$").unwrap());
static ADMISSION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"sorry|admit").unwrap());
static NAME_CHARACTER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[\p{L}\p{M}\p{N}_']$").unwrap());

/// Put trial imports after the module and prelude directives.
pub(super) fn with_research_library_imports(
    source: &str,
    imports: &[String],
) -> Result<String, String> {
    if imports.is_empty() {
        return Ok(source.to_owned());
    }
    let header = header(source)?;
    let offset = Offsets::new(source).byte(header.directives_end)?;
    let mut output = String::new();
    let rest = if offset == 0 {
        source
    } else {
        let rest = &source[offset..];
        let line_break = rest
            .strip_prefix("\r\n")
            .or_else(|| rest.strip_prefix('\n'));
        if let Some(rest) = line_break {
            output.push_str(&source[..source.len() - rest.len()]);
            rest
        } else {
            output.push_str(&source[..offset]);
            output.push('\n');
            rest
        }
    };
    for import in imports {
        output.push_str("import ");
        output.push_str(import);
        output.push('\n');
    }
    output.push_str(rest);
    Ok(output)
}

struct Source<'a> {
    text: &'a str,
    regions: Vec<Region<'a>>,
    names: Vec<String>,
}

impl<'a> Source<'a> {
    fn new(text: &'a str) -> Self {
        let regions = declarations::scan(text, Mode::Named);
        let names = declarations::qualified_names(text, &regions);
        Self {
            text,
            regions,
            names,
        }
    }

    fn declarations(&self) -> impl Iterator<Item = (&str, &Region<'a>)> {
        self.names.iter().map(String::as_str).zip(&self.regions)
    }

    fn declaration_text(&self, region: &Region<'_>) -> &str {
        let start = self.text[..region.start].rfind('\n').map_or(0, |i| i + 1);
        self.text[start..region.end].trim_end_matches(whitespace)
    }

    fn anchors(&self, original: &HashSet<(&str, &str)>) -> HashSet<usize> {
        self.declarations()
            .filter_map(|(name, region)| {
                original
                    .contains(&(name, region.name))
                    .then_some(region.start)
            })
            .collect()
    }
}

fn repeated_local_names(names: &[String]) -> HashMap<&str, usize> {
    let mut counts = HashMap::new();
    for name in names {
        let local = name.rsplit('.').next().unwrap();
        *counts.entry(local).or_insert(0) += 1;
    }
    counts.retain(|_, count| *count > 1);
    counts
}

fn scope_context(
    original: &Source<'_>,
    baseline: &Source<'_>,
    candidate: &Source<'_>,
    updated: &HashMap<&str, &Region<'_>>,
) -> Result<bool, String> {
    fn added_mathlib<'a>(source: &'a Header, baseline_imports: &HashSet<&str>) -> HashSet<&'a str> {
        source
            .imports
            .iter()
            .map(|import| import.name.as_str())
            .filter(|name| MATHLIB.is_match(name) && !baseline_imports.contains(name))
            .collect()
    }
    let baseline_header = header(baseline.text)?;
    let candidate_header = header(candidate.text)?;
    let baseline_imports = baseline_header
        .imports
        .iter()
        .map(|import| import.name.as_str())
        .collect();
    let baseline_added = HashSet::new();
    let candidate_added = added_mathlib(&candidate_header, &baseline_imports);
    let original_anchors = original
        .declarations()
        .map(|(name, region)| (name, region.name))
        .collect();
    let result = |source: &Source<'_>, added: &HashSet<&str>| {
        normalize_comments(&source_context(
            source.text,
            &source.regions,
            &source.anchors(&original_anchors),
            added,
        ))
    };
    if result(baseline, &baseline_added) != result(candidate, &candidate_added) {
        return Ok(false);
    }
    let prefix = |source: &Source<'_>, offset, added: &HashSet<&str>| {
        let text = &source.text[..offset];
        let regions = declarations::scan(text, Mode::Named);
        normalize_comments(&source_context(text, &regions, &HashSet::new(), added))
    };
    Ok(baseline.declarations().all(|(name, before)| {
        let after = updated[name];
        prefix(baseline, before.start, &baseline_added)
            == prefix(candidate, after.start, &candidate_added)
    }))
}

fn proof_keyword(source: &str, region: &Region<'_>) -> bool {
    let text = &source[region.start..region.body];
    ["theorem", "lemma"].into_iter().any(|keyword| {
        text.strip_prefix(keyword)
            .and_then(|rest| rest.chars().next())
            .is_some_and(whitespace)
    })
}

fn forbidden(source: &str, inherited_admissions: &[Range<usize>]) -> Option<String> {
    let masked = declarations::masked(source);
    let name_character =
        |character: char| NAME_CHARACTER.is_match(character.encode_utf8(&mut [0; 4]));
    let mut proof = masked.as_bytes().to_vec();
    for token in ADMISSION.find_iter(&masked) {
        if inherited_admissions
            .iter()
            .any(|region| region.contains(&token.start()))
            && !masked[..token.start()]
                .chars()
                .next_back()
                .is_some_and(name_character)
            && !masked[token.end()..]
                .chars()
                .next()
                .is_some_and(name_character)
        {
            proof[token.range()].fill(b' ');
        }
    }
    // These edits replace only ASCII admissions and preserve UTF-8.
    let proof = String::from_utf8(proof).unwrap();
    forbidden_library_token(&proof).map(|(_, token)| token.to_owned())
}

/// Check the editable source scope before independently verifying the target in Lean.
pub(super) fn research_candidate_scope_reason(
    original_source: &str,
    baseline_source: &str,
    candidate_source: &str,
    target_name: &str,
) -> Option<String> {
    let original = Source::new(original_source);
    let baseline = Source::new(baseline_source);
    let candidate = Source::new(candidate_source);
    let updated: HashMap<_, _> = candidate.declarations().collect();
    if updated.len() != candidate.names.len()
        || repeated_local_names(&candidate.names) != repeated_local_names(&baseline.names)
    {
        return Some("候选证明含重复或有歧义的声明名称，请保留基础声明的完整名称。".into());
    }
    let requested = target_name.strip_prefix("_root_.").unwrap_or(target_name);
    let mut targets = candidate.declarations().filter(|(name, region)| {
        *name == requested || (!requested.contains('.') && region.name == requested)
    });
    let target = match (targets.next(), targets.next()) {
        (Some((target, _)), None) => target,
        _ => {
            return Some("候选证明缺少唯一的指定目标声明，请保留任务要求的名称与命名空间。".into());
        }
    };
    let originals: HashSet<_> = original.names.iter().map(String::as_str).collect();
    let mut inherited_admissions = Vec::new();
    for (name, before) in baseline.declarations() {
        let after = updated.get(name).filter(|after| {
            before.kind == after.kind && before.declaration_type == after.declaration_type
        });
        let Some(after) = after else {
            return Some(format!(
                "候选证明改变或删除了基础声明 {name} 的名称、参数或类型，请仅补充证明。"
            ));
        };
        if name == target {
            continue;
        }
        let unchanged = baseline.declaration_text(before) == candidate.declaration_text(after);
        if originals.contains(name) {
            if !unchanged {
                return Some(format!(
                    "候选证明改变了非目标原始声明 {name} 的证明，请保留基础源码中的完整声明。"
                ));
            }
            inherited_admissions.push(after.body..after.end);
        } else if !(unchanged
            || proof_keyword(baseline.text, before) && proof_keyword(candidate.text, after))
        {
            return Some(format!(
                "候选证明改变了已有定义 {name} 的内容；仅可修补新增定理或引理的证明。"
            ));
        }
    }
    if !scope_context(&original, &baseline, &candidate, &updated).unwrap_or(false) {
        return Some(
            "候选证明改变了原有命名空间、section、变量、open、选项或导入上下文，请保留基础源码的作用域。"
                .into(),
        );
    }
    forbidden(candidate_source, &inherited_admissions)
        .map(|token| format!("候选证明含未完成证明或不允许的信任扩展：{token}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ORIGINAL: &str = "import Mathlib.Data.Nat.Basic\nnamespace Proof\n def marker : Nat := 0\n theorem original : True := by sorry\nend Proof\n";
    const HELPER: &str = " lemma helper : True := by ";

    fn source_with_helper(proof: &str) -> String {
        ORIGINAL.replace(" def marker", &format!("{HELPER}{proof}\n def marker"))
    }

    #[test]
    fn permits_completed_helpers_and_preserves_originals() {
        let baseline = source_with_helper("sorry");
        let candidate = source_with_helper("trivial");
        let reason = |source: &str| {
            research_candidate_scope_reason(ORIGINAL, &baseline, source, "Proof.helper")
        };
        assert_eq!(reason(&candidate), None);
        assert_eq!(
            reason(&format!("import Mathlib.Data.List.Basic\n{candidate}")),
            None
        );
        assert!(
            reason(&candidate.replace("Nat.Basic", "List.Basic"))
                .unwrap()
                .contains("上下文")
        );
        assert!(
            reason(&candidate.replace("Nat := 0", "Nat := 1"))
                .unwrap()
                .contains("非目标原始声明")
        );
        assert!(
            reason(&source_with_helper("admit"))
                .unwrap()
                .ends_with("admit")
        );
        let trust_escape = candidate.replace("by sorry", "by exact sorryAx True true");
        let trust_baseline = baseline.replace(
            "theorem original : True := by sorry",
            "theorem original : True := by exact sorryAx True true",
        );
        assert!(
            research_candidate_scope_reason(ORIGINAL, &trust_baseline, &trust_escape, "helper")
                .unwrap()
                .ends_with("sorryAx")
        );
    }

    #[test]
    fn rejects_rebinding_an_existing_declaration_to_a_new_context() {
        let baseline =
            source_with_helper("sorry").replace(" def marker", " open Classical\n def marker");
        let edited = baseline.replace(
            &format!("{HELPER}sorry\n open Classical\n"),
            &format!(" open Classical\n{HELPER}trivial\n"),
        );
        assert!(
            research_candidate_scope_reason(ORIGINAL, &baseline, &edited, "_root_.Proof.helper")
                .unwrap()
                .contains("上下文")
        );
    }

    #[test]
    fn inserts_imports_after_directives_with_utf16_offsets() {
        let source = "module -- 数学🧮\r\nprelude\r\n/-- Original documentation. -/\r\ntheorem goal : True := by sorry\r\n";
        assert_eq!(
            with_research_library_imports(source, &["Trial.Proof".into()]).unwrap(),
            source.replace("prelude\r\n", "prelude\r\nimport Trial.Proof\n")
        );
        assert_eq!(
            with_research_library_imports(
                "theorem goal : True := by sorry\n",
                &["Trial.Proof".into()]
            )
            .unwrap(),
            "import Trial.Proof\ntheorem goal : True := by sorry\n"
        );
    }
}
