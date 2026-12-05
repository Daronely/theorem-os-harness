//! Validate community inputs and check frozen Lean goals in the networkless worker.
use super::{
    ReadError,
    community::{str_field, task_number},
    prechecks::{Output, check_lean, diagnostics},
};
use rand::{RngCore, rngs::OsRng};
use regex::Regex;
use serde_json::{Value, json};
use std::{path::PathBuf, sync::LazyLock};
use theoremos_lean::{
    declarations::{self, Mode},
    header::header,
};
use tokio::sync::watch;

static FORBIDDEN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"#[a-z_]+|run_cmd|run_elab|run_meta|run_tac|elab_rules|elab|macro_rules|macro|syntax|declare_syntax_cat|notation|infixl|infixr|infix|prefix|postfix|builtin_initialize|initialize|unsafe|implemented_by|extern|axiom|native_decide|ofReduceBool|ofNat_native").unwrap()
});
static LEFT_NAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[\p{L}\p{M}\p{N}_'.?!]\z").unwrap());
static RIGHT_NAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A[\p{L}\p{M}\p{N}_'!?]").unwrap());
static COMMAND_LEFT_NAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[\p{L}\p{N}_'.]\z").unwrap());
static NAMESPACE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:namespace|section)\s+(?:_root_\.)?TheoremOSCommunity").unwrap()
});
static TASK_COMMAND: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:import|namespace|end)\s").unwrap());
static SET_OPTION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"set_option\s+(\S+)").unwrap());
static ALLOWED_OPTION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\A(?:maxHeartbeats|maxRecDepth|synthInstance\.maxHeartbeats|synthInstance\.maxSize|autoImplicit|relaxedAutoImplicit|linter\.[A-Za-z.]+|exponentiation\.threshold)\z").unwrap()
});
const UNAVAILABLE: &str = "证明校验服务暂不可用。";

fn preceded_by(pattern: &Regex, masked: &str, offset: usize) -> bool {
    masked[..offset]
        .char_indices()
        .next_back()
        .is_some_and(|(last, _)| pattern.is_match(&masked[last..offset]))
}

fn command_present(pattern: &Regex, masked: &str) -> bool {
    pattern
        .find_iter(masked)
        .any(|found| !preceded_by(&COMMAND_LEFT_NAME, masked, found.start()))
}

fn source_guard(
    source: &str,
    masked: &str,
    task_module: Option<(&str, &str)>,
) -> Result<Vec<String>, String> {
    if source
        .bytes()
        .any(|byte| matches!(byte, 0..=8 | 11 | 12 | 14..=31 | 127))
    {
        return Err("源码含有不允许的控制字符。".into());
    }
    if let Some(found) = FORBIDDEN.find_iter(masked).find(|found| {
        !preceded_by(&LEFT_NAME, masked, found.start())
            && !RIGHT_NAME.is_match(&masked[found.end()..])
    }) {
        return Err(format!("社区提交不允许使用 {}。", found.as_str()));
    }
    if task_module.is_some() {
        let regions = declarations::scan(source, Mode::Named);
        if command_present(&NAMESPACE, masked)
            || declarations::qualified_names(source, &regions)
                .iter()
                .any(|name| name.split('.').any(|part| part == "TheoremOSCommunity"))
        {
            return Err(
                "提交不能声明或进入 TheoremOSCommunity 命名空间；请在顶层写 theorem solution。"
                    .into(),
            );
        }
    }
    for captures in SET_OPTION.captures_iter(masked) {
        let offset = captures.get(0).unwrap().start();
        if !preceded_by(&COMMAND_LEFT_NAME, masked, offset)
            && !ALLOWED_OPTION.is_match(&captures[1])
        {
            return Err(format!("社区提交不允许 set_option {}。", &captures[1]));
        }
    }
    let imports = header(source)
        .map_err(|_| "社区提交包含无效的导入。".to_owned())?
        .imports;
    for import in &imports {
        let name = import.name.as_str();
        if !task_module.is_some_and(|(module, environment)| {
            name == module
                || environment == "mathlib" && (name == "Mathlib" || name.starts_with("Mathlib."))
        }) {
            return Err(format!("社区提交不允许导入 {name}。"));
        }
    }
    Ok(imports.into_iter().map(|import| import.name).collect())
}

fn trim(value: &str) -> &str {
    value.trim_matches(|ch: char| (ch.is_whitespace() && ch != '\u{85}') || ch == '\u{feff}')
}

pub(super) fn review_submission(
    module: &str,
    environment: &str,
    source: &str,
    limit: usize,
) -> Result<(), String> {
    if trim(source).is_empty() {
        return Err("提交内容为空。".into());
    }
    if source.len() > limit {
        return Err(format!("提交超过 {} KiB。", limit / 1024));
    }
    let imports = source_guard(
        source,
        &declarations::masked(source),
        Some((module, environment)),
    )?;
    if !imports.iter().any(|name| name == module) {
        return Err(format!("提交必须 import {module}。"));
    }
    let regions = declarations::scan(source, Mode::Named);
    let names = declarations::qualified_names(source, &regions);
    let mut targets = regions
        .iter()
        .zip(names)
        .filter(|(_, name)| name == "solution");
    if targets
        .next()
        .is_none_or(|(region, _)| region.kind != "theorem")
        || targets.next().is_some()
    {
        return Err("提交必须在顶层恰好声明一个 theorem solution。".into());
    }
    Ok(())
}

