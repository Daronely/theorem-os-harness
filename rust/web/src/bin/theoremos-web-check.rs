//! In-container Lean precheck entrypoint. Docker sets the current directory to the job's private writable tmpfs.
use serde::Deserialize;
use std::{
    env, fs,
    io::{self, Read},
    path::{Path, PathBuf},
    process::{Command, ExitCode},
};

#[derive(Deserialize)]
struct Module {
    file: String,
    source: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Check {
    modules: Vec<Module>,
    source: String,
    source_file: String,
    query: Option<String>,
    query_file: Option<String>,
}

fn write_source(file: &str, source: &str) -> io::Result<()> {
    if !file.ends_with(".lean")
        || file == "lakefile.lean"
        || file.encode_utf16().count() > 512
        || file.contains(['\\', '\0'])
        || file
            .split('/')
            .any(|part| part.is_empty() || part.starts_with('.') || part == "Solution.lean")
    {
        return Err(io::Error::other("web_check_source_path_invalid"));
    }
    if let Some(parent) = Path::new(file).parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(file, source)
}

fn lean(file: &str, save_module: bool, paths: &[PathBuf]) -> io::Result<u8> {
    let mut command = Command::new("lean");
    command.arg("--json");
    if !paths.is_empty() {
        command.env(
            "LEAN_PATH",
            env::join_paths(paths).map_err(io::Error::other)?,
        );
    }
    if save_module {
        command
            .arg("-o")
            .arg(Path::new(file).with_extension("olean"));
    }
    if file.starts_with('-') {
        command.arg(format!("./{file}"));
    } else {
        command.arg(file);
    }
    Ok(command
        .status()?
        .code()
        .and_then(|code| u8::try_from(code).ok())
        .unwrap_or(1))
}

fn run() -> io::Result<u8> {
    let mut args = env::args().skip(1);
    let profile = args.next();
    let mode = args.next();
    let with_files = match mode.as_deref() {
        Some("files") => true,
        Some("single") => false,
        _ => return Err(io::Error::other("web_check_mode_invalid")),
    };
    let mut paths = Vec::new();
    if with_files {
        paths.push(env::current_dir()?);
    }
    match profile.as_deref() {
        Some("standard") => {}
        Some("mathlib") => {
            paths.push("/opt/theoremos-library/.lake/build/lib/lean".into());
            let mut packages: Vec<_> = fs::read_dir("/opt/theoremos-mathlib/.lake/packages")?
                .collect::<io::Result<Vec<_>>>()?
                .into_iter()
                .map(|dir| dir.path().join(".lake/build/lib/lean"))
                .filter(|path| path.is_dir())
                .collect();
            packages.sort();
            paths.extend(packages);
        }
        _ => return Err(io::Error::other("web_check_profile_invalid")),
    }
    if !with_files {
        let mut source = String::new();
        io::stdin().read_to_string(&mut source)?;
        write_source("Submission.lean", &source)?;
        return lean(
            &env::current_dir()?
                .join("Submission.lean")
                .to_string_lossy(),
            false,
            &paths,
        );
    }
    let check: Check = serde_json::from_reader(io::stdin().lock())?;
    for module in check.modules {
        write_source(&module.file, &module.source)?;
        let status = lean(&module.file, true, &paths)?;
        if status != 0 {
            return Ok(status);
        }
    }
    write_source(&check.source_file, &check.source)?;
    let status = lean(&check.source_file, check.query.is_some(), &paths)?;
    if status != 0 {
        return Ok(status);
    }
    match (check.query, check.query_file) {
        (None, None) => Ok(0),
        (Some(query), Some(file)) => {
            write_source(&file, &query)?;
            lean(&file, false, &paths)
        }
        _ => Err(io::Error::other("web_check_query_invalid")),
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(status) => status.into(),
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
