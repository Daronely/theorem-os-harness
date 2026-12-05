use super::{Context, array, enc, error, error_box, escape, field, number, report, select, string};
use crate::browser::Listener;
use std::{cell::RefCell, fmt::Write, rc::Rc};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::spawn_local;
use web_sys::{
    AbortController, Element, HtmlButtonElement, HtmlSelectElement, RequestInit, UrlSearchParams,
};

pub(super) struct Picker {
    _state: Rc<State>,
    _listeners: [Listener; 3],
}

struct State {
    form: Element,
    context: Context,
    self_id: String,
    person_id: String,
    read: RefCell<Option<AbortController>>,
}

impl Picker {
    pub(super) fn mount(
        root: &Element,
        context: Context,
        self_id: String,
        person_id: String,
    ) -> Result<Self, JsValue> {
        root.set_inner_html(
            r#"<form class="research-project-picker" data-researcher-project-picker></form>"#,
        );
        let form = select(root, "form")?;
        let state = Rc::new(State {
            form: form.clone(),
            context,
            self_id,
            person_id,
            read: RefCell::default(),
        });
        let submit = {
            let weak = Rc::downgrade(&state);
            Listener::new(form.clone().into(), "submit", move |event| {
                event.prevent_default();
                if let Some(state) = weak.upgrade() {
                    report(state.open_project());
                }
            })?
        };
        let change = {
            let weak = Rc::downgrade(&state);
            Listener::new(form.clone().into(), "change", move |event| {
                if let Some(state) = weak.upgrade()
                    && let Some(input) = event
                        .target()
                        .and_then(|target| target.dyn_into::<HtmlSelectElement>().ok())
                {
                    report(select(&state.form, "button[type=submit]").map(|submit| {
                        submit
                            .unchecked_into::<HtmlButtonElement>()
                            .set_disabled(input.value().is_empty());
                    }));
                }
            })?
        };
        let retry = {
            let weak = Rc::downgrade(&state);
            Listener::new(form.into(), "click", move |event| {
                if let Some(state) = weak.upgrade()
                    && event
                        .target()
                        .and_then(|target| target.dyn_into::<Element>().ok())
                        .is_some_and(|target| target.has_attribute("data-project-picker-retry"))
                {
                    report(state.refresh());
                }
            })?
        };
        state.refresh()?;
        Ok(Self {
            _state: state,
            _listeners: [submit, change, retry],
        })
    }
}

impl State {
    fn refresh(self: &Rc<Self>) -> Result<(), JsValue> {
        if let Some(read) = self.read.take() {
            read.abort();
        }
        self.form.set_inner_html(&format!(
            r#"<p class="research-status" role="status">{}</p>"#,
            self.context
                .text("正在读取我管理的题目…", "Loading theorems I manage…"),
        ));
        let read = AbortController::new()?;
        let signal = read.signal();
        self.read.replace(Some(read));
        let weak = Rc::downgrade(self);
        let context = self.context.clone();
        let author = enc(&self.self_id);
        spawn_local(async move {
            let result: Result<Vec<(String, String)>, JsValue> =
                async {
                    let mut projects = Vec::new();
                    let mut offset = 0.0;
                    loop {
                        let options = RequestInit::new();
                        options.set_signal(Some(&signal));
                        let page = context.transport.request(
                        format!("/api/research/theorems?author={author}&offset={offset}&limit=100"),
                        options.unchecked_into(),
                    ).await?;
                        for project in array(&page, "items").iter() {
                            if field(&field(&project, "permissions"), "manage").as_bool()
                                == Some(true)
                            {
                                projects.push((string(&project, "id"), string(&project, "title")));
                            }
                        }
                        let Some(next) = number(&page, "nextOffset").filter(|next| *next > offset)
                        else {
                            return Ok(projects);
                        };
                        offset = next;
                    }
                }
                .await;
            let Some(state) = weak.upgrade().filter(|_| !signal.aborted()) else {
                return;
            };
            state.read.take();
            report(state.render(result));
        });
        Ok(())
    }

    fn render(&self, result: Result<Vec<(String, String)>, JsValue>) -> Result<(), JsValue> {
        let context = &self.context;
        let projects = match result {
            Ok(projects) => projects,
            Err(cause) => {
                self.form.set_inner_html(&format!(
                    r#"{}<button class="text-button" type="button" data-project-picker-retry>{}</button>"#,
                    error_box(&error(context, &cause)),
                    context.text("重新读取我的题目", "Reload my theorems"),
                ));
                return Ok(());
            }
        };
        if projects.is_empty() {
            let params = UrlSearchParams::new()?;
            params.set("collection", "research");
            params.set("create", "1");
            params.set("addResearcher", &self.person_id);
            let href = context.context_href(&format!("theorems.html?{}", params.to_string()));
            self.form.set_inner_html(&format!(
                r#"<p class="research-status">{} <a href="{}">{} →</a></p>"#,
                context.text(
                    "还没有可管理的题目。",
                    "You have no theorems to manage yet."
                ),
                escape(&href),
                context.text("创建题目", "Create a theorem"),
            ));
            return Ok(());
        }
        let mut html = format!(
            r#"<label class="research-field"><span>{}</span><select required><option value="">{}</option>"#,
            context.text("选择我管理的题目", "Choose a theorem I manage"),
            context.text("选择题目", "Select a theorem"),
        );
        for (id, title) in projects {
            write!(
                html,
                r#"<option value="{}">{}</option>"#,
                escape(&id),
                escape(&title)
            )
            .unwrap();
        }
        write!(
            html,
            r#"</select></label><p class="research-field-note">{}</p><button type="submit" class="button" disabled>{}</button>"#,
            context.text("这里只预填成员，保存后才会加入题目。", "This only prefills the member form. Save there to add the collaborator."),
            context.text("前往成员表单", "Open member form"),
        ).unwrap();
        self.form.set_inner_html(&html);
        Ok(())
    }

    fn open_project(&self) -> Result<(), JsValue> {
        let select = select(&self.form, "select")?.unchecked_into::<HtmlSelectElement>();
        let id = select.value();
        if !id.is_empty() {
            let href = self
                .context
                .context_href(&format!("theorems.html?id={}", enc(&id)));
            self.context.window.location().assign(&format!(
                "{href}&addResearcher={}#research-members",
                enc(&self.person_id)
            ))?;
        }
        Ok(())
    }
}

impl Drop for State {
    fn drop(&mut self) {
        if let Some(read) = self.read.take() {
            read.abort();
        }
    }
}
