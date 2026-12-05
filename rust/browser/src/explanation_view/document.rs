use super::{
    Context, count, index, indices, list,
    problem::Problem,
    section::{Section, Selection},
    string, title, value,
};
use crate::{
    browser::Listener, explanation_solution_route::build_native,
    solution_route_ui::SolutionRouteView,
};
use js_sys::Function;
use serde_json::Value;
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    rc::Rc,
};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{Element, HtmlDetailsElement, HtmlElement};

pub(super) struct RouteCallbacks {
    pub(super) toggle: Function,
    pub(super) select: Function,
    pub(super) open: Function,
}

struct Route {
    details: HtmlDetailsElement,
    graph: RefCell<Option<SolutionRouteView>>,
    selection: RefCell<String>,
    context: Context,
    data: Rc<Value>,
    proof: String,
    id: String,
    select: Function,
    open: Function,
}

impl Route {
    fn mount(&self) -> Result<(), JsValue> {
        if self.graph.borrow().is_some() {
            return Ok(());
        }
        let model = build_native(&self.data, &self.proof, &self.id, self.context.english);
        let host: HtmlElement = self
            .context
            .add(&self.details, "div", "solution-route-host")?
            .dyn_into()?;
        host.set_attribute("data-solution-route", "")?;
        let prose = self.context.prose.clone();
        match SolutionRouteView::with_rich_renderer(
            host.clone(),
            &model.to_string(),
            false,
            Some(self.select.clone()),
            Some(self.open.clone()),
            Some(Box::new(move |host, content, block| {
                let _ = prose.render_route(host, content, block);
            })),
        ) {
            Ok(graph) => {
                let node = self.selection.borrow();
                if !node.is_empty() {
                    graph.select(&node);
                }
                self.graph.replace(Some(graph));
                Ok(())
            }
            Err(error) => {
                host.remove();
                Err(error)
            }
        }
    }
}

pub(super) struct ReadingDocument {
    data: Rc<Value>,
    sections: Vec<Section>,
    route: Rc<Route>,
    _route_listener: Listener,
    problem: Option<Problem>,
}

impl ReadingDocument {
    pub(super) fn mount(
        cx: &Context,
        host: &Element,
        chosen: &Element,
        data: Value,
        run: &JsValue,
        callbacks: &RouteCallbacks,
        view: &JsValue,
    ) -> Result<Self, JsValue> {
        host.set_text_content(None);
        chosen.set_text_content(None);
        let data = Rc::new(data);
        let article = cx.add(host, "article", "explain-document container")?;
        article.set_attribute(
            "lang",
            if data["language"] == "en" {
                "en"
            } else {
                "zh-CN"
            },
        )?;
        let declarations = list(&data["sections"]);
        if let Some((index, declaration)) = declarations
            .iter()
            .enumerate()
            .find(|(_, d)| d["target"] == true)
        {
            let header = cx.add(&article, "header", "explain-lead")?;
            let heading = cx.add(&header, "h1", "explain-lead-title")?;
            cx.rich(&heading, title(declaration))?;
            let statement = cx.add(&header, "p", "explain-rich explain-lead-statement")?;
            cx.rich(&statement, string(&declaration["statement"]))?;
            let jump = cx.action(&header, "button explain-lead-jump", "proof-jump")?;
            jump.set_attribute("data-target", &index.to_string())?;
            cx.label(&jump, &cx.t("读主定理证明", &[]))?;
            cx.icon(&jump, "arrow-down")?;
        }
        let mainline = mainline(cx, &article, &data, declarations)?;
        let overview = string(&data["overview"]);
        if !mainline && !overview.trim().is_empty() {
            let section = cx.add(&article, "section", "explain-overview")?;
            cx.add(&section, "h2", "")?
                .set_text_content(Some(&cx.t("证明思路", &[])));
            let paragraph = cx.add(&section, "p", "explain-rich")?;
            cx.rich(&paragraph, overview)?;
        }
        let options = cx.add(&article, "div", "explain-reading-options")?;
        if mainline && !overview.trim().is_empty() {
            let detail = disclosure(
                cx,
                &options,
                "explain-overview-detail explain-disclosure",
                "book-open",
                "思路概述",
            )?;
            let paragraph = cx.add(&detail, "p", "explain-rich")?;
            cx.rich(&paragraph, overview)?;
        }
        let details: HtmlDetailsElement = disclosure(
            cx,
            &options,
            "explain-route explain-disclosure",
            "git-branch",
            "依赖图",
        )?
        .dyn_into()?;
        details.set_attribute("data-explain-route", "")?;
        let run_id = value(run, "id").as_string().unwrap_or_default();
        let id = format!(
            "{run_id}:explanation:{}:{}",
            string(&data["target"]),
            string(&data["language"])
        );
        let route = Rc::new(Route {
            details: details.clone(),
            graph: RefCell::new(None),
            selection: RefCell::new(value(view, "node").as_string().unwrap_or_default()),
            context: cx.clone(),
            data: data.clone(),
            proof: value(run, "proof").as_string().unwrap_or_default(),
            id,
            select: callbacks.select.clone(),
            open: callbacks.open.clone(),
        });
        let weak = Rc::downgrade(&route);
        let callback = callbacks.toggle.clone();
        let listener = Listener::new(details.into(), "toggle", move |_| {
            let Some(route) = weak.upgrade() else { return };
            let open = route.details.open();
            if open && let Err(error) = route.mount() {
                wasm_bindgen::throw_val(error);
            }
            let _ = callback.call1(&JsValue::UNDEFINED, &open.into());
        })?;
        provenance(cx, &options, &data)?;
        let problem = data
            .get("problem")
            .filter(|problem| !problem.is_null())
            .map(|problem| Problem::mount(cx, &article, chosen, problem))
            .transpose()?;
        let sections = declarations
            .iter()
            .enumerate()
            .map(|(index, declaration)| {
                Section::mount(cx, &article, declaration, index, declarations.len())
            })
            .collect::<Result<_, _>>()?;
        Ok(Self {
            data,
            sections,
            route,
            _route_listener: listener,
            problem,
        })
    }

