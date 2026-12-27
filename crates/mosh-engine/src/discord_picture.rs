//! Discord profile pictures, kept on disk.
//!
//! A [`PictureKey`] is the only way to name a picture: a Discord user id and an avatar hash that
//! Discord's own answers gave the signed-in user, never a peer's. [`fetch`] has [`Discord::avatar`]
//! get the picture from Discord's CDN, and the [`Cache`] keeps it. Either way the bytes are a PNG this app encoded with the pure Rust `image` crate under explicit limits, so
//! the webview never reads what Discord sent. The cache is safe to delete at any time. It is not
//! a persisted format.

use std::fs::{self, OpenOptions};
use std::io::{Cursor, Read, Write};
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use image::{ImageFormat, ImageReader, Limits};
use mosh_core::friends::{AvatarHash, FriendId};
use tokio::sync::Semaphore;

use crate::discord::{ApiError, Discord, MAX_AVATAR_BYTES};

/// The largest picture decoded, in pixels a side.
const MAX_SIDE: u32 = 256;
/// Memory one decode may take.
const MAX_DECODE_ALLOC: u64 = 4 * 1024 * 1024;
/// The most pictures the cache keeps: a full friends list and the account's own.
pub const MAX_CACHE_FILES: usize = 1024;
/// The most bytes the cached pictures may weigh together.
pub const MAX_CACHE_BYTES: u64 = 16 * 1024 * 1024;
/// Downloads that may run at once. A lobby with many friends asks for every picture together.
const MAX_FETCHES: usize = 6;
/// A temporary file older than this was left by a write that never finished.
const STALE_TEMP: Duration = Duration::from_secs(60 * 60);
const TEMP_PREFIX: &str = ".picture-";

/// A Discord user id and avatar hash, parsed. The only way to name a picture.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct PictureKey {
    id: FriendId,
    hash: AvatarHash,
}

/// Leaves out the id and the hash, which are not for logs.
impl std::fmt::Debug for PictureKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PictureKey(..)")
    }
}

impl PictureKey {
    pub fn new(id: FriendId, hash: AvatarHash) -> Self {
        Self { id, hash }
    }

    /// The key two strings name, by the rules of [`FriendId::parse`] and [`AvatarHash::parse`]:
    /// plain digits, and 32 lowercase hex characters with an optional `a_` in front.
    pub fn parse(id: &str, hash: &str) -> Option<Self> {
        Some(Self::new(FriendId::parse(id)?, AvatarHash::parse(hash)?))
    }

    /// The key a cache file's name holds, so the cache touches no file it did not name.
    fn from_file_name(name: &str) -> Option<Self> {
        let (id, hash) = name.strip_suffix(".png")?.split_once('-')?;
        Self::parse(id, hash).filter(|key| key.file_name() == name)
    }

    fn file_name(&self) -> String {
        format!("{}-{}.png", self.id.get(), self.hash.as_str())
    }
}

fn decode(bytes: &[u8]) -> Option<image::RgbaImage> {
    let mut reader = ImageReader::with_format(Cursor::new(bytes), ImageFormat::Png);
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_DECODE_ALLOC);
    reader.limits(limits);
    Some(reader.decode().ok()?.to_rgba8())
}

/// Whether `bytes` are a whole PNG of at most [`MAX_SIDE`] pixels a side.
fn decodes(bytes: &[u8]) -> bool {
    decode(bytes).is_some()
}

/// A PNG of at most [`MAX_SIDE`] pixels a side, decoded and encoded again as RGBA.
pub(crate) fn reencode(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut out = Cursor::new(Vec::new());
    decode(bytes)?.write_to(&mut out, ImageFormat::Png).ok()?;
    let out = out.into_inner();
    (out.len() <= MAX_AVATAR_BYTES).then_some(out)
}

/// Pictures on disk, one file per user. All methods block on file I/O.
#[derive(Clone, Debug)]
pub struct Cache {
    dir: PathBuf,
    max_files: usize,
    max_bytes: u64,
}

