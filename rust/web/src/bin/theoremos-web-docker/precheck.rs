//! One disposable, networkless Lean check. The worker image runs its native checker on the frozen input.
use super::*;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Check {
    id: String,
    image: String,
    environment: String,
    with_files: bool,
    payload: String,
}

fn create(check: &Check, name: &str) -> Command {
    let memory = if check.environment == "mathlib" {
        "6g"
    } else {
        "2g"
    };
    let tmp_bytes = if check.with_files {
        134217728
    } else {
        16777216
    };
    let mut cmd = docker();
    cmd.args([
        "create",
        "--interactive",
        "--pull=never",
        "--name",
        name,
        "--network=none",
        "--log-driver=none",
        "--read-only",
        "--cap-drop=ALL",
        "--security-opt=no-new-privileges",
        "--cpus=2",
    ])
    .args([
        format!("--memory={memory}"),
        format!("--memory-swap={memory}"),
    ])
    .args([
        "--pids-limit=128",
        "--ulimit",
        "nofile=1024:1024",
        "--tmpfs",
    ])
    .arg(format!(
        "/tmp:rw,noexec,nosuid,nodev,size={tmp_bytes},mode=1777"
    ));
    for hidden in ["/opt/theorem-os", "/opt/runtime-state"] {
        cmd.arg("--tmpfs").arg(format!(
            "{hidden}:ro,noexec,nosuid,nodev,size=4096,mode=0555"
        ));
    }
    cmd.args([
        "--workdir",
        "/tmp",
        "--entrypoint",
        "/usr/local/libexec/theoremos-web-check",
        &check.image,
        &check.environment,
        if check.with_files { "files" } else { "single" },
    ]);
    cmd
}

async fn execute(check: Check, name: &str, controls: &mut mpsc::Receiver<String>) -> Result<()> {
    // The owner can cancel while Docker creates the container. Let the owner confirm start after creation.
    send(&json!({"kind":"created"}))?;
    if control(controls).await.as_deref() != Some("start") {
        return Ok(());
    }
    let mut child = docker()
        .args(["start", "--attach", "--interactive", name])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|_| "无法启动隔离运行环境。")?;
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = child.stdout.take().unwrap();
    tokio::spawn(async move {
        let _ = stdin.write_all(check.payload.as_bytes()).await;
    });
    let mut output = Vec::new();
    let collect = async {
        // Existing diagnostic truncation counts JS UTF-16 units, including non-ASCII Lean output.
        let mut chunk = [0_u8; 8192];
        let mut units = 0;
        let mut decoded = 0;
        loop {
            let n = stdout
                .read(&mut chunk)
                .await
                .map_err(|_| "无法读取检查结果。")?;
            if n == 0 {
                break;
            }
            output.extend_from_slice(&chunk[..n]);
            while decoded < output.len() {
                match std::str::from_utf8(&output[decoded..]) {
                    Ok(text) => {
                        units += text.encode_utf16().count();
                        decoded = output.len();
                    }
                    Err(error) => {
                        let end = decoded + error.valid_up_to();
                        units += std::str::from_utf8(&output[decoded..end])
                            .unwrap()
                            .encode_utf16()
                            .count();
                        decoded = end;
                        // Keep an incomplete final character for the next read.
                        let Some(invalid_bytes) = error.error_len() else {
                            break;
                        };
                        units += 1; // UTF-8 decoding replaces the invalid sequence with one character.
                        decoded += invalid_bytes;
                    }
                }
            }
            if units > 1024 * 1024 {
                let _ = child.kill().await;
                return Result::Ok(None);
            }
        }
        Ok(child.wait().await.map_err(|_| "无法读取检查结果。")?.code())
    };
    let budget = Duration::from_secs(if check.environment == "mathlib" {
        90
    } else {
        30
    });
    let (exit_code, timed_out) = tokio::select! {
        result = tokio::time::timeout(budget, collect) => match result {
            Ok(result) => (result?, false),
            Err(_) => {
                let _ = child.kill().await;
                (None, true)
            }
        },
        _ = control(controls) => {
            let _ = child.kill().await;
            return Ok(());
        }
    };
    send(
        &json!({"kind":"value","value":{"output":String::from_utf8_lossy(&output),"exitCode":exit_code,"timedOut":timed_out}}),
    )
}

pub(super) async fn run() -> Result<()> {
    let (check, mut controls) = launch::<Check>()?;
    let name = format!("theoremos-check-{}", run_id(&check.id)?);
    if check.image.is_empty()
        || check.image.starts_with('-')
        || !matches!(check.environment.as_str(), "standard" | "mathlib")
    {
        return Err("运行请求无效。");
    }
    let result = if ok(create(&check, &name), 30).await {
        execute(check, &name, &mut controls).await
    } else {
        Err("无法创建隔离运行环境，请检查 Docker 与 worker 镜像。")
    };
    let mut remove = docker();
    remove.args(["rm", "--force", &name]);
    ok(remove, 15).await;
    result
}
