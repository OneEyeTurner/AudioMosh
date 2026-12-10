//! YouTube search for the queue's link box: up to three results for the words a member typed,
//! each with a thumbnail the page asks for on its own. The page queues a result by passing its
//! `url` to `enqueue_url`, as it does a pasted link. Nothing here is logged.

use std::sync::Mutex;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use mosh_core::playing::Art;
use mosh_engine::fetch::search::{
    Hit, Length, SEARCH_TIMEOUT, SearchQuery, VideoId, search, thumbnail,
};
use serde::Serialize;
use tauri::State;
use tokio::sync::oneshot;

use crate::commands::Res;
use crate::tools::ManagedTools;

/// One search at a time: a newer one stops the older one.
#[derive(Default)]
pub struct Searches(Mutex<Slot>);

#[derive(Default)]
struct Slot {
    next: u64,
    running: Option<Running>,
}

struct Running {
    id: u64,
    /// A send is the cancel button. A dropped sender is a newer search taking the slot.
    cancel: oneshot::Sender<()>,
}

impl Searches {
    /// Takes the slot. The older search's sender is dropped, which ends that search.
    fn begin(&self) -> (u64, oneshot::Receiver<()>) {
        let mut slot = self.0.lock().unwrap_or_else(|e| e.into_inner());
        slot.next += 1;
        let id = slot.next;
        let (cancel, cancelled) = oneshot::channel();
        slot.running = Some(Running { id, cancel });
        (id, cancelled)
    }

    /// Empties the slot only if search `id` still holds it.
    fn finish(&self, id: u64) {
        let mut slot = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if slot.running.as_ref().is_some_and(|r| r.id == id) {
            slot.running = None;
        }
    }

