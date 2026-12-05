use super::{HARNESS, MODEL, Page, Submission};
use js_sys::{Date, Object, Reflect};
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{
    Element, FocusOptions, HtmlAnchorElement, HtmlButtonElement, HtmlElement, HtmlInputElement,
    HtmlTextAreaElement,
};

impl Page {
    pub(super) fn field<T: JsCast>(&self, name: &str) -> T {
        self.root
            .query_selector(&format!("[data-field={name}]"))
            .ok()
            .flatten()
            .unwrap_or_else(|| panic!("community task field {name} is missing"))
            .unchecked_into()
    }

    fn set(&self, name: &str, text: &str) {
        self.field::<Element>(name).set_text_content(Some(text));
    }

    fn show(&self, name: &str, visible: bool) {
        self.field::<HtmlElement>(name).set_hidden(!visible);
    }

    pub(super) fn show_loading(&self) {
        self.root.set_inner_html(
            r#"<p class="community-empty" role="status" data-field="loading"></p>"#,
        );
        self.set("loading", self.text("正在读取题目…", "Loading problem…"));
    }

    pub(super) fn show_task(&self) {
        self.root.set_inner_html(&format!(
            r#"<article class="community-detail">
<button class="community-back" data-action="back">← {back}</button>
<header><span class="community-id" data-field="id"></span>
<h2 tabindex="-1" data-field="title"></h2><span data-field="status"></span></header>
<p class="community-description" data-field="description" hidden></p>
<dl class="community-facts">
<div><dt data-field="points-label"></dt><dd data-field="points"></dd></div>
<div><dt>{environment}</dt><dd data-field="environment"></dd></div>
<div><dt>{opened}</dt><dd data-field="opened"></dd></div>
<div><dt>{submissions}</dt><dd data-field="submission-count"></dd></div>
</dl>
<p class="community-hint" data-field="points-hint" hidden></p>
<h3>{frozen} <code data-field="file"></code></h3>
<pre class="community-code" data-field="source"></pre>
<h3 data-field="solution-title" hidden></h3>
<pre class="community-code" data-field="solution" hidden></pre>
<section class="community-work" data-field="work" hidden>
<h3>{claim_submit}</h3>
<p class="community-hint" data-field="claimants"></p>
<p data-field="signin"><a class="button" data-field="login">{login}</a></p>
<p class="community-hint" data-field="set-profile" hidden>{set_profile}</p>
<div data-field="form" hidden>
<div class="community-actions">
<button class="button" data-action="claim" data-field="claim"></button>
<button class="button" data-action="release" data-field="release" hidden>{release}</button>
<button class="button" data-action="withdraw" data-field="withdraw" hidden>{withdraw}</button>
</div>
<label class="community-field">{proof}<textarea rows="12" spellcheck="false" wrap="off" data-field="proof"></textarea></label>
<div class="community-inline">
<label class="community-field">{model}<input maxlength="64" data-field="model"></label>
<label class="community-field">{harness}<input maxlength="64" data-field="harness"></label>
</div>
<div class="community-actions">
<button class="button primary" data-action="submit" data-field="submit">{submit}</button>
<span class="community-hint" data-field="limit"></span>
</div>
</div>
<p class="community-message" role="status" tabindex="-1" data-field="message" hidden></p>
</section>
<h3>{submissions}</h3>
<p class="community-empty" data-field="empty-submissions">{empty}</p>
<ol class="community-submissions" data-field="submissions" hidden></ol>
</article>"#,
            back = self.text("全部题目", "All problems"),
            environment = self.text("环境", "Environment"),
            opened = self.text("开放于", "Opened"),
            submissions = self.text("提交次数", "Submissions"),
            frozen = self.text("冻结的题目模块", "Frozen problem module"),
            claim_submit = self.text("认领与提交", "Claim and submit"),
            login = self.text("登录后参与", "Sign in to take part"),
            set_profile = self.text("先在“参与”页设置一个公开名称，排行榜只显示公开名称。", "Set a public handle on the Join tab first; boards show handles only."),
            release = self.text("放弃", "Release"),
            withdraw = self.text("撤下", "Withdraw"),
            proof = self.text("证明（必须 import 题目模块，并在顶层声明 theorem solution）", "Proof (import the problem module and declare a top-level theorem solution)"),
            model = self.text("模型（自填，进模型榜）", "Model (self-reported)"),
            harness = self.text("工具链 / harness（自填）", "Harness (self-reported)"),
            submit = self.text("提交校验", "Submit for checking"),
            empty = self.text("还没有提交。", "No submissions yet."),
        ));
        self.field::<HtmlAnchorElement>("login")
            .set_href(&self.login_href);
        self.field::<HtmlInputElement>("model")
            .set_value(&self.storage(MODEL));
        self.field::<HtmlInputElement>("harness")
            .set_value(&self.storage(HARNESS));
        let saved = self.detail.borrow();
        let module = &saved.as_ref().unwrap().task.module;
        self.field::<HtmlTextAreaElement>("proof")
            .set_value(&format!(
                "import {module}\n\ntheorem solution : {module}.Goal := by\n  sorry\n"
            ));
    }

