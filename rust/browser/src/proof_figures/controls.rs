use super::{FigureStage, render};
use std::rc::Rc;
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{
    AbortSignal, AddEventListenerOptions, DomMatrix, Element, Event, HtmlElement, HtmlInputElement,
    HtmlOutputElement, PointerEvent, SvgGraphicsElement,
};

struct Figure {
    root: Element,
    board: Element,
    readout: Element,
    name: String,
    english: bool,
}

impl Figure {
    fn draw(&self, stage: &str) -> Option<FigureStage> {
        let frame = render(&self.name, stage, self.english)?;
        self.board.set_inner_html(&frame.board);
        self.readout.set_inner_html(&frame.readout);
        Some(frame)
    }
}

fn find(root: &Element, selector: &str) -> Result<Element, JsValue> {
    root.query_selector(selector)?
        .ok_or_else(|| js_sys::Error::new(&format!("Missing figure control {selector}")).into())
}

fn find_all(root: &Element, selector: &str) -> Result<Vec<Element>, JsValue> {
    let nodes = root.query_selector_all(selector)?;
    Ok((0..nodes.length())
        .filter_map(|index| nodes.item(index)?.dyn_into().ok())
        .collect())
}

fn listen(
    target: &Element,
    event: &str,
    signal: &AbortSignal,
    handler: impl FnMut(Event) + 'static,
) -> Result<(), JsValue> {
    let handler = Closure::new(handler);
    let options = AddEventListenerOptions::new();
    options.set_signal(signal);
    target.add_event_listener_with_callback_and_add_event_listener_options(
        event,
        handler.as_ref().unchecked_ref(),
        &options,
    )?;
    let _ = handler.into_js_value();
    Ok(())
}

fn set_pressed(buttons: &[Element], attribute: &str, value: &str) {
    for button in buttons {
        let pressed = button.get_attribute(attribute).as_deref() == Some(value);
        let _ = button.set_attribute("aria-pressed", if pressed { "true" } else { "false" });
    }
}

fn stage_buttons(
    figure: Rc<Figure>,
    prefix: &str,
    stage_name: &str,
    current: &str,
    signal: &AbortSignal,
) -> Result<(), JsValue> {
    let attribute = format!("data-{prefix}-{stage_name}");
    let buttons = Rc::new(find_all(&figure.root, &format!("button[{attribute}]"))?);
    for button in buttons.iter() {
        let Some(stage) = button.get_attribute(&attribute) else {
            continue;
        };
        let figure = figure.clone();
        let buttons = buttons.clone();
        let attribute = attribute.clone();
        let current = format!("data-{prefix}-{current}");
        let state = format!("data-{prefix}-state");
        listen(button, "click", signal, move |_| {
            if let Some(frame) = figure.draw(&stage) {
                let _ = figure.root.set_attribute(&current, &stage);
                if let Some(value) = frame.state {
                    let _ = figure.root.set_attribute(&state, value);
                }
                set_pressed(&buttons, &attribute, &stage);
            }
        })?;
    }
    Ok(())
}

fn mount_convex(figure: Rc<Figure>, signal: &AbortSignal) -> Result<(), JsValue> {
    let input: HtmlInputElement = find(&figure.root, "input[data-convex-mu]")?.dyn_into()?;
    let output: HtmlOutputElement = find(&figure.root, "[data-convex-output]")?.dyn_into()?;
    let reset = find(&figure.root, "button[data-convex-reset]")?;
    let update = Rc::new({
        let input = input.clone();
        move |value: &str| {
            let Some(frame) = figure.draw(value) else {
                return;
            };
            let (Some(control), Some(state)) = (frame.controls.first(), frame.state) else {
                return;
            };
            let value = control.value.to_string();
            input.set_value(&value);
            if let Some(text) = &control.aria_text {
                let _ = input.set_attribute("aria-valuetext", text);
            }
            output.set_value(&control.label);
            let _ = figure.root.set_attribute("data-convex-mu", &value);
            let _ = figure.root.set_attribute("data-convex-section", state);
        }
    });
    listen(&input, "input", signal, {
        let update = update.clone();
        let input = input.clone();
        move |_| update(&input.value())
    })?;
    listen(&reset, "click", signal, {
        let update = update.clone();
        move |_| update("0")
    })?;
    update(&input.value());
    Ok(())
}

fn mount_fiber(figure: Rc<Figure>, signal: &AbortSignal) -> Result<(), JsValue> {
    const STAGE: &str = "data-fiber-stage";
    const CURRENT: &str = "data-fiber-current";
    const BRANCH: &str = "data-fiber-branch";
    const CASE: &str = "data-fiber-case";
    let stages = find_all(&figure.root, "button[data-fiber-stage]")?;
    let branches = find_all(&figure.root, "button[data-fiber-branch]")?;
    let cases: HtmlElement = find(&figure.root, "[data-fiber-cases]")?.dyn_into()?;
    let update = Rc::new({
        let figure = figure.clone();
        let stages = stages.clone();
        let branches = branches.clone();
        move |stage: &str, branch: &str| {
            if figure.draw(&format!("{stage},{branch}")).is_some() {
                let _ = figure.root.set_attribute(CURRENT, stage);
                let _ = figure.root.set_attribute(CASE, branch);
                cases.set_hidden(stage == "sum");
                set_pressed(&stages, STAGE, stage);
                set_pressed(&branches, BRANCH, branch);
            }
        }
    });
    for button in &stages {
        let stage = button.get_attribute(STAGE).unwrap_or_default();
        let update = update.clone();
        let figure = figure.clone();
        listen(button, "click", signal, move |_| {
            if let Some(branch) = figure.root.get_attribute(CASE) {
                update(&stage, &branch);
            }
        })?;
    }
    for button in &branches {
        let branch = button.get_attribute(BRANCH).unwrap_or_default();
        let update = update.clone();
        let figure = figure.clone();
        listen(button, "click", signal, move |_| {
            if let Some(stage) = figure.root.get_attribute(CURRENT) {
                update(&stage, &branch);
            }
        })?;
    }
    Ok(())
}

