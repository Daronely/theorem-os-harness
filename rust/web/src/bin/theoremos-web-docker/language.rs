//! Stream a foreground formalization, its independent audit, or a proof explanation.
use super::*;

#[derive(Deserialize)]
struct Job {
    image: String,
    request: Value,
}

#[derive(Clone, Copy)]
pub(super) enum Role {
    Explain,
    Formalize,
}

struct Errors {
    create: &'static str,
    large: &'static str,
    cancelled: &'static str,
    timeout: &'static str,
}

impl Role {
    fn errors(self) -> Errors {
        match self {
            Self::Explain => Errors {
                create: "explanation_container_failed",
                large: "explanation_output_too_large",
                cancelled: "explanation_cancelled",
                timeout: "explanation_timeout",
            },
            Self::Formalize => Errors {
                create: "formalization_container_failed",
                large: "formalization_output_too_large",
                cancelled: "formalization_cancelled",
                timeout: "formalization_timeout",
            },
        }
    }
    fn worker(self) -> &'static str {
        match self {
            Self::Explain => "explain",
            Self::Formalize => "formalize-native",
        }
    }
}

fn create(job: &Job, role: Role, name: &str, environment: &str) -> Command {
    let memory = if environment == "mathlib" {
        "12g"
    } else {
        "4g"
    };
    let mut cmd = docker();
    cmd.args([
        "create",
        "--interactive",
        "--pull=never",
        "--name",
        name,
        "--add-host=host.docker.internal:host-gateway",
        "--log-driver=none",
        "--read-only",
        "--cap-drop=ALL",
        "--security-opt=no-new-privileges",
        "--security-opt=seccomp=unconfined",
        "--security-opt=apparmor=unconfined",
        "--security-opt=systempaths=unconfined",
        "--cpus=2",
    ])
    .args([
        format!("--memory={memory}"),
        format!("--memory-swap={memory}"),
    ])
    .args([
        "--pids-limit=512",
        "--tmpfs",
        "/work:rw,nosuid,nodev,size=67108864,uid=10001,gid=10001,mode=0700",
        "--tmpfs",
        "/tmp:rw,exec,nosuid,nodev,size=134217728,mode=1777",
        "--ulimit",
        "nofile=4096:4096",
        "--mount",
        "type=volume,destination=/var/tmp",
    ]);
    if environment == "mathlib" {
        cmd.arg("--device=/dev/fuse:/dev/fuse:rw");
    }
    cmd.args([&job.image, environment, role.worker()]);
    cmd
}

async fn execute(
    job: Job,
    name: &str,
    errors: &Errors,
    controls: &mut mpsc::Receiver<String>,
) -> Result<()> {
    send(&json!({"kind":"created"}))?;
    if control(controls).await.as_deref() != Some("start") {
        return Err(errors.cancelled);
    }
    let mut child = docker()
        .args(["start", "--attach", "--interactive", name])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|_| errors.create)?;
    let mut stdin = child.stdin.take().unwrap();
    let mut reader = BufReader::new(child.stdout.take().unwrap());
    let seconds = job.request["maxRunSeconds"].as_u64().ok_or(errors.create)?;
    let warmup = if job.request["environment"] == "mathlib" {
        1200
    } else {
        600
    };
    let timeout_ms = if seconds == 0 {
        0
    } else {
        seconds.saturating_add(warmup).saturating_mul(1000)
    };
    send(&json!({"kind":"attached","timeoutMs":timeout_ms}))?;
    let mut payload = serde_json::to_vec(&job.request).map_err(|_| errors.create)?;
    payload.push(b'\n');
    tokio::spawn(async move {
        let _ = stdin.write_all(&payload).await;
    });
    let stream = async {
        while let Some(raw) = line(&mut reader, 32 * 1024 * 1024, errors.large).await? {
            send(&json!({"kind":"worker","line":String::from_utf8_lossy(&raw)}))?;
        }
        child.wait().await.map_err(|_| errors.create)?;
        send(&json!({"kind":"value","value":null}))
    };
    tokio::select! {
        result=stream => result,
        command=control(controls) => {
            let _ = child.kill().await;
            Err(if command.as_deref()==Some("timeout"){errors.timeout}else{errors.cancelled})
        }
    }
}

pub(super) async fn run(role: Role) -> Result<()> {
    let (job, mut controls) = launch::<Job>()?;
    let errors = role.errors();
    let id = run_id(job.request["id"].as_str().unwrap_or(""))?;
    let environment = job.request["environment"].as_str().ok_or(errors.create)?;
    if !matches!(environment, "mathlib" | "standard")
        || job.image.is_empty()
        || job.image.starts_with('-')
    {
        return Err(errors.create);
    }
    let prefix = match role {
        Role::Explain => "explain",
        Role::Formalize if job.request.get("operation").is_some() => "formalize-audit",
        Role::Formalize => "formalize",
    };
    let name = format!("theoremos-{prefix}-{id}");
    let result = if ok(create(&job, role, &name, environment), 30).await {
        execute(job, &name, &errors, &mut controls).await
    } else {
        Err(errors.create)
    };
    remove(&name).await;
    result
}