fn task_module(
    id: &str,
    environment: &str,
    prelude: &str,
    statement: &str,
) -> Result<Value, String> {
    for source in [prelude, statement] {
        let masked = declarations::masked(source);
        let imports = source_guard(source, &masked, None)?;
        if !imports.is_empty() || command_present(&TASK_COMMAND, &masked) {
            return Err("前置定义和陈述里不能写 import、namespace 或 end。".into());
        }
    }
    let module = format!("TheoremOSCommunity.{id}");
    let mut source = String::new();
    if environment == "mathlib" {
        source.push_str("import Mathlib\n\n");
    }
    source.push_str(&format!("namespace {module}\n\n"));
    if !trim(prelude).is_empty() {
        source.push_str(trim(prelude));
        source.push_str("\n\n");
    }
    source.push_str(&format!(
        "def Goal : Prop :=\n  {}\n\nend {module}\n",
        trim(statement).replace('\n', "\n  ")
    ));
    Ok(json!({"module":module,"file":format!("TheoremOSCommunity/{id}.lean"),"source":source}))
}

#[derive(Clone)]
pub(super) struct Checker {
    helper: PathBuf,
    image: String,
}

impl Checker {
    pub fn new(helper: PathBuf, image: String) -> Self {
        Self { helper, image }
    }

    async fn compile(&self, environment: &str, files: Value) -> Option<Output> {
        let (_keep_open, mut cancel) = watch::channel(false);
        check_lean(
            &self.helper,
            &self.image,
            environment,
            files.to_string(),
            true,
            &mut cancel,
        )
        .await
    }

    pub async fn review_task(
        &self,
        id: &str,
        environment: &str,
        prelude: &str,
        statement: &str,
    ) -> Result<Value, (u16, String)> {
        let module =
            task_module(id, environment, prelude, statement).map_err(|reason| (400, reason))?;
        let files = json!({"source":module["source"],"sourceFile":module["file"],"modules":[]});
        let result = self
            .compile(environment, files)
            .await
            .ok_or_else(|| (503, UNAVAILABLE.to_owned()))?;
        let (messages, sorries, errors) = diagnostics(&result.output);
        if result.timed_out || result.exit_code != Some(0) || sorries != 0 || errors != 0 {
            let reason = first_error(&messages).unwrap_or(if result.timed_out {
                "编译超时。"
            } else {
                "含 sorry 或编译失败。"
            });
            return Err((400, format!("题目模块没有通过编译：{reason}")));
        }
        Ok(module)
    }

    pub async fn verdict(
        &self,
        task: &Value,
        submission: &Value,
        limit: usize,
    ) -> Result<(bool, Option<String>), ReadError> {
        let id = str_field(task, "id")?;
        let module = str_field(task, "module")?;
        let environment = str_field(task, "environment")?;
        let source = str_field(submission, "source")?;
        let file = str_field(task, "file")?;
        if task_number(id).is_none()
            || module != format!("TheoremOSCommunity.{id}")
            || file != format!("TheoremOSCommunity/{id}.lean")
            || !matches!(environment, "standard" | "mathlib")
        {
            return Err(ReadError::Invalid("invalid frozen community task".into()));
        }
        if let Err(reason) = review_submission(module, environment, source, limit) {
            return Ok((false, Some(truncate(&reason))));
        }
        let mut random = [0; 16];
        OsRng
            .try_fill_bytes(&mut random)
            .map_err(|error| ReadError::Invalid(error.to_string()))?;
        let nonce = random
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        let marker = format!("THEOREMOS_CANDIDATE_TARGET_{nonce}");
        let query = include_str!("community_target.lean")
            .replace("THEOREMOS_EXPECTED_GOAL", &format!("{module}.Goal"))
            .replace("THEOREMOS_CHECK_MARKER", &marker);
        let files = json!({
            "source":source,"sourceFile":"Submission.lean",
            "modules":[{"file":file,"source":str_field(task,"source")?}],
            "query":query,"queryFile":format!("TheoremOSCandidateCheck{nonce}.lean"),
        });
        let Some(result) = self.compile(environment, files).await else {
            return Ok((false, Some("校验服务出错，请稍后重新提交。".into())));
        };
        let (messages, sorries, errors) = diagnostics(&result.output);
        if result.exit_code == Some(0)
            && !result.timed_out
            && errors == 0
            && sorries == 0
            && result.output.lines().any(|line| {
                serde_json::from_str::<Value>(line)
                    .is_ok_and(|item| item["severity"] == "information" && item["data"] == marker)
            })
        {
            return Ok((true, None));
        }
        let reason = if result.timed_out {
            "校验超时。"
        } else {
            first_error(&messages).unwrap_or(if sorries != 0 {
                "证明仍含 sorry。"
            } else {
                "证明没有通过独立校验（类型不符或依赖了不允许的公理）。"
            })
        };
        Ok((false, Some(truncate(reason))))
    }
}

fn first_error(messages: &[Value]) -> Option<&str> {
    messages.iter().find(|item| item["severity"] == "error")?["message"].as_str()
}

fn truncate(text: &str) -> String {
    let mut units = 0;
    let end = text.char_indices().find_map(|(index, ch)| {
        units += ch.len_utf16();
        (units > 1500).then_some(index)
    });
    text[..end.unwrap_or(text.len())].to_owned()
}
