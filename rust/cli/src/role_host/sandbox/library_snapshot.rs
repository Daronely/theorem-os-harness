//! Project library sources presented to an independent Web audit.
use super::{Result, err};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs::{self, OpenOptions},
    io::Write,
    os::unix::fs::OpenOptionsExt,
    path::Path,
};
use theoremos_lean::image::hash;
use theoremos_library::{author::OpenRelease, io, lean_task};

pub(super) const ROOT: &str = "/opt/theoremos-library";
pub(super) const BUILD: &str = ".lake/build/lib/lean";
const CATALOG: &str = "release/catalog.json";
const RECEIPT: &str = "build-receipt.json";
const INVALID: &str = "formalization_sandbox_library_unavailable";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct BuildReceipt {
    schema: String,
    toolchain: String,
    mathlib_revision: Option<String>,
    environment_digest: String,
    catalog_digest: String,
    library: Value,
    catalog: Value,
    modules: Vec<ModuleReceipt>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ModuleReceipt {
    file: String,
    source_digest: String,
    olean_digest: String,
}

fn read(file: &Path, limit: u64) -> Result<Vec<u8>> {
    io::canonical(file)?;
    crate::edit::read(file, limit).map_err(err)
}

fn write(file: &Path, bytes: &[u8]) -> Result<()> {
    fs::create_dir_all(file.parent().unwrap()).map_err(err)?;
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o400)
        .open(file)
        .and_then(|mut file| file.write_all(bytes))
        .map_err(err)
}

pub(super) fn stage(snapshot: &Path, frozen: &Value, env: &Value) -> Result<Value> {
    stage_checked(snapshot, frozen, env).map_err(|detail| format!("{INVALID}: {detail}"))
}

