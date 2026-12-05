use super::{Exercise, Instruction, Panel, Route, model::NOTE_LIMIT};
use crate::archive_markup::{escape_html as esc, icon};
use js_sys::Date;
use std::fmt::Write;
use wasm_bindgen::JsValue;
use web_sys::Document;

impl Exercise {
    pub(super) fn mount_shell(&self, document: &Document) {
        let t = |zh, en| self.t(zh, en);
        let lang = t("zh", "en");
        document
            .document_element()
            .unwrap()
            .set_attribute("lang", t("zh-CN", "en"))
            .unwrap();
        document.set_title(t("研究演练 · TheoremOS", "Research exercise · TheoremOS"));
        for (selector, label, href) in [
            (
                "[data-practice-home]",
                t("打开工作台", "Open the workbench"),
                format!("./?lang={lang}"),
            ),
            (
                "[data-practice-language]",
                t("English", "中文"),
                format!("practice.html?lang={}", t("en", "zh")),
            ),
            (
                ".skip-link",
                t("跳到主要内容", "Skip to main content"),
                "#main".to_owned(),
            ),
        ] {
            if let Ok(Some(link)) = document.query_selector(selector) {
                link.set_text_content(Some(label));
                let _ = link.set_attribute("href", &href);
            }
        }
        self.root.set_inner_html(&format!(
            r#"<article class="research-practice" data-research-practice>
              <div class="practice-heading"><div><h1>{heading}</h1><p>{intro}</p></div></div>
              <div class="practice-notice">{play}<p><strong>{key}</strong> {notice}</p></div>
              <section class="practice-problem" aria-labelledby="practice-problem-title">
                <h2 id="practice-problem-title">{problem}</h2><p>{description}</p>
                <div class="practice-targets">
                  <div><code>Tutorial.add_zero</code> {right}</div>
                  <div><code>Tutorial.zero_add</code> {left}</div>
                </div>
              </section>
              <nav class="practice-roadmap" aria-label="{route}"></nav>
              <div class="practice-content"></div>
              <section class="practice-history" aria-labelledby="practice-history-title">
                <h2 id="practice-history-title">{history}</h2><p>{history_description}</p>
                <div id="practice-history-record"></div>
                <div class="practice-actions">
                  <button type="button" class="button" data-practice-download>{download_icon} {download}</button>
                  <button type="button" class="text-button" data-practice-reset>{reset_icon} {reset}</button>
                </div>
                <p id="practice-storage-error" role="alert" hidden>{storage_error}</p>
              </section>
              <p class="practice-announcement" role="status" aria-live="polite"></p>
            </article>"#,
            heading = t("亲手走完一次研究", "Make the research decisions"),
            intro = t("改计划、给指导，再对照证明路线和检查依据。", "Change a plan, give guidance, then connect the proof route to its evidence."),
            play = icon("play"),
            key = t("无需 Key。", "No API key needed."),
            notice = t("选择会切换研究路线，并显示对应的检查回执。", "Choices switch the research route and show the matching receipts."),
            problem = t("自然数加零", "Adding zero to a natural number"),
            description = t("对任意自然数 n，左右加零都不改变结果。两个目标都属于原题。", "For every natural number n, adding zero on either side leaves n unchanged. Both goals belong to the original problem."),
            right = formula("n + 0 = n"),
            left = formula("0 + n = n"),
            route = t("交互研究路线", "Interactive research route"),
            history = t("我的练习记录", "My exercise record"),
            history_description = t("练习仅保存在此浏览器；不会进入真实研究、Library 或账号通知。", "The exercise stays in this browser. It does not create a real research run, a Library asset or an account notification."),
            download_icon = icon("download"),
            download = t("下载练习记录", "Download exercise record"),
            reset_icon = icon("rotate-ccw"),
            reset = t("重新练习", "Start again"),
            storage_error = t("浏览器未允许保存，当前练习仍可继续。离开前可下载记录。", "Browser storage is unavailable. You can continue and download the record before leaving."),
        ));
    }

