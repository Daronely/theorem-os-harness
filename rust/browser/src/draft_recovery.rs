use crate::{
    browser::Listener,
    task_draft::{decode, editable_task_draft, envelope, get, matches, own, put, record, snapshot},
    workbench_messages::translate,
};
use js_sys::{Array, Function, JSON, Object, Promise, Reflect};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::spawn_local;
use web_sys::{HtmlButtonElement, HtmlDialogElement, HtmlElement};

const KEY: &str = "theorem-os.web-draft-recovery.v1";
const REASONS: &[&str] = &[
    "template", "reset", "reuse", "import", "source", "edit", "paste",
];

#[derive(Clone)]
struct Recovery {
    draft: Object,
    libraries: Option<Array>,
    reason: String,
    persisted: bool,
}

#[wasm_bindgen]
pub struct DraftRecovery {
    storage: Function,
    current: Option<Recovery>,
}

#[wasm_bindgen]
impl DraftRecovery {
    #[wasm_bindgen(constructor)]
    pub fn new(storage: Function) -> Self {
        Self {
            storage,
            current: None,
        }
    }

    #[wasm_bindgen(getter)]
    pub fn current(&self) -> Result<JsValue, JsValue> {
        let Some(recovery) = self.current.as_ref() else {
            return Ok(JsValue::UNDEFINED);
        };
        let output = Object::new();
        put(
            &output,
            "draft",
            snapshot(recovery.draft.clone().into())?.as_ref(),
        )?;
        put(&output, "reason", &recovery.reason.clone().into())?;
        put(&output, "persisted", &recovery.persisted.into())?;
        if let Some(libraries) = &recovery.libraries {
            put(
                &output,
                "libraries",
                library_refs(libraries.clone().into())?.as_ref(),
            )?;
        }
        Ok(output.into())
    }

    pub fn load(&mut self) {
        self.current = None;
        match self.read() {
            Ok(value) => self.current = value,
            Err(_) => self.remove_stored(),
        }
    }

    pub fn remember(
        &mut self,
        before: JsValue,
        after: JsValue,
        reason: String,
        libraries: JsValue,
    ) -> Result<(), JsValue> {
        let draft = snapshot(before)?;
        if JSON::stringify(draft.as_ref())? == JSON::stringify(snapshot(after)?.as_ref())? {
            return Ok(());
        }
        let recovery = Recovery {
            draft,
            reason,
            persisted: false,
            libraries: (!libraries.is_undefined())
                .then(|| library_refs(libraries))
                .transpose()?,
        };
        self.current = Some(recovery);
        let persisted = self.write(self.current.as_ref().unwrap()).is_ok();
        self.current.as_mut().unwrap().persisted = persisted;
        if !persisted {
            self.remove_stored();
        }
        Ok(())
    }

    pub fn clear(&mut self) {
        self.current = None;
        self.remove_stored();
    }
}

impl DraftRecovery {
    fn storage_method(&self, method: &str, value: Option<&JsValue>) -> Result<JsValue, JsValue> {
        let storage = self.storage.call0(&JsValue::UNDEFINED)?;
        let call: Function = Reflect::get(&storage, &method.into())?.dyn_into()?;
        if let Some(value) = value {
            call.call2(&storage, &KEY.into(), value)
        } else {
            call.call1(&storage, &KEY.into())
        }
    }

    fn remove_stored(&self) {
        let _ = self.storage_method("removeItem", None);
    }

    fn read(&self) -> Result<Option<Recovery>, JsValue> {
        let raw = self.storage_method("getItem", None)?;
        let Some(raw) = raw.as_string().filter(|raw| !raw.is_empty()) else {
            return Ok(None);
        };
        let input = record(JSON::parse(&raw)?)?;
        if own(&input, "schema")? != KEY {
            return Err(JsValue::UNDEFINED);
        }
        let reason = own(&input, "reason")?
            .as_string()
            .filter(|reason| REASONS.contains(&reason.as_str()))
            .ok_or(JsValue::UNDEFINED)?;
        let draft = decode(own(&input, "task")?)?;
        let libraries = get(&input, "libraries")?.map(library_refs).transpose()?;
        Ok(Some(Recovery {
            draft,
            libraries,
            reason,
            persisted: true,
        }))
    }

    fn write(&self, recovery: &Recovery) -> Result<(), JsValue> {
        let output = Object::new();
        put(&output, "schema", &KEY.into())?;
        put(&output, "reason", &recovery.reason.clone().into())?;
        put(
            &output,
            "task",
            envelope(recovery.draft.clone().into())?.as_ref(),
        )?;
        if let Some(libraries) = &recovery.libraries {
            put(&output, "libraries", libraries.as_ref())?;
        }
        self.storage_method("setItem", Some(JSON::stringify(output.as_ref())?.as_ref()))?;
        Ok(())
    }
}

