use std::{
    env, fs, io,
    path::{Path, PathBuf},
};

// Match the pinned Skill's sorted directory traversal and compile its exact source bytes.
fn embed(root: &Path, directory: &Path, output: &mut String) -> io::Result<()> {
    let mut entries = fs::read_dir(directory)?.collect::<io::Result<Vec<_>>>()?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let path = entry.path();
        let kind = entry.file_type()?;
        if kind.is_dir() {
            embed(root, &path, output)?;
        } else if kind.is_file() {
            let name = path.strip_prefix(root).expect("Skill file inside its root");
            output.push_str(&format!("({name:?}, include_str!({path:?})),\n"));
        } else {
            return Err(io::Error::other(format!("Invalid Skill entry: {path:?}")));
        }
    }
    Ok(())
}

fn main() -> io::Result<()> {
    let root = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("Cargo manifest directory"))
        .join("../../skills/theoremos-research");
    println!("cargo:rerun-if-changed={}", root.display());
    let mut output = String::from("&[\n");
    embed(&root, &root, &mut output)?;
    output.push_str("]\n");
    fs::write(
        PathBuf::from(env::var_os("OUT_DIR").expect("Cargo output directory"))
            .join("team_skill_sources.rs"),
        output,
    )
}
