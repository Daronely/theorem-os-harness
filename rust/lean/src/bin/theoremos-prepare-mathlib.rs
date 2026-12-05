//! Install the pinned Mathlib sources and compiler artifacts for the worker image.
use serde::Deserialize;
use serde_json::Value;
use std::{
    env,
    error::Error,
    ffi::OsStr,
    fs, io,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::process::Command;

const ENVIRONMENT: &str = include_str!("../../../../resources/mathlib/environment.json");
type Result<T> = std::result::Result<T, Box<dyn Error>>;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Environment {
    toolchain: String,
    mathlib_revision: String,
    lakefile: String,
    manifest: Value,
}

#[derive(Deserialize)]
struct Package {
    name: String,
    rev: String,
    url: String,
}

impl Package {
    fn valid(&self) -> bool {
        let mut name = self.name.bytes();
        name.next()
            .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
            && name.all(|b| b.is_ascii_alphanumeric() || b == b'_')
            && self.rev.len() == 40
            && self
                .rev
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
            && self.url.starts_with("https://github.com/")
    }
}

struct Installation {
    root: PathBuf,
    cache: PathBuf,
}

impl Installation {
    async fn run(
        &self,
        cwd: &Path,
        program: &str,
        args: impl IntoIterator<Item = impl AsRef<OsStr>>,
    ) -> Result<()> {
        let mut command = Command::new(program);
        command
            .args(args)
            .current_dir(cwd)
            .env("LEAN_NUM_THREADS", "2")
            .env("MATHLIB_CACHE_DIR", &self.cache)
            .kill_on_drop(true);
        let status = tokio::time::timeout(Duration::from_secs(30 * 60), command.status())
            .await
            .map_err(|_| format!("Mathlib preparation timed out: {program}"))?
            .map_err(|error| format!("Mathlib preparation could not start {program}: {error}"))?;
        if !status.success() {
            return Err(format!("Mathlib preparation failed: {program}: {status}").into());
        }
        Ok(())
    }

    async fn fetch(&self, package: Package) -> Result<()> {
        let directory = self.root.join(".lake/packages").join(package.name);
        fs::create_dir_all(&directory)?;
        self.run(&directory, "git", ["init", "--quiet"]).await?;
        self.run(&directory, "git", ["remote", "add", "origin", &package.url])
            .await?;
        self.run(
            &directory,
            "git",
            [
                "-c",
                "protocol.file.allow=never",
                "fetch",
                "--depth=1",
                "origin",
                &package.rev,
            ],
        )
        .await?;
        self.run(
            &directory,
            "git",
            ["checkout", "--detach", "--quiet", "FETCH_HEAD"],
        )
        .await
    }

    async fn build(&self, inputs: Environment) -> Result<()> {
        let packages: Vec<Package> = serde_json::from_value(inputs.manifest["packages"].clone())?;
        if packages.iter().any(|package| !package.valid()) {
            return Err("Invalid pinned package.".into());
        }
        fs::create_dir_all(
            self.root
                .parent()
                .ok_or("Choose an installation directory.")?,
        )?;
        fs::create_dir(&self.root).map_err(|error| {
            if error.kind() == io::ErrorKind::AlreadyExists {
                io::Error::new(error.kind(), "Use a new Mathlib installation directory.")
            } else {
                error
            }
        })?;
        let manifest = serde_json::to_string_pretty(&inputs.manifest)? + "\n";
        let manifest_path = self.root.join("lake-manifest.json");
        fs::write(&manifest_path, &manifest)?;
        fs::write(
            self.root.join("lean-toolchain"),
            inputs.toolchain.clone() + "\n",
        )?;
        fs::write(self.root.join("lakefile.toml"), inputs.lakefile)?;
        for package in packages {
            self.fetch(package).await?;
        }
        for attempt in 1..=3 {
            if self
                .run(&self.root, "lake", ["exe", "cache", "get"])
                .await
                .is_ok()
            {
                break;
            }
            if attempt == 3 {
                eprintln!("Mathlib cache is incomplete; compiling the remaining Mathlib modules.");
            } else {
                eprintln!("Retrying Mathlib cache download ({}/3).", attempt + 1);
            }
        }
        self.run(&self.root, "lake", ["build", "Mathlib"]).await?;
        if fs::read_to_string(manifest_path)? != manifest {
            return Err("Lake changed the frozen Mathlib dependency manifest.".into());
        }
        let probe = self.root.join("MathlibProbe.lean");
        fs::write(
            &probe,
            "import Mathlib\nexample (a b : ℝ) : (a + b)^2 = a^2 + 2*a*b + b^2 := by ring\n",
        )?;
        let args = ["env", "lean", "-j", "2"].map(OsStr::new);
        self.run(
            &self.root,
            "lake",
            args.into_iter().chain([probe.as_os_str()]),
        )
        .await?;
        fs::remove_file(probe)?;
        if self.cache == self.root.join("download-cache") {
            match fs::remove_dir_all(&self.cache) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
            }
        }
        println!(
            "Installed Mathlib {} with {}.",
            inputs.mathlib_revision, inputs.toolchain
        );
        Ok(())
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let mut args = env::args_os().skip(1);
    let path = args.next();
    if args.next().is_some() {
        return Err("Usage: theoremos-prepare-mathlib [DIRECTORY]".into());
    }
    if path
        .as_deref()
        .is_some_and(|path| path == "-h" || path == "--help")
    {
        println!("Usage: theoremos-prepare-mathlib [DIRECTORY]");
        return Ok(());
    }
    let root = std::path::absolute(path.unwrap_or_else(|| "/opt/theoremos-mathlib".into()))?;
    let cache = match env::var_os("MATHLIB_CACHE_DIR").filter(|value| !value.is_empty()) {
        Some(cache) => std::path::absolute(cache)?,
        None => root.join("download-cache"),
    };
    Installation { root, cache }
        .build(serde_json::from_str(ENVIRONMENT)?)
        .await
}
