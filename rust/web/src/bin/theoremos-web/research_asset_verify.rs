//! Independent checks for publication material and its invocation examples.
use crate::{
    ReadError,
    identity::digest,
    prechecks::{self, Output},
    record_file::write_record,
};
use regex::Regex;
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::LazyLock,
};
use theoremos_lean::{
    configuration::canonical_json,
    declarations::{self, Mode},
};
use theoremos_library::{
    author::{LibraryPack, forbidden_library_token, validate_pack},
    lean_task::environment_digest,
};
use tokio::sync::watch;

type Result<T> = std::result::Result<T, ReadError>;
const INVALID: ReadError = ReadError::Http(400, "研究资产内容无效。");
const UNAVAILABLE: ReadError = ReadError::Http(503, "当前运行器不能独立检查数学库。");
static LEAN_NAME: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"[\p{L}_][\p{L}\p{M}\p{N}_'?!]*(?:\.[\p{L}_][\p{L}\p{M}\p{N}_'?!]*)*").unwrap()
});

pub(super) struct Checker {
    helper: PathBuf,
    image: String,
}

impl Checker {
    pub(super) fn new(helper: PathBuf, image: String) -> Self {
        Self { helper, image }
    }

    async fn compile(
        &self,
        environment: &str,
        payload: &Value,
        cancel: &mut watch::Receiver<bool>,
    ) -> Result<Output> {
        if *cancel.borrow() {
            return Err(UNAVAILABLE);
        }
        prechecks::check_lean(
            &self.helper,
            &self.image,
            environment,
            payload.to_string(),
            true,
            cancel,
        )
        .await
        .ok_or(UNAVAILABLE)
    }