fn stage_checked(snapshot: &Path, frozen: &Value, env: &Value) -> Result<Value> {
    let catalog_file = Path::new(frozen["file"].as_str().ok_or("invalid catalog path")?);
    let root = catalog_file
        .ancestors()
        .nth(2)
        .filter(|p| p.is_absolute() && p.join(CATALOG) == catalog_file)
        .ok_or("invalid library installation path")?;
    let pin = frozen["digest"].as_str().ok_or("missing catalog pin")?;
    let catalog = read(catalog_file, 128 * 1024 * 1024)?;
    if hash(&catalog) != pin {
        return Err("installed catalog digest changed".into());
    }
    let release = OpenRelease::from_text(
        catalog_file
            .to_str()
            .ok_or("invalid catalog path")?
            .to_owned(),
        std::str::from_utf8(&catalog).map_err(err)?,
        pin,
    )?;
    let manifest = release.manifest();
    let modules: Vec<_> = manifest
        .modules
        .iter()
        .map(|module| json!({"file":module.file,"digest":module.sha256}))
        .collect();
    if frozen["id"] != manifest.id
        || frozen["revision"] != manifest.revision
        || frozen["environmentDigest"] != manifest.environment_digest
        || env["dependencyDigest"] != manifest.environment_digest
        || frozen["modules"] != json!(modules)
    {
        return Err("frozen library identity changed".into());
    }

    let receipt_text = read(&root.join(RECEIPT), 2_000_000)?;
    let receipt: BuildReceipt = serde_json::from_slice(&receipt_text).map_err(err)?;
    let expected_library = json!({"id":manifest.id,"revision":manifest.revision,
        "catalogDigest":pin,"environmentDigest":manifest.environment_digest});
    if receipt.schema != "theorem-os.web-library-build.v1"
        || env["toolchain"] != receipt.toolchain
        || receipt.mathlib_revision.as_deref() != env["mathlibRevision"].as_str()
        || receipt.environment_digest != manifest.environment_digest
        || receipt.catalog_digest != pin
        || receipt.catalog != json!({"file":CATALOG,"sha256":pin})
        || receipt.library != expected_library
        || receipt.modules.len() != manifest.modules.len()
    {
        return Err("installed library build receipt changed".into());
    }
    let mut receipts: HashMap<_, _> = receipt
        .modules
        .into_iter()
        .map(|module| (module.file.clone(), module))
        .collect();
    write(&snapshot.join(CATALOG), &catalog)?;
    write(&snapshot.join(RECEIPT), &receipt_text)?;
    for (file, expected) in lean_task::bytes_for(env)? {
        let bytes = read(&root.join(&file), 2_000_000)?;
        if expected.as_str().map(str::as_bytes) != Some(&bytes) {
            return Err("installed library configuration changed".into());
        }
        write(&snapshot.join(file), &bytes)?;
    }
    for module in &manifest.modules {
        let record = receipts
            .remove(&module.file)
            .ok_or("missing library module receipt")?;
        let source = read(&root.join(&module.file), 4 * 1024 * 1024)?;
        if record.source_digest != module.sha256 || hash(&source) != module.sha256 {
            return Err("installed library module source changed".into());
        }
        let object = Path::new("release/objects").join(format!("{}.lean", module.sha256));
        if !snapshot.join(&object).try_exists().map_err(err)? {
            if read(&root.join(&object), 4 * 1024 * 1024)? != source {
                return Err("installed library source object changed".into());
            }
            write(&snapshot.join(&object), &source)?;
        }
        write(&snapshot.join(&module.file), &source)?;
        let output = Path::new(BUILD).join(Path::new(&module.file).with_extension("olean"));
        let olean = read(&root.join(&output), 128 * 1024 * 1024)?;
        if hash(&olean) != record.olean_digest {
            return Err("installed library module build output changed".into());
        }
        write(&snapshot.join(output), &olean)?;
    }
    Ok(json!({"root":ROOT,"catalogDigest":pin,"buildReceiptSha256":hash(&receipt_text)}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshots_only_the_frozen_release_and_rejects_changed_oleans() {
        let directory = tempfile::tempdir().unwrap();
        let installation = directory.path().join("installation");
        let env = lean_task::current_environment("mathlib").unwrap();
        let id = "example/audit-fixture";
        let revision = "v1";
        let file = "Submission/Library/AuditFixture.lean";
        let source = "def auditFixture : Nat := 0\n";
        let source_digest = hash(source);
        let release = theoremos_library::author::write_release(
            installation.join("release").to_str().unwrap(),
            json!({"id": id, "revision":revision,"environment":"mathlib","packs":[{
                "schema":"theorem-os.library-pack.v1","modules":[{"file":file,"source":source,
                    "origin":{"kind":"run","runId":"audit-fixture","commit":"a".repeat(40),"file":"Submission.lean"}}]
            }]}),
        )
        .unwrap();
        let catalog_digest = &release["digest"];
        let frozen = json!({"file":installation.join(CATALOG),"digest":catalog_digest,
            "id":id,"revision":revision,"environmentDigest":env["dependencyDigest"],
            "modules":[{"file":file,"digest":source_digest}]});
        for (name, contents) in lean_task::bytes_for(env).unwrap() {
            write(
                &installation.join(name),
                contents.as_str().unwrap().as_bytes(),
            )
            .unwrap();
        }
        let olean = b"isolated fixture artifact";
        let output = Path::new(BUILD).join(Path::new(file).with_extension("olean"));
        write(&installation.join(file), source.as_bytes()).unwrap();
        write(&installation.join(&output), olean).unwrap();
        write(
            &installation.join("unrelated.txt"),
            b"not part of the release",
        )
        .unwrap();
        let receipt = serde_json::to_vec(&json!({
            "schema":"theorem-os.web-library-build.v1","toolchain":env["toolchain"],
            "mathlibRevision":env["mathlibRevision"],"environmentDigest":env["dependencyDigest"],
            "catalogDigest":catalog_digest,"catalog":{"file":CATALOG,"sha256":catalog_digest},
            "library":{"id":id,"revision":revision,"catalogDigest":catalog_digest,"environmentDigest":env["dependencyDigest"]},
            "modules":[{"file":file,"sourceDigest":source_digest,"oleanDigest":hash(olean)}]
        })).unwrap();
        write(&installation.join(RECEIPT), &receipt).unwrap();

        let snapshot = directory.path().join("snapshot");
        let mounted = stage(&snapshot, &frozen, env).unwrap();
        assert_eq!(mounted["buildReceiptSha256"], hash(&receipt));
        assert_eq!(fs::read(snapshot.join(&output)).unwrap(), olean);
        assert!(!snapshot.join("unrelated.txt").exists());

        fs::remove_file(installation.join(&output)).unwrap();
        write(&installation.join(&output), b"different build output").unwrap();
        assert!(
            stage(&directory.path().join("changed"), &frozen, env)
                .unwrap_err()
                .contains("installed library module build output changed")
        );
    }
}