    pub(super) fn update(&mut self, cx: &Context, view: &JsValue) -> Result<(), JsValue> {
        let active = value(view, "active");
        let active_section = index(&value(&active, "section"));
        let statement = value(&active, "statement").as_bool().unwrap_or_default();
        let step = index(&value(&active, "step"));
        let gap = index(&value(view, "gap"));
        let opened = indices(&value(view, "opened"))
            .into_iter()
            .collect::<HashSet<_>>();
        let outline = value(view, "detail").as_string().as_deref() == Some("outline");
        let declarations = list(&self.data["sections"]);
        let owned = owned(declarations);
        for (position, section) in self.sections.iter_mut().enumerate() {
            let selected = active_section == Some(position);
            section.update(
                cx,
                position,
                Selection {
                    folded: outline && !opened.contains(&position),
                    active: selected,
                    statement: selected && statement,
                    step: if selected { step } else { None },
                    gap: if selected { gap } else { None },
                },
                declarations,
                &owned,
            )?;
        }
        let selection = value(view, "node").as_string().unwrap_or_default();
        if *self.route.selection.borrow() != selection {
            self.route.selection.replace(selection.clone());
            if let Some(graph) = self.route.graph.borrow().as_ref() {
                graph.select(&selection);
            }
        }
        let open = value(view, "routeOpen").as_bool().unwrap_or_default();
        if open != self.route.details.open() {
            self.route.details.set_open(open);
        }
        if open {
            self.route.mount()?;
        }
        if let Some(problem) = &mut self.problem {
            problem.update(cx, &indices(&value(view, "chosen")), &value(view, "step"))?;
        }
        Ok(())
    }
}

fn owned(declarations: &[Value]) -> HashMap<&str, usize> {
    declarations
        .iter()
        .enumerate()
        .map(|(index, item)| (string(&item["name"]), index))
        .collect()
}

fn disclosure(
    cx: &Context,
    parent: &Element,
    class: &str,
    icon: &str,
    label: &str,
) -> Result<Element, JsValue> {
    let details = cx.add(parent, "details", class)?;
    let summary = cx.add(&details, "summary", "")?;
    cx.icon(&summary, icon)?;
    cx.label(&summary, &cx.t(label, &[]))?;
    Ok(details)
}

