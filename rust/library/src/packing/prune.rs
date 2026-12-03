//! Remove original targets, incomplete declarations, and their transitive users.
use crate::{catalog::Dropped, terms::re};
use std::collections::HashSet;
use theoremos_lean::declarations::{Mode, Region, masked, scan, whitespace};

fn local(name: &str) -> &str {
    name.rsplit('.').next().unwrap()
}
fn line_start(source: &str, position: usize) -> usize {
    source[..position].rfind('\n').map_or(0, |p| p + 1)
}
fn attributes(line: &str) -> bool {
    let clean = masked(line);
    let mut rest = clean.trim_matches(whitespace);
    while rest.starts_with("@[") {
        let mut depth = 1;
        let mut end = 2;
        for (offset, ch) in rest[2..].char_indices() {
            match ch {
                '[' => depth += 1,
                ']' => depth -= 1,
                _ => (),
            }
            if depth == 0 {
                end = offset + 3;
                break;
            }
        }
        if depth != 0 {
            return false;
        }
        rest = rest[end..].trim_matches(whitespace);
    }
    rest.is_empty()
}
fn attached(source: &str, offset: usize) -> usize {
    let mut start = line_start(source, offset);
    let mut cursor = start;
    while cursor > 0 {
        let begin = line_start(source, cursor - 1);
        let line = source[begin..cursor - 1].trim_matches(whitespace);
        if line.is_empty() {
            cursor = begin;
            continue;
        }
        if line.starts_with("@[") && attributes(line) {
            cursor = begin;
        } else if line.ends_with("-/") {
            let Some(open) = source[..cursor - 1].rfind("/--") else {
                break;
            };
            let doc = source[open..cursor - 1].trim_end_matches(whitespace);
            if doc.find("-/") != Some(doc.len() - 2) {
                break;
            }
            cursor = line_start(source, open);
        } else {
            break;
        }
        start = cursor;
    }
    start
}
fn gap(clean: &str) -> bool {
    let id = |c: char| re!(r"^[\p{L}\p{M}\p{N}_']$").is_match(c.encode_utf8(&mut [0; 4]));
    re!(r"sorry|admit").find_iter(clean).any(|m| {
        !clean[..m.start()].chars().next_back().is_some_and(id)
            && !clean[m.end()..].chars().next().is_some_and(id)
    })
}
fn tokens(text: &str) -> impl Iterator<Item = &str> {
    re!(r"[\p{L}_][\p{L}\p{M}\p{N}_'?!]*(?:\.[\p{L}_][\p{L}\p{M}\p{N}_'?!]*)*")
        .find_iter(text)
        .map(|m| m.as_str())
}
struct Module<'a> {
    source: &'a str,
    regions: Vec<Region<'a>>,
    reasons: Vec<Option<&'static str>>,
    references: Vec<HashSet<String>>,
}
impl<'a> Module<'a> {
    fn new(
        file: &str,
        source: &'a str,
        originals: &HashSet<&str>,
        drop_unproved: bool,
        removed: &mut HashSet<String>,
    ) -> Result<Self, String> {
        let regions = scan(source, Mode::Named);
        let clean = masked(source);
        let mut reasons = Vec::new();
        let mut references = Vec::new();
        for region in &regions {
            let name = local(region.name);
            let reason = if originals.contains(name) {
                Some("original")
            } else if gap(&clean[region.body..region.end]) {
                if !drop_unproved {
                    return Err(format!(
                        "math_library_extract_unproved: {file} {}; rerun with --drop-unproved",
                        region.name
                    ));
                }
                Some("unproved")
            } else {
                None
            };
            if reason.is_some() {
                removed.insert(name.to_owned());
            }
            reasons.push(reason);
            let used = tokens(&clean[region.start..region.end])
                .flat_map(|n| n.split('.'))
                .filter(|n| *n != name)
                .map(str::to_owned)
                .collect();
            references.push(used);
        }
        Ok(Self {
            source,
            regions,
            reasons,
            references,
        })
    }
    fn dependents(&mut self, removed: &mut HashSet<String>) {
        for ((region, reason), references) in self
            .regions
            .iter()
            .zip(&mut self.reasons)
            .zip(&self.references)
        {
            if reason.is_none() && !removed.is_disjoint(references) {
                *reason = Some("dependent");
                removed.insert(local(region.name).to_owned());
            }
        }
    }
    fn finish(self) -> (String, Vec<Dropped>) {
        let mut output = self.source.to_owned();
        let mut dropped = Vec::new();
        for (region, reason) in self.regions.iter().zip(self.reasons).rev() {
            if let Some(reason) = reason {
                let start = attached(&output, region.start);
                output.replace_range(start..region.end, "");
                dropped.push(Dropped {
                    name: region.name.into(),
                    reason: reason.into(),
                });
            }
        }
        dropped.reverse();
        (output, dropped)
    }
}
pub(super) fn prune(
    sources: &[(String, String)],
    originals: &HashSet<&str>,
    drop_unproved: bool,
) -> Result<Vec<(String, Vec<Dropped>)>, String> {
    let mut removed = HashSet::new();
    let mut modules = sources
        .iter()
        .map(|(file, source)| Module::new(file, source, originals, drop_unproved, &mut removed))
        .collect::<Result<Vec<_>, _>>()?;
    loop {
        let previous = removed.len();
        for module in &mut modules {
            module.dependents(&mut removed);
        }
        if removed.len() == previous {
            break;
        }
    }
    Ok(modules.into_iter().map(Module::finish).collect())
}
