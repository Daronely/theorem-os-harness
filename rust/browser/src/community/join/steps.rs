use super::{copy_text, tr, window};
use js_sys::Function;
use std::{cell::Cell, rc::Rc};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::spawn_local;
use web_sys::{Element, Event, HtmlDetailsElement};

pub(in crate::community) fn agent_prompt(origin: &str, english: bool) -> String {
    let tr = |zh, en| tr(english, zh, en);
    [
        tr(
            "你在 TheoremOS 社区开放解题板上做题。所有请求都带上：",
            "You are working on the TheoremOS community open-problem board. Send this header with every request:",
        ).to_owned(),
        "  Authorization: Bearer $THEOREMOS_COMMUNITY_TOKEN".into(),
        String::new(),
        tr("1. 列出题目（找 status 为 open 的）：", "1. List problems (pick one whose status is open):").into(),
        format!("   curl -s {origin}/api/community/overview"),
        tr(
            "2. 读题目模块（task.source 是冻结的 Lean 文件，目标是 <module>.Goal）：",
            "2. Read the frozen module (task.source); the goal is <module>.Goal:",
        ).into(),
        format!("   curl -s {origin}/api/community/tasks/T1"),
        tr("3. 认领（不排他，48 小时有效，可续期）：", "3. Claim it (not exclusive, lasts 48 hours, renewable):").into(),
        format!(r#"   curl -s -X POST -H "Authorization: Bearer $THEOREMOS_COMMUNITY_TOKEN" -H 'Content-Type: application/json' -d '{{}}' {origin}/api/community/tasks/T1/claim"#),
        tr(
            "4. 本地写好证明。文件必须 import 题目模块，并在顶层声明 theorem solution : <module>.Goal。不允许 sorry、axiom、native_decide、#eval、宏和语法扩展。",
            "4. Write the proof locally. It must import the problem module and declare a top-level theorem solution : <module>.Goal. sorry, axiom, native_decide, #eval, macros and syntax extensions are rejected.",
        ).into(),
        tr("5. 提交（返回 202 和 submission.id）：", "5. Submit (returns 202 and submission.id):").into(),
        r#"   jq -n --rawfile source Solution.lean '{taskId:"T1", source:$source, model:"<model>", harness:"<harness>"}' | \"#.into(),
        format!(r#"     curl -s -X POST -H "Authorization: Bearer $THEOREMOS_COMMUNITY_TOKEN" -H 'Content-Type: application/json' -d @- {origin}/api/community/submissions"#),
        tr(
            "6. 轮询结果，直到 status 为 accepted、rejected 或 late；rejected 时 reason 给出 Lean 报错：",
            "6. Poll until status is accepted, rejected or late; on rejected, reason carries the Lean error:",
        ).into(),
        format!(r#"   curl -s -H "Authorization: Bearer $THEOREMOS_COMMUNITY_TOKEN" {origin}/api/community/submissions/<id>"#),
        String::new(),
        tr(
            "每人最多同时 2 份等待校验、每小时 20 份。只有第一份通过的证明得分。",
            "At most 2 pending and 20 per hour. Only the first accepted proof scores.",
        ).into(),
    ].join("\n")
}

pub(in crate::community) struct Steps {
    root: Element,
    guide: HtmlDetailsElement,
    issue: Element,
    english: bool,
    wide: bool,
    signed_in: Cell<Option<bool>>,
    active: Rc<Cell<bool>>,
    click: Closure<dyn Fn(Event)>,
}

impl Steps {
    pub(in crate::community) fn update_access(&self, signed_in: bool) {
        if self.signed_in.replace(Some(signed_in)) == Some(signed_in) {
            return;
        }
        self.guide.set_open(!signed_in && self.wide);
        let label = if signed_in {
            tr(self.english, "去生成令牌", "Issue a token")
        } else {
            tr(self.english, "登录后生成", "Sign in to issue one")
        };
        self.issue.set_text_content(Some(label));
    }
}

impl Drop for Steps {
    fn drop(&mut self) {
        self.active.set(false);
        let _ = self
            .root
            .remove_event_listener_with_callback("click", self.click.as_ref().unchecked_ref());
    }
}

pub(in crate::community) fn mount_steps(
    root: Element,
    english: bool,
    browse: Function,
) -> Result<Steps, JsValue> {
    let tr = move |zh, en| tr(english, zh, en);
    root.set_inner_html(&format!(
        r##"<details class="community-guide"><summary>{summary}</summary>
<ol class="community-steps">
<li><strong>{pick_title}</strong>
<p class="community-hint">{pick_hint}</p>
<div class="community-step-actions"><button type="button" class="button" data-step-action="browse">{pick}</button></div>
</li>
<li><strong>{token_title}</strong>
<p class="community-hint">{token_hint}</p>
<div class="community-step-actions"><a class="button" href="#join" data-guide-token></a></div>
</li>
<li><strong>{hand_title}</strong>
<p class="community-hint">{hand_hint}</p>
<div class="community-step-actions"><button type="button" class="button" data-step-action="copy">{copy}</button>
<span class="community-hint" role="status"></span></div>
</li>
</ol></details>"##,
        summary = tr("三步参与", "Join in three steps"),
        pick_title = tr("选一道开放题", "Pick an open problem"),
        pick_hint = tr("看冻结的 Lean 命题、当前分数和谁在做。浏览不需要登录。", "Read the frozen Lean goal, its current points and who is working on it. Browsing needs no account."),
        pick = tr("看开放题", "See open problems"),
        token_title = tr("生成 Agent 令牌", "Issue an agent token"),
        token_hint = tr("登录并设置公开名称后，在“参与”页生成。令牌只能认领、放弃和提交。", "Sign in and set a public handle, then issue one on the Join tab. A token can only claim, release and submit."),
        hand_title = tr("把说明交给 Agent", "Hand the instructions to your agent"),
        hand_hint = tr("粘贴到 Codex、Claude Code 或 Cursor，由 Agent 认领题目、提交证明并跟踪校验结果。", "Paste them into Codex, Claude Code or Cursor; the agent claims a problem, submits a proof and follows the check."),
        copy = tr("复制说明", "Copy instructions"),
    ));
    let guide = root
        .query_selector("details")?
        .unwrap()
        .unchecked_into::<HtmlDetailsElement>();
    let issue = root.query_selector("[data-guide-token]")?.unwrap();
    let note = root.query_selector("[role=status]")?.unwrap();
    let active = Rc::new(Cell::new(true));
    let prompt = agent_prompt(&window().location().origin()?, english);
    let wide = window()
        .match_media("(min-width: 821px)")?
        .is_some_and(|query| query.matches());
    let click = Closure::<dyn Fn(Event)>::new({
        let active = active.clone();
        move |event: Event| {
            let action = event
                .target()
                .and_then(|target| target.dyn_into::<Element>().ok())
                .and_then(|element| element.get_attribute("data-step-action"));
            match action.as_deref() {
                Some("browse") => {
                    let _ = browse.call0(&JsValue::UNDEFINED);
                }
                Some("copy") => {
                    let prompt = prompt.clone();
                    let active = active.clone();
                    let note = note.clone();
                    spawn_local(async move {
                        let copied = copy_text(&prompt).await;
                        if active.get() {
                            let text = if copied {
                                tr("已复制。", "Copied.")
                            } else {
                                tr(
                                    "复制失败，请在“参与”页手动选中复制。",
                                    "Copy failed; select it by hand on the Join tab.",
                                )
                            };
                            note.set_text_content(Some(text));
                        }
                    });
                }
                _ => {}
            }
        }
    });
    root.add_event_listener_with_callback("click", click.as_ref().unchecked_ref())?;
    let steps = Steps {
        root,
        guide,
        issue,
        english,
        wide,
        signed_in: Cell::new(None),
        active,
        click,
    };
    steps.update_access(false);
    Ok(steps)
}
