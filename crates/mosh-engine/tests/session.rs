//! `Session` against real rooms on loopback. Nothing here opens an audio device.
mod common;

use std::time::Duration;

use common::*;
use mosh_core::ids::SourceId;
use mosh_core::room::{SourceInfo, SourceKind};
use mosh_engine::{Output, Session, SourceInput};

fn label(label: &str) -> SourceInfo {
    SourceInfo {
        label: label.into(),
        kind: SourceKind::System,
    }
}

const TONE: SourceInput = SourceInput::Tone { hz: 440.0 };

#[tokio::test]
async fn publish_returns_once_the_host_lists_the_source_and_then_sends() {
    let (room, _ticket) = host().await;
    let s = Session::start(room, Output::None).unwrap();
    s.publish(SourceId(1), label("tone"), TONE).await.unwrap();
    assert!(
        s.room()
            .state()
            .borrow()
            .is_published(key(s.room().me(), 1))
    );
    tokio::time::timeout(WAIT, async {
        while s.stats().packets_sent == 0 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the source never sent");
    s.close().await;
}

#[tokio::test]
async fn publish_fails_when_the_host_never_lists_the_source() {
    let (room, _ticket) = host().await;
    let s = Session::start(room, Output::None).unwrap();
    // The reducer refuses an empty label, so the host never lists the source.
    assert!(s.publish(SourceId(1), label(""), TONE).await.is_err());
    s.close().await;
}
