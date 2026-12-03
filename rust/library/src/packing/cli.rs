use super::{Env, Input, Result, extract, io, pack, reason, upstream};
use serde_json::{Value, json};
use std::{
    collections::HashMap, fs::OpenOptions, io::Write, os::unix::fs::OpenOptionsExt, path::Path,
};

const HELP: &str = "Usage: theorem-os library-pack extract --state RUN/state.json --file Submission/Helpers.lean [--file F]
                      [--commit OID] [--into NAME] [--drop-unproved] [--base PACK] --output PACK
       theorem-os library-pack upstream --repo LEAN_REPO --commit REV --file Mathlib/X/Y.lean [--file F]
                      [--into NAME] [--base PACK] --output PACK
       theorem-os library-pack inspect PACK
Builds a theorem-os.library-pack.v1 JSON for bootstrap-lean-eval --library-pack. Modules land under Submission/Library/NAME.
extract copies owned files of a run commit (default: its canonical commit) and removes the original problem declarations,
proofs with sorry or admit (only with --drop-unproved) and every declaration that mentions a removed name.
upstream copies files of a local repository revision verbatim, renaming imports among the selected files.
Imports of a --base pack's modules are kept; --output is created and never overwritten. Without --output only the summary prints.
Lexical checks only: the bootstrap installs the modules byte-frozen and every run rechecks them in Lean before solving.";

fn receipt(command: &str, args: &[String]) -> Result<Value> {
    let mut options = HashMap::new();
    let mut args = args.iter();
    let mut positionals = Vec::new();
    let mut files = Vec::new();
    let mut drop_unproved = false;
    while let Some(flag) = args.next() {
        let (key, inline) = flag
            .split_once('=')
            .map_or((flag.as_str(), None), |(key, value)| (key, Some(value)));
        match key {
            "--drop-unproved" => {
                drop_unproved = true;
            }
            "--state" | "--repo" | "--commit" | "--into" | "--base" | "--output" | "--file" => {
                let value = inline
                    .or_else(|| {
                        args.next()
                            .map(String::as_str)
                            .filter(|v| !v.starts_with('-'))
                    })
                    .ok_or_else(|| format!("Option {key} needs a value"))?;
                if key == "--file" {
                    files.push(value.to_owned());
                } else {
                    options.insert(key, value);
                }
            }
            "--" => {
                positionals.extend(args.map(String::as_str));
                break;
            }
            _ if key.starts_with('-') => return Err(format!("Unexpected argument: {key}")),
            _ => positionals.push(flag.as_str()),
        }
    }
    if command == "inspect" {
        if positionals.len() != 1 {
            return Err("inspect takes one PACK file".into());
        }
        return pack::summary(&pack::read(positionals[0])?);
    }
    if let Some(arg) = positionals.first() {
        return Err(format!("Unexpected argument: {arg}"));
    }
    let value = |key| options.get(key).copied().filter(|s| !s.is_empty());
    let env: Env = std::env::vars().collect();
    let input = Input {
        state_file: value("--state").map(str::to_owned),
        repository: value("--repo").map(str::to_owned),
        files,
        commit: options.get("--commit").map(|s| s.to_string()),
        into: options.get("--into").map(|s| s.to_string()),
        drop_unproved,
        base: value("--base").map(pack::read).transpose()?,
        ..Default::default()
    };
    let pack = match command {
        "extract" if input.state_file.is_some() && !input.files.is_empty() => extract(input, &env)?,
        "extract" => return Err("extract requires --state and --file".into()),
        "upstream"
            if input.repository.is_some()
                && value("--commit").is_some()
                && !input.files.is_empty() =>
        {
            upstream(input, &env)?
        }
        "upstream" => return Err("upstream requires --repo, --commit and --file".into()),
        _ => return Err(format!("Unknown library-pack command: {command}")),
    };
    let mut receipt = pack::summary(&pack)?;
    if let Some(output) = value("--output") {
        let path = io::absolute(Path::new(output))?;
        let mut file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&path)
            .map_err(|e| {
                if e.kind() == std::io::ErrorKind::AlreadyExists {
                    format!("EEXIST: file already exists, open '{}'", path.display())
                } else {
                    reason(e)
                }
            })?;
        serde_json::to_writer(&mut file, &pack).map_err(reason)?;
        file.write_all(b"\n").map_err(reason)?;
        receipt["output"] = json!(path);
    } else {
        receipt["dryRun"] = json!(true);
    }
    Ok(receipt)
}
pub fn run(args: &[String]) -> Result<()> {
    let Some((command, options)) = args.split_first() else {
        println!("{HELP}");
        return Ok(());
    };
    if matches!(command.as_str(), "help" | "--help" | "-h") || options.iter().any(|a| a == "--help")
    {
        println!("{HELP}");
        return Ok(());
    }
    let packet = receipt(command, options)?;
    println!("{}", serde_json::to_string_pretty(&packet).map_err(reason)?);
    Ok(())
}
