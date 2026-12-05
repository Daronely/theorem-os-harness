use super::*;
use crate::{
    archive_chrome::render_archive_icons, archive_markup::icon, markup_text::escape_html as escape,
};
use js_sys::encode_uri_component;
use std::collections::HashMap;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Group {
    Waiting,
    Running,
    Recent,
}

impl Group {
    fn key(self) -> &'static str {
        match self {
            Self::Waiting => "waiting",
            Self::Running => "running",
            Self::Recent => "recent",
        }
    }
}

struct Row<'a> {
    item: &'a Conversation,
    group: Group,
    decision: String,
    status: String,
    failed: bool,
    accepted: bool,
    active: bool,
}

fn attr(node: &Element, name: &str) -> String {
    node.get_attribute(name).unwrap_or_default()
}

fn lower(text: &str) -> String {
    JsString::from(text).to_locale_lower_case(None).into()
}

fn href(id: &str) -> String {
    escape(&String::from(encode_uri_component(id)))
}

fn reconcile(
    parent: &Element,
    current: &mut HashMap<String, Element>,
    children: Vec<(&str, String)>,
    key: &str,
    rich: &Function,
) -> Result<bool, JsValue> {
    let document = parent.owner_document().ok_or("Missing history document")?;
    let mut next = parent.first_element_child();
    let mut inserted = false;
    for (id, html) in children {
        let row = if let Some(row) = current.remove(id) {
            row
        } else {
            let row = document.create_element("div")?;
            row.set_attribute(key, id)?;
            row.set_class_name(if key == "data-chat-row" {
                "chat-history-row"
            } else {
                "chat-problem-record"
            });
            let content = document.create_element("div")?;
            content.set_attribute("data-history-content", "")?;
            row.append_child(&content)?;
            row
        };
        // A stable row keeps its disclosure and any confirmation form through polling.
        let content = row
            .first_element_child()
            .ok_or("Missing history row contents")?;
        if attr(&content, "data-history-rendered") != html {
            let open = content.query_selector("details[open]")?.is_some();
            let focused = document
                .active_element()
                .filter(|node| content.contains(Some(node)));
            let focus_selector = focused.as_ref().and_then(|node| {
                [
                    "data-chat-row-actions",
                    "data-chat-rename",
                    "data-chat-delete",
                    "data-chat-delete-record",
                ]
                .into_iter()
                .find(|key| node.has_attribute(key))
            });
            content.set_inner_html(&html);
            content.set_attribute("data-history-rendered", &html)?;
            if let Some(target) = content.query_selector("[data-history-rich]")? {
                let text = target.text_content().unwrap_or_default();
                let inline = key == "data-chat-record";
                rich.call3(&JsValue::UNDEFINED, &target, &text.into(), &inline.into())?;
            }
            if open && let Some(details) = content.query_selector("details")? {
                details.set_attribute("open", "")?;
            }
            if let Some(selector) = focus_selector
                && let Some(node) = content
                    .query_selector(&format!("[{selector}]"))?
                    .and_then(|node| node.dyn_into::<HtmlElement>().ok())
            {
                node.focus()?;
            }
            inserted = true;
        }
        if Some(&row) == next.as_ref() {
            next = row.next_element_sibling();
        } else {
            let focused = document
                .active_element()
                .filter(|node| row.contains(Some(node)));
            parent.insert_before(&row, next.as_ref().map(AsRef::as_ref))?;
            if let Some(node) = focused.and_then(|node| node.dyn_into::<HtmlElement>().ok()) {
                node.focus()?;
            }
        }
    }
    Ok(inserted)
}

impl History {
    fn escaped(&self, key: &str) -> String {
        escape(&self.label(key))
    }

    fn required(&self, selector: &str) -> Result<Element, JsValue> {
        self.query(selector)
            .ok_or_else(|| format!("Missing history element {selector}").into())
    }