fn mainline(
    cx: &Context,
    article: &Element,
    data: &Value,
    declarations: &[Value],
) -> Result<bool, JsValue> {
    let owned = owned(declarations);
    let stages = list(&data["route"])
        .iter()
        .filter_map(|stage| {
            let claim = string(&stage["claim"]);
            let mut seen = HashSet::new();
            let sections = list(&stage["declarations"])
                .iter()
                .filter_map(|item| owned.get(string(item)).copied())
                .filter(|index| seen.insert(*index))
                .collect::<Vec<_>>();
            (!sections.is_empty() && !claim.trim().is_empty()).then_some((claim, sections))
        })
        .collect::<Vec<_>>();
    if stages.is_empty() {
        return Ok(false);
    }
    let section = cx.add(
        article,
        "section",
        "explain-overview explain-mainline-section",
    )?;
    section.set_attribute("aria-labelledby", "explain-mainline-heading")?;
    let heading = cx.add(&section, "h2", "")?;
    heading.set_attribute("id", "explain-mainline-heading")?;
    heading.set_text_content(Some(&cx.t("证明主线", &[])));
    let line = cx.add(&section, "ol", "explain-mainline")?;
    for (stage, (claim, declarations_in_stage)) in stages.into_iter().enumerate() {
        let item = cx.add(&line, "li", "")?;
        let paragraph = cx.add(&item, "p", "explain-rich explain-mainline-claim")?;
        cx.rich(&paragraph, claim)?;
        let container = if declarations_in_stage.len() > 3 {
            let details = cx.add(&item, "details", "explain-mainline-declarations")?;
            cx.add(&details, "summary", "")?
                .set_text_content(Some(&cx.t(
                    "相关声明（{0}）",
                    &[&declarations_in_stage.len().to_string()],
                )));
            details
        } else {
            item
        };
        let links = cx.add(&container, "ul", "explain-mainline-links")?;
        for index in declarations_in_stage {
            let item = cx.add(&links, "li", "")?;
            let jump = cx.action(&item, "text-button", "mainline-jump")?;
            jump.set_attribute("data-stage", &stage.to_string())?;
            jump.set_attribute("data-target", &index.to_string())?;
            let heading = cx.add(&jump, "span", "")?;
            cx.rich(&heading, title(&declarations[index]))?;
            cx.icon(&jump, "arrow-down")?;
        }
    }
    Ok(true)
}

fn provenance(cx: &Context, parent: &Element, data: &Value) -> Result<(), JsValue> {
    let details = disclosure(
        cx,
        parent,
        "explain-reviews explain-provenance explain-disclosure",
        "shield-check",
        "讲解来源与审阅",
    )?;
    cx.add(&details, "p", "")?.set_text_content(Some(&cx.t(
        "Lean 已检查证明。讲解由模型撰写，{0} 个审核模型逐步对照 Lean 核对，未经人工审阅。",
        &[&count(&data["auditors"]).to_string()],
    )));
    let linked_document = list(&data["sections"]).iter().any(|section| {
        !list(&section["statementLinks"]).is_empty()
            || list(&section["steps"])
                .iter()
                .any(|step| !list(&step["links"]).is_empty())
    });
    if linked_document {
        cx.add(&details, "p", "")?.set_text_content(Some(&cx.t(
            "讲解中划虚线的短语各对应一段 Lean，点它标出那段 Lean；审核模型核对过每一对。",
            &[],
        )));
    }
    let facts = cx.add(&details, "dl", "facts explain-facts")?;
    let metrics = &data["metrics"];
    for (label, metric) in [
        ("声明数", "declarations"),
        ("步骤数", "steps"),
        ("引用数", "citations"),
    ] {
        cx.fact(
            &facts,
            label,
            &count(&metrics[metric]).to_string(),
            false,
            false,
        )?;
    }
    let proof_lines = count(&metrics["proofLines"]);
    if proof_lines > 0 {
        cx.fact(
            &facts,
            "逐步讲到的证明行",
            &format!("{}/{proof_lines}", count(&metrics["explainedLines"])),
            false,
            false,
        )?;
    }
    let ambiguous = count(&metrics["ambiguousExcerpts"]);
    if ambiguous > 0 {
        cx.fact(
            &facts,
            "重复出现的引用片段",
            &ambiguous.to_string(),
            false,
            false,
        )?;
    }
    cx.fact(&facts, "模型", string(&data["model"]), true, false)?;
    let effort = match string(&data["effort"]) {
        "none" => "不设置",
        "low" => "低",
        "medium" => "中",
        "high" => "高",
        "xhigh" => "很高",
        "max" => "最高",
        value => value,
    };
    cx.fact(&facts, "推理强度", &cx.t(effort, &[]), false, false)?;
    cx.fact(
        &facts,
        "审核轮次",
        &count(&data["rounds"]).to_string(),
        false,
        false,
    )?;
    let tokens = if data["tokens"].is_null() {
        cx.t("未记录", &[])
    } else {
        cx.tokens(count(&data["tokens"]))
    };
    cx.fact(&facts, "Token 用量", &tokens, false, false)?;
    cx.fact(
        &facts,
        "Lean 工具链",
        string(&data["toolchain"]),
        true,
        true,
    )?;
    if let Some(revision) = data["mathlibRevision"]
        .as_str()
        .filter(|revision| !revision.is_empty())
    {
        cx.fact(&facts, "Mathlib 版本", revision, true, true)?;
    }
    let axioms = list(&data["axioms"]).iter().map(string).collect::<Vec<_>>();
    let axioms = if axioms.is_empty() {
        cx.t("无", &[])
    } else {
        axioms.join(", ")
    };
    cx.fact(&facts, "依赖的公理", &axioms, true, false)?;
    Ok(())
}
