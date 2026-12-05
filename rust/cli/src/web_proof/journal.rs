//! Stream public proof messages and keep the evidence Docker can recover after detach.
use super::observation::CatalogUpdate;
use serde_json::{Map, Value, json};
use std::{
    borrow::Cow,
    collections::HashSet,
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::Arc,
};
use theoremos_lean::image::hash;

const MAX_MESSAGE_BYTES: usize = 16 * 1024 * 1024;
const MAX_OBSERVATION_BYTES: usize = 15 * 1024 * 1024;

pub(super) struct Sink {
    web_run_id: String,
    secret: String,
    directory: Option<PathBuf>,
    references: bool,
    previous_sources: HashSet<String>,
    transitions: Vec<Value>,
    catalog_key: Option<String>,
    catalog: Option<Arc<Value>>,
    disconnected: bool,
}

impl Sink {
    pub(super) fn new(
        web_run_id: &str,
        key: &str,
        directory: Option<&Path>,
        source_refs: bool,
    ) -> Result<Self, String> {
        let directory = directory
            .map(|directory| {
                let path = fs::canonicalize(directory).map_err(|error| error.to_string())?;
                if !path.is_dir() {
                    return Err("math_web_journal_directory_invalid".to_owned());
                }
                Ok(path)
            })
            .transpose()?;
        let secret = serde_json::to_string(key).map_err(|error| error.to_string())?;
        Ok(Self {
            web_run_id: web_run_id.into(),
            secret: secret[1..secret.len() - 1].into(),
            directory,
            references: source_refs,
            previous_sources: HashSet::new(),
            transitions: Vec::new(),
            catalog_key: None,
            catalog: None,
            disconnected: false,
        })
    }

    pub(super) fn send(&mut self, message: &Value) -> Result<(), String> {
        self.send_to(message, &mut io::stdout().lock())
    }

    pub(super) fn current_catalog(&self) -> (Option<String>, Option<Arc<Value>>) {
        (self.catalog_key.clone(), self.catalog.clone())
    }

    pub(super) fn publish_catalog(&mut self, update: Option<CatalogUpdate>) -> Result<(), String> {
        let Some(CatalogUpdate {
            key,
            value,
            mut partial,
        }) = update
        else {
            return Ok(());
        };
        if let Some(catalog) = value
            && self.catalog.as_deref() != Some(&catalog)
        {
            let mut message = json!({"type":"catalog","catalog":catalog});
            let wire = encode(&message)?;
            // Rewriting source bytes would invalidate the proofs and content hashes.
            if wire.len() <= MAX_MESSAGE_BYTES
                && (self.secret.is_empty() || !wire.contains(&self.secret))
            {
                self.send(&message)?;
                self.catalog = Some(Arc::new(message["catalog"].take()));
            } else {
                partial = true;
            }
        }
        if partial {
            self.send(&json!({
                "type":"progress","event":"knowledge_capture_partial",
                "message":"部分知识材料未能归档。已保存的材料仍可查阅。"
            }))?;
        }
        self.catalog_key = Some(key);
        Ok(())
    }

    pub(super) fn capture_reply(
        &self,
        observation: Value,
        transition: Option<&Value>,
    ) -> Result<Value, String> {
        let message = json!({"type":"observation","observation":observation});
        let (public, _) = self.redacted(&message)?;
        if public["observation"]["webRunId"] != self.web_run_id {
            return Err("math_web_observation_run_changed".into());
        }
        let mut frame = standalone(&public)?;
        let fields = frame.as_object_mut().unwrap();
        fields.shift_remove("type");
        fields.insert("id".into(), "capture".into());
        fields.insert("status".into(), "captured".into());
        if let Some(transition) = transition {
            fields.insert("libraryRestart".into(), transition.clone());
        }
        if let Some(catalog) = &self.catalog {
            frame["catalog"] = catalog.as_ref().clone();
            if encode(&frame)?.len() >= MAX_MESSAGE_BYTES {
                frame.as_object_mut().unwrap().shift_remove("catalog");
            }
        }
        Ok(frame)
    }

