//! Build a portable SquashFS seed for the worker image without mounting it.
use crate::{
    configuration::{canonical, canonical_json, configuration},
    image::{HELPER, Inventory, METADATA, content_digest, hash},
    snapshot,
};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    fs::{self, DirBuilder, OpenOptions, Permissions},
    io::{self, Write},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

type Result<T> = std::result::Result<T, String>;
const IMAGE: &str = "dependencies.squashfs";

fn err(error: io::Error) -> String {
    error.to_string()
}

fn write_readonly(path: &Path, contents: &str, mode: u32) -> Result<()> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .map_err(err)?;
    file.write_all(contents.as_bytes()).map_err(err)?;
    file.set_permissions(Permissions::from_mode(mode))
        .map_err(err)
}

fn run(command: &mut Command) -> Result<()> {
    let program = command.get_program().to_string_lossy().into_owned();
    let status = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .status()
        .map_err(|error| format!("Could not start {program}: {error}"))?;
    if !status.success() {
        return Err(format!(
            "Proof environment seed tool {program} failed: {status}"
        ));
    }
    Ok(())
}

fn list_extracted(root: &Path, relative: &Path, paths: &mut BTreeSet<PathBuf>) -> Result<()> {
    for entry in fs::read_dir(root.join(relative)).map_err(err)? {
        let entry = entry.map_err(err)?;
        let path = relative.join(entry.file_name());
        let kind = entry.file_type().map_err(err)?;
        if kind.is_dir() {
            list_extracted(root, &path, paths)?;
        } else if kind.is_file() {
            paths.insert(path);
        } else {
            return Err("Proof environment seed contains an unexpected path kind.".into());
        }
    }
    Ok(())
}

fn verify_extracted(
    root: &Path,
    inventory: &Inventory,
    files: &[Value],
    metadata: &str,
    buffer: &mut [u8],
) -> Result<()> {
    let expected = inventory
        .inputs
        .iter()
        .map(|file| file.relative.clone())
        .chain([PathBuf::from(METADATA)])
        .collect();
    let mut paths = BTreeSet::new();
    list_extracted(root, Path::new(""), &mut paths)?;
    if paths != expected {
        return Err("Proof environment seed input set differs from the authorized source.".into());
    }
    for (input, file) in inventory.inputs.iter().zip(files) {
        let actual =
            snapshot::copy_file(&root.join(&input.relative), None, buffer, &mut || Ok(()))?;
        let mode = 0o400 | (file["mode"].as_u64().unwrap() & 0o111);
        if actual["digest"] != file["digest"] || actual["mode"] != mode {
            return Err(format!(
                "Proof environment seed bytes or permissions differ for {}.",
                input.relative.display()
            ));
        }
    }
    let actual = snapshot::copy_file(&root.join(METADATA), None, buffer, &mut || Ok(()))?;
    if actual["digest"] != hash(metadata) || actual["mode"] != 0o400 {
        return Err("Proof environment seed metadata changed.".into());
    }
    Ok(())
}

fn publish(output: &Path, image: &Path, seed: &Value) -> Result<()> {
    canonical(output)?;
    DirBuilder::new().mode(0o700).create(output).map_err(err)?;
    let result = (|| -> Result<()> {
        fs::set_permissions(image, Permissions::from_mode(0o444)).map_err(err)?;
        fs::rename(image, output.join(IMAGE)).map_err(err)?;
        write_readonly(
            &output.join("manifest.json"),
            &format!("{}\n", canonical_json(seed)),
            0o444,
        )?;
        fs::set_permissions(output, Permissions::from_mode(0o555)).map_err(err)
    })();
    if let Err(error) = result {
        fs::remove_dir_all(output)
            .map_err(|cleanup| format!("{error}; could not remove incomplete seed: {cleanup}"))?;
        return Err(error);
    }
    Ok(())
}

