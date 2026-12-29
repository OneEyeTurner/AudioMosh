use std::cell::RefCell;
use std::collections::BTreeSet;
use std::sync::Arc;

use js_sys::{Function, Promise, Uint8Array};
use mosh_core::ids::PeerAddr;
use mosh_core::pass::{Pass, SERVICE_KEYS};
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;

use crate::end::Reason;
use crate::event::Event;
use crate::friends::{self, Asker, Roster};
use crate::relay;
use crate::session::{self, Control, Page, Welcomed, device_key, secret_of};
use crate::uplink::Uplink;

struct Callbacks {
    on_event: Function,
    on_audio: Function,
}

/// Hands `value` to the page's `callback` as a JavaScript object.
fn call(callback: &Function, value: &serde_json::Value) {
    if let Ok(object) = js_sys::JSON::parse(&value.to_string()) {
        let _ = callback.call1(&JsValue::NULL, &object);
    }
}

impl Page for Callbacks {
    fn event(&self, event: Event<'_>) {
        call(&self.on_event, &event.to_json());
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
        let cancel = resolved(cancel);
        let joined = session::join(&ticket, name, &key, &pass, &relays, page, cancel).await;
        Listener::following(joined)
    }

    /// Joins the room that the friend's device `host`, 64 hex characters, is hosting, with no
    /// invite: the host lets the page in on its pass, or says it is not letting friends walk in.
    /// The rest is as `join`, dialing `host` on each of `relays`.
    #[allow(clippy::too_many_arguments)]
    pub async fn join_friend(
        host: String,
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
        let cancel = resolved(cancel);
        let joined = session::join_friend(&host, name, &key, &pass, &relays, page, cancel).await;
        Listener::following(joined)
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

impl Listener {
    /// The handle on a visit that was let in, which now follows the room on its own.
    fn following(joined: Result<Welcomed<Callbacks>, Reason>) -> Result<Listener, JsError> {
        let welcomed = joined.map_err(|reason| JsError::new(reason.name()))?;
        let listener = Listener {
            control: welcomed.control(),
        };
        wasm_bindgen_futures::spawn_local(welcomed.run());
        Ok(listener)
    }
}

async fn resolved(promise: Promise) {
    let _ = JsFuture::from(promise).await;
}

/// The friends list's answers, held from one round of asks to the next.
#[wasm_bindgen]
#[derive(Default)]
pub struct Lobby {
    roster: RefCell<Roster>,
}

#[wasm_bindgen]
impl Lobby {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Lobby {
        Lobby::default()
    }

    /// Asks `devices`, 64 hex characters each, whether their owners are in a room: at most 128,
    /// in order, 32 at once and 4 s each. `friends` are the Discord ids whose answers count.
    /// `on_view` gets the rooms and the open friends after each device, with `answered`, the
    /// devices that have answered in this round. Resolves once every device has answered or run
    /// out of time, or once `cancel` resolves.
    #[allow(clippy::too_many_arguments)]
    pub async fn ask(
        &self,
        key: Vec<u8>,
        pass: Vec<u8>,
        devices: Vec<String>,
        friends: Vec<String>,
        relays: Vec<String>,
        on_view: Function,
        cancel: Promise,
    ) -> Result<(), JsError> {
        console_error_panic_hook::set_once();
        let secret = secret_of(&key).map_err(|_| JsError::new("identity"))?;
        let asker = Asker {
            pass: Pass::parse(&pass).map_err(|_| JsError::new("pass"))?,
            keys: SERVICE_KEYS,
            friends: friends.iter().filter_map(|id| id.parse().ok()).collect(),
            now_ms: js_sys::Date::now() as u64,
        };
        let relays = relay::parse(&relays);
        let devices: Vec<_> = devices.iter().filter_map(|d| device_key(d)).collect();
        self.roster
            .borrow_mut()
            .keep_only(&devices.iter().copied().collect(), &asker.friends);
        let targets = devices
            .into_iter()
            .filter_map(|d| relay::member_addr(d, &PeerAddr::default(), &relays))
            .collect();
        let Some(endpoint) = Uplink::open(secret, &relays).await else {
            return Err(JsError::new("relay"));
        };
        let me = mosh_core::ids::PeerId(*endpoint.id().as_bytes());
        let mut answered = BTreeSet::new();
        let round = friends::round(&endpoint, targets, &asker, |device, heard| {
            if heard.is_some() {
                answered.insert(data_encoding::HEXLOWER.encode(&device.0));
            }
            let mut roster = self.roster.borrow_mut();
            roster.hear(device, heard);
            let mut view = roster.view(me);
            view["answered"] = serde_json::json!(answered);
            drop(roster);
            call(&on_view, &view);
        });
        tokio::select! {
            biased;
            () = resolved(cancel) => {}
            () = round => {}
        }
        endpoint.close().await;
        Ok(())
    }
}
