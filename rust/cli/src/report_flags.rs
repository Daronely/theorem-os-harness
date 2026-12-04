use std::collections::HashMap;
pub(crate) type Flags<'a> = HashMap<&'a str, &'a str>;

pub(crate) fn flags<'a>(args: &'a [String], options: &[&str]) -> Result<Flags<'a>, String> {
    let mut flags = Flags::new();
    let mut args = args.iter().map(String::as_str);
    while let Some(arg) = args.next() {
        if arg == "--" && args.len() == 0 {
            break;
        }
        let opt = arg
            .strip_prefix("--")
            .ok_or_else(|| format!("Unexpected argument: {arg}"))?;
        let (key, inline) = opt
            .split_once('=')
            .map_or((opt, None), |(k, v)| (k, Some(v)));
        let value = match key {
            "help" if inline.is_none() => "true",
            _ if options.contains(&key) => match inline {
                Some(v) => v,
                None => args
                    .next()
                    .filter(|v| !v.starts_with('-') || *v == "-")
                    .ok_or_else(|| format!("--{key} requires a value"))?,
            },
            _ => return Err(format!("Unknown option: --{key}")),
        };
        if flags.insert(key, value).is_some() {
            return Err(format!("Duplicate argument: --{key}"));
        }
    }
    Ok(flags)
}
pub(crate) fn required<'a>(flags: &Flags<'a>, key: &str) -> Result<&'a str, String> {
    flags
        .get(key)
        .copied()
        .map(|s| s.trim_matches(|c: char| c == '\u{feff}' || c != '\u{85}' && c.is_whitespace()))
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("--{key} is required"))
}