    fn redacted<'a>(&self, message: &'a Value) -> Result<(Cow<'a, Value>, String), String> {
        let mut wire = encode(message)?;
        if self.secret.is_empty() || !wire.contains(&self.secret) {
            return Ok((Cow::Borrowed(message), wire));
        }
        wire = wire.replace(&self.secret, "[REDACTED]");
        let mut public = decode(&wire)?;
        if message["type"] == "observation" {
            let coverage = public
                .pointer_mut("/observation/coverage")
                .and_then(Value::as_object_mut)
                .ok_or("math_web_observation_invalid")?;
            coverage.insert("sources".into(), "partial".into());
            coverage.insert("checks".into(), "partial".into());
            wire = encode(&public)?;
        }
        Ok((Cow::Owned(public), wire))
    }

    fn send_to(&mut self, message: &Value, output: &mut impl Write) -> Result<(), String> {
        let (public, mut wire) = self.redacted(message)?;
        let kind = message["type"].as_str().unwrap_or_default();
        let file = match kind {
            "library_restart" => Some("transitions.json"),
            "observation" => Some("observation.json"),
            "artifact" => Some("artifact.json"),
            "catalog" => Some("catalog.json"),
            "result" | "error" => Some("terminal.json"),
            _ => None,
        };
        let mut standalone = None;
        if kind == "observation" {
            if public["observation"]["webRunId"] != self.web_run_id {
                return Err("math_web_observation_run_changed".into());
            }
            if self.references || self.directory.is_some() {
                // Redact the source first so every reference matches the public blob it resolves.
                standalone = Some(self::standalone(&public)?);
            }
        }

        if let Some((directory, file)) = self.directory.as_deref().zip(file) {
            let record = match kind {
                "library_restart" => {
                    self.transitions.push(decode(&wire)?);
                    json!({"webRunId":self.web_run_id,"messages":self.transitions})
                }
                _ => {
                    let stored = match standalone.as_ref() {
                        Some(frame) => frame.clone(),
                        None => decode(&wire)?,
                    };
                    json!({"webRunId":self.web_run_id,"messages":[stored]})
                }
            };
            let bytes = encode(&record)?;
            // A failed backup write does not suppress the live result.
            if bytes.len() <= MAX_MESSAGE_BYTES + 4095 {
                let _ = durable(directory, file, bytes.as_bytes());
            }
        }

        if self.disconnected {
            return Ok(());
        }
        let mut sources = None;
        if let Some(mut frame) = standalone.filter(|_| self.references) {
            let blobs = frame["sourceBlobs"]
                .as_object_mut()
                .ok_or("math_web_observation_source_invalid")?;
            sources = Some(blobs.keys().cloned().collect());
            blobs.retain(|digest, _| !self.previous_sources.contains(digest));
            wire = encode(&frame)?;
        }
        if wire.len() > MAX_MESSAGE_BYTES {
            return Err("math_web_worker_message_too_large".into());
        }
        wire.push('\n');
        if output
            .write_all(wire.as_bytes())
            .and_then(|()| output.flush())
            .is_err()
        {
            self.disconnected = true;
        } else if let Some(sources) = sources {
            self.previous_sources = sources;
        }
        Ok(())
    }
}

fn encode(value: &Value) -> Result<String, String> {
    serde_json::to_string(value).map_err(|error| error.to_string())
}

fn decode(text: &str) -> Result<Value, String> {
    serde_json::from_str(text).map_err(|_| "math_web_worker_message_invalid".into())
}

pub(super) fn durable(directory: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    let mut temporary = tempfile::NamedTempFile::new_in(directory)?;
    temporary.write_all(bytes)?;
    temporary.write_all(b"\n")?;
    temporary.as_file().sync_all()?;
    temporary.persist(directory.join(name))?;
    fs::File::open(directory)?.sync_all()
}