    pub(super) fn roadmap(&self) -> String {
        let t = |zh, en| self.t(zh, en);
        let approved = self.state.approved();
        let repaired = self.state.repaired();
        let direct = self.state.plan.route == Route::Direct;
        let revision = format!("v{}", self.state.revision);
        let (right_title, right_detail, path) = if direct {
            (
                t("查看首次尝试", "Inspect the first attempt"),
                t("两个目标尝试 rfl", "Try rfl on both goals"),
                t(
                    "当前路线：检查两个 rfl 候选，保留已通过部分，再依据诊断修复。",
                    "Current route: inspect both rfl candidates, keep the valid part, then repair the failed goal.",
                ),
            )
        } else {
            (
                t("先证明右加零", "Prove right addition first"),
                "n + 0 = n",
                t(
                    "当前路线：先保留右加零的结果，再修复左加零，最后核对完整原题。",
                    "Current route: keep the right-addition result, repair left addition, then inspect whole-problem verification.",
                ),
            )
        };
        let nodes = [
            (
                Panel::Plan,
                t("确认研究计划", "Review the plan"),
                revision.as_str(),
                false,
            ),
            (Panel::Right, right_title, right_detail, !approved),
            (
                Panel::Left,
                t("指导左加零修复", "Guide the left-addition repair"),
                if repaired {
                    "exact Nat.zero_add n"
                } else {
                    "0 + n = n"
                },
                !approved,
            ),
            (
                Panel::Evidence,
                t("查看检查回执", "Read the check receipts"),
                t("完整原题 · 两个目标", "Whole problem · Both goals"),
                !repaired,
            ),
        ];
        let mut html = String::from("<ol>");
        for (node, title, detail, inactive) in nodes {
            let current = if node == self.panel {
                r#" aria-current="step""#
            } else {
                ""
            };
            write!(html, r#"<li><button type="button" data-practice-node="{}"{}{}><span>{title}</span><small>{detail}</small></button></li>"#,
                node.id(), disabled(inactive), current).unwrap();
        }
        write!(html, "</ol><p>{path}</p>").unwrap();
        html
    }

    pub(super) fn panel_markup(&self) -> String {
        let (title, contents) = match self.panel {
            Panel::Plan => (
                self.t("这条路线怎样推进", "Choose how to approach the problem"),
                self.plan(),
            ),
            Panel::Right => (
                self.t("同一种写法，两个结果", "One tactic, two different results"),
                self.right(),
            ),
            Panel::Left => (
                self.t("你的指导会改变哪一步", "See what your guidance changes"),
                self.left(),
            ),
            Panel::Evidence => (
                self.t("核对检查回执", "Read the check receipts"),
                self.evidence(),
            ),
        };
        let id = self.panel.id();
        format!(
            r#"<section aria-labelledby="practice-{id}-title"><h2 tabindex="-1" id="practice-{id}-title">{title}</h2>{contents}</section>"#
        )
    }

    fn plan(&self) -> String {
        let t = |zh, en| self.t(zh, en);
        let revision = self.state.revision;
        let approval = match (self.english, self.state.approved()) {
            (false, false) => format!("批准计划 v{revision}"),
            (false, true) => format!("已批准 v{revision}"),
            (true, false) => format!("Approve plan v{revision}"),
            (true, true) => format!("v{revision} approved"),
        };
        format!(
            r#"<form id="practice-plan-form">
              <fieldset class="practice-options">
                <legend>{legend}</legend>
                <label><input type="radio" name="practice-route" value="direct"{direct_checked}><span><strong>{direct_title}</strong><span>{direct_desc}</span></span></label>
                <label><input type="radio" name="practice-route" value="split"{split_checked}><span><strong>{split_title}</strong><span>{split_desc}</span></span></label>
              </fieldset>
              <label class="practice-field" for="practice-plan-note">{note}<textarea id="practice-plan-note" rows="2" maxlength="{NOTE_LIMIT}" placeholder="{placeholder}"></textarea></label>
              <div class="practice-actions">
                <button type="submit" class="button" data-practice-save-plan>{save}</button>
                <button type="button" class="button primary" data-practice-approve>{approval}</button>
              </div>
              <p id="practice-unsaved-plan" class="practice-hint" hidden>{hint}</p>
            </form>
            <p class="practice-hint">{policy}</p>"#,
            legend = t("选择计划", "Choose a plan"),
            direct_checked = checked(self.draft.route == Route::Direct),
            direct_title = t("先看直接尝试", "Inspect a direct attempt"),
            direct_desc = t(
                "对两个目标先尝试 rfl，根据检查结果决定修复。",
                "Try rfl on both goals, then decide on a repair from the check results."
            ),
            split_checked = checked(self.draft.route == Route::Split),
            split_title = t("分开处理两个目标", "Handle the goals separately"),
            split_desc = t(
                "先检查 n + 0 = n，再把注意力放到 0 + n = n。",
                "Check n + 0 = n first, then focus on 0 + n = n."
            ),
            note = t(
                "计划备注（随练习保存）",
                "Plan note (saved with the exercise)"
            ),
            placeholder = t(
                "例如：保留已经检查的右加零，左加零优先查标准库。",
                "For example: keep the right-addition result and look for a standard-library lemma for left addition."
            ),
            save = t("保存计划修改", "Save plan changes"),
            hint = t(
                "请先保存修改，再批准这一版计划。",
                "Save your changes before approving this version."
            ),
            policy = t(
                "修改已批准的计划后，需要重新批准；后续指导与回执会绑定到新版本。",
                "Changing an approved plan requires a new approval. Subsequent guidance and receipt references belong to that version."
            ),
        )
    }

