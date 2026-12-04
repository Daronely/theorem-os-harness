//! Name reservations and publication in the module pool shared by concurrent builds.
use super::{Result, inspect::validate_request, parse_record, s};
use crate::{catalog::hash, io};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    fs,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
};
use theoremos_lean::configuration::canonical_json;

pub struct Pool {
    pub directory: PathBuf,
    build_id: String,
}

fn names(directory: &Path) -> Result<Vec<String>> {
    io::canonical(directory)?;
    let entries = match fs::read_dir(directory) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
        result => result.map_err(|e| e.to_string())?,
    };
    let mut names = vec![];
    for entry in entries {
        let file = entry.map_err(|e| e.to_string())?.file_name();
        if let Some(name) = file.to_str().and_then(|s| s.strip_suffix(".json"))
            && name.as_bytes().first().is_some_and(u8::is_ascii_uppercase)
            && name.bytes().all(|b| b.is_ascii_alphanumeric())
        {
            names.push(name.to_owned());
        }
    }
    Ok(names)
}
fn owner(file: &Path) -> Option<String> {
    let value: Value = serde_json::from_str(&io::text(file, 4096).ok()?).ok()?;
    value["buildId"].as_str().map(str::to_owned)
}
impl Pool {
    pub fn for_build(directory: &Path, input: &Value) -> Result<Self> {
        let request = validate_request(directory)?.value;
        if input["requestDigest"] != hash(&canonical_json(&request)) {
            return Err("auto_library_resume_identity_changed".into());
        }
        Ok(Self {
            directory: io::resolve(Path::new(s(&request["pool"])))?,
            build_id: s(&request["buildId"]).to_owned(),
        })
    }
    pub fn ensure(&self) -> Result<()> {
        for path in [
            &self.directory,
            &self.directory.join("modules"),
            &self.directory.join("reservations"),
        ] {
            io::canonical(path)?;
            fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(path)
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }
    pub fn taken(&self) -> Result<BTreeSet<String>> {
        let mut taken = names(&self.directory.join("modules"))?
            .into_iter()
            .collect::<BTreeSet<_>>();
        let reservations = self.directory.join("reservations");
        for name in names(&reservations)? {
            if owner(&reservations.join(format!("{name}.json"))).as_ref() != Some(&self.build_id) {
                taken.insert(name);
            }
        }
        Ok(taken)
    }
    /// Caller holds pool.lock. Own reservations survive a restart.
    pub fn reserve(&self, name: &str) -> Result<bool> {
        if !(3..=48).contains(&name.len())
            || !name.as_bytes()[0].is_ascii_uppercase()
            || !name.bytes().all(|b| b.is_ascii_alphanumeric())
            || self.taken()?.iter().any(|n| n.eq_ignore_ascii_case(name))
        {
            return Ok(false);
        }
        let file = self
            .directory
            .join("reservations")
            .join(format!("{name}.json"));
        io::canonical(&file)?;
        if !file.try_exists().map_err(|e| e.to_string())? {
            super::cli::write_mode(&file, &json!({"name":name,"buildId":self.build_id}), 0o600)?;
        }
        Ok(true)
    }
    /// Caller holds pool.lock and has completed the extraction and fresh Lean check.
    pub fn publish(&self, build: &Path, input: &Value) -> Result<()> {
        let invalid = "auto_library_publication_changed";
        let module = input["module"].as_u64().ok_or(invalid)?;
        let round = input["round"].as_u64().filter(|n| *n > 0).ok_or(invalid)?;
        let file = build
            .join("modules")
            .join(module.to_string())
            .join(format!("round-{round}"))
            .join("record.json");
        io::canonical(&file)?;
        let record = parse_record(&io::text(&file, 4 << 20)?)?;
        if hash(&canonical_json(&record)) != input["recordDigest"] {
            return Err(invalid.into());
        }
        let name = s(&record["name"]);
        if record["buildId"] != self.build_id {
            return Err("auto_library_publication_changed".into());
        }
        let file = self.directory.join("modules").join(format!("{name}.json"));
        io::canonical(&file)?;
        if file.try_exists().map_err(|e| e.to_string())? {
            if io::text(&file, usize::MAX)? == canonical_json(&record) {
                return Ok(());
            }
            return Err(format!("auto_library_name_taken: {name}"));
        }
        let reservation = self
            .directory
            .join("reservations")
            .join(format!("{name}.json"));
        if owner(&reservation).as_ref() != Some(&self.build_id) {
            return Err(format!("auto_library_reservation_missing: {name}"));
        }
        super::cli::write(&file, &record)
    }
}
