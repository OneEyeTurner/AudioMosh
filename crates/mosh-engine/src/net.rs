//! Endpoint identity and binding.

use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::net::Ipv4Addr;
use std::path::Path;

use std::time::Duration;

use anyhow::{Context, Result, bail};
use iroh::endpoint::{
    ConnectError, ConnectOptions, Connection, IdleTimeout, QuicTransportConfig, presets,
};
use iroh::{Endpoint, EndpointAddr, RelayMode, SecretKey};
use mosh_core::friend;
use mosh_core::wire::{ALPN, ALPNS, MAX_CONTROL_FRAME, Version};

/// Receive window of the control stream, and of the whole connection, since that stream is the
/// only one a peer may open.
const STREAM_WINDOW: u32 = 320 * 1024;
// A full control frame and its 4-byte length must fit in one window.
const _: () = assert!(STREAM_WINDOW as usize > MAX_CONTROL_FRAME + 4);
/// About 100 full-size audio datagrams waiting for the reader. Older ones are dropped first.
const DATAGRAM_BUFFER: usize = 128 * 1024;
/// Unacknowledged control data this endpoint keeps per connection: two full frames. The QUIC
/// default of 10 MB would let a peer that withholds ACKs pin that much in its host.
const SEND_WINDOW: u64 = 2 * MAX_CONTROL_FRAME as u64;
/// A connection that hears nothing for this long is gone, so a member notices a vanished host
/// within about 8 s and starts looking for the room.
const IDLE_TIMEOUT: Duration = Duration::from_secs(8);
/// Keeps an idle room's connections alive. QUIC restarts the idle timer when it sends after
/// hearing nothing, so a dead peer is noticed up to one keep-alive after the idle timeout.
const KEEP_ALIVE: Duration = Duration::from_secs(1);
/// The idle timeout and one keep-alive: a host that hears nothing on a guest's connection for this
/// long counts the guest as gone. QUIC's own idle timer never fires before three probe timeouts,
/// up to 60 s, and a round trip measured across a sleep of this machine makes those long.
pub(crate) const SILENT_MS: u64 = (IDLE_TIMEOUT.as_millis() + KEEP_ALIVE.as_millis()) as u64;

/// The identity key's name in the app's config folder. Older builds read it only under this name.
pub const IDENTITY_FILE: &str = "identity.key";

/// What every endpoint lists for friends. The accepting side's order picks, so a peer that offers
/// more than one gets the watch, by its newer name when both apps know it.
const FRIEND_ALPNS: [&[u8]; 4] = [
    friend::WATCH3_ALPN,
    friend::WATCH2_ALPN,
    friend::WATCH_ALPN,
    friend::ALPN,
];