impl Cache {
    /// Creates nothing until [`Cache::put`].
    pub fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            max_files: MAX_CACHE_FILES,
            max_bytes: MAX_CACHE_BYTES,
        }
    }

    /// Whether the folder is a real folder. A link in its place turns the cache off, so nothing
    /// is read, written or deleted through it.
    fn usable(&self) -> bool {
        fs::symlink_metadata(&self.dir).is_ok_and(|m| m.is_dir())
    }

    /// The cached picture. A hit counts as a use, so eviction takes it later. A file that no
    /// longer decodes is a miss, and the fetch that follows replaces it.
    pub fn get(&self, key: &PictureKey) -> Option<Vec<u8>> {
        if !self.usable() {
            return None;
        }
        let path = self.dir.join(key.file_name());
        let meta = fs::symlink_metadata(&path).ok()?;
        if !meta.is_file() || meta.len() > MAX_AVATAR_BYTES as u64 {
            return None;
        }
        // Windows changes a file's times only through a handle that may write.
        let file = OpenOptions::new().read(true).write(true).open(&path).ok()?;
        let mut out = Vec::new();
        (&file)
            .take(MAX_AVATAR_BYTES as u64 + 1)
            .read_to_end(&mut out)
            .ok()?;
        if out.len() > MAX_AVATAR_BYTES || !decodes(&out) {
            return None;
        }
        // Best effort: an old time only makes the file go sooner.
        let _ = file.set_modified(SystemTime::now());
        Some(out)
    }

    /// Keeps `png`, drops the user's older pictures and evicts down to the limits. Best effort:
    /// a picture that is not kept is fetched again.
    pub fn put(&self, key: &PictureKey, png: &[u8]) {
        let name = key.file_name();
        if png.len() > MAX_AVATAR_BYTES || self.write(&name, png).is_err() {
            return;
        }
        for (other, path, _) in self.files() {
            if other.id == key.id && other != *key {
                let _ = fs::remove_file(path);
            }
        }
        self.sweep_temps();
        self.evict();
    }

    /// Deletes every picture, for a sign-out. Files the cache did not name stay.
    pub fn clear(&self) {
        for (_, path, _) in self.files() {
            let _ = fs::remove_file(path);
        }
    }

    /// Writes a temporary file and renames it over `name`, so a reader never sees half a picture.
    /// The folder is private to the user on Unix: its file names are Discord ids.
    fn write(&self, name: &str, bytes: &[u8]) -> std::io::Result<()> {
        crate::fetch::make_private_dir(&self.dir)?;
        if !self.usable() {
            return Err(std::io::ErrorKind::NotADirectory.into());
        }
        let mut tmp = tempfile::Builder::new()
            .prefix(TEMP_PREFIX)
            .tempfile_in(&self.dir)?;
        tmp.write_all(bytes)?;
        tmp.persist(self.dir.join(name))?;
        Ok(())
    }

    /// The regular files directly in the folder, without following a link.
    fn entries(&self) -> Vec<(String, PathBuf, fs::Metadata)> {
        if !self.usable() {
            return Vec::new();
        }
        let Ok(entries) = fs::read_dir(&self.dir) else {
            return Vec::new();
        };
        entries
            .filter_map(|entry| {
                let entry = entry.ok()?;
                let name = entry.file_name().into_string().ok()?;
                // `DirEntry::metadata` does not follow a link.
                let meta = entry.metadata().ok()?;
                meta.is_file().then(|| (name, entry.path(), meta))
            })
            .collect()
    }

    /// The pictures: the regular files named as [`PictureKey::file_name`] names them. Any other
    /// file is not the cache's to count or delete.
    fn files(&self) -> Vec<(PictureKey, PathBuf, fs::Metadata)> {
        self.entries()
            .into_iter()
            .filter_map(|(name, path, meta)| Some((PictureKey::from_file_name(&name)?, path, meta)))
            .collect()
    }

    /// Deletes temporary files a killed write left behind. The age spares another instance's
    /// write in progress.
    fn sweep_temps(&self) {
        for (name, path, meta) in self.entries() {
            let stale = meta
                .modified()
                .ok()
                .and_then(|at| at.elapsed().ok())
                .is_some_and(|age| age > STALE_TEMP);
            if name.starts_with(TEMP_PREFIX) && stale {
                let _ = fs::remove_file(path);
            }
        }
    }

    /// Removes the least recently used pictures until both limits hold.
    fn evict(&self) {
        let mut files: Vec<(SystemTime, u64, PathBuf)> = self
            .files()
            .into_iter()
            .map(|(_, path, meta)| {
                let used = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
                (used, meta.len(), path)
            })
            .collect();
        files.sort();
        let mut count = files.len();
        let mut bytes: u64 = files.iter().map(|f| f.1).sum();
        for (_, len, path) in files {
            if count <= self.max_files && bytes <= self.max_bytes {
                break;
            }
            // Gone already when another eviction took it first.
            let gone = match fs::remove_file(&path) {
                Ok(()) => true,
                Err(e) => e.kind() == std::io::ErrorKind::NotFound,
            };
            if gone {
                count -= 1;
                bytes -= len;
            }
        }
    }
}