    fn cancel(&self) {
        let mut slot = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(r) = slot.running.take() {
            let _ = r.cancel.send(());
        }
    }
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HitView {
    id: String,
    /// Built by `VideoId::watch_url`. The page passes it to `enqueue_url`.
    url: String,
    title: String,
    channel: Option<String>,
    length_ms: Option<u32>,
    live: bool,
}

impl From<&Hit> for HitView {
    fn from(h: &Hit) -> HitView {
        HitView {
            id: h.id.as_str().to_owned(),
            url: h.id.watch_url(),
            title: h.title.clone(),
            channel: h.channel.clone(),
            length_ms: match h.length {
                Length::Ms(ms) => Some(ms),
                Length::Live | Length::Unknown => None,
            },
            live: h.length == Length::Live,
        }
    }
}

#[tauri::command]
pub async fn search_youtube(
    tools: State<'_, ManagedTools>,
    searches: State<'_, Searches>,
    query: String,
) -> Res<Vec<HitView>> {
    let query = SearchQuery::parse(&query).map_err(|e| e.to_string())?;
    let (id, cancelled) = searches.begin();
    let opts = tools.fetch_options();
    let found = tokio::select! {
        r = search(&query, &opts, SEARCH_TIMEOUT) => r.map_err(|e| e.to_string()),
        _ = cancelled => Err("Cancelled.".to_owned()),
    };
    searches.finish(id);
    Ok(found?.iter().map(HitView::from).collect())
}

#[tauri::command]
pub async fn cancel_search(searches: State<'_, Searches>) -> Res<()> {
    searches.cancel();
    Ok(())
}

/// A `data:image/jpeg;base64,` URL, or None. `id` is checked with `VideoId::parse`.
#[tauri::command]
pub async fn search_thumbnail(id: String) -> Res<Option<String>> {
    let Some(id) = VideoId::parse(&id) else {
        return Ok(None);
    };
    #[cfg(debug_assertions)]
    if let Some(dir) = crate::e2e::tools_override() {
        let art = tauri::async_runtime::spawn_blocking(move || stand_in(&dir, &id))
            .await
            .map_err(|e| e.to_string())?;
        return Ok(art.map(|a| data_url(&a)));
    }
    Ok(thumbnail(&id).await.map(|a| data_url(&a)))
}

fn data_url(art: &Art) -> String {
    format!("data:image/jpeg;base64,{}", STANDARD.encode(&art.0))
}

/// The e2e folder's `thumbs/<id>.jpg`, so the proof journey shows thumbnails with no network.
#[cfg(debug_assertions)]
fn stand_in(dir: &std::path::Path, id: &VideoId) -> Option<Art> {
    use mosh_engine::playing::art::{MAX_FETCH_BYTES, encode};
    let file = dir.join("thumbs").join(format!("{}.jpg", id.as_str()));
    let meta = std::fs::metadata(&file).ok()?;
    if !meta.is_file() || meta.len() > MAX_FETCH_BYTES as u64 {
        return None;
    }
    encode(&std::fs::read(file).ok()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hit(length: Length) -> Hit {
        Hit {
            id: VideoId::parse("dQw4w9WgXcQ").unwrap(),
            title: "Song".into(),
            channel: Some("Band".into()),
            length,
        }
    }

    #[test]
    fn a_view_links_to_the_watch_page_built_from_the_id() {
        let v = HitView::from(&hit(Length::Ms(214_000)));
        assert_eq!(v.id, "dQw4w9WgXcQ");
        assert_eq!(v.url, "https://www.youtube.com/watch?v=dQw4w9WgXcQ");
        assert_eq!((v.length_ms, v.live), (Some(214_000), false));
        assert_eq!(v.channel.as_deref(), Some("Band"));
    }

    #[test]
    fn live_and_unknown_lengths_have_no_milliseconds() {
        let live = HitView::from(&hit(Length::Live));
        assert_eq!((live.length_ms, live.live), (None, true));
        let unknown = HitView::from(&hit(Length::Unknown));
        assert_eq!((unknown.length_ms, unknown.live), (None, false));
    }

    #[test]
    fn a_view_is_camel_case_json() {
        let json = serde_json::to_value(HitView::from(&hit(Length::Ms(5)))).unwrap();
        assert_eq!(json["lengthMs"], 5);
        assert_eq!(json["live"], false);
        assert!(json.get("length_ms").is_none());
    }

    #[test]
    fn a_second_search_cancels_the_first() {
        let s = Searches::default();
        let (_, mut first) = s.begin();
        assert!(matches!(
            first.try_recv(),
            Err(oneshot::error::TryRecvError::Empty)
        ));
        let (_, mut second) = s.begin();
        assert!(matches!(
            first.try_recv(),
            Err(oneshot::error::TryRecvError::Closed)
        ));
        assert!(matches!(
            second.try_recv(),
            Err(oneshot::error::TryRecvError::Empty)
        ));
    }

    #[test]
    fn a_finished_search_does_not_clear_a_newer_ones_slot() {
        let s = Searches::default();
        let (older, _first) = s.begin();
        let (_, mut newer) = s.begin();
        s.finish(older);
        assert!(matches!(
            newer.try_recv(),
            Err(oneshot::error::TryRecvError::Empty)
        ));
        s.cancel();
        assert!(
            newer.try_recv().is_ok(),
            "the newer search still held the slot"
        );
    }

    #[test]
    fn a_finished_search_empties_its_own_slot() {
        let s = Searches::default();
        let (id, mut rx) = s.begin();
        s.finish(id);
        s.cancel();
        assert!(matches!(
            rx.try_recv(),
            Err(oneshot::error::TryRecvError::Closed)
        ));
    }

    #[test]
    fn cancel_stops_the_running_search_and_does_nothing_when_idle() {
        let s = Searches::default();
        s.cancel();
        let (_, mut rx) = s.begin();
        s.cancel();
        assert!(rx.try_recv().is_ok());
    }

    #[cfg(debug_assertions)]
    mod stand_in {
        use super::*;
        use image::codecs::jpeg::JpegEncoder;
        use image::{Rgb, RgbImage};

        struct Dir(std::path::PathBuf);

        impl Drop for Dir {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }

        fn jpeg(w: u32, h: u32) -> Vec<u8> {
            let img = RgbImage::from_fn(w, h, |x, y| Rgb([(x % 256) as u8, (y % 256) as u8, 90]));
            let mut out = Vec::new();
            JpegEncoder::new_with_quality(&mut out, 80)
                .encode_image(&img)
                .unwrap();
            out
        }

        #[test]
        fn a_thumbnail_in_the_folder_is_encoded_for_the_page() {
            let dir = Dir(std::env::temp_dir().join(format!("mosh-thumbs-{}", std::process::id())));
            std::fs::create_dir_all(dir.0.join("thumbs")).unwrap();
            let id = VideoId::parse("dQw4w9WgXcQ").unwrap();
            std::fs::write(dir.0.join("thumbs/dQw4w9WgXcQ.jpg"), jpeg(320, 180)).unwrap();
            let art = stand_in(&dir.0, &id).unwrap();
            assert_eq!(mosh_core::playing::jpeg_size(&art.0), Some((128, 72)));
            assert!(data_url(&art).starts_with("data:image/jpeg;base64,"));
            let other = VideoId::parse("rFZHOHl-L8A").unwrap();
            assert_eq!(stand_in(&dir.0, &other), None, "no file");
            std::fs::create_dir(dir.0.join("thumbs/aaaaaaaaaaa.jpg")).unwrap();
            let folder = VideoId::parse("aaaaaaaaaaa").unwrap();
            assert_eq!(stand_in(&dir.0, &folder), None, "not a regular file");
        }

        #[test]
        fn a_file_that_is_not_an_image_or_is_too_big_gives_nothing() {
            let dir =
                Dir(std::env::temp_dir().join(format!("mosh-thumbs-bad-{}", std::process::id())));
            std::fs::create_dir_all(dir.0.join("thumbs")).unwrap();
            std::fs::write(dir.0.join("thumbs/bbbbbbbbbbb.jpg"), b"not an image").unwrap();
            let big = vec![0u8; mosh_engine::playing::art::MAX_FETCH_BYTES + 1];
            std::fs::write(dir.0.join("thumbs/ccccccccccc.jpg"), big).unwrap();
            for id in ["bbbbbbbbbbb", "ccccccccccc"] {
                assert_eq!(stand_in(&dir.0, &VideoId::parse(id).unwrap()), None, "{id}");
            }
        }
    }
}
