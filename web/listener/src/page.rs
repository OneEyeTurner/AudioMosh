//! The JavaScript API.

use std::sync::Arc;

use js_sys::{Function, Uint8Array};
use wasm_bindgen::prelude::*;

use crate::event::Event;
use crate::relay;
use crate::session::{self, Control, Page};

struct Callbacks {
    on_event: Function,
    on_audio: Function,
}

impl Page for Callbacks {
    fn event(&self, event: Event<'_>) {
        if let Ok(object) = js_sys::JSON::parse(&event.to_json().to_string()) {
            let _ = self.on_event.call1(&JsValue::NULL, &object);
        }
    }

    fn audio(&self, key: u32, seq: u32, payload: &[u8]) {
        let payload = Uint8Array::from(payload);
        let _ = self
            .on_audio
            .call3(&JsValue::NULL, &key.into(), &seq.into(), &payload);
    }
}

/// A page's place in a room.
#[wasm_bindgen]
pub struct Listener {
    control: Arc<Control>,
    key: [u8; 32],
}

#[wasm_bindgen]
impl Listener {
    /// The relay URLs the page allows by default: n0's public relays, as `iroh`'s N0 preset
    /// lists them.
    pub fn default_relays() -> Vec<String> {
        relay::default_relays()
    }

    /// Joins the room in `ticket` as `name`, only listening. `key` is the 32-byte identity, or
    /// empty for a new one. The ticket's relay must be one of `relays`, else it fails before any
    /// connection. Resolves once the host welcomed it; `on_event` gets `knocking` before that if
    /// the host must admit it. A failure reaches `on_event` as `ended` before the promise rejects.
    pub async fn join(
        ticket: String,
        name: String,
        key: Vec<u8>,
        relays: Vec<String>,
        on_event: Function,
        on_audio: Function,
    ) -> Result<Listener, JsError> {
        console_error_panic_hook::set_once();
        let page = Callbacks { on_event, on_audio };
        let welcomed = session::join(&ticket, name, &key, &relays, page)
            .await
            .map_err(|reason| JsError::new(reason.name()))?;
        let listener = Listener {
            control: welcomed.control(),
            key: welcomed.key(),
        };
        wasm_bindgen_futures::spawn_local(welcomed.run());
        Ok(listener)
    }

    /// The identity to keep in storage.
    pub fn key(&self) -> Vec<u8> {
        self.key.to_vec()
    }

    /// The page's own playout delay in ms, sent as `OwnDelay` to a host that reads it.
    pub fn set_own_delay(&self, ms: u32) {
        self.control.set_own_delay(ms);
    }

    /// Leaves with the "left" close code, so the host drops the member at once.
    pub fn leave(&self) {
        self.control.leave();
    }
}