    fn right(&self) -> String {
        let t = |zh, en| self.t(zh, en);
        format!(
            r#"<div class="practice-deductions">
              <div><h3><code>n + 0 = n</code></h3><p>{right}</p></div>
              <div><h3><code>0 + n = n</code></h3><p>{left}</p></div>
            </div>
            {source}
            <button type="button" class="button primary" data-practice-next>{next} {arrow}</button>"#,
            right = t(
                "自然数加法对第二个参数递归定义；第二项是零时，表达式按定义化简为 n，因此 rfl 可以完成目标。",
                "Natural-number addition recurses on its second argument. With zero as that argument, the expression reduces to n, so rfl closes the goal."
            ),
            left = t(
                "这里第二项是任意 n，不能直接按定义化简。rfl 无法完成这个目标，需要已有引理或归纳证明。",
                "Here the second argument is an arbitrary n, so definition reduction alone does not close the goal. rfl cannot finish it; a lemma or induction is needed."
            ),
            source = source(
                t("查看失败的候选", "Inspect the failed candidate"),
                &self.recording.failed,
                false
            ),
            next = t("给出修复指导", "Give repair guidance"),
            arrow = icon("arrow-right"),
        )
    }

    fn left(&self) -> String {
        let t = |zh, en| self.t(zh, en);
        let revision = self.state.revision;
        let intro = if self.english {
            format!(
                "Plan v{revision} keeps both original goals. Right addition already has a valid proof; left addition still needs a repair."
            )
        } else {
            format!("计划 v{revision} 保留原题的两个目标。右加零已有可用证明；左加零仍需要修复。")
        };
        let mut html = format!("<p>{intro}</p>");
        for item in self.state.current_guidance() {
            let (class, status, description) = if item.accepted {
                (
                    " is-accepted",
                    "accepted",
                    t(
                        "保留 add_zero，用 Nat.zero_add n 补全左加零。后续路线改为“修复左加零 → 核对两个目标的检查回执”。",
                        "Keep add_zero and complete left addition with Nat.zero_add n. The route now continues through the left-addition repair to the check receipts for both goals.",
                    ),
                )
            } else {
                (
                    "",
                    "declined",
                    t(
                        "只提交 add_zero 会漏掉原题中的 zero_add。不能用删去目标的方式完成原题；路线保留在左加零修复，等待新的指导。",
                        "Submitting only add_zero would omit the original zero_add goal. Dropping a goal does not solve the original problem. The route stays at the repair and awaits further guidance.",
                    ),
                )
            };
            write!(
                html,
                r#"<div class="practice-outcome{class}" data-practice-guidance="{status}">
              <h3>{receipt} {id} · {outcome}</h3><p>{description}</p>{note}
              <p class="practice-meta">{plan} v{revision} · {date}</p>
            </div>"#,
                receipt = t("指导回执", "Guidance receipt"),
                id = item.id,
                outcome = self.outcome(item.accepted),
                note = note(&item.note),
                plan = t("计划", "Plan"),
                revision = item.revision,
                date = self.date(&item.at),
            )
            .unwrap();
        }
        if self.state.repaired() {
            write!(html, r#"{source}<button type="button" class="button primary" data-practice-open-evidence>{inspect} {arrow}</button>"#,
                source = source(t("查看修复后的源码", "See the repaired source"), &self.recording.accepted, true),
                inspect = t("核对检查回执", "Inspect the check receipts"),
                arrow = icon("arrow-right"),
            ).unwrap();
        } else {
            write!(html, r#"<form id="practice-guidance-form">
              <fieldset class="practice-options"><legend>{legend}</legend>
                <label><input type="radio" name="practice-guidance" value="use-lemma"{keep}><span>{keep_text}</span></label>
                <label><input type="radio" name="practice-guidance" value="drop-goal"{drop_goal}><span>{drop_text}</span></label>
              </fieldset>
              <label class="practice-field" for="practice-guidance-note">{note}<textarea id="practice-guidance-note" rows="2" maxlength="{NOTE_LIMIT}"></textarea></label>
              <button type="submit" class="button primary" data-practice-send-guidance>{send} {send_icon}</button>
            </form>"#,
                legend = t("选择一条指导，看看路线怎么变", "Choose guidance and watch the route change"),
                keep = checked(self.instruction == Instruction::UseLemma),
                keep_text = t("保留右加零，用 Nat.zero_add 修复左加零。", "Keep right addition and repair left addition with Nat.zero_add."),
                drop_goal = checked(self.instruction == Instruction::DropGoal),
                drop_text = t("只提交已通过的右加零，略去左加零。", "Submit only the proved right-addition goal and omit left addition."),
                note = t("补充备注（随练习保存）", "Additional note (saved with the exercise)"),
                send = t("发送指导", "Send guidance"),
                send_icon = icon("send"),
            ).unwrap();
        }
        html
    }

