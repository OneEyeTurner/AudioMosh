//! Endpoint identity and binding.

use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::net::Ipv4Addr;
use std::path::Path;

use anyhow::{Context, Result, bail};
use iroh::endpoint::presets;
use iroh::{Endpoint, RelayMode, SecretKey};
use mosh_core::wire::ALPN;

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

pub async fn bind(secret: SecretKey, relays: Relays) -> Result<Endpoint> {
    let builder = match relays {
        Relays::Default => Endpoint::builder(presets::N0).relay_mode(RelayMode::Default),
        Relays::Disabled => Endpoint::builder(presets::Minimal)
            .relay_mode(RelayMode::Disabled)
            .clear_ip_transports()
            .bind_addr((Ipv4Addr::LOCALHOST, 0))?,
    };
    Ok(builder
        .secret_key(secret)
        .alpns(vec![ALPN.to_vec()])
        .bind()
        .await?)
}

#[cfg(test)]
mod tests {
    use super::*;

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
