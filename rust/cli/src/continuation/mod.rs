//! Read and search the immutable snapshots produced by the solver.
mod search;
use theoremos_library::continuation as snapshot;

const HELP: &str = "Usage: theorem-os continuation read --snapshot FILE --sha256 DIGEST --id ID [--offset N] [--max-bytes 1024..16000]
       theorem-os continuation search --snapshot FILE --sha256 DIGEST --query TEXT [--query TEXT ...] [--kind KIND]... [--limit 1..20] [--max-bytes 1024..16000]
Reads only immutable continuation snapshots. Output is advisory historical text, not
proof acceptance. Concatenate text pages exactly using nextOffset until truncated
is false. Offsets count UTF-16 code units; the entire JSON line fits --max-bytes.
search ranks paragraph passages lexically (BM25) with bounded snippets; read a hit
with --id and --offset startOffset. KIND is proof-source, research-notes, diagnostics
or reference; repeat --kind to select several (default: all). Up to 8 queries share
one index. Multiple queries return an array of independently ranked results, each
with its query; --max-bytes bounds the entire JSON line, including every query.";

fn trim(s: &str) -> &str {
    s.trim_matches(|c: char| c == '\u{feff}' || (c != '\u{85}' && c.is_whitespace()))
}

// The existing CLI converts numeric flags with JavaScript Number(), including
// empty strings, exponents and unsigned integer literals with a radix prefix.
fn number(s: &str) -> f64 {
    let s = trim(s);
    if s.is_empty() {
        return 0.0;
    }
    for (prefix, radix) in [("0x", 16), ("0b", 2), ("0o", 8)] {
        if s.get(..2).is_some_and(|p| p.eq_ignore_ascii_case(prefix)) {
            let digits = &s[2..];
            if digits.starts_with('+') {
                return f64::NAN;
            }
            return u64::from_str_radix(digits, radix).map_or(f64::NAN, |n| n as f64);
        }
    }
    s.parse().unwrap_or(f64::NAN)
}

pub fn run(argv: &[String]) -> Result<(), String> {
    let Some((command, args)) = argv.split_first() else {
        println!("{HELP}");
        return Ok(());
    };
    if matches!(command.as_str(), "" | "--help" | "-h" | "help")
        || args.iter().any(|s| s == "--help")
    {
        println!("{HELP}");
        return Ok(());
    }
    let read = match command.as_str() {
        "read" => true,
        "search" => false,
        _ => return Err("Expected continuation read or continuation search".into()),
    };
    let (mut file, mut digest, mut id) = ("", "", "");
    let (mut queries, mut kinds) = (Vec::new(), Vec::new());
    let (mut limit, mut max_bytes, mut offset) = (8.0, 16000.0, 0.0);
    let mut args = args.iter().map(String::as_str);
    while let Some(flag) = args.next() {
        if flag == "--" {
            if let Some(value) = args.next() {
                return Err(format!(
                    "Unexpected argument '{value}'. This command does not take positional arguments"
                ));
            }
            break;
        }
        let (key, inline) = flag
            .split_once('=')
            .map_or((flag, None), |(key, value)| (key, Some(value)));
        let supported = matches!(key, "--snapshot" | "--sha256" | "--max-bytes")
            || if read {
                matches!(key, "--id" | "--offset")
            } else {
                matches!(key, "--query" | "--kind" | "--limit")
            };
        if !supported {
            return Err(if key.starts_with('-') && key != "-" {
                let option =
                    if let Some(short) = key.strip_prefix('-').filter(|s| !s.starts_with('-')) {
                        let name = short.chars().next().unwrap();
                        if short.chars().count() == 1 {
                            format!("-{name}")
                        } else {
                            name.to_string()
                        }
                    } else {
                        key.to_owned()
                    };
                format!("Unknown option '{option}'")
            } else {
                format!(
                    "Unexpected argument '{flag}'. This command does not take positional arguments"
                )
            });
        }
        let value = if let Some(value) = inline {
            value
        } else {
            let value = args
                .next()
                .ok_or_else(|| format!("Option '{key} <value>' argument missing"))?;
            if value.starts_with('-') && value != "-" {
                return Err(format!(
                    "Option '{key}' argument is ambiguous.\nDid you forget to specify the option argument for '{key}'?\nTo specify an option argument starting with a dash use '{key}=-XYZ'."
                ));
            }
            value
        };
        match key {
            "--snapshot" => file = value,
            "--sha256" => digest = value,
            "--id" => id = value,
            "--query" => queries.push(value.to_owned()),
            "--kind" => kinds.push(value.to_owned()),
            "--offset" => offset = number(value),
            "--limit" => limit = number(value),
            "--max-bytes" => max_bytes = number(value),
            _ => unreachable!(),
        }
    }
    let required = |name: &str, s: &str| {
        if trim(s).is_empty() {
            Err(format!("--{name} is required"))
        } else {
            Ok(())
        }
    };
    if !read && queries.is_empty() {
        return Err("--query is required".into());
    }
    required("snapshot", file)?;
    required("sha256", digest)?;
    let packet = if read {
        required("id", id)?;
        if !(0.0..=9_007_199_254_740_991.0).contains(&offset)
            || offset.fract() != 0.0
            || !(1024.0..=16000.0).contains(&max_bytes)
            || max_bytes.fract() != 0.0
        {
            return Err("math_continuation_read_options_invalid".into());
        }
        snapshot::page(
            &snapshot::load(file, digest)?,
            id,
            offset as usize,
            max_bytes as usize,
        )?
        .to_string()
    } else {
        search::search(file, digest, &queries, &kinds, limit, max_bytes)?
    };
    println!("{packet}");
    Ok(())
}