    pub(super) fn mount(&self) -> Result<(), JsValue> {
        let search = self.escaped("搜索对话标题");
        let heading = |group: Group, label: &str| {
            let key = group.key();
            let label = self.escaped(label);
            if group == Group::Recent {
                format!(
                    r#"<p class="chat-history-heading" data-history-heading="{key}" hidden>{label}</p><div data-history-group="{key}"></div>"#
                )
            } else {
                format!(
                    r#"<section class="chat-history-{key}" data-history-heading="{key}" aria-label="{label}" hidden><p class="chat-history-heading">{label}</p><div data-history-group="{key}"></div></section>"#
                )
            }
        };
        self.root.set_inner_html(&format!(r#"<nav class="chat-history" aria-label="{}">
<label class="chat-history-search"><span class="sr-only">{search}</span>{}<input type="search" data-chat-search placeholder="{search}"></label>
{}{}{}<div data-history-empty></div>
<details id="chat-problem-records" class="chat-problem-records">
<summary>{}<span data-history-record-count></span></summary>
<p class="chat-history-empty">{}</p>
<div data-history-records></div>
<p class="chat-history-empty" data-history-no-records>{}</p>
<p class="chat-history-empty" data-history-notice role="status" hidden></p>
</details></nav>"#,
            self.escaped("对话历史"), icon("search"), heading(Group::Waiting, "等你处理"),
            heading(Group::Running, "运行中"), heading(Group::Recent, "最近"),
            self.escaped("管理题目记录"), self.escaped("记录满后可在这里清理。有研究使用的题目，需要先删除关联研究。"),
            self.escaped("还没有形式化记录。")));
        render_archive_icons()?;
        self.draw()
    }