    pub(super) fn render(&self) {
        let saved = self.detail.borrow();
        let detail = saved.as_ref().unwrap();
        let task = &detail.task;
        self.set("id", &task.id);
        self.set("title", &task.title);
        self.status(&self.field::<Element>("status"), &task.status);
        self.show("description", !task.description.is_empty());
        self.set("description", &task.description);
        let open = task.status == "open";
        self.set(
            "points-label",
            if open {
                self.text("现在提交可得", "Worth now")
            } else {
                self.text("得分", "Points")
            },
        );
        self.set("points", &task.current_points.to_string());
        self.set(
            "environment",
            if task.environment == "mathlib" {
                "Mathlib"
            } else {
                "Lean core"
            },
        );
        self.set("opened", &self.date(&task.opened_at));
        self.set("submission-count", &task.submissions.to_string());
        self.set("file", &task.file);
        self.set("source", &task.source);
        self.show("solution-title", detail.solution.is_some());
        self.show("solution", detail.solution.is_some());
        if let Some(solution) = &detail.solution {
            self.set(
                "solution-title",
                &format!(
                    "{} · {}",
                    self.text("通过的证明", "Accepted proof"),
                    authors(
                        solution.who.as_deref().unwrap_or_default(),
                        &solution.model,
                        &solution.harness
                    )
                ),
            );
            self.set("solution", &solution.source);
        }

        let claimants = detail
            .claimants
            .iter()
            .map(|claim| claim.who.as_deref().unwrap_or_default())
            .collect::<Vec<_>>();
        let hint = if claimants.is_empty() {
            self.text("还没人认领。认领不排他，只是告诉别人你在做。", "No one has claimed it yet. Claims are not exclusive; they tell others you are on it.").to_owned()
        } else if self.english {
            format!(
                "Working on it: {}. Claims are not exclusive; they tell others you are on it.",
                claimants.join(", ")
            )
        } else {
            format!(
                "正在做：{}。认领不排他，只是告诉别人你在做。",
                claimants.join("、")
            )
        };
        self.set("claimants", &hint);
        self.update_access();

        let list = self.field::<Element>("submissions");
        list.set_text_content(None);
        self.show("submissions", !detail.submissions.is_empty());
        self.show("empty-submissions", detail.submissions.is_empty());
        for item in &detail.submissions {
            self.append_submission(&list, item);
        }
    }

    pub(super) fn update_access(&self) {
        let access = self.access.borrow();
        let me = access.me.as_ref();
        let open = self
            .detail
            .borrow()
            .as_ref()
            .is_some_and(|detail| detail.task.status == "open");
        let minutes = me.map_or(60, |me| (me.limits.points_interval_seconds + 30) / 60);
        let hint = if self.english {
            format!(
                "Each {minutes} minutes open adds a point. Points lock when you submit; only the first accepted proof scores."
            )
        } else {
            format!(
                "开放期间每过 {minutes} 分钟加 1 分；分数在你提交时锁定，只有第一份通过的证明得分。"
            )
        };
        self.set("points-hint", &hint);
        self.show("points-hint", open);
        let has_profile = me.is_some_and(|me| me.profile.is_some());
        let claimed = self.claimed();
        self.show("work", !access.read_only && open);
        self.show("signin", !access.signed_in);
        self.show("set-profile", access.signed_in && !has_profile);
        self.show("form", access.signed_in && has_profile);
        self.show("release", claimed);
        self.show("withdraw", me.is_some_and(|me| me.admin));
        self.set(
            "claim",
            if claimed {
                self.text("续期认领", "Renew claim")
            } else {
                self.text("认领", "Claim")
            },
        );
        if let Some(me) = me {
            let left = me.limits.submissions_left;
            self.set(
                "limit",
                &if self.english {
                    format!("{left} submissions left this hour")
                } else {
                    format!("本小时还可提交 {left} 次")
                },
            );
        }
        self.update_buttons();
    }

