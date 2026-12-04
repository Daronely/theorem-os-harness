//! Declaration and open-command visibility in a full solver projection.
use crate::{
    declarations::{self, Mode, Text, whitespace},
    offsets::Offsets,
    type_query,
};
use regex::Regex;
use serde_json::{Value, json};
use std::{ops::Range, sync::LazyLock};

static SCOPED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^scoped(?-u:\b)").unwrap());
static LOCAL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+in\s*$").unwrap());

pub(crate) struct Context {
    pub namespace: String,
    pub opens: Vec<Value>,
    pub end: usize,
}

struct Scope {
    namespace: String,
    opens: Vec<Value>,
    end: usize,
}

/// Each marker consumes command-local opens. Exclude commands inside declarations and notation bodies.
pub(crate) fn contexts(
    text: &Text,
    offsets: &Offsets,
    mut excluded: Vec<Range<usize>>,
    markers: &[usize],
) -> Vec<Context> {
    excluded.sort_by_key(|span| span.start);
    let mut commands = type_query::SCOPE.captures_iter(&text.masked).peekable();
    let mut scopes = vec![Scope {
        namespace: String::new(),
        opens: vec![],
        end: text.raw.len(),
    }];
    let mut active = vec![0];
    let mut local_opens = Vec::new();
    let mut snapshots = Vec::with_capacity(markers.len());
    let mut excluded_index = 0;
    // A final sentinel closes frames whose closing end follows the last marker.
    for &marker in markers.iter().chain(std::iter::once(&usize::MAX)) {
        while let Some(command) = commands.next_if(|c| c.get(0).unwrap().start() < marker) {
            let span = command.get(0).unwrap();
            while excluded
                .get(excluded_index)
                .is_some_and(|r| r.end <= span.start())
            {
                excluded_index += 1
            }
            if excluded
                .get(excluded_index)
                .is_some_and(|r| r.start <= span.start())
            {
                continue;
            }
            let arg = command
                .get(2)
                .map(|s| text.context(s.range()))
                .unwrap_or_default();
            let arg = arg.trim_matches(whitespace);
            let current = *active.last().unwrap();
            match &command[1] {
                "namespace" | "section" | "mutual" => {
                    let mut namespace = scopes[current].namespace.clone();
                    if &command[1] == "namespace" && !arg.is_empty() {
                        if !namespace.is_empty() {
                            namespace.push('.')
                        }
                        namespace.push_str(arg);
                    }
                    active.push(scopes.len());
                    scopes.push(Scope {
                        namespace,
                        opens: vec![],
                        end: text.raw.len(),
                    });
                }
                "end" if active.len() > 1 => {
                    scopes[current].end = span.start();
                    active.pop();
                }
                "open" if !SCOPED.is_match(arg) => {
                    let local = LOCAL.find(arg);
                    let command = local.map_or(arg, |suffix| &arg[..suffix.start()]);
                    let entry = json!({"namespace":scopes[current].namespace,"command":command,
                        "startOffset":offsets.units(span.start()),"endOffset":offsets.units(span.end()),"local":local.is_some()});
                    if local.is_some() {
                        local_opens.push(entry)
                    } else {
                        scopes[current].opens.push(entry)
                    }
                }
                _ => (),
            }
        }
        if marker == usize::MAX {
            break;
        }
        let mut opens: Vec<_> = active
            .iter()
            .flat_map(|&id| scopes[id].opens.iter().cloned())
            .collect();
        opens.append(&mut local_opens);
        snapshots.push((*active.last().unwrap(), opens));
    }
    snapshots
        .into_iter()
        .map(|(id, opens)| Context {
            namespace: scopes[id].namespace.clone(),
            opens,
            end: scopes[id].end,
        })
        .collect()
}

pub fn index(source: &str) -> Vec<Value> {
    let text = Text::new(source);
    let regions = declarations::scan(source, Mode::Projection);
    let offsets = Offsets::new(source);
    let scopes = contexts(
        &text,
        &offsets,
        regions.iter().map(|r| r.start..r.end).collect(),
        &regions.iter().map(|r| r.start).collect::<Vec<_>>(),
    );
    regions.into_iter().zip(scopes).map(|(region,scope)|{
        let mut declaration=json!({"namespace":scope.namespace, "opens":scope.opens,"parametersOffset":offsets.units(region.parameters),
            "startOffset":offsets.units(region.start),"bodyOffset":offsets.units(region.body),"endOffset":offsets.units(region.end),
            "declarationType":region.declaration_type});
        if !region.name.is_empty(){
            let name=if let Some(name)=region.name.strip_prefix("_root_."){name.to_owned()}
                else if scope.namespace.is_empty(){region.name.to_owned()}else{format!("{}.{}",scope.namespace,region.name)};
            declaration["name"]=json!(region.name);
            declaration["qualifiedName"]=json!(name);
        }
        declaration
    }).collect()
}
