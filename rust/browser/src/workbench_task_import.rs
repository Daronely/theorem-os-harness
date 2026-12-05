use crate::{
    browser::Listener,
    task_draft::{editable_task_draft, read_task_draft_file},
    workbench_messages::{localize, translate},
};
use js_sys::{Array, Function, Object, Reflect};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::spawn_local;
use web_sys::{
    Document, Element, HtmlButtonElement, HtmlDialogElement, HtmlElement, HtmlInputElement,
};

struct Preview {
    revision: f64,
    draft: Object,
}

struct State {
    revision: f64,
    submitting: bool,
    session: JsValue,
    unresolved: bool,
}

impl State {
    fn can_import(&self) -> bool {
        self.session.is_object() && !self.submitting
    }
}

struct Import {
    english: bool,
    document: Document,
    dialog: HtmlDialogElement,
    input: HtmlInputElement,
    current: Function,
    show: Function,
    apply: Function,
    toast: Function,
    sequence: Cell<u32>,
    pending: RefCell<Option<Preview>>,
}

#[wasm_bindgen]
pub struct WorkbenchTaskImport {
    import: Rc<Import>,
    _listeners: Vec<Listener>,
}

#[wasm_bindgen]
impl WorkbenchTaskImport {
    #[wasm_bindgen(constructor)]
    pub fn new(
        dialog: HtmlDialogElement,
        english: bool,
        current: Function,
        show: Function,
        apply: Function,
        toast: Function,
    ) -> Result<Self, JsValue> {
        let document = dialog
            .owner_document()
            .ok_or("Missing task import document")?;
        let input = element(&document, "task-file")?.dyn_into::<HtmlInputElement>()?;
        let import = Rc::new(Import {
            dialog: dialog.clone(),
            document: document.clone(),
            input: input.clone(),
            english,
            current,
            show,
            apply,
            toast,
            sequence: Cell::new(0),
            pending: RefCell::new(None),
        });
        let mut listeners = Vec::new();
        for (id, action) in [
            (
                "import-task",
                Import::pick as fn(&Rc<Import>) -> Result<(), JsValue>,
            ),
            ("cancel-import", Import::close),
            ("close-import", Import::close),
            ("confirm-import", Import::confirm),
        ] {
            let weak = Rc::downgrade(&import);
            listeners.push(Listener::new(
                element(&document, id)?.into(),
                "click",
                move |_| {
                    if let Some(import) = weak.upgrade()
                        && let Err(error) = action(&import)
                    {
                        let _ = import.error(&error);
                    }
                },
            )?);
        }
        let weak = Rc::downgrade(&import);
        listeners.push(Listener::new(input.into(), "change", move |_| {
            if let Some(import) = weak.upgrade()
                && let Err(error) = import.read()
            {
                let _ = import.error(&error);
            }
        })?);
        let weak = Rc::downgrade(&import);
        listeners.push(Listener::new(dialog.into(), "close", move |_| {
            if let Some(import) = weak.upgrade()
                && !import.dialog.open()
            {
                import.pending.take();
            }
        })?);
        Ok(Self {
            import,
            _listeners: listeners,
        })
    }

    pub fn update(&self) -> Result<(), JsValue> {
        self.import.update()
    }

    pub fn reset(&self) {
        self.import.next_sequence();
        self.import.pending.take();
        self.import.dialog.close();
        for id in [
            "import-filename",
            "import-facts",
            "import-task-preview",
            "import-source-preview",
        ] {
            if let Ok(target) = element(&self.import.document, id) {
                target.set_text_content(None);
            }
        }
    }
}

impl Import {
    fn t(&self, key: &str, args: &[&str]) -> String {
        translate(self.english, key, args)
    }

    fn state(&self) -> Result<State, JsValue> {
        let value = self.current.call0(&JsValue::UNDEFINED)?;
        Ok(State {
            revision: property(&value, "revision")
                .as_f64()
                .ok_or("Missing draft revision")?,
            submitting: property(&value, "submitting").is_truthy(),
            session: property(&value, "session"),
            unresolved: property(&value, "unresolved").is_truthy(),
        })
    }

    fn next_sequence(&self) -> u32 {
        let value = self.sequence.get().wrapping_add(1);
        self.sequence.set(value);
        value
    }

    fn pick(self: &Rc<Self>) -> Result<(), JsValue> {
        if self.state()?.can_import() {
            self.input.click();
        }
        Ok(())
    }

    fn close(self: &Rc<Self>) -> Result<(), JsValue> {
        self.dialog.close();
        Ok(())
    }

    fn confirm(self: &Rc<Self>) -> Result<(), JsValue> {
        let state = self.state()?;
        let draft = self
            .pending
            .borrow()
            .as_ref()
            .filter(|preview| preview.revision == state.revision && state.can_import())
            .map(|preview| preview.draft.clone());
        if let Some(draft) = draft {
            // Applying the draft runs app callbacks that may update the open preview.
            self.apply.call1(&JsValue::UNDEFINED, &draft)?;
        } else {
            self.update()?;
        }
        Ok(())
    }

