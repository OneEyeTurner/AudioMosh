use std::sync::Arc;

use js_sys::{Function, Promise, Uint8Array};
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;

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

#[wasm_bindgen]
pub struct Listener {
    control: Arc<Control>,
}

#[wasm_bindgen]
impl Listener {
    /// The relay URLs the page allows by default: n0's public relays, as `iroh`'s N0 preset
    /// lists them.
    pub fn default_relays() -> Vec<String> {
        relay::default_relays()
    }

    /// Joins the room in `ticket` as `name`, only listening. `key` is the 32-byte identity, or
    /// empty for a new one. `pass` is the 142-byte Discord pass for that key, or empty for none;
    /// bytes that are no pass are sent as none. The ticket's relay must be one of `relays`, else
    /// it fails before any connection. Resolves once the host welcomed it; `on_event` gets
    /// `knocking` before that if the host must admit it. Resolving `cancel` before then leaves. A
    /// failure reaches `on_event` as `ended` before the promise rejects.
    #[allow(clippy::too_many_arguments)]
    pub async fn join(
        ticket: String,
        name: String,
        key: Vec<u8>,
        pass: Vec<u8>,
        relays: Vec<String>,
        on_event: Function,
        on_audio: Function,
        cancel: Promise,
    ) -> Result<Listener, JsError> {
        console_error_panic_hook::set_once();
        let page = Callbacks { on_event, on_audio };
        let cancel = async {
            let _ = JsFuture::from(cancel).await;
        };
        let welcomed = session::join(&ticket, name, &key, &pass, &relays, page, cancel)
            .await
            .map_err(|reason| JsError::new(reason.name()))?;
        let listener = Listener {
            control: welcomed.control(),
        };
        wasm_bindgen_futures::spawn_local(welcomed.run());
        Ok(listener)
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
