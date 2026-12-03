//! Check planner specifications and proved modules before reusing them in a child task.
use crate::{author::pack, terms::re};
use std::collections::HashSet;
use theoremos_lean::declarations::{self, Mode};

fn name_char(c: char) -> bool {
    re!(r"^[\p{L}\p{M}\p{N}_']$").is_match(c.encode_utf8(&mut [0; 4]))
}
fn word(text: &str, token: regex::Match<'_>, dot_before: bool, punctuation_after: bool) -> bool {
    !text[..token.start()]
        .chars()
        .next_back()
        .is_some_and(|c| name_char(c) || dot_before && c == '.')
        && !text[token.end()..]
            .chars()
            .next()
            .is_some_and(|c| name_char(c) || punctuation_after && matches!(c, '?' | '!'))
}

pub fn inspect(
    name: &str,
    source: &str,
    modules: &HashSet<String>,
    allow_sorry: bool,
) -> Vec<String> {
    if !re!(r"^[A-Z][A-Za-z0-9]{2,47}$").is_match(name) {
        return vec!["module name must match ^[A-Z][A-Za-z0-9]{2,47}$".into()];
    }
    let limit = if allow_sorry { 128 } else { 160 } * 1024;
    if source.len() > limit {
        return vec![format!("source is larger than {limit} bytes")];
    }
    if source.bytes().any(|c| matches!(c,0..=8|11|12|14..=31|127)) {
        return vec!["source must be UTF-8 text without control characters".into()];
    }
    let mut issues = Vec::new();
    match theoremos_lean::header::header(source) {
        Ok(header) => {
            for span in header.imports {
                let import = span.name.replace(['«', '»'], "");
                let problem = if import == format!("Submission.Library.Auto.{name}") {
                    Some("the module imports itself".into())
                } else if matches!(import.split('.').next(), Some("Challenge" | "Submission"))
                    && !modules.contains(&import)
                {
                    Some(format!(
                        "import {import} is not an available library module"
                    ))
                } else {
                    None
                };
                if let Some(problem) = problem {
                    let line = 1 + source
                        .encode_utf16()
                        .take(span.start)
                        .filter(|&c| c == 10)
                        .count();
                    issues.push(format!("line {line}: {problem}"));
                }
            }
        }
        Err(_) => issues.push("the import header does not parse".into()),
    }
    let regions = declarations::scan(source, Mode::Named);
    let mut masked = declarations::masked(source);
    if allow_sorry {
        for region in regions.iter().filter(|r| r.kind == "theorem") {
            let body = &masked[region.body..region.end];
            let gaps = re!("sorry")
                .find_iter(body)
                .filter(|m| word(body, *m, false, false))
                .map(|m| region.body + m.start()..region.body + m.end())
                .collect::<Vec<_>>();
            for gap in gaps {
                masked.replace_range(gap, "     ");
            }
        }
    }
    if let Some((line, token)) = pack::forbidden(&masked) {
        issues.push(format!(
            "line {line}: {token} is not allowed{}",
            if token == "sorry" { " here" } else { "" }
        ));
    }
    if re!("_root_")
        .find_iter(&masked)
        .any(|m| word(&masked, m, false, false))
    {
        issues.push("\x60_root_\x60 is not allowed".into());
    }
    let prefix = format!("TheoremOS.Auto.{name}");
    let mut scopes: Vec<Option<&str>> = Vec::new();
    for (i, line) in masked.split('\n').enumerate() {
        let number = i + 1;
        let ns = scopes
            .iter()
            .filter_map(|v| *v)
            .collect::<Vec<_>>()
            .join(".");
        let inside = ns == prefix
            || ns
                .strip_prefix(&prefix)
                .is_some_and(|suffix| suffix.starts_with('.'));
        if let Some(c) = re!(r"^\s*(?:@\[[^\]]*\]\s*)?(?:(local|scoped)\s+)?(notation[0-9]*|infix[lr]?|prefix|postfix|macro_rules|macro|syntax|elab_rules|elab|declare_syntax_cat|initialize|builtin_initialize|register_[A-Za-z0-9_]+|attribute)(.*)$").captures(line) {
            let cmd=c.get(2).unwrap();
            if !line[cmd.end()..].chars().next().is_some_and(|c|name_char(c)||matches!(c,'?'|'!')) {
                let cmd=cmd.as_str();
                let issue=if matches!(cmd,"elab_rules"|"elab"|"declare_syntax_cat"|"initialize"|"builtin_initialize")||cmd.starts_with("register_") {Some(format!("{cmd} is not allowed in a library module"))}
                    else if cmd=="attribute" {
                        let good=re!(r"^\s*\[([^\]]*)\]").captures(&c[3]).is_some_and(|a|a[1].split(',').all(|item|re!(r"^\s*(?:local|scoped)\s").is_match(item)));
                        (!good).then(||"an attribute command must be local or scoped".into())
                    } else {c.get(1).is_none().then(||format!("{cmd} must be local or scoped"))};
                if let Some(issue)=issue {issues.push(format!("line {number}: {issue}"));}
            }
        }
        if let Some(c) = re!(
            r"^\s*(?:(?:noncomputable|public|private|meta)\s+)*(namespace|section|end|mutual)(.*)$"
        )
        .captures(line)
        {
            let cmd = c.get(1).unwrap();
            let rest = c.get(2).unwrap().as_str();
            if !rest
                .chars()
                .next()
                .is_some_and(|c| name_char(c) || matches!(c, '?' | '!'))
            {
                let cmd = cmd.as_str();
                if cmd == "mutual" {
                    if !inside {
                        issues.push(format!(
                            "line {number}: mutual blocks must be inside namespace {prefix}"
                        ));
                    }
                    scopes.push(None);
                    continue;
                }
                let written = rest.trim_matches(declarations::whitespace);
                if !written.is_empty()
                    && !re!(r"^[\p{L}_«][\p{L}\p{M}\p{N}_'?!.«»]*$").is_match(written)
                {
                    issues.push(format!(
                        "line {number}: write {cmd} commands on their own line"
                    ));
                    continue;
                }
                if cmd == "end" {
                    scopes.truncate(scopes.len().saturating_sub(written.split('.').count()));
                } else {
                    scopes.extend(
                        written.split('.').map(|part| {
                            (cmd == "namespace").then_some(part.trim_matches(['«', '»']))
                        }),
                    );
                }
                continue;
            }
        }
        if !inside && !line.trim_matches(declarations::whitespace).is_empty() && !re!(r"^\s*import\s").is_match(line) &&
            (!re!(r"^\s*(?:import\s|open\s|set_option\s|universe\s|variable\s|(?:noncomputable\s+)?section(?-u:\b)|namespace\s|end(?-u:\b)|$)").is_match(line) ||
                re!(r"theorem|lemma|def|abbrev|instance|example|opaque|structure|inductive|class|axiom|export|mutual").find_iter(line).any(|m|word(line,m,true,true))) {
            issues.push(format!("line {number}: declarations and commands must be inside namespace {prefix}"));
        }
    }
    if !regions.iter().any(|r| r.kind == "theorem") {
        issues.push("the module states no theorem or lemma".into());
    }
    let names = declarations::qualified_names(source, &regions);
    let (mut seen, mut repeated) = (HashSet::new(), Vec::new());
    for name in &names {
        let last = name.rsplit('.').next().unwrap();
        if !seen.insert(last) && !repeated.contains(&last) && repeated.len() < 8 {
            repeated.push(last);
        }
    }
    if !repeated.is_empty() {
        issues.push(format!(
            "declaration names repeat their final component: {}",
            repeated.join(", ")
        ));
    }
    let mut seen = HashSet::new();
    issues.retain(|s| seen.insert(s.clone()));
    issues.truncate(24);
    issues
}