/// The picture from Discord's CDN, as [`Discord::avatar`] makes it. At most [`MAX_FETCHES`] run
/// at once.
pub async fn fetch(discord: &Discord, key: &PictureKey) -> Result<Vec<u8>, ApiError> {
    static TURNS: Semaphore = Semaphore::const_new(MAX_FETCHES);
    let _turn = TURNS.acquire().await;
    discord.avatar(key.id, &key.hash).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::discord::stub::{self, AVATAR, Stub, USER_ID};
    use image::{Rgba, RgbaImage};

    const HASH: &str = "0123456789abcdef0123456789abcdef";
    const OTHER_HASH: &str = "a_ffffffffffffffffffffffffffffffff";

    fn key(id: &str) -> PictureKey {
        PictureKey::parse(id, HASH).unwrap()
    }

    fn png(side: u32) -> Vec<u8> {
        let img = RgbaImage::from_fn(side, side, |x, y| {
            Rgba([x as u8, y as u8, 7, (x + y) as u8])
        });
        let mut out = Cursor::new(Vec::new());
        img.write_to(&mut out, ImageFormat::Png).unwrap();
        out.into_inner()
    }

    #[test]
    fn a_key_and_its_file_name_name_each_other() {
        for (id, hash) in [
            ("1", HASH),
            ("80351110224678912", OTHER_HASH),
            ("18446744073709551615", HASH),
        ] {
            let key = PictureKey::parse(id, hash).unwrap();
            assert_eq!(key.file_name(), format!("{id}-{hash}.png"));
            assert_eq!(PictureKey::from_file_name(&key.file_name()), Some(key));
        }
        for name in [
            "holiday.png",
            "1-x.png",
            "01-0123456789abcdef0123456789abcdef.png",
        ] {
            assert!(PictureKey::from_file_name(name).is_none(), "{name}");
        }
    }

    #[test]
    fn hostile_ids_and_hashes_make_no_key() {
        for id in [
            "",
            "0",
            "../../x",
            "1/2",
            "1?a",
            "1#a",
            "1@evil.com",
            "1%2f",
            " 1",
            "1 ",
            "+1",
            "-1",
            "\u{661}\u{662}",
            "000000000000000000001",
            "99999999999999999999",
        ] {
            assert!(PictureKey::parse(id, HASH).is_none(), "{id:?}");
        }
        let upper = HASH.to_ascii_uppercase();
        let short = &HASH[..31];
        let long = format!("{HASH}0");
        let dotted = format!("..{}", &HASH[2..]);
        let slashed = format!("{}/x", &HASH[2..]);
        let twice = format!("a_a_{HASH}");
        for hash in [
            "", "a_", &upper, short, &long, &dotted, &slashed, &twice, "../../x",
        ] {
            assert!(PictureKey::parse("1", hash).is_none(), "{hash:?}");
        }
    }

    fn cache() -> (tempfile::TempDir, Cache) {
        let tmp = tempfile::tempdir().unwrap();
        let cache = Cache::new(tmp.path().join("pictures"));
        (tmp, cache)
    }

    /// Makes a cached picture last used `secs` after the epoch.
    fn used_at(cache: &Cache, key: &PictureKey, secs: u64) {
        let path = cache.dir.join(key.file_name());
        let file = OpenOptions::new().write(true).open(path).unwrap();
        file.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(secs))
            .unwrap();
    }

    fn kept(cache: &Cache) -> Vec<String> {
        let mut names: Vec<String> = cache.entries().into_iter().map(|f| f.0).collect();
        names.sort();
        names
    }

    fn names(ids: &[&str]) -> Vec<String> {
        ids.iter().map(|id| key(id).file_name()).collect()
    }

    #[test]
    fn a_put_picture_is_got_and_a_new_hash_replaces_it() {
        let (_tmp, cache) = cache();
        let (old, new) = (key("1"), PictureKey::parse("1", OTHER_HASH).unwrap());
        assert_eq!(cache.get(&old), None);
        assert!(!cache.dir.exists());
        cache.put(&old, &png(8));
        cache.put(&key("11"), &png(8));
        assert_eq!(cache.get(&old), Some(png(8)));
        cache.put(&new, &png(9));
        assert_eq!(cache.get(&old), None);
        assert_eq!(cache.get(&new), Some(png(9)));
        assert!(cache.get(&key("11")).is_some(), "another user's picture");
    }

    #[test]
    fn a_put_evicts_the_least_recently_used_first() {
        let (_tmp, mut cache) = cache();
        for (i, id) in ["1", "2", "3", "4"].iter().enumerate() {
            cache.put(&key(id), &png(8));
            used_at(&cache, &key(id), 100 + i as u64);
        }
        // A hit is a use: the oldest is now newer than the rest.
        cache.get(&key("1")).unwrap();
        cache.max_files = 4;
        cache.put(&key("5"), &png(8));
        assert_eq!(kept(&cache), names(&["1", "3", "4", "5"]));
        used_at(&cache, &key("5"), 200);
        cache.max_bytes = 2 * png(8).len() as u64;
        cache.put(&key("6"), &png(8));
        assert_eq!(kept(&cache), names(&["1", "6"]));
    }

    #[test]
    fn a_file_the_cache_did_not_name_is_never_deleted() {
        let (_tmp, mut cache) = cache();
        cache.put(&key("1"), &png(8));
        let theirs = ["holiday.png", "1-x.png", "notes.txt"];
        for name in theirs {
            fs::write(cache.dir.join(name), png(8)).unwrap();
        }
        (cache.max_files, cache.max_bytes) = (0, 0);
        cache.put(&key("2"), &png(8));
        cache.clear();
        let mut want: Vec<String> = theirs.iter().map(|n| n.to_string()).collect();
        want.sort();
        assert_eq!(kept(&cache), want);
    }

    #[test]
    fn a_stale_temporary_file_is_swept_and_a_fresh_one_is_left() {
        let (_tmp, cache) = cache();
        cache.put(&key("1"), &png(8));
        let (stale, fresh) = (
            cache.dir.join(".picture-old"),
            cache.dir.join(".picture-new"),
        );
        fs::write(&stale, b"half").unwrap();
        fs::write(&fresh, b"half").unwrap();
        let file = OpenOptions::new().write(true).open(&stale).unwrap();
        file.set_modified(SystemTime::now() - 2 * STALE_TEMP)
            .unwrap();
        cache.put(&key("2"), &png(8));
        assert!(!stale.exists() && fresh.exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_that_is_a_link_turns_the_cache_off() {
        let tmp = tempfile::tempdir().unwrap();
        let theirs = tmp.path().join("photos");
        fs::create_dir(&theirs).unwrap();
        let name = key("1").file_name();
        fs::write(theirs.join(&name), png(8)).unwrap();
        let mut cache = Cache::new(tmp.path().join("pictures"));
        std::os::unix::fs::symlink(&theirs, &cache.dir).unwrap();
        (cache.max_files, cache.max_bytes) = (0, 0);
        assert_eq!(cache.get(&key("1")), None);
        cache.put(&key("2"), &png(8));
        cache.clear();
        let left: Vec<_> = fs::read_dir(&theirs)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(left, [name.as_str()]);
    }

    #[test]
    fn a_damaged_file_is_a_miss() {
        let (_tmp, cache) = cache();
        cache.put(&key("1"), &png(8));
        let whole = png(8);
        fs::write(
            cache.dir.join(key("1").file_name()),
            &whole[..whole.len() / 2],
        )
        .unwrap();
        assert_eq!(cache.get(&key("1")), None);
    }

    #[test]
    fn what_is_not_a_picture_of_ours_is_not_read() {
        let (_tmp, cache) = cache();
        cache.put(&key("1"), &png(8));
        fs::write(cache.dir.join(key("2").file_name()), b"<svg/>").unwrap();
        assert_eq!(cache.get(&key("2")), None);
        let mut big = png(8);
        big.resize(MAX_AVATAR_BYTES + 1, 0);
        fs::write(cache.dir.join(key("3").file_name()), big).unwrap();
        assert_eq!(cache.get(&key("3")), None);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_in_the_folder_is_neither_read_nor_followed() {
        let (tmp, cache) = cache();
        cache.put(&key("3"), &png(8));
        let outside = tmp.path().join("outside.png");
        fs::write(&outside, png(8)).unwrap();
        let link = cache.dir.join(key("2").file_name());
        std::os::unix::fs::symlink(&outside, &link).unwrap();
        assert_eq!(cache.get(&key("2")), None);
        cache.clear();
        assert!(
            fs::symlink_metadata(&link).is_ok(),
            "the link is left alone"
        );
        // A put over the link replaces the link, not what it points at.
        cache.put(&key("2"), &png(9));
        assert_eq!(cache.get(&key("2")), Some(png(9)));
        assert_eq!(fs::read(&outside).unwrap(), png(8));
    }

    #[tokio::test]
    async fn a_fetched_picture_is_one_the_cache_keeps() {
        let stub = Stub::start().await;
        let discord = Discord::new(stub.config()).unwrap();
        let (_tmp, cache) = cache();
        let key = PictureKey::parse(&USER_ID.to_string(), AVATAR).unwrap();
        let fetched = fetch(&discord, &key).await.unwrap();
        assert_eq!(Some(&fetched), reencode(stub::PNG).as_ref());
        cache.put(&key, &fetched);
        assert_eq!(cache.get(&key), Some(fetched));
        // A picture Discord does not have is an error.
        let gone = PictureKey::parse("7", AVATAR).unwrap();
        assert!(fetch(&discord, &gone).await.is_err());
    }
}
