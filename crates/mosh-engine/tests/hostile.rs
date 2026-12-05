//! Peers that try to exhaust the host, block joins, or outstay their removal.
mod common;

use std::time::Duration;

use common::*;
use mosh_core::wire::{ALPN, MAX_CONTROL_FRAME};

/// Long enough for a stream or a dial that is allowed to finish on loopback.
const BLOCKED: Duration = Duration::from_millis(300);

#[tokio::test]
async fn a_peer_cannot_open_uni_streams_or_a_second_bidi_stream() {
    let (_host, ticket) = host().await;
    let member = RawGuest::join(&ticket, "mallory").await;
    let ep = endpoint().await;
    let stranger = ep.connect(ticket.addr.clone(), ALPN).await.unwrap();
    for conn in [&member.conn, &stranger] {
        let uni = tokio::time::timeout(BLOCKED, conn.open_uni()).await;
        assert!(uni.is_err(), "a uni stream opened");
    }
    let _control = stranger.open_bi().await.unwrap();
    for conn in [&member.conn, &stranger] {
        let bidi = tokio::time::timeout(BLOCKED, conn.open_bi()).await;
        assert!(bidi.is_err(), "a second bidi stream opened");
    }
}

#[tokio::test]
async fn a_stream_nobody_reads_stalls_after_one_control_frame() {
    let (writer, reader) = (endpoint().await, endpoint().await);
    let addr = reader.addr();
    let hold = tokio::spawn(async move {
        let conn = reader
            .accept()
            .await
            .unwrap()
            .accept()
            .unwrap()
            .await
            .unwrap();
        let _streams = conn.accept_bi().await.unwrap();
        let _keep = (reader, conn);
        std::future::pending::<()>().await
    });
    let conn = writer.connect(addr, ALPN).await.unwrap();
    let (mut send, _recv) = conn.open_bi().await.unwrap();
    let chunk = vec![0u8; 16 * 1024];
    let mut buffered = 0;
    while let Ok(Ok(n)) = tokio::time::timeout(BLOCKED, send.write(&chunk)).await {
        buffered += n;
    }
    hold.abort();
    assert!(buffered > MAX_CONTROL_FRAME + 4, "{buffered} bytes");
    assert!(buffered <= 2 * MAX_CONTROL_FRAME, "{buffered} bytes");
}