    fn update(&self) -> Result<(), JsValue> {
        let state = self.state()?;
        element(&self.document, "import-task")?
            .dyn_into::<HtmlButtonElement>()?
            .set_disabled(!state.can_import());
        let Some(revision) = self
            .pending
            .borrow()
            .as_ref()
            .map(|preview| preview.revision)
        else {
            return Ok(());
        };
        let notice = if revision != state.revision {
            self.t("草稿已变化，请重新选择文件。", &[])
        } else if state.submitting {
            self.t("正在提交任务，请稍后再载入。", &[])
        } else {
            String::new()
        };
        let message = element(&self.document, "import-notice")?.dyn_into::<HtmlElement>()?;
        message.set_text_content(Some(&notice));
        message.set_hidden(notice.is_empty());
        element(&self.document, "confirm-import")?
            .dyn_into::<HtmlButtonElement>()?
            .set_disabled(!notice.is_empty() || !state.session.is_object());
        Ok(())
    }

    fn read(self: &Rc<Self>) -> Result<(), JsValue> {
        let file = self.input.files().and_then(|files| files.get(0));
        self.input.set_value("");
        let Some(file) = file else { return Ok(()) };
        let state = self.state()?;
        if !state.can_import() {
            return Ok(());
        }
        let sequence = self.next_sequence();
        let revision = state.revision;
        element(&self.document, "draft-error")?
            .dyn_into::<HtmlElement>()?
            .set_hidden(true);
        let name = file.name();
        let weak = Rc::downgrade(self);
        spawn_local(async move {
            let read = read_task_draft_file(file.into()).await;
            let Some(import) = weak.upgrade() else { return };
            if import.sequence.get() != sequence {
                return;
            }
            if let Err(error) = import.preview(read, &name, revision) {
                let _ = import.error(&error);
            }
        });
        Ok(())
    }

    fn preview(
        &self,
        read: Result<Object, JsValue>,
        name: &str,
        revision: f64,
    ) -> Result<(), JsValue> {
        let state = self.state()?;
        let draft = match read {
            Ok(draft) => draft,
            Err(error) if revision == state.revision => return Err(error),
            Err(_) => return Ok(()),
        };
        if revision != state.revision || !state.can_import() {
            self.toast.call1(
                &JsValue::UNDEFINED,
                &self.t("草稿已变化，未导入文件", &[]).into(),
            )?;
            return Ok(());
        }
        let draft = editable_task_draft(draft, state.unresolved, None)?;
        self.render(&draft, name, &state)?;
        self.pending.replace(Some(Preview { revision, draft }));
        self.update()?;
        self.show.call1(&JsValue::UNDEFINED, self.dialog.as_ref())?;
        element(&self.document, "cancel-import")?
            .dyn_into::<HtmlElement>()?
            .focus()
    }

    fn error(&self, error: &JsValue) -> Result<(), JsValue> {
        let message = property(error, "message")
            .as_string()
            .unwrap_or_else(|| "任务草稿格式无效".into());
        let target = element(&self.document, "draft-error")?.dyn_into::<HtmlElement>()?;
        target.set_text_content(Some(&localize(self.english, &message)));
        target.set_hidden(false);
        Ok(())
    }