struct RestoreContext {
    owner: String,
    revision: f64,
    selected_id: JsValue,
    composing: bool,
    libraries: String,
    unresolved: bool,
}

struct RecoveryPanel {
    recovery: RefCell<DraftRecovery>,
    panel: HtmlElement,
    text: HtmlElement,
    local: HtmlElement,
    restore: [HtmlButtonElement; 2],
    settings: HtmlDialogElement,
    english: bool,
    state: Function,
    prepare: Function,
    apply: Function,
    toast: Function,
    focus: Function,
    submitting: Cell<bool>,
    restoring: Cell<bool>,
}

#[wasm_bindgen]
pub struct WorkbenchDraftRecovery {
    panel: Rc<RecoveryPanel>,
    _listeners: Vec<Listener>,
}

#[wasm_bindgen]
impl WorkbenchDraftRecovery {
    #[wasm_bindgen(constructor)]
    pub fn new(
        panel: HtmlElement,
        english: bool,
        storage: Function,
        state: Function,
        prepare: Function,
        apply: Function,
        toast: Function,
        focus: Function,
    ) -> Result<Self, JsValue> {
        let document = panel
            .owner_document()
            .ok_or("Missing draft recovery document")?;
        let element = |id: &str| {
            document
                .get_element_by_id(id)
                .ok_or_else(|| JsValue::from(format!("Missing draft recovery element {id}")))
        };
        let panel = Rc::new(RecoveryPanel {
            recovery: RefCell::new(DraftRecovery::new(storage)),
            panel,
            text: element("draft-recovery-text")?.dyn_into()?,
            local: element("draft-recovery-local")?.dyn_into()?,
            restore: [
                element("restore-draft")?.dyn_into()?,
                element("restore-draft-settings")?.dyn_into()?,
            ],
            settings: element("run-settings")?.dyn_into()?,
            english,
            state,
            prepare,
            apply,
            toast,
            focus,
            submitting: Cell::new(false),
            restoring: Cell::new(false),
        });
        let mut listeners = Vec::new();
        for button in &panel.restore {
            let weak = Rc::downgrade(&panel);
            listeners.push(Listener::new(button.clone().into(), "click", move |_| {
                if let Some(panel) = weak.upgrade() {
                    panel.restore();
                }
            })?);
        }
        let weak = Rc::downgrade(&panel);
        listeners.push(Listener::new(
            element("dismiss-draft-recovery")?.into(),
            "click",
            move |_| {
                if let Some(panel) = weak.upgrade() {
                    panel.clear();
                    let _ = panel.focus.call0(&JsValue::UNDEFINED);
                }
            },
        )?);
        Ok(Self {
            panel,
            _listeners: listeners,
        })
    }

    pub fn update(&self, submitting: bool) {
        self.panel.submitting.set(submitting);
        self.panel.render();
    }

    pub fn load(&self) {
        self.panel.recovery.borrow_mut().load();
        self.panel.render();
    }

    pub fn remember(
        &self,
        before: JsValue,
        after: JsValue,
        reason: String,
        libraries: JsValue,
    ) -> Result<(), JsValue> {
        self.panel
            .recovery
            .borrow_mut()
            .remember(before, after, reason, libraries)?;
        self.panel.render();
        Ok(())
    }

    pub fn clear(&self) {
        self.panel.clear();
    }
}

impl RecoveryPanel {
    fn render(&self) {
        let recovery = self.recovery.borrow();
        let hidden = recovery.current.is_none();
        self.panel.set_hidden(hidden);
        for button in &self.restore {
            button.set_hidden(hidden);
            button.set_disabled(self.submitting.get() || self.restoring.get());
        }
        let Some(recovery) = &recovery.current else {
            return;
        };
        let label = match recovery.reason.as_str() {
            "template" => "已切换示例",
            "reset" => "已重置草稿",
            "reuse" => "已复用任务",
            "import" => "已载入任务文件",
            "source" => "已导入 Lean 文件",
            "edit" => "已应用源码编辑",
            "paste" => "粘贴的 Lean 代码已设为原始题目",
            _ => return,
        };
        let text = translate(self.english, label, &[]);
        if self.text.text_content().as_deref() != Some(&text) {
            self.text.set_text_content(Some(&text));
        }
        self.local.set_hidden(recovery.persisted);
    }

    fn context(&self) -> Result<Option<RestoreContext>, JsValue> {
        let value = self.state.call0(&JsValue::UNDEFINED)?;
        let property = |key: &str| Reflect::get(&value, &key.into());
        let Some(owner) = property("owner")?.as_string() else {
            return Ok(None);
        };
        if property("submitting")?.is_truthy() {
            return Ok(None);
        }
        Ok(Some(RestoreContext {
            owner,
            revision: property("revision")?
                .as_f64()
                .ok_or("Missing draft revision")?,
            selected_id: property("selectedId")?,
            composing: property("composing")?.is_truthy(),
            libraries: String::from(JSON::stringify(&property("libraries")?)?),
            unresolved: property("unresolved")?.is_truthy(),
        }))
    }