// PointerEvent coordinates can be fractional even though web-sys exposes
// the inherited MouseEvent accessors as i32.
#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(extends = PointerEvent)]
    type FigurePointerEvent;

    #[wasm_bindgen(method, getter, js_name = clientX)]
    fn client_x_f64(this: &FigurePointerEvent) -> f64;

    #[wasm_bindgen(method, getter, js_name = clientY)]
    fn client_y_f64(this: &FigurePointerEvent) -> f64;
}

fn mount_cover(figure: Rc<Figure>, signal: &AbortSignal) -> Result<(), JsValue> {
    let axes = ["p", "q"].map(|axis| {
        let input: HtmlInputElement = find(
            &figure.root,
            &format!(r#"[data-cover-coordinate="{axis}"]"#),
        )?
        .dyn_into()?;
        let output: HtmlOutputElement =
            find(&figure.root, &format!(r#"[data-cover-output="{axis}"]"#))?.dyn_into()?;
        Ok::<_, JsValue>((input, output))
    });
    let [p, q] = axes;
    let axes = [p?, q?];
    let board: SvgGraphicsElement = figure.board.clone().dyn_into()?;
    let update = Rc::new({
        let axes = axes.clone();
        move |value: &str| {
            let Some(frame) = figure.draw(value) else {
                return;
            };
            let Some(state) = frame.state else {
                return;
            };
            let _ = figure.root.set_attribute("data-cover-corner", state);
            for ((input, output), control) in axes.iter().zip(frame.controls) {
                input.set_value(&control.value.to_string());
                output.set_value(&control.label);
            }
        }
    });
    let update_sliders = Rc::new({
        let axes = axes.clone();
        let update = update.clone();
        move || update(&format!("{},{}", axes[0].0.value(), axes[1].0.value()))
    });
    for (input, _) in &axes {
        let update_sliders = update_sliders.clone();
        listen(input, "input", signal, move |_| update_sliders())?;
    }
    let move_pointer = Rc::new({
        let board = board.clone();
        move |event: &PointerEvent| {
            let Some(transform) = board.get_screen_ctm() else {
                return;
            };
            // SVG returns a DOMMatrix in browsers.
            let transform = transform.unchecked_into::<DomMatrix>().inverse();
            let event = event.unchecked_ref::<FigurePointerEvent>();
            let (x, y) = (event.client_x_f64(), event.client_y_f64());
            let board_x = transform.a() * x + transform.c() * y + transform.e();
            let board_y = transform.b() * x + transform.d() * y + transform.f();
            update(&format!("pointer:{board_x},{board_y}"));
        }
    });
    listen(&board, "pointerdown", signal, {
        let board = board.clone();
        let move_pointer = move_pointer.clone();
        move |event| {
            let event: PointerEvent = event.unchecked_into();
            if event.is_primary() && event.button() == 0 {
                let _ = board.set_pointer_capture(event.pointer_id());
                move_pointer(&event);
            }
        }
    })?;
    listen(&board, "pointermove", signal, {
        let board = board.clone();
        move |event| {
            let event: PointerEvent = event.unchecked_into();
            if board.has_pointer_capture(event.pointer_id()) {
                move_pointer(&event);
            }
        }
    })?;
    listen(&board, "pointerup", signal, {
        let board = board.clone();
        move |event| {
            let event: PointerEvent = event.unchecked_into();
            if board.has_pointer_capture(event.pointer_id()) {
                let _ = board.release_pointer_capture(event.pointer_id());
            }
        }
    })?;
    update_sliders();
    Ok(())
}

#[wasm_bindgen]
pub fn bind_proof_figures(root: &Element, signal: &AbortSignal) -> Result<(), JsValue> {
    for root in find_all(root, "[data-proof-figure]")? {
        let name = root.get_attribute("data-proof-figure").unwrap_or_default();
        let (prefix, board, stage) = match name.as_str() {
            "triangle-matchings" => ("triangle", "picture", Some(("choice", "choice"))),
            "convex-mass-section" => ("convex", "picture", None),
            "four-corner-cover" => ("cover", "picture", None),
            "color-separation" => ("separation", "picture", Some(("case", "current"))),
            "hadamard-fiber" => ("fiber", "picture", None),
            "snaky" => ("snaky", "board", Some(("stage", "current"))),
            "snaky-fork" => ("snaky-fork", "board", Some(("stage", "current"))),
            "truffet-elimination" => ("truffet", "board", Some(("stage", "current"))),
            _ => continue,
        };
        let figure = Rc::new(Figure {
            board: find(&root, &format!("[data-{prefix}-{board}]"))?,
            readout: find(&root, &format!("[data-{prefix}-readout]"))?,
            english: root.get_attribute("data-locale").as_deref() == Some("en"),
            root,
            name,
        });
        match stage {
            Some((stage, current)) => stage_buttons(figure, prefix, stage, current, signal)?,
            None if prefix == "convex" => mount_convex(figure, signal)?,
            None if prefix == "cover" => mount_cover(figure, signal)?,
            None => mount_fiber(figure, signal)?,
        }
    }
    Ok(())
}