    fn render(&self, draft: &Object, name: &str, state: &State) -> Result<(), JsValue> {
        let empty = self.t("未填写", &[]);
        let provider_id = property(draft, "providerId")
            .as_string()
            .unwrap_or_default();
        let provider = find_named(&state.session, "providers", &provider_id);
        let provider_name = provider
            .as_ref()
            .and_then(|value| property(value, "name").as_string())
            .unwrap_or_else(|| {
                let unselected = self.t("未选择", &[]);
                let id = if provider_id.is_empty() {
                    &unselected
                } else {
                    &provider_id
                };
                self.t("{0} · 当前不可用", &[id])
            });
        let environment_id = property(draft, "environment")
            .as_string()
            .unwrap_or_default();
        let environment = find_named(&state.session, "environments", &environment_id)
            .and_then(|value| property(&value, "name").as_string())
            .unwrap_or_else(|| {
                self.t(
                    if environment_id == "mathlib" {
                        "TheoremOS 数学环境"
                    } else {
                        "Lean 标准库"
                    },
                    &[],
                )
            });
        let portable = provider
            .as_ref()
            .and_then(|value| property(value, "harness").as_string())
            .is_some_and(|harness| !harness.is_empty() && harness != "codex");
        let capacity = property(draft, "nativeTeamCapacity").as_f64();
        let native_team = if state.unresolved {
            capacity.is_some()
        } else {
            provider.is_some()
                && !portable
                && property(&property(&state.session, "runtime"), "nativeTeam").is_truthy()
        };
        let workers = if state.unresolved {
            property(draft, "workers").as_string().unwrap_or_default()
        } else {
            "1".into()
        };
        let effort_id = property(draft, "effort").as_string().unwrap_or_default();
        let effort = self.t(
            match effort_id.as_str() {
                "none" => "不设置",
                "low" => "低",
                "medium" => "中",
                "high" => "高",
                "xhigh" => "很高",
                "max" => "最高",
                _ => &effort_id,
            },
            &[],
        );
        let limit = |key: &str| {
            property(draft, key)
                .as_string()
                .filter(|value| {
                    value
                        .parse::<f64>()
                        .is_ok_and(|num| num != 0.0 && !num.is_nan())
                })
                .unwrap_or_else(|| self.t("不限", &[]))
        };
        let mut facts = vec![
            ("证明环境", environment.into()),
            ("服务商", provider_name.into()),
            ("模型", or_default(property(draft, "model"), &empty)),
            ("推理强度", effort.into()),
            ("轮次上限", limit("maxTurns").into()),
            ("解题预算 / 秒", limit("maxRunSeconds").into()),
        ];
        if native_team {
            facts.push((
                "团队人数上限（含 Lead）",
                capacity.unwrap_or(4.0).to_string().into(),
            ));
            if let Ok(profiles) = property(draft, "nativeTeamPreferredProfiles").dyn_into::<Array>()
                && profiles.length() > 0
            {
                facts.push(("角色偏好（可选）", profiles.join(", ").into()));
            }
        } else {
            facts.push((
                "Agent 数量",
                if workers.is_empty() {
                    empty.clone()
                } else {
                    workers.clone()
                }
                .into(),
            ));
        }
        facts.push(("用量上限 / 万 Token", limit("maxTotalTokens").into()));
        let plan = property(draft, "modulePlan");
        if !native_team && state.unresolved && plan.is_object() {
            facts.push(("模块方案", self.plan_summary(&plan).into()));
        }
        let mode = if native_team {
            "Codex 原生团队"
        } else if workers == "1" {
            "单 Agent 研究"
        } else if property(draft, "coordination") == "cooperative" {
            "任务协作"
        } else {
            "独立并行"
        };
        facts.push(("研究方式", self.t(mode, &[]).into()));
        if property(draft, "planApproval").is_truthy() && (native_team || state.unresolved) {
            facts.push(("先审路线再开工", self.t("开启", &[]).into()));
        }

        let root = element(&self.document, "import-facts")?;
        root.set_text_content(None);
        for (title, text) in facts {
            let row = self.document.create_element("div")?;
            let label = self.document.create_element("dt")?;
            label.set_text_content(Some(&self.t(title, &[])));
            let value = self.document.create_element("dd")?;
            if title == "模型" {
                value.set_class_name("mono");
            }
            set_text(&value, &text)?;
            row.append_child(&label)?;
            row.append_child(&value)?;
            root.append_child(&row)?;
        }
        element(&self.document, "import-filename")?.set_text_content(Some(name));
        for (id, key) in [
            ("import-task-preview", "task"),
            ("import-source-preview", "source"),
        ] {
            set_text(
                &element(&self.document, id)?,
                &or_default(property(draft, key), &empty),
            )?;
        }
        Ok(())
    }

    fn plan_summary(&self, plan: &JsValue) -> String {
        let scheduler = property(plan, "scheduler");
        let scheduler = if scheduler == "critical-path" {
            "优先关键路径"
        } else if scheduler == "continuation" {
            "延续证明前沿"
        } else {
            "按研究计划"
        };
        let context = if property(plan, "context") == "essential" {
            "精简研究上下文"
        } else {
            "完整研究上下文"
        };
        let custom = Array::from(&property(plan, "custom"));
        let enabled = custom
            .iter()
            .filter(|item| property(item, "enabled").is_truthy())
            .count()
            .to_string();
        [
            self.t(scheduler, &[]),
            self.t(context, &[]),
            self.t(
                "启用 {0} / {1} 条自定义规则",
                &[&enabled, &custom.length().to_string()],
            ),
        ]
        .join(" · ")
    }
}

fn element(document: &Document, id: &str) -> Result<Element, JsValue> {
    document
        .get_element_by_id(id)
        .ok_or_else(|| format!("Missing task import element {id}").into())
}

fn property(object: &JsValue, key: &str) -> JsValue {
    Reflect::get(object, &key.into()).unwrap_or(JsValue::UNDEFINED)
}

fn find_named(session: &JsValue, list: &str, id: &str) -> Option<JsValue> {
    property(session, list)
        .dyn_into::<Array>()
        .ok()?
        .iter()
        .find(|item| property(item, "id") == id)
}

fn or_default(value: JsValue, fallback: &str) -> JsValue {
    if value.is_truthy() {
        value
    } else {
        fallback.into()
    }
}

fn set_text(element: &Element, text: &JsValue) -> Result<(), JsValue> {
    Reflect::set(element, &"textContent".into(), text)?;
    Ok(())
}
