//! Discord profile pictures for the webview, as `data:` URLs: the CSP allows images from `self`
//! and `data:` only, so the page never loads one from Discord (ARCHITECTURE.md, Discord pictures).
//!
//! There is no command here. Rust decides whose picture to load, from ids and hashes that
//! Discord's own answers gave the signed-in user, and puts the URL in the view it sends.
//!
//! A sign-out forgets every picture, and a load that was under way then keeps nothing: each load
//! carries the [`Pictures::epoch`] it started in, and only a load of the current epoch writes.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use mosh_engine::discord::{ApiError, Discord};
use mosh_engine::discord_picture::{Cache, MAX_CACHE_BYTES, MAX_CACHE_FILES, PictureKey, fetch};
use tauri::async_runtime::spawn_blocking;
use tauri::{AppHandle, Manager};

/// The cache's folder, in the app's cache directory. Safe to delete at any time.
const DIR: &str = "discord-pictures";
/// The most bytes of URLs kept in memory: the cache's bytes, in base64.
const MAX_LOADED_BYTES: usize = MAX_CACHE_BYTES as usize / 3 * 4;

/// The pictures loaded since the app started, over the cache on disk.
#[derive(Default)]
pub struct Pictures(Arc<Shared>);

#[derive(Default)]
struct Shared {
    /// `None` when the system names no cache directory: a picture is then fetched once a start.
    cache: Option<Cache>,
    /// Held for every write, on disk too, so a write and [`Pictures::forget`] never interleave.
    kept: Mutex<Kept>,
}

#[derive(Default)]
struct Kept {
    /// Goes up at every [`Pictures::forget`].
    epoch: u64,
    loaded: HashMap<PictureKey, String>,
    bytes: usize,
}

impl Shared {
    fn kept(&self) -> MutexGuard<'_, Kept> {
        self.kept.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Keeps a picture in memory, and on disk with `png`, unless a sign-out came since `epoch`.
    fn keep(&self, epoch: u64, key: &PictureKey, url: &str, png: Option<&[u8]>) {
        let mut kept = self.kept();
        if kept.epoch != epoch {
            return;
        }
        if let (Some(cache), Some(png)) = (&self.cache, png) {
            cache.put(key, png);
        }
        // Past either limit, start over rather than track an order.
        if kept.loaded.len() >= MAX_CACHE_FILES || kept.bytes + url.len() > MAX_LOADED_BYTES {
            kept.loaded.clear();
            kept.bytes = 0;
        }
        if kept.loaded.insert(key.clone(), url.to_owned()).is_none() {
            kept.bytes += url.len();
        }
    }
}

impl Pictures {
    pub fn open(app: &AppHandle) -> Self {
        Self::over(crate::files::beside_identity(
            app.path().app_cache_dir(),
            DIR,
        ))
    }

    /// Pictures cached in `dir`, or in memory alone.
    pub fn over(dir: Option<PathBuf>) -> Self {
        Self(Arc::new(Shared {
            cache: dir.map(Cache::new),
            kept: Mutex::default(),
        }))
    }

    /// Read it where the key is read, under the account's lock, and hand it to [`Self::load`].
    pub fn epoch(&self) -> u64 {
        self.0.kept().epoch
    }

    /// The picture as a `data:image/png;base64,` URL of a PNG this app encoded: from memory,
    /// else from the cache, else from Discord's CDN. Nothing is kept when a sign-out came since
    /// `epoch`.
    pub async fn load(
        &self,
        discord: &Discord,
        key: &PictureKey,
        epoch: u64,
    ) -> Result<String, ApiError> {
        if let Some(url) = self.0.kept().loaded.get(key) {
            return Ok(url.clone());
        }
        let (shared, k) = (self.0.clone(), key.clone());
        let cached = spawn_blocking(move || shared.cache.as_ref()?.get(&k)).await;
        let (png, fetched) = match cached {
            Ok(Some(png)) => (png, false),
            _ => (fetch(discord, key).await?, true),
        };
        let url = format!("data:image/png;base64,{}", STANDARD.encode(&png));
        let (shared, k, u) = (self.0.clone(), key.clone(), url.clone());
        let _ =
            spawn_blocking(move || shared.keep(epoch, &k, &u, fetched.then_some(&png[..]))).await;
        Ok(url)
    }

    /// Drops every picture, on disk too, for a sign-out. Blocks on file I/O.
    pub fn forget(&self) {
        let mut kept = self.0.kept();
        kept.epoch += 1;
        kept.loaded.clear();
        kept.bytes = 0;
        if let Some(cache) = &self.0.cache {
            cache.clear();
        }
    }
}
