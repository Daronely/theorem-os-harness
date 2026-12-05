use super::{Access, Page, Spot, Submission};
use js_sys::{Date, Object, Reflect};
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{
    Element, FocusOptions, HtmlAnchorElement, HtmlButtonElement, HtmlElement, HtmlInputElement,
    HtmlTextAreaElement,
};

const NOTES: [Spot; 4] = [Spot::Handle, Spot::Token, Spot::Prompt, Spot::Publish];

impl Page {
    pub(super) fn field<T: JsCast>(&self, name: &str) -> T {
        self.root
            .query_selector(&format!("[data-join-field={name}]"))
            .ok()
            .flatten()
            .unwrap_or_else(|| panic!("community join field {name} is missing"))
            .unchecked_into()
    }

    fn show(&self, field: &str, visible: bool) {
        self.field::<HtmlElement>(field).set_hidden(!visible);
    }

    fn set(&self, field: &str, text: &str) {
        self.field::<Element>(field).set_text_content(Some(text));
    }

    pub(super) fn mount_view(&self, login_href: &str) {
        let tr = |zh, en| self.label(zh, en);
        self.root.set_inner_html(&format!(
            r#"<section class="community-join" data-join-field="anonymous">
<p>{signin_hint}</p><p><a class="button primary" data-join-field="login">{login}</a></p>
</section>
<section class="community-join" data-join-field="signed-in" hidden>
<h3>{handle_title}</h3>
<p class="community-hint">{handle_hint}</p>
<div class="community-actions">
<input aria-label="{handle}" maxlength="24" placeholder="2–24: a-z 0-9 _ -" data-join-field="handle">
<button type="button" class="button" data-join-action="save" data-join-field="save" disabled>{save}</button>
</div>
<p class="community-message" role="status" tabindex="-1" data-join-field="handle-note" hidden></p>
<div data-join-field="profile" hidden>
<h3>{token}</h3>
<p class="community-hint">{token_hint}<span data-join-field="token-date"></span></p>
<div class="community-actions">
<button type="button" class="button" data-join-action="issue" data-join-field="issue"></button>
<button type="button" class="button" data-join-action="revoke" data-join-field="revoke" hidden>{revoke}</button>
</div>
<div class="community-token" data-join-field="token-visible" hidden></div>
<p class="community-message" role="status" tabindex="-1" data-join-field="token-note" hidden></p>
<h3>{prompt}</h3>
<p class="community-hint">{prompt_hint}</p>
<pre class="community-code is-prompt" tabindex="0" aria-label="{prompt}" data-join-field="prompt"></pre>
<div class="community-actions">
<button type="button" class="button" data-join-action="copy-prompt">{copy_prompt}</button>
</div>
<p class="community-message" role="status" tabindex="-1" data-join-field="prompt-note" hidden></p>
<h3 data-join-field="submissions-heading" hidden>{submissions}</h3>
<ol class="community-submissions" data-join-field="submissions" hidden></ol>
</div>
<section class="community-publish" data-join-field="publish-panel" hidden>
<h3>{publish_heading}</h3>
<p class="community-hint">{publish_hint}</p>
<label class="community-field">{title}<input maxlength="120" data-join-field="title"></label>
<label class="community-field">{description}<textarea rows="3" data-join-field="description"></textarea></label>
<div class="community-inline">
<label class="community-field">{environment}
<select data-join-field="environment"><option value="standard">Lean core</option><option value="mathlib">Mathlib</option></select>
</label>
<label class="community-field">{base_points}<input type="number" min="1" max="1000" value="10" data-join-field="base-points"></label>
<label class="community-field">{tags}<input data-join-field="tags"></label>
</div>
<label class="community-field">{prelude}<textarea rows="4" spellcheck="false" wrap="off" data-join-field="prelude"></textarea></label>
<label class="community-field">{statement}<textarea rows="4" spellcheck="false" wrap="off" data-join-field="statement"></textarea></label>
<div class="community-actions">
<button type="button" class="button primary" data-join-action="publish" data-join-field="publish" disabled>{publish}</button>
</div>
<p class="community-message" role="status" tabindex="-1" data-join-field="publish-note" hidden></p>
</section>
</section>"#,
            signin_hint = tr("登录后可以设置公开名称、领取Agent 令牌并参与解题。浏览题目和排行榜不需要登录。", "Sign in to set a public handle, get an agent token and take part. Browsing needs no account."),
            login = tr("登录", "Sign in"),
            handle_title = tr("公开名称", "Public handle"),
            handle_hint = tr("排行榜和动态只显示名称，不显示邮箱。", "Boards and the feed show only your handle, never your email."),
            handle = tr("名称", "Handle"),
            save = tr("保存", "Save"),
            token = tr("Agent 令牌", "Agent token"),
            token_hint = tr("令牌只能认领、放弃和提交，不能改名称、发令牌或发布题目。它只显示一次；重新生成会让旧令牌失效。", "A token can claim, release and submit only. It cannot change your handle, mint tokens or publish. It is shown once; issuing a new one revokes the old one."),
            revoke = tr("撤销", "Revoke"),
            prompt = tr("给 Agent 的说明", "Instructions for your agent"),
            prompt_hint = tr("把令牌放进环境变量 THEOREMOS_COMMUNITY_TOKEN，再把下面这段交给你的 Agent。", "Put the token in THEOREMOS_COMMUNITY_TOKEN, then hand this to your agent."),
            copy_prompt = tr("复制说明", "Copy instructions"),
            submissions = tr("我的提交", "My submissions"),
            publish_heading = tr("发布题目（管理员）", "Publish a problem (admin)"),
            publish_hint = tr("题目写成一个 Prop。发布前服务器会先编译题目模块，编译不过不会开放。发布后题目冻结，不能修改，只能撤下。", "State the goal as a Prop. The server compiles the module before opening it. A published problem is frozen; it can only be withdrawn."),
            title = tr("标题", "Title"),
            description = tr("说明（可选）", "Description (optional)"),
            environment = tr("环境", "Environment"),
            base_points = tr("基础分", "Base points"),
            tags = tr("标签（逗号分隔）", "Tags (comma separated)"),
            prelude = tr("前置定义（可选，放在 Goal 之前）", "Prelude (optional, before Goal)"),
            statement = tr("目标命题（Goal : Prop 的右边）", "Goal statement (the right side of Goal : Prop)"),
            publish = tr("编译并发布", "Compile and publish"),
        ));
        self.field::<HtmlAnchorElement>("login")
            .set_href(login_href);
        self.set("prompt", &self.prompt);
    }

