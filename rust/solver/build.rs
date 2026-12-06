use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

fn main() {
    println!("cargo:rerun-if-env-changed=ELAN_HOME");
    println!("cargo:rerun-if-env-changed=HOME");
    println!("cargo:rustc-check-cfg=cfg(theoremos_native_proof_helpers)");
    for source in ["export", "replay"] {
        println!("cargo:rerun-if-changed=src/proof/{source}.lean");
    }
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("linux")
        || env::var("HOST") != env::var("TARGET")
    {
        return;
    }
    let Some(elan) = env::var_os("ELAN_HOME")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .or_else(|| env::home_dir().map(|home| home.join(".elan")))
    else {
        return;
    };
    let toolchain = elan.join("toolchains/leanprover--lean4---v4.36.0");
    let bin = toolchain.join("bin");
    let lean = bin.join("lean");
    let leanc = bin.join("leanc");
    println!("cargo:rerun-if-changed={}", lean.display());
    println!("cargo:rerun-if-changed={}", leanc.display());
    if !lean.is_file() || !leanc.is_file() {
        return;
    }
    let Some(version) = Command::new(&lean)
        .arg("--version")
        .output()
        .ok()
        .filter(|output| {
            output.status.success() && output.stdout.starts_with(b"Lean (version 4.36.0,")
        })
        .map(|output| output.stdout)
    else {
        return;
    };
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    for name in ["export", "replay"] {
        if let Err(error) = compile(&toolchain, &out, name) {
            println!("cargo:warning=Cannot precompile the Lean proof helpers: {error}");
            return;
        }
    }
    fs::write(out.join("proof-lean-version"), version).unwrap();
    println!("cargo:rustc-cfg=theoremos_native_proof_helpers");
}

fn compile(toolchain: &Path, out: &Path, name: &str) -> Result<(), String> {
    let source = fs::canonicalize(format!("src/proof/{name}.lean")).map_err(|e| e.to_string())?;
    let c = out.join(format!("{name}.c"));
    let executable = out.join(format!("proof-{name}"));
    let bin = toolchain.join("bin");
    let run = |command: &mut Command| {
        let output = command
            .env_remove("LEAN_PATH")
            .env_remove("LEAN_CC")
            .env("LEAN_SYSROOT", toolchain)
            .output()
            .map_err(|e| e.to_string())?;
        if output.status.success() {
            Ok(())
        } else {
            Err(format!(
                "{}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            ))
        }
    };
    run(Command::new(bin.join("lean"))
        .args(["-j1", "-c"])
        .arg(&c)
        .arg(source))?;
    // The runtime mounts the matching Lean distribution at this path.
    run(Command::new(bin.join("leanc"))
        .args([
            "-leanshared",
            "-O2",
            "-Wl,-rpath,/toolchains/elan/lib/lean",
            "-o",
        ])
        .arg(executable)
        .arg(c)
        .args([
            "-lLeanExport",
            "-lleanshared",
            "-lInit_shared",
            "-lleanshared_1",
            "-lleanshared_2",
        ]))
}