    pub(super) fn update_buttons(&self) {
        let busy = self.busy.get();
        for field in ["claim", "release", "withdraw"] {
            self.field::<HtmlButtonElement>(field).set_disabled(busy);
        }
        let proof = self.field::<HtmlTextAreaElement>("proof").value();
        self.field::<HtmlButtonElement>("submit")
            .set_disabled(busy || !self.access.borrow().checker || proof.trim().is_empty());
    }

    pub(super) fn message(&self, message: &str) {
        if self.detail.borrow().is_none() {
            self.set("loading", message);
        } else {
            self.set("message", message);
            self.show("message", !message.is_empty());
            if !message.is_empty() {
                self.focus_if_needed("message");
            }
        }
    }

    pub(super) fn focus_if_needed(&self, field: &str) {
        let Some(document) = self.root.owner_document() else {
            return;
        };
        if document
            .active_element()
            .is_none_or(|active| active.tag_name() == "BODY")
        {
            let options = FocusOptions::new();
            options.set_prevent_scroll(true);
            let _ = self
                .field::<HtmlElement>(field)
                .focus_with_options(&options);
        }
    }

    fn append_submission(&self, list: &Element, item: &Submission) {
        let document = self.root.owner_document().unwrap();
        let row = document.create_element("li").unwrap();
        let status = document.create_element("span").unwrap();
        self.status(&status, &item.status);
        let who = item
            .who
            .as_deref()
            .map(|who| self.localize(who))
            .unwrap_or_default();
        let author = document.create_element("span").unwrap();
        author.set_text_content(Some(&authors(&who, &item.model, &item.harness)));
        let meta = document.create_element("span").unwrap();
        meta.set_class_name("community-meta");
        meta.set_text_content(Some(&format!(
            "{} · {}{}",
            self.date(&item.submitted_at),
            item.points,
            self.text("分", " pts")
        )));
        let _ = row.append_child(&status);
        let _ = row.append_child(&author);
        let _ = row.append_child(&meta);
        if let Some(reason) = item.reason.as_deref().filter(|reason| !reason.is_empty()) {
            let message = document.create_element("blockquote").unwrap();
            message.set_text_content(Some(&self.localize(reason)));
            let _ = row.append_child(&message);
        }
        let _ = list.append_child(&row);
    }

    fn status(&self, element: &Element, status: &str) {
        let text = match status {
            "open" => self.text("开放", "Open"),
            "solved" => self.text("已解出", "Solved"),
            "withdrawn" => self.text("已撤下", "Withdrawn"),
            "queued" => self.text("排队中", "Queued"),
            "checking" => self.text("校验中", "Checking"),
            "accepted" => self.text("通过", "Accepted"),
            "rejected" => self.text("未通过", "Rejected"),
            "late" => self.text("通过但晚了", "Accepted, too late"),
            _ => status,
        };
        element.set_class_name(&format!("community-status is-{status}"));
        element.set_text_content(Some(text));
    }

    fn date(&self, timestamp: &str) -> String {
        let date = Date::new(&JsValue::from_str(timestamp));
        let options = Object::new();
        for (key, value) in [
            ("month", "short"),
            ("day", "numeric"),
            ("hour", "2-digit"),
            ("minute", "2-digit"),
        ] {
            let _ = Reflect::set(&options, &key.into(), &value.into());
        }
        date.to_locale_string(self.text("zh-CN", "en"), &options)
            .into()
    }
}

fn authors(who: &str, model: &str, harness: &str) -> String {
    let mut text = who.to_owned();
    for label in [model, harness]
        .into_iter()
        .filter(|label| !label.is_empty())
    {
        text.push_str(" · ");
        text.push_str(label);
    }
    text
}
