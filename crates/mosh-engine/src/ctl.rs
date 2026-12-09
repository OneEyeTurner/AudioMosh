//! Control-stream helpers shared by host and guest.

use std::time::Duration;

use anyhow::{Result, anyhow};
use iroh::endpoint::{RecvStream, SendStream};
use mosh_core::wire::{FrameDecoder, Message, Version, encode_frame_for};

/// Next validated message, or `None` on a clean end of stream. Cancel-safe: bytes read are pushed
/// into `dec` before any await point that could drop them.
pub(crate) async fn read_msg<T: Message>(
    recv: &mut RecvStream,
    dec: &mut FrameDecoder<T>,
) -> Result<Option<T>> {
    let mut buf = [0u8; 8192];
    loop {
        if let Some(msg) = dec.next_msg()? {
            return Ok(Some(msg));
        }
        match recv.read(&mut buf).await.map_err(|e| anyhow!(e))? {
            Some(n) => dec.push(&buf[..n]),
            None => return Ok(None),
        }
    }
}

/// Writes `msg` for a connection that speaks `version`. A message newer than that is not
/// written: the peer could not read it.
pub(crate) async fn write_msg<T: Message>(
    send: &mut SendStream,
    msg: &T,
    version: Version,
) -> Result<()> {
    let Some(frame) = encode_frame_for(msg, version) else {
        return Ok(());
    };
    send.write_all(&frame).await.map_err(|e| anyhow!(e))
}

/// Ends the stream and waits briefly for the peer to take everything, so a following connection
/// close does not discard the last message.
pub(crate) async fn finish_flush(send: &mut SendStream) {
    if send.finish().is_ok() {
        let _ = tokio::time::timeout(Duration::from_secs(1), send.stopped()).await;
    }
}