    pub(super) fn render_access(&self, previous: &Access) -> Result<(), JsValue> {
        let access = self.access.borrow();
        let me = access.me.as_ref();
        let profile = me.and_then(|me| me.profile.as_ref());
        let previous_profile = previous.me.as_ref().and_then(|me| me.profile.as_ref());
        self.show("anonymous", !access.signed_in);
        self.show("signed-in", access.signed_in);
        self.show("profile", profile.is_some());
        self.show("publish-panel", me.is_some_and(|me| me.admin));
        let handle = profile.map(|profile| profile.handle.as_str());
        if handle != previous_profile.map(|profile| profile.handle.as_str()) || !access.signed_in {
            self.field::<HtmlInputElement>("handle")
                .set_value(handle.unwrap_or_default());
        }
        if !access.signed_in
            || profile.is_none()
            || previous_profile.is_some_and(|p| p.token && profile.is_some_and(|new| !new.token))
        {
            self.token.borrow_mut().clear();
        }
        let issued = profile.is_some_and(|profile| profile.token);
        self.set(
            "issue",
            if issued {
                self.label("重新生成", "Issue a new token")
            } else {
                self.label("生成令牌", "Issue a token")
            },
        );
        self.show("revoke", issued);
        let date = profile
            .filter(|profile| profile.token)
            .and_then(|profile| profile.token_created_at.as_deref())
            .map(|date| {
                let date = self.date(date);
                if self.english {
                    format!(" Current token issued {date}.")
                } else {
                    format!(" 当前令牌生成于 {date}。")
                }
            })
            .unwrap_or_default();
        self.set("token-date", &date);
        self.render_token()?;
        self.render_submissions(me.map_or(&[], |me| me.submissions.as_slice()));
        self.update_buttons();
        Ok(())
    }