    fn row<'a>(&self, item: &'a Conversation) -> Row<'a> {
        let run = self
            .snapshot
            .runs
            .iter()
            .find(|run| Some(run.id.as_str()) == item.run_id.as_deref());
        let record = self
            .snapshot
            .records
            .iter()
            .find(|record| Some(record.id.as_str()) == item.formalization_id.as_deref());
        let decision = if item.run_id.is_some() {
            run.filter(|run| run.awaiting).map(|_| "研究计划等你批准")
        } else {
            record
                .filter(|record| record.human_review && record.run_id.is_none())
                .and_then(|record| match record.status.as_str() {
                    "review" => Some("等你确认题意"),
                    "confirmed" => Some("继续拟定研究计划"),
                    _ => None,
                })
        };
        let active = decision.is_none()
            && run
                .map(|run| run.active)
                .or_else(|| record.map(Record::active))
                .unwrap_or(item.answering);
        let failed = run.map(|run| run.failed).unwrap_or_else(|| {
            record.is_some_and(|record| matches!(record.status.as_str(), "error" | "exhausted"))
        });
        let status = if active {
            run.map(|run| run.phase.clone()).unwrap_or_else(|| {
                self.label(if item.answering {
                    "正在回答"
                } else {
                    "形式化进行中"
                })
            })
        } else if failed {
            self.label(if run.is_some() {
                "研究未完成"
            } else {
                "形式化未完成"
            })
        } else {
            String::new()
        };
        let group = if decision.is_some() {
            Group::Waiting
        } else if active {
            Group::Running
        } else {
            Group::Recent
        };
        let group = self
            .edit
            .as_ref()
            .filter(|edit| edit.id == item.id)
            .and_then(|edit| edit.group)
            .unwrap_or(group);
        Row {
            item,
            active,
            decision: decision.map(|key| self.label(key)).unwrap_or_default(),
            status,
            failed,
            accepted: run.is_some_and(|run| run.accepted),
            group,
        }
    }

    fn rows(&self) -> Vec<Row<'_>> {
        let query = self
            .query("[data-chat-search]")
            .and_then(|input| input.dyn_into::<HtmlInputElement>().ok())
            .map(|input| lower(input.value().trim()))
            .unwrap_or_default();
        self.snapshot
            .items
            .iter()
            .filter(|item| lower(&item.title).contains(&query))
            .map(|item| self.row(item))
            .collect()
    }

    fn row_html(&self, row: &Row<'_>) -> Result<String, JsValue> {
        let item = row.item;
        let selected = if item.id == self.snapshot.selected_id {
            r#" aria-current="page""#
        } else {
            ""
        };
        let status = if !row.decision.is_empty() {
            format!(
                r#"<span class="chat-history-status" data-chat-awaiting>{}</span>"#,
                escape(&row.decision)
            )
        } else if !row.status.is_empty() {
            format!(
                r#"<span class="chat-history-status" data-chat-history-status data-tone="{}">{}</span>"#,
                if row.failed { "danger" } else { "running" },
                escape(&row.status)
            )
        } else {
            String::new()
        };
        let spinner = if row.active && item.answering {
            r#"<span class="spinner" aria-hidden="true"></span>"#
        } else {
            ""
        };
        let accepted = if row.accepted && !row.active {
            let label = self.escaped("证明已验收");
            format!(
                r#"<span class="chat-history-verified" role="img" aria-label="{label}" title="{label}">{}</span>"#,
                icon("check")
            )
        } else {
            String::new()
        };
        let actions = self.escaped("对话操作");
        let title = escape(&item.title);
        let date = js_sys::Date::new(&item.updated_at.as_str().into());
        let time = if date.get_time().is_finite() {
            self.time
                .call1(&JsValue::UNDEFINED, &date)?
                .as_string()
                .unwrap_or_default()
        } else {
            item.updated_at.clone()
        };
        Ok(format!(
            r#"<a href="?chat={}" class="chat-history-item"{selected} title="{title}">
<span class="chat-history-copy"><span class="chat-history-title" translate="no" data-history-rich>{title}</span>{status}</span>{spinner}{accepted}</a>
<details class="chat-history-actions" name="chat-history-actions">
<summary class="icon-button" data-chat-row-actions aria-label="{actions}" title="{actions}">{}</summary>
<div class="chat-history-menu">
<button type="button" class="run-menu-item" data-chat-rename>{}{}</button>
<button type="button" class="run-menu-item danger" data-chat-delete>{}{}</button>
<time class="chat-history-time" datetime="{}">{}</time></div></details>"#,
            href(&item.id),
            icon("ellipsis"),
            icon("square-pen"),
            self.escaped("重命名对话"),
            icon("trash-2"),
            self.escaped("删除对话"),
            escape(&item.updated_at),
            escape(&time)
        ))
    }

    fn record_html(&self, item: &Record) -> String {
        let run = item
            .run_id
            .as_ref()
            .map(|id| {
                format!(
                    r#"<a class="text-button" href="?run={}">{}</a>"#,
                    href(id),
                    self.escaped("查看关联研究")
                )
            })
            .unwrap_or_default();
        let disabled = if item.active() { " disabled" } else { "" };
        format!(
            r#"<a href="formalize.html?id={}" target="_blank" rel="noreferrer" translate="no" data-history-rich>{}</a>
<div>{run}<button type="button" class="text-button" data-chat-delete-record{disabled}>{}</button></div>"#,
            href(&item.id),
            escape(&item.original),
            self.escaped("删除题目")
        )
    }

    pub(super) fn draw(&self) -> Result<(), JsValue> {
        let rows = self.rows();
        let mut current = self.index("[data-chat-row]", "data-chat-row")?;
        let mut render_icons = false;
        for group in [Group::Waiting, Group::Running, Group::Recent] {
            let key = group.key();
            let entries = rows
                .iter()
                .filter(|row| row.group == group)
                .map(|row| Ok((row.item.id.as_str(), self.row_html(row)?)))
                .collect::<Result<Vec<_>, JsValue>>()?;
            let hidden =
                entries.is_empty() || (group == Group::Recent && entries.len() == rows.len());
            let node = self.required(&format!(r#"[data-history-heading="{key}"]"#))?;
            node.toggle_attribute_with_force("hidden", hidden)?;
            node.toggle_attribute_with_force(&format!("data-chat-{key}"), !hidden)?;
            let group_node = self.required(&format!(r#"[data-history-group="{key}"]"#))?;
            render_icons |= reconcile(
                &group_node,
                &mut current,
                entries,
                "data-chat-row",
                &self.rich,
            )?;
        }
        for row in current.into_values() {
            row.remove();
        }
        let empty = self.required("[data-history-empty]")?;
        let content = if !rows.is_empty() {
            String::new()
        } else if !self.snapshot.items.is_empty() {
            format!(
                r#"<p class="chat-history-empty">{}</p>"#,
                self.escaped("没有匹配的对话")
            )
        } else if self.snapshot.failed {
            format!(
                r#"<p class="chat-history-empty" role="alert">{} <button type="button" class="text-button" data-chat-history-retry>{}</button></p>"#,
                self.escaped("对话列表暂时没有加载出来。"),
                self.escaped("重试")
            )
        } else {
            format!(
                r#"<p class="chat-history-empty">{}</p>"#,
                self.escaped("还没有对话")
            )
        };
        if empty.inner_html() != content {
            empty.set_inner_html(&content);
        }
        let mut current = self.index("[data-chat-record]", "data-chat-record")?;
        let records = self
            .snapshot
            .records
            .iter()
            .map(|item| (item.id.as_str(), self.record_html(item)))
            .collect();
        render_icons |= reconcile(
            &self.required("[data-history-records]")?,
            &mut current,
            records,
            "data-chat-record",
            &self.rich,
        )?;
        for row in current.into_values() {
            row.remove();
        }
        self.required("[data-history-record-count]")?
            .set_text_content(Some(&format!(
                "{} / {}",
                self.snapshot.records.len(),
                self.snapshot.record_limit
            )));
        self.required("[data-history-no-records]")?
            .toggle_attribute_with_force("hidden", !self.snapshot.records.is_empty())?;
        let notice = self.required("[data-history-notice]")?;
        notice.set_text_content(Some(&self.notice));
        notice.toggle_attribute_with_force("hidden", self.notice.is_empty())?;
        if render_icons {
            render_archive_icons()?;
        }
        self.draw_edit()
    }

    fn index(&self, selector: &str, key: &str) -> Result<HashMap<String, Element>, JsValue> {
        let nodes = self.root.query_selector_all(selector)?;
        Ok((0..nodes.length())
            .filter_map(|index| {
                let node: Element = nodes.item(index)?.dyn_into().ok()?;
                Some((node.get_attribute(key)?, node))
            })
            .collect())
    }

    pub(super) fn start_edit(&mut self, button: Element) -> Result<(), JsValue> {
        let (action, id, title, group, row, trigger) =
            if button.has_attribute("data-chat-delete-record") {
                let Some(row) = button.closest("[data-chat-record]")? else {
                    return Ok(());
                };
                let id = attr(&row, "data-chat-record");
                let Some(record) = self.snapshot.records.iter().find(|item| item.id == id) else {
                    return Ok(());
                };
                (
                    Action::Record,
                    id,
                    record.original.clone(),
                    None,
                    row,
                    button,
                )
            } else {
                let Some(row) = button.closest("[data-chat-row]")? else {
                    return Ok(());
                };
                let id = attr(&row, "data-chat-row");
                let Some(item) = self.snapshot.items.iter().find(|item| item.id == id) else {
                    return Ok(());
                };
                if let Some(menu) = button.closest("details")? {
                    menu.remove_attribute("open")?;
                }
                let trigger = row
                    .query_selector("[data-chat-row-actions]")?
                    .ok_or("Missing history action trigger")?;
                (
                    if button.has_attribute("data-chat-rename") {
                        Action::Rename
                    } else {
                        Action::Delete
                    },
                    id,
                    item.title.clone(),
                    Some(self.row(item).group),
                    row,
                    trigger,
                )
            };
        let document = row.owner_document().ok_or("Missing history document")?;
        self.close_edit(false)?;
        self.notice.clear();
        let form: HtmlElement = document.create_element("form")?.dyn_into()?;
        form.set_class_name("chat-history-edit");
        let prompt = match action {
            Action::Rename => format!(
                r#"<label>{}<input data-chat-title maxlength="80" required></label>"#,
                self.escaped("对话标题")
            ),
            Action::Delete => format!(
                "<p>{}</p>",
                self.escaped("只删除这段对话，题目、证明任务和分享链接仍保留。")
            ),
            Action::Record => format!(
                "<p>{}</p>",
                self.escaped("删除这份题目与形式化审核记录？对话记录仍保留。")
            ),
        };
        form.set_inner_html(&format!(r#"{prompt}<div><button type="submit" class="button" data-chat-history-confirm></button><button type="button" class="text-button" data-chat-history-cancel>{}</button></div><p class="chat-history-error" role="alert" hidden></p>"#, self.escaped("取消")));
        if let Some(input) = form
            .query_selector("[data-chat-title]")?
            .and_then(|input| input.dyn_into::<HtmlInputElement>().ok())
        {
            input.set_value(&title);
        }
        row.append_child(&form)?;
        self.edit = Some(Edit {
            id,
            action,
            title,
            group,
            trigger: trigger.dyn_into()?,
            form: form.clone(),
            busy: false,
        });
        self.draw_edit()?;
        if let Some(target) = form
            .query_selector("[data-chat-title], [data-chat-history-cancel]")?
            .and_then(|node| node.dyn_into::<HtmlElement>().ok())
        {
            target.focus()?;
        }
        Ok(())
    }

    pub(super) fn draw_edit(&self) -> Result<(), JsValue> {
        let busy = self.edit.as_ref().is_some_and(|edit| edit.busy);
        let nodes = self.root.query_selector_all(
            "[data-chat-rename], [data-chat-delete], [data-chat-delete-record]",
        )?;
        for index in 0..nodes.length() {
            if let Some(node) = nodes
                .item(index)
                .and_then(|node| node.dyn_into::<Element>().ok())
            {
                let active_record = node.closest("[data-chat-record]")?.is_some_and(|row| {
                    let id = attr(&row, "data-chat-record");
                    self.snapshot
                        .records
                        .iter()
                        .any(|record| record.id == id && record.active())
                });
                node.toggle_attribute_with_force("disabled", busy || active_record)?;
            }
        }
        if let Some(edit) = &self.edit {
            if let Some(confirm) = edit.form.query_selector("[data-chat-history-confirm]")? {
                confirm.toggle_attribute_with_force(
                    "disabled",
                    busy || edit.title.trim().is_empty(),
                )?;
                confirm.set_text_content(Some(&self.label(if busy {
                    "正在处理…"
                } else if edit.action == Action::Rename {
                    "保存"
                } else {
                    "确认删除"
                })));
            }
            for selector in ["[data-chat-title]", "[data-chat-history-cancel]"] {
                if let Some(control) = edit.form.query_selector(selector)? {
                    control.toggle_attribute_with_force("disabled", busy)?;
                }
            }
        }
        Ok(())
    }

    pub(super) fn close_edit(&mut self, restore_focus: bool) -> Result<(), JsValue> {
        let Some(edit) = self.edit.take() else {
            return Ok(());
        };
        let document = edit
            .form
            .owner_document()
            .ok_or("Missing history document")?;
        let active = document.active_element();
        let restore_focus = restore_focus
            && active
                .as_ref()
                .is_none_or(|node| edit.form.contains(Some(node)) || node.tag_name() == "BODY");
        edit.form.remove();
        if restore_focus {
            let focus: Option<HtmlElement> = if edit.trigger.is_connected() {
                Some(edit.trigger)
            } else if edit.action != Action::Record {
                let id = web_sys::css::escape(&edit.id);
                self.query(&format!(
                    r#"[data-chat-row="{id}"] [data-chat-row-actions]"#
                ))
                .and_then(|node| node.dyn_into().ok())
            } else {
                None
            };
            if let Some(node) = focus.or_else(|| {
                self.query("[data-chat-search]")
                    .and_then(|node| node.dyn_into().ok())
            }) {
                node.focus()?;
            }
        }
        Ok(())
    }
}
