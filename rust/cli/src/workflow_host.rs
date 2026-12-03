//! Start the remaining language-role workflows with the addon selected by the frozen build.
use sha2::{Digest, Sha256};
use std::{fs, os::unix::process::CommandExt, path::Path, process::Command};
use theoremos_library::io;
pub(crate) fn run(root: &Path, workflow: &str, args: &[String]) -> Result<u8, String> {
    let mut cmd = Command::new("bun");
    let mut running = fs::File::open("/proc/self/exe").map_err(|e| e.to_string())?;
    let mut sha = Sha256::new();
    std::io::copy(&mut running, &mut sha).map_err(|e| e.to_string())?;
    let launcher = serde_json::json!({
        "file": std::env::current_exe().map_err(|e| e.to_string())?,
        "sha256": format!("{:x}", sha.finalize()),
    });
    cmd.arg("--define")
        .arg(format!("__THEOREMOS_ROLE_LAUNCHER__:{launcher}"));
    // The package keeps the addon's read-only pin alongside its worker bundle.
    let pin = root.join("out/main/theoremos-process.sha256");
    if pin.try_exists().map_err(|e| e.to_string())? {
        use std::os::unix::fs::PermissionsExt;
        io::canonical(&pin)?;
        let sum = io::text(&pin, 65)?;
        let sha = sum.trim_end_matches('\n');
        if fs::metadata(&pin)
            .map_err(|e| e.to_string())?
            .permissions()
            .mode()
            & 0o222
            != 0
            || sha.len() != 64
            || !sha
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err("math_native_process_digest_invalid".into());
        }
        cmd.arg("--define")
            .arg(format!("__THEOREMOS_WORKER_PROCESS_SHA256__:\"{sha}\""));
    }
    // Match the package launcher when it supplies the default provider profile.
    if std::env::var_os("CODEX_HOME").is_none_or(|value| value.is_empty())
        && let Some(home) = std::env::home_dir()
    {
        cmd.env(
            "CODEX_HOME",
            home.join(".config/deepscientist/math-sol-codex"),
        );
    }
    let script = match workflow {
        "formalize" => "formalize.ts",
        "informalize" => "informalize.ts",
        "evaluate-formalization" => "evaluateFormalization.ts",
        _ => return Err(format!("Unknown hosted workflow: {workflow}")),
    };
    let e = cmd
        .arg(root.join("scripts/mathematics").join(script))
        .args(args)
        .exec();
    Err(format!("Cannot start the {workflow} session host: {e}"))
}
