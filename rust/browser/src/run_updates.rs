use crate::browser::Listener;
use js_sys::Function;
use serde::Deserialize;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{EventSource, EventTarget, MessageEvent};

#[derive(Deserialize)]
struct RunInvalidation {
    version: String,
}

struct Callbacks {
    connected: Cell<bool>,
    changed: Function,
    connection_changed: Function,
}

impl Callbacks {
    fn set_connected(&self, connected: bool) {
        if self.connected.replace(connected) != connected {
            let _ = self.connection_changed.call0(&JsValue::UNDEFINED);
        }
    }
}

struct RunStream {
    source: EventSource,
    listeners: Vec<Listener>,
}

impl RunStream {
    fn open(callbacks: &Rc<Callbacks>) -> Result<Self, JsValue> {
        let source = EventSource::new("/api/runs/stream")?;
        let target = source.unchecked_ref::<EventTarget>().clone();
        let mut stream = Self {
            source,
            listeners: Vec::new(),
        };
        let updates = callbacks.clone();
        stream.listeners.push(Listener::new(
            target.clone(),
            "runs-changed",
            move |event| {
                let Some(data) = event
                    .dyn_ref::<MessageEvent>()
                    .and_then(|message| message.data().as_string())
                else {
                    return;
                };
                let Ok(invalidation) = serde_json::from_str::<RunInvalidation>(&data) else {
                    return;
                };
                if !invalidation.version.is_empty() {
                    updates.set_connected(true);
                    let _ = updates
                        .changed
                        .call1(&JsValue::UNDEFINED, &invalidation.version.into());
                }
            },
        )?);
        let errors = callbacks.clone();
        stream
            .listeners
            .push(Listener::new(target, "error", move |_| {
                errors.set_connected(false);
            })?);
        Ok(stream)
    }
}

impl Drop for RunStream {
    fn drop(&mut self) {
        self.listeners.clear();
        self.source.close();
    }
}

/// Receives run-list invalidations. The workbench refreshes through its existing authenticated read.
#[wasm_bindgen]
pub struct RunUpdates {
    stream: RefCell<Option<RunStream>>,
    callbacks: Rc<Callbacks>,
}

#[wasm_bindgen]
impl RunUpdates {
    #[wasm_bindgen(constructor)]
    pub fn new(changed: Function, connection_changed: Function) -> Self {
        Self {
            stream: RefCell::new(None),
            callbacks: Rc::new(Callbacks {
                connected: Cell::new(false),
                changed,
                connection_changed,
            }),
        }
    }

    #[wasm_bindgen(getter)]
    pub fn connected(&self) -> bool {
        self.callbacks.connected.get()
    }

    pub fn start(&self) {
        let mut stream = self.stream.borrow_mut();
        if stream.is_none() {
            *stream = RunStream::open(&self.callbacks).ok();
        }
    }

    pub fn stop(&self) {
        let stream = self.stream.borrow_mut().take();
        drop(stream);
        self.callbacks.set_connected(false);
    }
}