    pub(super) async fn verify(
        &self,
        data: &Path,
        asset: &Value,
        material: Value,
        cancel: &mut watch::Receiver<bool>,
    ) -> Result<Value> {
        let pack_json = &material["pack"];
        let pack: LibraryPack = serde_json::from_value(pack_json.clone()).map_err(|_| INVALID)?;
        validate_pack(&pack).map_err(|_| INVALID)?;
        if pack.requires.as_ref().is_some_and(|rows| !rows.is_empty()) {
            return Err(ReadError::Http(
                400,
                "共享数学库必须包含完整依赖，不能引用发布包外的本地文件。",
            ));
        }
        let environment = material["environment"].as_str().ok_or(INVALID)?;
        let env_pin = environment_digest(environment)
            .filter(|pin| material["environmentDigest"] == *pin)
            .ok_or(ReadError::Http(
                409,
                "数学成果的环境摘要与平台固定环境不匹配。",
            ))?;
        let declarations = material["declarations"]
            .as_array()
            .filter(|rows| (1..=10_000).contains(&rows.len()))
            .ok_or(INVALID)?;
        if declarations.iter().any(|row| {
            row["name"].as_str().is_none_or(str::is_empty)
                || row["type"].as_str().is_none_or(str::is_empty)
                || !pack.modules.iter().any(|module| row["file"] == module.file)
        }) {
            return Err(ReadError::Http(400, "数学声明未对应到发布包模块。"));
        }
        let imports = pack
            .modules
            .iter()
            .map(|module| {
                format!(
                    "import {}",
                    module.file.trim_end_matches(".lean").replace('/', ".")
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        let modules = prechecks::modules(pack_json.clone()).map_err(|_| INVALID)?;
        let payload = json!({"source":format!("{imports}\n"),"sourceFile":"Submission.lean","modules":modules});
        let output = self.compile(environment, &payload, cancel).await?;
        let (diagnostics, sorries, errors) = prechecks::diagnostics(&output.output);
        let passed =
            output.exit_code == Some(0) && !output.timed_out && sorries == 0 && errors == 0;
        let pack_digest = digest(&canonical_json(pack_json));
        let receipt = json!({"schema":"theorem-os.research-library-check.v1","packDigest":pack_digest,
            "environment":environment,"environmentDigest":env_pin,"passed":passed,"exitCode":output.exit_code,
            "timedOut":output.timed_out,"diagnostics":diagnostics,"checkedAt":now()});
        let id = save_receipt(data, &receipt)?;
        if !passed {
            return Err(failure(
                &receipt,
                "数学库检查超时。",
                "数学库未通过独立编译，请补全源码和依赖。",
            ));
        }
        let mut verified = json!({
            "environment":environment,"environmentDigest":env_pin,"pack":pack_json,"packDigest":pack_digest,
            "declarations":declarations,"receiptRefs":[id],"source":asset["draft"]["source"],
        });
        if let Some(receipts) = material
            .get("sourceReceiptRefs")
            .filter(|value| value.as_array().is_some_and(|rows| !rows.is_empty()))
        {
            verified["sourceReceiptRefs"] = receipts.clone();
        }
        if let Some(usage) = asset["draft"].get("usage") {
            let mut seen = HashSet::new();
            let mut examples = Vec::new();
            for example in usage["examples"].as_array().ok_or(INVALID)? {
                let id = example["id"].as_str().ok_or(INVALID)?;
                if !seen.insert(id) {
                    return Err(ReadError::Http(400, "数学调用示例的编号不能重复。"));
                }
                examples.push(
                    self.verify_example(data, &verified, &modules, &imports, example, cancel)
                        .await?,
                );
            }
            verified["usage"] = json!({"conditions":usage["conditions"],"result":usage["result"],"examples":examples});
        }
        Ok(verified)
    }

    async fn verify_example(
        &self,
        data: &Path,
        material: &Value,
        modules: &Value,
        imports: &str,
        example: &Value,
        cancel: &mut watch::Receiver<bool>,
    ) -> Result<Value> {
        let id = example["id"].as_str().ok_or(INVALID)?;
        let declaration = example["declaration"].as_str().ok_or(INVALID)?;
        let kind = example["type"].as_str().ok_or(INVALID)?.trim();
        let proof = example["proof"].as_str().ok_or(INVALID)?.trim();
        if !material["declarations"]
            .as_array()
            .is_some_and(|rows| rows.iter().any(|row| row["name"] == declaration))
        {
            return Err(ReadError::Http(400, "调用示例必须选择本成果中的数学声明。"));
        }
        let target = format!("TheoremOSLibraryExample_{}", &digest(id)[..20]);
        let source = format!("{imports}\n\ntheorem {target} : {kind} := {proof}\n");
        let regions = declarations::scan(&source, Mode::Named);
        if regions.len() != 1
            || regions[0].kind != "theorem"
            || regions[0].name != target
            || forbidden_library_token(&declarations::masked(&source)).is_some()
        {
            return Err(ReadError::Http(
                400,
                "调用示例只能包含完整目标类型和证明体，不能加入其他声明、未完成证明或信任扩展。",
            ));
        }
        if !LEAN_NAME
            .find_iter(&declarations::masked(proof))
            .any(|name| {
                name.as_str().trim_start_matches("_root_.")
                    == declaration.trim_start_matches("_root_.")
            })
        {
            return Err(ReadError::Http(
                400,
                "调用示例的证明体需要使用所选声明的完整 Lean 名称。",
            ));
        }
        let nonce = std::fs::read_to_string("/proc/sys/kernel/random/uuid")?
            .trim()
            .replace('-', "");
        let marker = format!("THEOREMOS_CANDIDATE_TARGET_{nonce}");
        let query = include_str!("community_target.lean")
            .replace("\"solution\"", &format!("\"{target}\""))
            .replace("THEOREMOS_CHECK_MARKER", &marker)
            .replace("\"THEOREMOS_EXPECTED_GOAL\"", &json!(kind).to_string());
        let payload = json!({"source":source,"sourceFile":"Submission.lean","modules":modules,
            "query":query,"queryFile":format!("TheoremOSCandidateCheck{nonce}.lean")});
        let output = self
            .compile(
                material["environment"].as_str().ok_or(INVALID)?,
                &payload,
                cancel,
            )
            .await?;
        let (diagnostics, sorries, errors) = prechecks::diagnostics(&output.output);
        let passed = output.exit_code == Some(0)
            && !output.timed_out
            && sorries == 0
            && errors == 0
            && output.output.lines().any(|line| {
                serde_json::from_str::<Value>(line)
                    .is_ok_and(|row| row["severity"] == "information" && row["data"] == marker)
            });
        let receipt = json!({"schema":"theorem-os.research-library-example-check.v1","exampleId":id,
            "declaration":declaration,"sourceDigest":digest(&source),"libraryPackDigest":material["packDigest"],
            "environment":material["environment"],"environmentDigest":material["environmentDigest"],
            "checkedDeclaration":target,"passed":passed,"exitCode":output.exit_code,"timedOut":output.timed_out,
            "diagnostics":diagnostics,"checkedAt":now()});
        let id = save_receipt(data, &receipt)?;
        if !passed {
            return Err(failure(
                &receipt,
                "数学调用示例检查超时，尚未发布。",
                "数学调用示例未通过目标及证明依赖的独立检查，尚未发布。",
            ));
        }
        let mut checked = example.clone();
        checked["source"] = source.into();
        checked["sourceDigest"] = receipt["sourceDigest"].clone();
        checked["check"] = json!({"receiptId":id,"receipt":receipt});
        Ok(checked)
    }
}

fn now() -> String {
    crate::research_assets::mutations::now()
}

fn save_receipt(data: &Path, receipt: &Value) -> Result<String> {
    let id = digest(&canonical_json(receipt));
    write_record(
        &data.join("research/checks").join(format!("{id}.json")),
        receipt,
    )?;
    Ok(id)
}

fn failure(receipt: &Value, timeout: &'static str, fallback: &'static str) -> ReadError {
    if receipt["timedOut"] == true {
        return ReadError::Http(400, timeout);
    }
    let message = receipt["diagnostics"]
        .as_array()
        .and_then(|rows| rows.iter().find(|row| row["severity"] == "error"))
        .and_then(|row| row["message"].as_str());
    message.map_or(ReadError::Http(400, fallback), |message| {
        ReadError::Invalid(message.to_owned())
    })
}