/// Loads the endpoint secret key from `path`, or creates it (mode 0600 on unix) when missing.
pub fn load_or_create_identity(path: &Path) -> Result<SecretKey> {
    // shortcut: a crash mid-write leaves a short file that errors below rather than being
    // overwritten, so the owner decides whether to delete it. Upgrade to write-then-rename if
    // that ever bites.
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
    }
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    match opts.open(path) {
        Ok(mut f) => {
            let key = SecretKey::generate();
            f.write_all(&key.to_bytes())
                .with_context(|| format!("write {}", path.display()))?;
            Ok(key)
        }
        Err(e) if e.kind() == ErrorKind::AlreadyExists => {
            let bytes = fs::read(path).with_context(|| format!("read {}", path.display()))?;
            let Ok(bytes) = <[u8; 32]>::try_from(bytes.as_slice()) else {
                bail!("{} is not a 32-byte secret key", path.display());
            };
            Ok(SecretKey::from_bytes(&bytes))
        }
        Err(e) => Err(e).with_context(|| format!("create {}", path.display())),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Relays {
    Default,
    /// For tests: no relays, no address lookup, loopback only.
    Disabled,
}

fn builder(relays: Relays) -> Result<iroh::endpoint::Builder> {
    Ok(match relays {
        Relays::Default => Endpoint::builder(presets::N0).relay_mode(RelayMode::Default),
        Relays::Disabled => Endpoint::builder(presets::Minimal)
            .relay_mode(RelayMode::Disabled)
            .clear_ip_transports()
            .bind_addr((Ipv4Addr::LOCALHOST, 0))?,
    })
}

pub async fn bind(secret: SecretKey, relays: Relays) -> Result<Endpoint> {
    let builder = builder(relays)?;
    // A room's endpoint takes the friend link too, so a member answers friends from inside it.
    let alpns = ALPNS.iter().copied().chain(FRIEND_ALPNS);
    Ok(builder
        .secret_key(secret)
        .alpns(alpns.map(<[u8]>::to_vec).collect())
        .transport_config(transport())
        .bind()
        .await?)
}

/// The lobby's endpoint: it speaks the friend link and nothing of the room protocol.
pub(crate) async fn bind_friend_link(secret: SecretKey, relays: Relays) -> Result<Endpoint> {
    Ok(builder(relays)?
        .secret_key(secret)
        .alpns(FRIEND_ALPNS.map(<[u8]>::to_vec).to_vec())
        .transport_config(transport())
        .bind()
        .await?)
}

/// Dials `addr`, offering every protocol this build speaks. The accepting side picks one, and
/// [`version`] reads which.
pub(crate) async fn connect(
    endpoint: &Endpoint,
    addr: impl Into<EndpointAddr>,
) -> Result<Connection, ConnectError> {
    let older = ALPNS.iter().filter(|a| **a != ALPN).map(|a| a.to_vec());
    let opts = ConnectOptions::new().with_additional_alpns(older.collect());
    Ok(endpoint.connect_with_opts(addr, ALPN, opts).await?.await?)
}

/// Dials a friend's device on the friend link, offering the watch ahead of it when `watch` says
/// so. The connection's ALPN says which one the friend's app picked.
pub(crate) async fn dial_friend(
    endpoint: &Endpoint,
    addr: EndpointAddr,
    watch: bool,
) -> Result<Connection, ConnectError> {
    if !watch {
        return endpoint.connect(addr, friend::ALPN).await;
    }
    let older = [friend::WATCH2_ALPN, friend::WATCH_ALPN, friend::ALPN].map(<[u8]>::to_vec);
    let opts = ConnectOptions::new().with_additional_alpns(older.to_vec());
    let dialing = endpoint.connect_with_opts(addr, friend::WATCH3_ALPN, opts);
    Ok(dialing.await?.await?)
}

/// The protocol version a connection negotiated. Both sides offer only [`ALPNS`], so it is one
/// of them; anything else would get the oldest, which sends nothing newer.
pub(crate) fn version(conn: &Connection) -> Version {
    Version::from_alpn(conn.alpn()).unwrap_or(Version::V20)
}

/// Caps what a peer, with or without an invite, can make this endpoint buffer, in either
/// direction. The QUIC defaults allow 100 streams of each kind at 1.25 MB each, and 10 MB unsent.
fn transport() -> QuicTransportConfig {
    QuicTransportConfig::builder()
        .max_concurrent_uni_streams(0u32.into())
        .max_concurrent_bidi_streams(1u32.into())
        .stream_receive_window(STREAM_WINDOW.into())
        .receive_window(STREAM_WINDOW.into())
        .datagram_receive_buffer_size(Some(DATAGRAM_BUFFER))
        .send_window(SEND_WINDOW)
        .max_idle_timeout(Some(
            IdleTimeout::try_from(IDLE_TIMEOUT).expect("8 s fits a QUIC idle timeout"),
        ))
        .keep_alive_interval(KEEP_ALIVE)
        .build()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_stable_release_reads_the_identity_key_this_build_writes() {
        // The writer stores the key as its 32 raw bytes, which is what the fixture holds.
        let dir = tempfile::tempdir().unwrap();
        let fresh = dir.path().join("new").join(IDENTITY_FILE);
        let made = load_or_create_identity(&fresh).unwrap();
        assert_eq!(fs::read(&fresh).unwrap(), made.to_bytes());
        // A fixed key, so the fixture stays put.
        let key = SecretKey::from_bytes(&[7; 32]);
        crate::downgrade::fixture(IDENTITY_FILE, &key.to_bytes());
        let path = dir.path().join(IDENTITY_FILE);
        fs::write(&path, key.to_bytes()).unwrap();
        assert_eq!(
            load_or_create_identity(&path).unwrap().to_bytes(),
            key.to_bytes()
        );
    }

    #[test]
    fn identity_is_created_once_and_private() {
        let dir = std::env::temp_dir().join(format!("mosh-id-{}", rand::random::<u64>()));
        let path = dir.join("sub/key");
        let a = load_or_create_identity(&path).unwrap();
        let b = load_or_create_identity(&path).unwrap();
        assert_eq!(a.to_bytes(), b.to_bytes());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        fs::write(&path, b"short").unwrap();
        assert!(load_or_create_identity(&path).is_err());
        fs::remove_dir_all(dir).unwrap();
    }
}