    fn evidence(&self) -> String {
        let t = |zh, en| self.t(zh, en);
        let recording = &self.recording.evidence;
        let mut html = format!(
            r#"<p>{intro}</p>
          <dl class="practice-evidence-meta"><div><dt>{checked}</dt><dd>{date}</dd></div><div><dt>{method_title}</dt><dd>{method}</dd></div><div><dt>{scope_title}</dt><dd>{scope}</dd></div></dl>
          <ul class="practice-receipts">"#,
            intro = t(
                "两个目标各有一次 Lean 内核检查。检查对象是保存的源码，不包括你在这次练习里写的计划和备注。",
                "Each goal has its own Lean kernel check. It covers the saved source, not the plan or notes you wrote in this exercise."
            ),
            checked = t("检查时间", "Checked"),
            date = self.date(recording["checkedAt"].as_str().unwrap_or_default()),
            method_title = t("检查方式", "Check method"),
            method = esc(recording["method"].as_str().unwrap_or_default()),
            scope_title = t("范围", "Scope"),
            scope = t("自然数加零教程", "The addition-by-zero tutorial"),
        );
        for target in recording["targets"].as_array().into_iter().flatten() {
            write!(html, r#"<li><div>{shield}<strong>{theorem}</strong><span>{passed}</span></div><p><code>{receipt}</code></p><p><code>{declaration}</code></p><p>{placeholders}: {count}</p></li>"#,
                shield = icon("shield-check"),
                theorem = esc(target["theorem"].as_str().unwrap_or_default()),
                passed = t("检查通过", "Check passed"),
                receipt = esc(target["receiptId"].as_str().unwrap_or_default()),
                declaration = esc(target["declaration"].as_str().unwrap_or_default()),
                placeholders = t("未完成证明占位符", "Unfinished proof placeholders"),
                count = target["sorryCount"].as_u64().unwrap_or_default(),
            ).unwrap();
        }
        let saved = self.state.saved_receipt.is_some();
        write!(html, r#"</ul><div class="practice-actions">
            <button type="button" class="button primary" data-practice-save-receipt{disabled}>{save}</button>
            <a class="text-button" href="https://theoremos.top/{prefix}archive.html#view=quickstart" target="_blank" rel="noreferrer">{replay} {arrow}</a>
          </div>"#,
            disabled = disabled(saved),
            save = if saved { t("已加入练习记录", "Added to the exercise record") } else { t("保存回执引用", "Save receipt references") },
            prefix = t("", "en/"),
            replay = t("打开完整回放", "Open the full replay"),
            arrow = icon("arrow-up-right"),
        ).unwrap();
        if let Some(receipt) = &self.state.saved_receipt {
            write!(html, r#"<p class="practice-saved" data-practice-saved>{linked} v{revision} · {date}</p>"#,
                linked = t("关联练习计划", "Linked to exercise plan"),
                revision = receipt.revision,
                date = self.date(&receipt.at),
            ).unwrap();
        }
        write!(html, r#"<div class="practice-real-task"><h3>{title}</h3><p>{description}</p>
            <a class="button" href="./?entry=statement&amp;template=add-zero&amp;environment=standard&amp;lang={lang}">{prepare}</a>
          </div>"#,
            title = t("准备自己的题目", "Prepare your own problem"),
            description = t("带入自然数加零模板后，可以改成自己的题目。真实提交前再配置模型和预算。", "Start from the addition-by-zero template and replace it with your own problem. Configure a model and budget before making a real submission."),
            lang = t("zh", "en"),
            prepare = t("准备研究草稿", "Prepare a research draft"),
        ).unwrap();
        html
    }

