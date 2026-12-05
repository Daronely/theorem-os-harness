use crate::{
    browser::Listener,
    research_page::{Context, Mounted, ResearchPage, element, mount_page},
};
use serde_json::Value;
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{AbortSignal, Element, UrlSearchParams};

mod directory;
mod own;
mod profile;

impl Context {
    fn people_href(&self, user: Option<&str>) -> String {
        let search = self.search();
        let params = UrlSearchParams::new().expect("empty query");
        if let Some(id) = user {
            params.set("id", id);
        }
        for name in ["q", "field", "offset"] {
            if let Some(value) = search.get(name).filter(|value| !value.is_empty()) {
                params.set(name, &value);
            }
        }
        let query = String::from(params.to_string());
        if query.is_empty() {
            self.context_href("people.html")
        } else {
            self.context_href(&format!("people.html?{query}"))
        }
    }

    fn login_href(&self) -> String {
        let location = self.window.location();
        self.sign_in_href(&format!(
            "/people.html{}{}",
            location.search().unwrap_or_default(),
            location.hash().unwrap_or_default(),
        ))
    }

    async fn request_text(&self, url: &str, signal: Option<&AbortSignal>) -> Result<Value, String> {
        self.request(url, signal)
            .await
            .map_err(|cause| self.error(&cause))
    }
}
fn mount_view(root: &Element, context: Context) -> Result<Mounted, JsValue> {
    let search = context.search();
    let selected = search.get("id").unwrap_or_else(|| {
        if search.get("editProfile").as_deref() == Some("1") {
            context.own_id.clone()
        } else {
            String::new()
        }
    });
    let own = !selected.is_empty() && selected == context.own_id;
    let directory = selected.is_empty();
    root.set_inner_html(
            r#"<div class="research-heading">
                <div><span class="research-eyebrow">TheoremOS / People</span><h1 data-people-profile-title></h1><p data-people-intro></p></div>
                <div class="research-heading-actions"></div>
            </div><div data-people-body></div>"#,
        );
    let title = element(root, "h1")?;
    title.set_text_content(Some(if directory {
        context.text("发现数学家", "Discover mathematicians")
    } else if own {
        context.text("我的主页", "My profile")
    } else {
        context.text("数学家主页", "Researcher profile")
    }));
    let intro = element(root, "[data-people-intro]")?;
    if directory {
        intro.set_attribute("data-people-directory-intro", "")?;
        intro.set_text_content(Some(context.text(
            "按姓名、简介或研究领域寻找数学家，再从主页了解他们的研究。",
            "Find mathematicians by name, biography or field, then explore their research.",
        )));
    } else {
        intro.set_attribute("data-people-profile-intro", "")?;
        intro.set_text_content(Some(context.text(
            "了解研究方向、参与的定理与贡献来源。",
            "Explore research interests, theorem projects and contributions.",
        )));
    }
    let actions = element(root, ".research-heading-actions")?;
    let link = |text: &str, href: &str| -> Result<Element, JsValue> {
        let link = context.document.create_element("a")?;
        link.set_class_name("button");
        link.set_attribute("href", href)?;
        link.set_text_content(Some(text));
        actions.append_child(&link)?;
        Ok(link)
    };
    if !directory {
        link(
            context.text("发现数学家", "Discover mathematicians"),
            &context.people_href(None),
        )?;
    }
    let account = if context.authenticated && !context.own_id.is_empty() {
        link(
            context.text("我的主页", "My profile"),
            &context.people_href(Some(&context.own_id)),
        )?
    } else {
        link(
            context.text("登录参与研究", "Sign in to collaborate"),
            &context.login_href(),
        )?
    };
    account.set_attribute("data-people-account-link", "")?;
    if own {
        account.set_attribute("aria-current", "page")?;
        link(
            context.text("完善我的资料", "Complete my profile"),
            "#profile-management",
        )?
        .set_attribute("data-people-edit-profile", "")?;
    }
    if context.authenticated {
        link(
            context.text("我的 Agent 与 Skill", "My agents and skills"),
            &context.context_href("library.html?mine=1&type=agent"),
        )?;
    }
    let body = element(root, "[data-people-body]")?;
    if directory {
        directory::mount(&body, context)
    } else {
        let document = context.document.clone();
        let edit = Listener::new(root.clone().into(), "click", move |event| {
            if event
                .target()
                .and_then(|node| node.dyn_into::<Element>().ok())
                .is_some_and(|node| node.has_attribute("data-people-edit-profile"))
            {
                let _ = profile::reveal_editor(&document);
            }
        })?;
        let profile = profile::mount(&body, context, selected)?;
        Ok(Mounted::new((profile, edit)))
    }
}

#[wasm_bindgen]
pub fn mount_research_people() -> Result<ResearchPage, JsValue> {
    mount_page(("数学家", "Mathematicians"), mount_view)
}
