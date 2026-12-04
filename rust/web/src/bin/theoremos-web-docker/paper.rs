//! Render one paper with the separate networkless TeX image and return its bounded output.
use super::*;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Paper {
    id: String,
    image: String,
    script: String,
    payload: String,
    max_output_bytes: u64,
    max_run_seconds: u64,
}

fn create(paper: &Paper, name: &str) -> Command {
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
        "--user",
        "10001:10001",
        "--cap-drop=ALL",
        "--security-opt=no-new-privileges",
        "--cpus=2",
        "--memory=1g",
        "--memory-swap=1g",
        "--pids-limit=128",
        "--ulimit",
        "nofile=1024:1024",
        "--env",
        "HOME=/tmp",
        "--tmpfs",
        "/work:rw,nosuid,nodev,size=67108864,uid=10001,gid=10001,mode=0700",
        "--tmpfs",
        "/tmp:rw,exec,nosuid,nodev,size=268435456,mode=1777",
        "--entrypoint",
        "sh",
        &paper.image,
        "-c",
        &paper.script,
    ]);
    cmd
}

async fn render(paper: Paper, name: &str, controls: &mut mpsc::Receiver<String>) -> Result<()> {
    send(&json!({"kind":"created"}))?;
    if control(controls).await.as_deref() != Some("start") {
        return Err("paper_pdf_cancelled");
    }
    let mut child = docker()
        .args(["start", "--attach", "--interactive", name])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|_| "paper_pdf_container_failed")?;
    let mut stdin = child.stdin.take().unwrap();
    tokio::spawn(async move {
        let _ = stdin.write_all(paper.payload.as_bytes()).await;
    });
    let mut stdout = child
        .stdout
        .take()
        .unwrap()
        .take(paper.max_output_bytes.saturating_add(1));
    let collect = async {
        let mut bytes = Vec::new();
        stdout
            .read_to_end(&mut bytes)
            .await
            .map_err(|_| "paper_pdf_container_failed")?;
        if bytes.len() as u64 > paper.max_output_bytes {
            return Err("paper_pdf_output_too_large");
        }
        let status = child
            .wait()
            .await
            .map_err(|_| "paper_pdf_container_failed")?;
        if status.code().is_some_and(|code| code != 0) {
            return Err("paper_pdf_compile_failed");
        }
        send(&json!({"kind":"value","value":String::from_utf8_lossy(&bytes)}))
    };
    tokio::select! {
        result=tokio::time::timeout(Duration::from_secs(paper.max_run_seconds),collect) => {
            result.map_err(|_|"paper_pdf_timeout")?
        }
        _=control(controls) => Err("paper_pdf_cancelled"),
    }
}

pub(super) async fn run() -> Result<()> {
    let (paper, mut controls) = launch::<Paper>()?;
    let name = format!("theoremos-paper-{}", run_id(&paper.id)?);
    if paper.image.is_empty() || paper.image.starts_with('-') {
        return Err("paper_pdf_container_failed");
    }
    let result = if ok(create(&paper, &name), 30).await {
        render(paper, &name, &mut controls).await
    } else {
        Err("paper_pdf_container_failed")
    };
    remove(&name).await;
    result
}
