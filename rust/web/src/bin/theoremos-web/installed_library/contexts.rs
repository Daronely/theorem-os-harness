use regex::Regex;
use serde_json::{Map, Value, json};
use std::{collections::HashMap, sync::LazyLock};
use theoremos_lean::declarations::{self, Mode, Text, whitespace};

static SCOPE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^[ \t]*(?:(?:noncomputable|public|private|meta)[ \t]+)*(namespace|section|mutual|end|variable)(?:[ \t]+[^\n]*)?[ \t]*\r?$").unwrap()
});
static WHERE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?-u:\bwhere\b)").unwrap());

fn binder_continuation(line: &str) -> bool {
    line.starts_with([' ', '\t'])
        && line
            .trim_start_matches(whitespace)
            .starts_with(['(', '[', '{', '⦃'])
}

fn variable_end(masked: &str, mut end: usize) -> usize {
    for line in masked[end..]
        .strip_prefix('\n')
        .into_iter()
        .flat_map(|tail| tail.split('\n'))
    {
        if !binder_continuation(line) {
            break;
        }
        end += 1 + line.len();
    }
    end
}

fn documentation(before: &str) -> &str {
    let before = before.trim_end_matches(whitespace);
    before
        .rfind("/--")
        .and_then(|start| before.get(start + 3..)?.strip_suffix("-/"))
        .map_or("", |doc| doc.trim_matches(whitespace))
}

/// Project documentation and definitions from the already digest-checked module.
pub(super) fn declarations(source: &str, entries: &[Value]) -> Result<Value, String> {
    let mut requested = HashMap::new();
    for entry in entries {
        let name = entry["name"].as_str().ok_or("Invalid catalog entry name")?;
        requested.insert(name, entry["kind"] == "definition");
    }
    let text = Text::new(source);
    let regions = declarations::scan(source, Mode::Named);
    let names = declarations::scoped_names(source, &regions);
    let mut commands = SCOPE.captures_iter(&text.masked).peekable();
    let mut frames = vec![Vec::new()];
    let mut definitions = Map::new();
    let mut contexts = Map::new();
    for (region, (_, name)) in regions.iter().zip(names) {
        let Some(is_definition) = requested.remove(name.as_str()) else {
            continue;
        };
        while let Some(command) = commands.next_if(|c| c.get(0).unwrap().start() < region.start) {
            let span = command.get(0).unwrap();
            if regions
                .iter()
                .any(|r| (r.start..r.end).contains(&span.start()))
            {
                continue;
            }
            match &command[1] {
                "namespace" | "section" | "mutual" => frames.push(Vec::new()),
                "end" if frames.len() > 1 => {
                    frames.pop();
                }
                "variable" => {
                    let end = variable_end(&text.masked, span.end());
                    frames
                        .last_mut()
                        .unwrap()
                        .push(source[span.start()..end].trim_matches(whitespace));
                }
                _ => {}
            }
        }
        let start = source[..region.start]
            .rfind('\n')
            .map_or(0, |newline| newline + 1);
        let context = json!({
            "documentation": documentation(&source[..start]),
            "context": frames.iter().flatten().collect::<Vec<_>>(),
            "line": source[..start].bytes().filter(|&byte| byte == b'\n').count() + 1,
        });
        if is_definition {
            let body_start = WHERE
                .find(&text.masked[region.start..region.body])
                .map_or(region.body, |marker| region.start + marker.start());
            let mut definition = context.clone();
            definition["source"] = json!(source[start..region.end].trim_end_matches(whitespace));
            definition["body"] = json!(source[body_start..region.end].trim_matches(whitespace));
            definitions.insert(name.clone(), definition);
        }
        contexts.insert(name, context);
    }
    if let Some(name) = requested.keys().next() {
        return Err(format!("Declaration source is missing: {name}"));
    }
    Ok(json!({"definitions": definitions, "contexts": contexts}))
}
