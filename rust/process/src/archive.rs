use napi::{Error, Result};
use std::fs::{self, Metadata, OpenOptions, Permissions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::Path;

fn identity(stat: &Metadata) -> String {
    let ns = |seconds: i64, nanos: i64| i128::from(seconds) * 1_000_000_000 + i128::from(nanos);
    format!(
        "{}:{}:{}:{}:{}:{}",
        stat.dev(),
        stat.ino(),
        stat.size(),
        stat.mode(),
        ns(stat.mtime(), stat.mtime_nsec()),
        ns(stat.ctime(), stat.ctime_nsec())
    )
}

fn file_error(file: &Path, error: io::Error) -> Error<String> {
    // The JS boundary translates negative errno to its runtime's symbolic code.
    let code = error
        .raw_os_error()
        .map(|errno| (-errno).to_string())
        .unwrap_or_else(|| "GenericFailure".into());
    Error::new(code, format!("{error}, '{}'", file.display()))
}

#[cfg_attr(not(test), napi_derive::napi)]
pub fn read_run_archive(file: String) -> Result<String, String> {
    let path = Path::new(&file);
    let io = |e| file_error(path, e);
    let mut handle = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(io)?;
    let before = handle.metadata().map_err(io)?;
    let integrity = || Error::new("GenericFailure".into(), "math_runtime_integrity");
    if !before.is_file() || before.nlink() != 1 {
        return Err(integrity());
    }
    let expected = identity(&before);
    let mut bytes = Vec::new();
    handle.read_to_end(&mut bytes).map_err(io)?;
    let after = handle.metadata().map_err(io)?;
    let current = fs::symlink_metadata(path).map_err(io)?;
    if expected != identity(&after) || expected != identity(&current) || current.nlink() != 1 {
        return Err(integrity());
    }
    let mut text = String::from_utf8(bytes).map_err(|_| {
        Error::new(
            "ERR_ENCODING_INVALID_ENCODED_DATA".into(),
            "The encoded data was not valid for encoding utf-8",
        )
    })?;
    if text.starts_with('\u{feff}') {
        text.drain(..3);
    }
    Ok(text)
}

#[cfg_attr(not(test), napi_derive::napi)]
pub fn run_archive_matches(file: String, expected: String) -> bool {
    fs::symlink_metadata(file).is_ok_and(|stat| identity(&stat) == expected)
}

#[cfg_attr(not(test), napi_derive::napi)]
pub fn write_run_archive(file: String, canonical_json: String) -> Result<String, String> {
    let path = Path::new(&file);
    let directory = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let io = |e| file_error(path, e);
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let temporary = tempfile::Builder::new()
        .prefix(&format!("{name}."))
        .suffix(".tmp")
        .tempfile_in(directory)
        .map_err(io)?;
    // Retain an incomplete checkpoint as evidence if the write or commit fails.
    let (mut handle, temporary) = temporary.keep().map_err(|e| io(e.error))?;
    handle.write_all(canonical_json.as_bytes()).map_err(io)?;
    handle
        .set_permissions(Permissions::from_mode(0o600))
        .map_err(io)?;
    handle.sync_all().map_err(io)?;
    // Cache the inode we actually wrote. A concurrent replacement must invalidate it.
    fs::rename(&temporary, path).map_err(io)?;
    let committed = identity(&handle.metadata().map_err(io)?);
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(directory)
        .and_then(|dir| dir.sync_all())
        .map_err(io)?;
    Ok(committed)
}

#[cfg(not(test))]
#[napi_derive::napi(object)]
pub struct InspectionJournal {
    pub journal: serde_json::Value,
    pub events_json: String,
}
#[cfg(not(test))]
#[napi_derive::napi]
pub fn read_inspection_journal(
    run_id: String,
    output: Option<String>,
    batch: Option<String>,
    log: Option<String>,
) -> Result<InspectionJournal> {
    let (mut journal, bytes) = theoremos_library::inspection::journal(
        output.as_deref(),
        batch.as_deref().map(Path::new),
        log.as_deref().map(Path::new),
    )
    .map_err(Error::from_reason)?;
    let events_json = theoremos_library::inspection::indexed(&mut journal, &bytes, &run_id);
    Ok(InspectionJournal {
        journal,
        events_json,
    })
}

#[cfg(not(test))]
#[napi_derive::napi]
pub fn inspect_stored_artifacts(state_file: String, state: serde_json::Value) -> serde_json::Value {
    use theoremos_library::inspection::artifacts::{continuation, declarations};
    let file = Path::new(&state_file);
    serde_json::json!({"continuation":continuation(file,&state),"declarations":declarations(file,&state)})
}

#[cfg(not(test))]
#[napi_derive::napi]
pub fn build_contribution_flow(
    state: serde_json::Value,
    journal: Option<serde_json::Value>,
    continuation: serde_json::Value,
) -> serde_json::Value {
    theoremos_library::inspection::report::flow::build(
        &state,
        journal.as_ref().unwrap_or(&serde_json::Value::Null),
        &continuation,
    )
}

#[cfg(not(test))]
#[napi_derive::napi]
pub fn build_inspection_base(
    state: serde_json::Value,
    result: Option<serde_json::Value>,
) -> serde_json::Value {
    use theoremos_library::inspection::report::{base, details};
    let mut report = base(&state, result.as_ref().unwrap_or(&serde_json::Value::Null));
    details(&mut report, &state);
    report
}

#[cfg(not(test))]
#[napi_derive::napi]
pub fn render_inspection_report(report: serde_json::Value) -> String {
    theoremos_library::inspection::markdown::render(&report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_rename_retains_the_checkpoint_and_allows_retry() {
        let directory = tempfile::tempdir().unwrap();
        let target = directory.path().join("state.json");
        fs::create_dir(&target).unwrap();
        let file = target.to_str().unwrap().to_owned();
        let bytes = r#"{"turn":1}"#;
        assert!(write_run_archive(file.clone(), bytes.into()).is_err());
        assert!(target.is_dir());
        let retained = fs::read_dir(directory.path())
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .find(|path| path.extension().is_some_and(|ext| ext == "tmp"))
            .unwrap();
        assert_eq!(fs::read_to_string(retained).unwrap(), bytes);
        fs::remove_dir(&target).unwrap();
        let committed = write_run_archive(file.clone(), bytes.into()).unwrap();
        assert!(run_archive_matches(file.clone(), committed));
        assert_eq!(read_run_archive(file).unwrap(), bytes);
    }
}
