//! Image labels used by both the public readiness response and job dispatch.
use serde::Serialize;
use serde_json::{Value, json};
use std::{process::Stdio, time::Duration};
use tokio::{io::AsyncReadExt, process::Command};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Capabilities {
    pub result: Value,
    pub worker_control: bool,
    pub rust_proof_inputs: bool,
    pub rust_proof_knowledge: bool,
    pub rust_proof_module_plans: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image_id: Option<String>,
}

pub async fn probe(image: &str) -> Capabilities {
    let labels = concat!(
        r#"{{index .Config.Labels "org.theoremos.native-agent-control"}}|"#,
        r#"{{index .Config.Labels "org.theoremos.team-profile-preferences"}}|"#,
        r#"{{index .Config.Labels "org.theoremos.team-expert-cards"}}|"#,
        r#"{{index .Config.Labels "org.theoremos.worker-control"}}|"#,
        r#"{{index .Config.Labels "org.theoremos.native-team-workflow"}}|{{.Id}}|"#,
        r#"{{index .Config.Labels "org.theoremos.rust-proof-inputs"}}"#,
    );
    let inspect = async {
        let mut child = Command::new("docker")
            .args(["image", "inspect", "--format", labels, image])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .ok()?;
        let mut bytes = Vec::new();
        child
            .stdout
            .take()?
            .take(4097)
            .read_to_end(&mut bytes)
            .await
            .ok()?;
        if bytes.len() > 4096 || !child.wait().await.ok()?.success() {
            return None;
        }
        Some(String::from_utf8_lossy(&bytes).trim().to_owned())
    };
    let meta = tokio::time::timeout(Duration::from_secs(5), inspect)
        .await
        .ok()
        .flatten();
    let ready = meta.is_some();
    let columns: Vec<_> = meta.as_deref().unwrap_or("").split('|').collect();
    let version = |index| columns.get(index) == Some(&"v1");
    let image_id = columns
        .get(5)
        .filter(|id| {
            id.strip_prefix("sha256:").is_some_and(|hash| {
                hash.len() == 64
                    && hash
                        .bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            })
        })
        .map(|id| (*id).to_owned());
    let team = version(0) && version(4) && image_id.is_some();
    let rust_proof_inputs =
        matches!(columns.get(6), Some(&("v3" | "v4" | "v5"))) && image_id.is_some();
    let rust_proof_knowledge = matches!(columns.get(6), Some(&("v4" | "v5"))) && image_id.is_some();
    let rust_proof_module_plans = columns.get(6) == Some(&"v5") && image_id.is_some();
    let mut result = json!({"ready":ready,"nativeTeam":team,"nativeTeamPreferences":team && version(1),
        "nativeTeamExpertCards":team && version(2),
        "message":if ready {"运行环境就绪"}
        else {"运行镜像尚未就绪，请先构建 theorem-os-worker 镜像。"}});
    if rust_proof_module_plans {
        result["rustProofModulePlans"] = true.into();
    }
    Capabilities {
        result,
        worker_control: version(3),
        rust_proof_inputs,
        rust_proof_knowledge,
        rust_proof_module_plans,
        image_id,
    }
}