    pub(super) fn history(&self) -> String {
        let t = |zh, en| self.t(zh, en);
        let state = &self.state;
        let mut html = format!(
            "<dl><div><dt>{plan}</dt><dd>v{revision} · {approval}</dd></div>+          <div><dt>{guidance}</dt><dd>{items}</dd></div><div><dt>{receipts}</dt><dd>{count}</dd></div></dl>",
            plan = t("当前计划", "Current plan"),
            revision = state.revision,
            approval = if state.approved() {
                t("已批准", "Approved")
            } else {
                t("待批准", "Awaiting approval")
            },
            guidance = t("指导回执", "Guidance receipts"),
            items = state.guidance.len(),
            receipts = t("检查回执引用", "Check receipt references"),
            count = if state.saved_receipt.is_some() {
                self.recording.count()
            } else {
                0
            },
        );
        if !state.guidance.is_empty() {
            write!(
                html,
                "<details><summary>{}</summary><ul>",
                t(
                    "查看历次指导与计划版本",
                    "Read guidance across plan versions"
                )
            )
            .unwrap();
            for item in &state.guidance {
                let choice = match item.instruction {
                    Instruction::UseLemma => t("引用 Nat.zero_add", "Use Nat.zero_add"),
                    Instruction::DropGoal => t("略去左加零", "Omit left addition"),
                };
                write!(
                    html,
                    "<li>v{} · {choice} · {}{}</li>",
                    item.revision,
                    self.outcome(item.accepted),
                    note(&item.note)
                )
                .unwrap();
            }
            html.push_str("</ul></details>");
        }
        html
    }

    fn outcome(&self, accepted: bool) -> &str {
        if accepted {
            self.t("已采纳", "Accepted")
        } else {
            self.t("未采纳", "Declined")
        }
    }

    fn date(&self, at: &str) -> String {
        let date = Date::new(&JsValue::from_str(at));
        esc(&String::from(date.to_locale_string(
            self.t("zh-CN", "en-US"),
            &JsValue::UNDEFINED,
        )))
    }
}

fn formula(text: &str) -> String {
    format!(
        r#"<span class="math math-source" title="{text}" translate="no" data-practice-math>{text}</span>"#
    )
}

fn source(summary: &str, text: &str, expanded: bool) -> String {
    let open = if expanded { " open" } else { "" };
    format!(
        r#"<details class="practice-source"{open}><summary>{summary}</summary><pre><code>{}</code></pre></details>"#,
        esc(text)
    )
}

fn note(text: &str) -> String {
    if text.is_empty() {
        String::new()
    } else {
        format!("<blockquote>{}</blockquote>", esc(text))
    }
}

fn disabled(value: bool) -> &'static str {
    if value { " disabled" } else { "" }
}

fn checked(value: bool) -> &'static str {
    if value { " checked" } else { "" }
}