pub fn build(
    project: &Path,
    packages: &Path,
    output: &Path,
    sources_only: bool,
    progress: impl Fn(&str),
) -> Result<Value> {
    for path in [project, packages, output] {
        canonical(path)?;
        path.to_str().ok_or("math_path_invalid")?;
    }
    if !project.is_dir() || !packages.is_dir() {
        return Err("The project and package roots must be directories.".into());
    }
    if output.starts_with(packages) {
        return Err("Proof environment seed output overlaps dependencies.".into());
    }
    match output.symlink_metadata() {
        Ok(_) => return Err("Use a new proof environment seed directory.".into()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(err(error)),
    }

    progress("enumerating_dependencies");
    let inventory = Inventory::capture(project, packages, sources_only, HELPER, &mut || Ok(()))?;
    let parent = output.parent().ok_or("Missing seed output parent.")?;
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(parent)
        .map_err(err)?;
    canonical(parent)?;
    let temporary = tempfile::Builder::new()
        .prefix("proof-environment-seed-")
        .tempdir_in(parent)
        .map_err(err)?;
    let source = temporary.path().join("packages");
    let extracted = temporary.path().join("extracted");
    let image = temporary.path().join(IMAGE);
    DirBuilder::new().mode(0o700).create(&source).map_err(err)?;
    let mut buffer = vec![0; 1 << 20];

    progress("copying_dependencies");
    let mut files = Vec::with_capacity(inventory.inputs.len());
    for input in &inventory.inputs {
        let mut file = snapshot::copy_file(
            &input.source,
            Some(&source.join(&input.relative)),
            &mut buffer,
            &mut || Ok(()),
        )?;
        file["path"] = json!(input.relative);
        files.push(file);
    }
    let bytes: u64 = files
        .iter()
        .map(|file| file["bytes"].as_u64().unwrap())
        .sum();
    let mut metadata = json!({
        "schema": "deepscientist.math.proof-environment-inputs.v1",
        "sourceCacheRoot": packages,
        "config": inventory.config,
        "sourceIdentity": content_digest(&files)?,
        "stats": {"files": files.len(), "bytes": bytes, "publications": 1},
    });
    if sources_only {
        metadata["contents"] = "sources".into();
    }
    let encoded = canonical_json(&metadata);
    write_readonly(&source.join(METADATA), &encoded, 0o400)?;

    progress("building_image");
    run(Command::new("mksquashfs").args([&source, &image]).args([
        "-noappend",
        "-quiet",
        "-no-progress",
        "-processors",
        "2",
        "-mem",
        "128M",
        "-comp",
        "lz4",
    ]))?;
    // Free the staging copy before extracting another full package tree.
    fs::remove_dir_all(source).map_err(err)?;

    progress("verifying_image");
    run(Command::new("unsquashfs")
        .args(["-no-progress", "-processors", "2", "-d"])
        .args([&extracted, &image]))?;
    verify_extracted(&extracted, &inventory, &files, &encoded, &mut buffer)?;
    fs::remove_dir_all(extracted).map_err(err)?;

    progress("verifying_source");
    let fresh = snapshot::inputs(packages, sources_only, &mut || Ok(()))?;
    if json!(fresh) != json!(inventory.inputs) {
        return Err("Proof environment dependency set changed during seed creation.".into());
    }
    for (input, original) in fresh.iter().zip(&files) {
        let current = snapshot::copy_file(&input.source, None, &mut buffer, &mut || Ok(()))?;
        if current["digest"] != original["digest"] || current["identity"] != original["identity"] {
            return Err("Proof environment dependency changed during seed creation.".into());
        }
    }
    if configuration(project)? != inventory.config {
        return Err("Proof environment configuration changed during seed creation.".into());
    }
    let image_snapshot = snapshot::copy_file(&image, None, &mut buffer, &mut || Ok(()))?;
    let seed = json!({
        "schema": "deepscientist.math.proof-environment-seed.v1",
        "helperSha256": hash(HELPER),
        "imageName": IMAGE,
        "imageSha256": image_snapshot["digest"],
        "imageBytes": image_snapshot["bytes"],
        "metadata": metadata,
    });
    publish(output, &image, &seed)?;
    Ok(seed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image::seed::read;

    #[test]
    fn native_reader_accepts_both_seed_variants() {
        if ["mksquashfs", "unsquashfs"]
            .iter()
            .any(|tool| Command::new(tool).arg("-version").output().is_err())
        {
            eprintln!("Skipping seed fixture without squashfs-tools.");
            return;
        }
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path().canonicalize().unwrap();
        let project = root.join("project");
        let packages = root.join("packages");
        fs::create_dir(&project).unwrap();
        fs::write(project.join("lakefile.toml"), "name = 'seed_fixture'\n").unwrap();
        fs::create_dir_all(packages.join("example/.lake/build")).unwrap();
        fs::write(
            packages.join("example/Test.lean"),
            "example : True := by trivial",
        )
        .unwrap();
        fs::write(packages.join("example/.lake/build/Test.olean"), b"fixture").unwrap();
        let config = configuration(&project).unwrap();
        for (contents, sources_only, count) in [("complete", false, 2), ("sources", true, 1)] {
            let output = root.join(contents);
            let seed = build(&project, &packages, &output, sources_only, |_| {}).unwrap();
            let saved = read(
                &output.join("manifest.json"),
                &hash(HELPER),
                &config,
                contents,
            )
            .unwrap()
            .unwrap();
            fs::set_permissions(&output, Permissions::from_mode(0o700)).unwrap();
            assert_eq!(saved["metadata"], seed["metadata"]);
            assert_eq!(saved["metadata"]["stats"]["files"], count);
            assert_eq!(saved["imagePath"], json!(output.join(IMAGE)));
        }
        temporary.close().unwrap();
    }
}
