//! Project one declaration and the local source it needs, keeping Lean scope commands.
use regex::Regex;
use serde_json::{Value, json};
use std::{
    collections::{BTreeSet, HashMap},
    sync::LazyLock,
};
use theoremos_lean::declarations::{self, Mode, Region};

static IDENTIFIER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"[\p{L}_][\p{L}\p{M}\p{N}_'?!]*(?:\.[\p{L}_][\p{L}\p{M}\p{N}_'?!]*)*").unwrap()
});

pub(super) fn theorems(source: &str, file: &str) -> Vec<Value> {
    let regions = declarations::scan(source, Mode::Named);
    declarations::qualified_names(source, &regions)
        .into_iter()
        .zip(regions)
        .filter(|(_, region)| region.kind == "theorem")
        .map(|(name, region)| json!({"name":name,"type":region.declaration_type,"file":file}))
        .collect()
}

fn only_attributes(line: &str) -> bool {
    let masked = declarations::masked(line);
    let mut text = masked.trim();
    while let Some(attribute) = text.strip_prefix("@[") {
        let mut depth = 1;
        let end = attribute.bytes().enumerate().find_map(|(i, c)| {
            match c {
                b'[' => depth += 1,
                b']' => depth -= 1,
                _ => (),
            }
            (depth == 0).then_some(i + 1)
        });
        let Some(end) = end else { return false };
        text = attribute[end..].trim();
    }
    text.is_empty()
}

fn attached_start(source: &str, offset: usize) -> usize {
    let mut start = source[..offset].rfind('\n').map_or(0, |i| i + 1);
    let mut cursor = start;
    while cursor > 0 {
        let line_end = cursor - 1;
        let line_start = source[..line_end].rfind('\n').map_or(0, |i| i + 1);
        let line = source[line_start..line_end].trim();
        if line.is_empty() {
            cursor = line_start;
            continue;
        }
        if line.starts_with("@[") && only_attributes(line) {
            start = line_start;
        } else if line.ends_with("-/") {
            let Some(open) = source[..line_end].rfind("/--") else {
                break;
            };
            let doc = source[open..line_end].trim_end();
            if doc.find("-/") != doc.len().checked_sub(2) {
                break;
            }
            start = source[..open].rfind('\n').map_or(0, |i| i + 1);
        } else {
            break;
        }
        cursor = start;
    }
    start
}

fn references(
    text: &str,
    namespace: &str,
    by_name: &HashMap<&str, usize>,
    regions: &[Region<'_>],
    keep: &mut BTreeSet<usize>,
    pending: &mut Vec<usize>,
) {
    let mut retain = |i| {
        if keep.insert(i) {
            pending.push(i);
        }
    };
    for token in IDENTIFIER.find_iter(text) {
        let name = token.as_str();
        if let Some(name) = name.strip_prefix("_root_.") {
            if let Some(&i) = by_name.get(name) {
                retain(i);
            }
            continue;
        }
        let mut scope = namespace;
        let known = loop {
            if scope.is_empty() {
                break by_name.get(name).copied();
            }
            if let Some(&i) = by_name.get(format!("{scope}.{name}").as_str()) {
                break Some(i);
            }
            scope = scope.rsplit_once('.').map_or("", |(parent, _)| parent);
        };
        if let Some(i) = known {
            retain(i);
        } else {
            // An open declaration can make a declaration visible from another namespace.
            for (i, _) in regions.iter().enumerate().filter(|(_, r)| r.name == name) {
                retain(i);
            }
        }
    }
}

pub(super) fn select(source: &str, name: &str) -> Option<String> {
    let regions = declarations::scan(source, Mode::Named);
    let scoped = declarations::scoped_names(source, &regions);
    let by_name: HashMap<_, _> = scoped
        .iter()
        .enumerate()
        .map(|(i, (_, name))| (name.as_str(), i))
        .collect();
    let name = name.strip_prefix("_root_.").unwrap_or(name);
    let target = if let Some(i) = by_name.get(name) {
        *i
    } else {
        let mut candidates = regions
            .iter()
            .enumerate()
            .filter(|(_, region)| region.name == name);
        let (i, _) = candidates.next()?;
        if candidates.next().is_some() {
            return None;
        }
        i
    };
    let masked = declarations::masked(source);
    let attached = regions
        .iter()
        .map(|r| attached_start(source, r.start))
        .collect::<Vec<_>>();
    let mut context = masked.clone();
    for r in regions.iter().rev() {
        context.get(r.start..r.end)?;
        context.replace_range(r.start..r.end, &" ".repeat(r.end - r.start));
    }
    let mut keep = BTreeSet::from([target]);
    let mut pending = vec![target];
    references(&context, "", &by_name, &regions, &mut keep, &mut pending);
    for (i, r) in regions.iter().enumerate() {
        if (r.kind == "instance" || source[attached[i]..r.start].contains("@["))
            && !IDENTIFIER.find_iter(&masked[r.body..r.end]).any(|token| {
                token
                    .as_str()
                    .split('.')
                    .any(|part| matches!(part, "sorry" | "admit"))
            })
            && keep.insert(i)
        {
            pending.push(i);
        }
    }
    let mut cursor = 0;
    while let Some(&i) = pending.get(cursor) {
        let r = &regions[i];
        references(
            &masked[r.start..r.end],
            &scoped[i].0,
            &by_name,
            &regions,
            &mut keep,
            &mut pending,
        );
        cursor += 1;
    }
    let mut result = source.to_owned();
    for (i, r) in regions.iter().enumerate().rev() {
        if !keep.contains(&i) {
            result.get(attached[i]..r.end)?;
            result.replace_range(attached[i]..r.end, "");
        }
    }
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retains_scoped_dependencies_and_drops_unrelated_proofs() {
        let source = "namespace Local\n\ndef helper : Prop := True\n\n/-- Keep this proof. -/\ntheorem chosen : helper := by trivial\n\n/-- Remove this proof and its attribute. -/\n@[simp]\ntheorem unfinished : False := by sorry\n\nend Local\n";
        let selected = select(source, "Local.chosen").expect("known declaration");
        assert!(selected.contains("def helper"));
        assert!(selected.contains("/-- Keep this proof. -/"));
        assert!(selected.contains("end Local"));
        assert!(!selected.contains("unfinished"));
        assert!(!selected.contains("Remove this proof"));
        assert_eq!(
            theorems(&selected, "Submission.lean")[0]["name"],
            "Local.chosen"
        );
    }
}