    fn clear(&self) {
        self.recovery.borrow_mut().clear();
        self.render();
    }

    fn notify(&self, text: &str) {
        let _ = self.toast.call1(&JsValue::UNDEFINED, &text.into());
    }

    fn restore(self: &Rc<Self>) {
        if self.restoring.get() {
            return;
        }
        let Some(recovery) = self.recovery.borrow().current.clone() else {
            return;
        };
        let Ok(Some(context)) = self.context() else {
            return;
        };
        let identity = self.identity();
        let from_settings = self.settings.open();
        self.restoring.set(true);
        self.render();
        let panel = self.clone();
        spawn_local(async move {
            if let Err(error) = panel
                .apply_recovery(recovery, context, identity, from_settings)
                .await
            {
                let detail = error
                    .dyn_ref::<js_sys::Error>()
                    .and_then(|error| error.message().as_string())
                    .unwrap_or_else(|| translate(panel.english, "请求失败，请重试", &[]));
                let prefix = if panel.english {
                    "Could not restore the fixed dependencies. Your drafts are preserved; retry Undo. "
                } else {
                    "暂时无法恢复固定依赖，两份草稿均已保留，请重新撤销。"
                };
                panel.notify(&format!("{prefix}{detail}"));
            }
            panel.restoring.set(false);
            panel.render();
        });
    }

    fn identity(&self) -> Option<String> {
        let recovery = self.recovery.borrow().current().ok()?;
        if recovery.is_undefined() {
            return None;
        }
        JSON::stringify(&recovery).ok().map(String::from)
    }

    async fn apply_recovery(
        &self,
        recovery: Recovery,
        before: RestoreContext,
        identity: Option<String>,
        from_settings: bool,
    ) -> Result<(), JsValue> {
        let pinned = recovery
            .libraries
            .as_ref()
            .filter(|libraries| libraries.length() > 0);
        let environment =
            pinned.and_then(|_| own(&recovery.draft, "environment").ok()?.as_string());
        let draft = editable_task_draft(recovery.draft, before.unresolved, environment)?;
        let selected = if let Some(libraries) = pinned {
            let environment = own(&draft, "environment")?;
            let team = get(&draft, "nativeTeamCapacity")?.is_some_and(|value| value.is_truthy());
            let request =
                self.prepare
                    .call3(&JsValue::UNDEFINED, libraries, &environment, &team.into())?;
            Promise::resolve(&request).await?
        } else {
            JsValue::UNDEFINED
        };
        let unchanged = self.context()?.is_some_and(|current| {
            current.owner == before.owner
                && current.revision == before.revision
                && current.selected_id == before.selected_id
                && current.composing == before.composing
                && current.libraries == before.libraries
        });
        if !unchanged || identity != self.identity() {
            self.notify(if self.english {
                "The draft changed while checking its dependencies. Choose Undo again."
            } else {
                "核对依赖期间草稿已变化，请重新选择撤销。"
            });
            return Ok(());
        }
        self.clear();
        self.apply.call4(
            &JsValue::UNDEFINED,
            &draft,
            &selected,
            &recovery.libraries.is_some().into(),
            &from_settings.into(),
        )?;
        self.notify(&translate(
            self.english,
            "已恢复替换前的草稿，请重新填写 API Key",
            &[],
        ));
        Ok(())
    }
}

fn library_refs(value: JsValue) -> Result<Array, JsValue> {
    let input: Array = value.dyn_into()?;
    if input.length() > 32 {
        return Err(js_sys::Error::new("Invalid recovery libraries").into());
    }
    let output = Array::new();
    for item in input.iter() {
        let item = record(item)?;
        let reference = Object::new();
        for (key, pattern) in [
            ("assetId", r"^[A-Za-z0-9_-]{1,128}$"),
            ("version", r"^[A-Za-z0-9._-]{1,64}$"),
            ("digest", r"^[a-f0-9]{64}$"),
        ] {
            let Some(value) =
                get(&item, key)?.filter(|value| key != "digest" || !value.is_undefined())
            else {
                if key == "digest" {
                    continue;
                }
                return Err(js_sys::Error::new("Invalid recovery libraries").into());
            };
            if !matches(&value, pattern) {
                return Err(js_sys::Error::new("Invalid recovery libraries").into());
            }
            put(&reference, key, &value)?;
        }
        output.push(reference.as_ref());
    }
    Ok(output)
}