fn standalone(message: &Value) -> Result<Value, String> {
    let mut observation = message["observation"].clone();
    let mut blobs = Map::new();
    for entry in observation["sources"]
        .as_array_mut()
        .ok_or("math_web_observation_sources_invalid")?
    {
        add_source(entry, &mut blobs)?;
        if let Some(dependencies) = entry.get_mut("dependencySources") {
            for dependency in dependencies
                .as_array_mut()
                .ok_or("math_web_observation_sources_invalid")?
            {
                add_source(dependency, &mut blobs)?;
            }
        }
    }
    let frame = json!({"type":"observation","observation":observation,"sourceBlobs":blobs});
    if encode(&frame)?.len() > MAX_OBSERVATION_BYTES {
        return Err("math_web_observation_too_large".into());
    }
    Ok(frame)
}

fn add_source(entry: &mut Value, blobs: &mut Map<String, Value>) -> Result<(), String> {
    let entry = entry
        .as_object_mut()
        .ok_or("math_web_observation_source_invalid")?;
    let source = entry
        .shift_remove("source")
        .filter(Value::is_string)
        .ok_or("math_web_observation_source_invalid")?;
    let digest = hash(source.as_str().unwrap_or_default());
    entry.insert("source".into(), json!({"sha256":digest}));
    blobs.entry(digest).or_insert(source);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Detached;
    impl Write for Detached {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::ErrorKind::BrokenPipe.into())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn retained_observation_replays_redacted_sources_after_detach() {
        let journal = tempfile::tempdir().unwrap();
        let mut sink = Sink::new("web-id", "fixture-secret", Some(journal.path()), true).unwrap();
        let observation = |sequence| {
            json!({"type":"observation","observation":{
                "webRunId":"web-id","sequence":sequence,"coverage":{"sources":"recorded","checks":"recorded"},
                "sources":[{"source":"-- fixture-secret","dependencySources":[{"source":"-- fixture-secret"}]}]
            }})
        };
        let digest = hash("-- [REDACTED]");
        let decode_bytes = |bytes: &[u8]| serde_json::from_slice::<Value>(bytes).unwrap();
        let mut wire = Vec::new();
        sink.send_to(&observation(1), &mut wire).unwrap();
        assert_eq!(decode_bytes(&wire)["sourceBlobs"][&digest], "-- [REDACTED]");
        wire.clear();
        sink.send_to(&observation(2), &mut wire).unwrap();
        assert_eq!(decode_bytes(&wire)["sourceBlobs"], json!({}));
        sink.send_to(&observation(3), &mut Detached).unwrap();

        let retained = fs::read(journal.path().join("observation.json")).unwrap();
        assert!(!String::from_utf8_lossy(&retained).contains("fixture-secret"));
        let retained = decode_bytes(&retained);
        assert_eq!(retained["webRunId"], "web-id");
        let frame = &retained["messages"][0];
        assert_eq!(frame["observation"]["sequence"], 3);
        assert_eq!(frame["observation"]["coverage"]["sources"], "partial");
        assert_eq!(
            frame["observation"]["sources"][0]["source"]["sha256"],
            digest
        );
        assert_eq!(frame["sourceBlobs"][&digest], "-- [REDACTED]");

        sink.send_to(
            &json!({"type":"result","result":{"status":"evaluated_passed"}}),
            &mut wire,
        )
        .unwrap();
        let terminal = fs::read(journal.path().join("terminal.json")).unwrap();
        assert_eq!(
            decode_bytes(&terminal)["messages"][0]["result"]["status"],
            "evaluated_passed"
        );
    }

    #[test]
    fn credential_in_catalog_preserves_previous_journal() {
        let journal = tempfile::tempdir().unwrap();
        let mut sink = Sink::new("web-id", "fixture-secret", Some(journal.path()), true).unwrap();
        sink.disconnected = true;
        let record = journal.path().join("catalog.json");
        let update = |key: &str, contents: &str| {
            Some(CatalogUpdate {
                key: key.into(),
                value: Some(json!({"sources":{"digest":contents}})),
                partial: false,
            })
        };
        sink.publish_catalog(update("first", "safe source"))
            .unwrap();
        let previous = fs::read(&record).unwrap();
        sink.publish_catalog(update("second", "-- fixture-secret"))
            .unwrap();
        assert_eq!(fs::read(&record).unwrap(), previous);
        assert_eq!(
            sink.current_catalog().1.unwrap()["sources"]["digest"],
            "safe source"
        );
    }
}
