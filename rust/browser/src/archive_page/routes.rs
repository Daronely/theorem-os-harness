use super::*;
use crate::{archive_solution_route::build_routes_for_run, solution_route_ui::SolutionRouteView};
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct Routes {
    mounted: Option<Mounted>,
    modes: HashMap<(String, String), String>,
}

struct Mounted {
    root: Element,
    key: (String, String),
    models: Vec<Value>,
    view: SolutionRouteView,
}

impl Routes {
    pub(super) fn switch_mode(&mut self, button: &Element, mode: &str) -> Result<(), JsValue> {
        let Some(mounted) = self
            .mounted
            .as_ref()
            .filter(|mount| mount.root.contains(Some(button)))
        else {
            return Ok(());
        };
        let Some(model) = mounted.models.iter().find(|model| model["basis"] == mode) else {
            return Ok(());
        };
        mounted.view.update(&model.to_string())?;
        self.modes.insert(mounted.key.clone(), mode.to_owned());
        let buttons = mounted.root.query_selector_all("[data-solution-mode]")?;
        for index in 0..buttons.length() {
            if let Some(item) = buttons
                .item(index)
                .and_then(|node| node.dyn_into::<Element>().ok())
            {
                item.set_attribute(
                    "aria-pressed",
                    if item == *button { "true" } else { "false" },
                )?;
            }
        }
        Ok(())
    }
}

impl Page {
    pub(super) fn mount_routes(self: &Rc<Self>) -> Result<(), JsValue> {
        let root = self
            .inspector
            .query_selector("[data-solution-route-record]")?;
        let mut routes = self.routes.borrow_mut();
        if routes
            .mounted
            .as_ref()
            .is_some_and(|mounted| Some(&mounted.root) == root.as_ref())
        {
            return Ok(());
        }
        routes.mounted = None;
        let Some(root) = root else { return Ok(()) };
        let Some(record) = self.record().filter(|record| {
            data(&root, "solution-route-record").as_deref() == Some(record.id.as_str())
        }) else {
            return Ok(());
        };
        let Some(process) = self.assets.process(&record.id) else {
            return Ok(());
        };
        let run = data(&root, "solution-route-run").unwrap_or_default();
        let models = match self
            .process_data(&process)
            .and_then(|process| build_routes_for_run(&record.value, &process, &run, self.english))
        {
            Ok(models) => models,
            Err(_) => {
                root.set_attribute("data-solution-route-state", "failed")?;
                root.set_text_content(Some(text(
                    self.english,
                    "解题路线载入失败。",
                    "The solution route could not be loaded.",
                )));
                return Ok(());
            }
        };
        let key = (record.id.clone(), run);
        let active = routes
            .modes
            .get(&key)
            .and_then(|mode| models.iter().find(|model| model["basis"] == mode.as_str()))
            .or_else(|| models.iter().find(|model| model["basis"] == "explanation"))
            .unwrap_or(&models[0]);
        let navigation: HtmlElement = self.document.create_element("div")?.dyn_into()?;
        navigation.set_class_name("solution-route-modes");
        navigation.set_hidden(models.len() == 1);
        for model in &models {
            let mode = model["basis"].as_str().unwrap_or_default();
            let button = self.document.create_element("button")?;
            button.set_attribute("type", "button")?;
            button.set_attribute("data-solution-mode", mode)?;
            button.set_attribute(
                "aria-pressed",
                if model == active { "true" } else { "false" },
            )?;
            button.set_text_content(Some(match mode {
                "recorded" => text(self.english, "解题路线", "Solution route"),
                "explanation" => text(self.english, "证明推导", "Derivation"),
                _ => text(self.english, "证明结构", "Proof structure"),
            }));
            navigation.append_child(&button)?;
        }
        let graph: HtmlElement = self.document.create_element("div")?.dyn_into()?;
        root.replace_children_with_node_2(&navigation, &graph);
        let page = Rc::downgrade(self);
        let open = Closure::<dyn Fn(String)>::new(move |target: String| {
            if let Some(page) = page.upgrade()
                && let Ok(detail) = JSON::parse(&target)
            {
                report(page.open_solution(detail));
            }
        });
        let prose = self.prose.clone();
        let view = SolutionRouteView::with_rich_renderer(
            graph,
            &active.to_string(),
            false,
            None,
            Some(open.into_js_value().unchecked_into()),
            Some(Box::new(move |root, text, block| {
                report(prose.render_route(root, text, block));
            })),
        )?;
        root.set_attribute("data-solution-route-state", "ready")?;
        routes.mounted = Some(Mounted {
            root,
            key,
            models,
            view,
        });
        Ok(())
    }
}
