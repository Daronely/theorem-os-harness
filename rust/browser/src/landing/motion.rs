use crate::browser::{Listener, animate};
use js_sys::Array;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{
    Animation, Document, Element, IntersectionObserver, IntersectionObserverEntry,
    IntersectionObserverInit, MediaQueryList, Window,
};

const REVEALS: &str = ".section-heading, .workflow-steps li, .proof-row, .featured-proof, \
    .component-explorer, .component-panel, .module-media, .archive-footer, .start-copy, .faq-list";

struct Runtime {
    observer: IntersectionObserver,
    _callback: Closure<dyn FnMut(Array, IntersectionObserver)>,
    _preference: Listener,
}

impl Drop for Runtime {
    fn drop(&mut self) {
        self.observer.disconnect();
    }
}

thread_local! {
    static MOTION: RefCell<Option<Runtime>> = const { RefCell::new(None) };
}

struct Motion {
    window: Window,
    document: Document,
    reduced_motion: MediaQueryList,
    intro_played: Cell<bool>,
    revealed: RefCell<Vec<Element>>,
    animations: RefCell<Vec<Animation>>,
}

fn matching(document: &Document, selector: &str) -> Vec<Element> {
    document
        .query_selector_all(selector)
        .ok()
        .into_iter()
        .flat_map(|nodes| (0..nodes.length()).filter_map(move |i| nodes.item(i)))
        .filter_map(|node| node.dyn_into::<Element>().ok())
        .collect()
}

fn children(element: &Element) -> Vec<Element> {
    let children = element.children();
    (0..children.length())
        .filter_map(|i| children.item(i))
        .collect()
}

impl Motion {
    fn entrance(
        &self,
        targets: Vec<Element>,
        from: &str,
        opacity: f64,
        duration: i32,
        delay: i32,
        stagger: i32,
    ) {
        for (index, target) in targets.into_iter().enumerate() {
            let delay = delay + index as i32 * stagger;
            let animation = animate(
                &target,
                [(opacity, from), (1.0, "none")],
                duration as f64,
                delay as f64,
                "cubic-bezier(.215,.61,.355,1)",
                "backwards",
            );
            if let Ok(animation) = animation {
                // Remove the effect at its end so resting styles also settle on a controlled page clock.
                let completed = animation.clone();
                let cleanup = Closure::once_into_js(move || completed.cancel());
                let _ = self
                    .window
                    .set_timeout_with_callback_and_timeout_and_arguments_0(
                        cleanup.unchecked_ref(),
                        delay + duration,
                    );
                self.animations.borrow_mut().push(animation);
            }
        }
    }

    fn intro(&self) {
        if self.intro_played.replace(true) {
            return;
        }
        self.entrance(
            matching(&self.document, ".hero-name"),
            "translateY(110%)",
            1.0,
            850,
            0,
            100,
        );
        self.entrance(
            matching(&self.document, ".hero-category, .hero-description"),
            "translateY(12px)",
            0.0,
            650,
            160,
            60,
        );
        self.entrance(
            matching(&self.document, ".hero-actions"),
            "translateY(10px)",
            0.0,
            650,
            280,
            0,
        );
    }

    fn reveal(&self, observer: &IntersectionObserver, entries: Array) {
        if self.reduced_motion.matches() {
            return;
        }
        for entry in entries
            .iter()
            .filter_map(|entry| entry.dyn_into::<IntersectionObserverEntry>().ok())
        {
            if !entry.is_intersecting() {
                continue;
            }
            let target = entry.target();
            observer.unobserve(&target);
            if self.revealed.borrow().contains(&target) {
                continue;
            }
            self.revealed.borrow_mut().push(target.clone());
            let matches = |selector| target.matches(selector).unwrap_or(false);
            let (elements, from, opacity, stagger) = if matches(".proof-row") {
                (children(&target), "translateX(16px)", 0.4, 60)
            } else if matches(".component-explorer") {
                let tabs = target
                    .query_selector_all(".component-tab")
                    .ok()
                    .into_iter()
                    .flat_map(|nodes| (0..nodes.length()).filter_map(move |i| nodes.item(i)))
                    .filter_map(|node| node.dyn_into::<Element>().ok())
                    .collect();
                (tabs, "translateX(-20px)", 0.35, 70)
            } else if matches(".faq-list") {
                (children(&target), "translateX(20px)", 0.4, 80)
            } else if matches(".section-heading, .record-notes, .start-copy, .audience-grid") {
                (children(&target), "translateY(18px)", 0.4, 80)
            } else {
                (vec![target], "translateY(20px)", 0.4, 0)
            };
            self.entrance(elements, from, opacity, 600, 0, stagger);
        }
    }

    fn refresh(&self, observer: &IntersectionObserver) {
        observer.disconnect();
        if self.reduced_motion.matches() {
            for animation in self.animations.borrow_mut().drain(..) {
                animation.cancel();
            }
        } else {
            self.intro();
            let revealed = self.revealed.borrow();
            for target in matching(&self.document, REVEALS) {
                if !revealed.contains(&target) {
                    observer.observe(&target);
                }
            }
        }
    }
}

pub(super) fn mount(
    document: &Document,
    window: &Window,
    reduced_motion: &MediaQueryList,
) -> Result<(), JsValue> {
    let motion = Rc::new(Motion {
        window: window.clone(),
        document: document.clone(),
        reduced_motion: reduced_motion.clone(),
        intro_played: Cell::new(false),
        revealed: RefCell::new(Vec::new()),
        animations: RefCell::new(Vec::new()),
    });
    let reveal = Rc::clone(&motion);
    let callback =
        Closure::<dyn FnMut(Array, IntersectionObserver)>::new(move |entries, observer| {
            reveal.reveal(&observer, entries);
        });
    let options = IntersectionObserverInit::new();
    options.set_root_margin("0px 0px -35px 0px");
    options.set_threshold(&0.08.into());
    let observer =
        IntersectionObserver::new_with_options(callback.as_ref().unchecked_ref(), &options)?;
    motion.refresh(&observer);
    let refresh = observer.clone();
    let preference = Listener::new(reduced_motion.clone().into(), "change", move |_| {
        motion.refresh(&refresh)
    })?;
    MOTION.replace(Some(Runtime {
        observer,
        _callback: callback,
        _preference: preference,
    }));
    Ok(())
}
