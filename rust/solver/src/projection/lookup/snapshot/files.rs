//! Apply selected removals and qualify the assumed input terms in the retained target.
use super::*;
use crate::projection::render;
impl Snapshot {
    pub(super) fn render_file(
        &self,
        file: &str,
        data: &LeanFile,
        lookup: &Lookup,
        selected: &graph::Selection,
        req: &FileRequest<'_>,
    ) -> Result<String, String> {
        let removed = |id: &str| {
            selected
                .removed
                .binary_search_by(|x| x.as_str().cmp(id))
                .is_ok()
        };
        let mut commands = Vec::new();
        for &i in &data.notations {
            let node = &self.nodes[i];
            let d = &node.declaration;
            if removed(&d.id) && !selected.required_notations.contains(&d.id) {
                commands.push(json!({"start":d.start_offset,"end":node.end_offset}));
            }
        }
        for open in self.opens.restricted.get(file).into_iter().flatten() {
            let excluded = |name: &str| {
                let mut candidates = open
                    .namespaces
                    .iter()
                    .filter_map(|ns| lookup.names.get(&format!("{ns}.{name}")))
                    .flatten()
                    .filter(|c| lookup.visible[file].contains(&c.file))
                    .peekable();
                candidates.peek().is_some() && candidates.all(|c| removed(&c.id))
            };
            let replacement = if open.mode == "hiding" {
                let members = open.excluded.as_deref().unwrap_or_default();
                let keep: Vec<_> = members
                    .iter()
                    .filter(|s| !excluded(s))
                    .map(String::as_str)
                    .collect();
                if keep.len() == members.len() {
                    continue;
                }
                if keep.is_empty() {
                    format!("open {}", open.name)
                } else {
                    format!("open {} hiding {}", open.name, keep.join(" "))
                }
            } else {
                let aliases = open.aliases.as_deref().unwrap_or_default();
                let keep: Vec<_> = aliases.iter().filter(|a| !excluded(&a.from)).collect();
                if keep.len() == aliases.len() {
                    continue;
                }
                if keep.is_empty() {
                    String::new()
                } else if open.mode == "selected" {
                    format!(
                        "open {} ({})",
                        open.name,
                        keep.iter()
                            .map(|a| a.from.as_str())
                            .collect::<Vec<_>>()
                            .join(" ")
                    )
                } else {
                    format!(
                        "open {} renaming {}",
                        open.name,
                        keep.iter()
                            .map(|a| format!("{}→{}", a.from, a.to))
                            .collect::<Vec<_>>()
                            .join(",")
                    )
                }
            };
            let suffix = if !replacement.is_empty() && open.command.local {
                " in"
            } else {
                ""
            };
            commands.push(json!({"start":open.command.start_offset,"end":open.command.end_offset,"replacement":format!("{replacement}{suffix}")}));
        }
        let mut edits = Vec::new();
        let offsets = Offsets::new(&data.masked);
        for (j, region) in data.regions.iter().enumerate().rev() {
            let i = *data.by_offset.get(&region.start_offset).ok_or(INVALID)?;
            let d = &lookup.declarations[i];
            let floor = if j == 0 {
                0
            } else {
                data.regions[j - 1].end_offset
            };
            let mut span =
                json!({"start":region.start_offset,"end":region.end_offset,"floor":floor});
            if !req.conditions.is_empty() && d.id == req.target {
                let source = data
                    .masked
                    .get(offsets.byte(region.body_offset)?..offsets.byte(region.end_offset)?)
                    .ok_or(INVALID)?;
                let mut terms = vec![];
                for r in syntax::tokens(source, region.body_offset)
                    .into_iter()
                    .rev()
                    .filter(|r| !r.receiver_field)
                {
                    let exact = req
                        .conditions
                        .iter()
                        .position(|t| t["theoremName"] == r.name);
                    let dependency = exact.or_else(|| {
                        if !r.name.contains('.') && d.bound_at(&r.name, r.offset) {
                            return None;
                        }
                        let candidates = lookup.resolve(d, &r.name);
                        let [id] = candidates.as_slice() else {
                            return None;
                        };
                        req.assumptions.get(id).copied()
                    });
                    if let Some(j) = dependency {
                        terms.push(json!({"start":r.offset,"end":r.offset+r.name.encode_utf16().count(),"value":format!("_root_.{}",field(&req.inputs[j],"theoremName"))}));
                    }
                }
                span["conditional"] = json!({"body":region.body_offset,"writtenName":region.name,"definition":req.definition,"dependencies":req.inputs,"terms":terms});
            } else if !removed(&d.id) {
                continue;
            }
            edits.push(span);
        }
        let mut modules = vec![];
        if req.task["proofPath"] == file {
            for condition in req.conditions {
                for r in syntax::tokens(field(condition, "type"), 0) {
                    let mut prefix = r.name.strip_prefix("_root_.").unwrap_or(&r.name);
                    while let Some((parent, _)) = prefix.rsplit_once('.') {
                        if let Some(module) = self.frozen_modules.get(prefix) {
                            modules.push(module);
                            break;
                        }
                        prefix = parent;
                    }
                }
            }
            modules.sort_unstable_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
            modules.dedup();
        }
        render::render(
            &self.problem,
            data.masked.clone(),
            decode(json!({"commands":commands,"declarations":edits,"modules":modules}))?,
        )
    }
}
