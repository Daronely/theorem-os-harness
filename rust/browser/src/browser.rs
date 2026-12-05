#[cfg(feature = "workbench")]
pub(crate) use crate::browser_translate::translated;
use js_sys::{Array, Object, Reflect};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{Animation, Element, Event, EventTarget};

pub(crate) struct Listener {
    target: EventTarget,
    event: &'static str,
    capture: bool,
    handler: Closure<dyn FnMut(Event)>,
}

impl Listener {
    pub(crate) fn new(
        target: EventTarget,
        event: &'static str,
        handler: impl FnMut(Event) + 'static,
    ) -> Result<Self, JsValue> {
        Self::with_capture(target, event, false, handler)
    }

    pub(crate) fn with_capture(
        target: EventTarget,
        event: &'static str,
        capture: bool,
        handler: impl FnMut(Event) + 'static,
    ) -> Result<Self, JsValue> {
        let handler = Closure::new(handler);
        target.add_event_listener_with_callback_and_bool(
            event,
            handler.as_ref().unchecked_ref(),
            capture,
        )?;
        Ok(Self {
            target,
            event,
            capture,
            handler,
        })
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        let _ = self.target.remove_event_listener_with_callback_and_bool(
            self.event,
            self.handler.as_ref().unchecked_ref(),
            self.capture,
        );
    }
}

// The stable web-sys bindings do not yet expose Element.animate with an options object.
#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(extends = Element)]
    type AnimatedElement;

    #[wasm_bindgen(method, catch, js_name = animate)]
    fn animate_keyframes(
        this: &AnimatedElement,
        keyframes: &Array,
        options: &Object,
    ) -> Result<Animation, JsValue>;
}

pub(crate) fn animate(
    element: &Element,
    keyframes: [(f64, &str); 2],
    duration: f64,
    delay: f64,
    easing: &str,
    fill: &str,
) -> Result<Animation, JsValue> {
    animate_property(
        element,
        "transform",
        keyframes,
        duration,
        delay,
        easing,
        fill,
    )
}

pub(crate) fn animate_property(
    element: &Element,
    property: &str,
    keyframes: [(f64, &str); 2],
    duration: f64,
    delay: f64,
    easing: &str,
    fill: &str,
) -> Result<Animation, JsValue> {
    let frames = Array::new();
    for (opacity, value) in keyframes {
        let frame = Object::new();
        Reflect::set(&frame, &"opacity".into(), &opacity.into())?;
        Reflect::set(&frame, &property.into(), &value.into())?;
        frames.push(&frame);
    }
    let options = Object::new();
    Reflect::set(&options, &"duration".into(), &duration.into())?;
    Reflect::set(&options, &"delay".into(), &delay.into())?;
    Reflect::set(&options, &"easing".into(), &easing.into())?;
    Reflect::set(&options, &"fill".into(), &fill.into())?;
    element
        .unchecked_ref::<AnimatedElement>()
        .animate_keyframes(&frames, &options)
}