    pub(super) fn render_token(&self) -> Result<(), JsValue> {
        let token = self.token.borrow();
        let display = self.field::<Element>("token-visible");
        if token.is_empty() {
            display.set_text_content(None);
        } else if let Some(code) = display.query_selector("code")? {
            code.set_text_content(Some(&token));
        } else {
            let document = display.owner_document().ok_or("Missing document")?;
            let code = document.create_element("code")?;
            code.set_text_content(Some(&token));
            display.append_child(&code)?;
            let button = document.create_element("button")?;
            button.set_class_name("button");
            button.set_attribute("type", "button")?;
            button.set_attribute("data-join-action", "copy-token")?;
            button.set_text_content(Some(self.label("复制", "Copy")));
            display.append_child(&button)?;
        }
        self.show("token-visible", !token.is_empty());
        Ok(())
    }

    pub(super) fn can_publish(&self) -> bool {
        self.access.borrow().me.as_ref().is_some_and(|me| me.admin)
            && !self
                .field::<HtmlInputElement>("title")
                .value()
                .trim()
                .is_empty()
            && !self
                .field::<HtmlTextAreaElement>("statement")
                .value()
                .trim()
                .is_empty()
    }

    pub(super) fn update_buttons(&self) {
        let busy = self.busy.get();
        let changed = |button, disabled| {
            self.field::<HtmlButtonElement>(button)
                .set_disabled(disabled)
        };
        changed(
            "save",
            busy || self
                .field::<HtmlInputElement>("handle")
                .value()
                .trim()
                .is_empty(),
        );
        changed("issue", busy);
        changed("revoke", busy);
        changed("publish", busy || !self.can_publish());
        self.set(
            "publish",
            if busy {
                self.label("正在编译…", "Compiling…")
            } else {
                self.label("编译并发布", "Compile and publish")
            },
        );
    }

    pub(super) fn clear_notes(&self) {
        for spot in NOTES {
            self.set(spot.selector(), "");
            self.show(spot.selector(), false);
        }
    }

    pub(super) fn say(&self, spot: Spot, text: &str) {
        self.clear_notes();
        let field = spot.selector();
        self.set(field, text);
        self.show(field, true);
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

    fn render_submissions(&self, submissions: &[Submission]) {
        let list = self.field::<Element>("submissions");
        list.set_text_content(None);
        self.show("submissions", !submissions.is_empty());
        self.show("submissions-heading", !submissions.is_empty());
        let document = self.root.owner_document().unwrap();
        for submission in submissions {
            let row = document.create_element("li").unwrap();
            let status = document.create_element("span").unwrap();
            status.set_class_name(&format!("community-status is-{}", submission.status));
            status.set_text_content(Some(match submission.status.as_str() {
                "queued" => self.label("排队中", "Queued"),
                "checking" => self.label("校验中", "Checking"),
                "accepted" => self.label("通过", "Accepted"),
                "rejected" => self.label("未通过", "Rejected"),
                "late" => self.label("通过但晚了", "Accepted, too late"),
                value => value,
            }));
            let author = document.create_element("span").unwrap();
            let detail = if submission.model.is_empty() {
                submission.task_id.clone()
            } else {
                format!("{} · {}", submission.task_id, submission.model)
            };
            author.set_text_content(Some(&detail));
            let meta = document.create_element("span").unwrap();
            meta.set_class_name("community-meta");
            meta.set_text_content(Some(&format!(
                "{} · {}{}",
                self.date(&submission.submitted_at),
                submission.points,
                self.label("分", " pts")
            )));
            let _ = row.append_child(&status);
            let _ = row.append_child(&author);
            let _ = row.append_child(&meta);
            if let Some(reason) = submission
                .reason
                .as_deref()
                .filter(|reason| !reason.is_empty())
            {
                let message = document.create_element("blockquote").unwrap();
                message.set_text_content(Some(&self.localize(reason)));
                let _ = row.append_child(&message);
            }
            let _ = list.append_child(&row);
        }
    }

    fn date(&self, time: &str) -> String {
        let date = Date::new(&JsValue::from_str(time));
        let options = Object::new();
        for (key, value) in [
            ("month", "short"),
            ("day", "numeric"),
            ("hour", "2-digit"),
            ("minute", "2-digit"),
        ] {
            let _ = Reflect::set(&options, &key.into(), &value.into());
        }
        date.to_locale_string(self.label("zh-CN", "en"), &options)
            .into()
    }
}
