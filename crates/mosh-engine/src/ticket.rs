//! Room tickets: the host's address plus the room secret, as one pasteable string.

use std::fmt;
use std::str::FromStr;

use anyhow::{Context, Result, bail, ensure};
use data_encoding::BASE32_NOPAD;
use iroh::EndpointAddr;
use mosh_core::wire::RoomSecret;

const PREFIX: &str = "mosh1";
const MAX_TICKET_LEN: usize = 4096;

#[derive(Clone)]
pub struct RoomTicket {
    pub addr: EndpointAddr,
    pub secret: RoomSecret,
}

impl fmt::Display for RoomTicket {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let body = postcard::to_stdvec(&(&self.addr, &self.secret)).map_err(|_| fmt::Error)?;
        write!(f, "{PREFIX}{}", BASE32_NOPAD.encode(&body).to_lowercase())
    }
}

// The secret must not reach logs, so Debug shows the host id only.
impl fmt::Debug for RoomTicket {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "RoomTicket(host {})", self.addr.id.fmt_short())
    }
}

impl FromStr for RoomTicket {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self> {
        ensure!(s.len() <= MAX_TICKET_LEN, "ticket is too long");
        let Some(body) = s.trim().strip_prefix(PREFIX) else {
            bail!("ticket must start with {PREFIX}");
        };
        let bytes = BASE32_NOPAD
            .decode(body.to_uppercase().as_bytes())
            .context("ticket is not valid base32")?;
        let ((addr, secret), rest) =
            postcard::take_from_bytes::<(EndpointAddr, RoomSecret)>(&bytes)
                .context("ticket body is malformed")?;
        ensure!(rest.is_empty(), "ticket has trailing bytes");
        Ok(Self { addr, secret })
    }
}
