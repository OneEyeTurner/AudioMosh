//! Guarded live test: AudioMosh never captures its own playback.
//!
//! The host plays what it receives to a real output device and publishes `everything`. The guest
//! publishes a 1 kHz tone, which the host plays, and records the host's stream. The recording
//! must not contain 1 kHz.
//!
//! This plays sound, so it refuses while a Discord screen share with audio is live, and it needs
//! a silent output: `PULSE_SINK=<null sink> MOSH_TEST_DEVICE=alsa:pulse cargo test -p mosh-engine
//! --test selfcapture -- --ignored --nocapture`. Nothing else may play while it runs, because the
//! check counts any sound near 1 kHz in the host's stream as self-capture.
mod common;

use std::time::Duration;

use common::*;
use mosh_audio::capture::{CaptureTarget, default_exclusions, discord_share_active};
use mosh_core::ids::SourceId;
use mosh_engine::{Listen, Output, Session, SourceInput};

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "plays sound into a null sink and refuses while Discord captures every stream"]
async fn own_playback_is_not_captured() {
    assert!(
        !discord_share_active(),
        "refusing to play test audio: a Discord screen share with audio may be capturing \
         every output stream, or this OS cannot tell. Stop any screen share and rerun."
    );
    let Ok(device) = std::env::var("MOSH_TEST_DEVICE") else {
        println!("skipped: set MOSH_TEST_DEVICE to a silent output device and PULSE_SINK");
        return;
    };
    // Without it, `alsa:pulse` plays the guest's tone on the default sink: the speakers.
    assert!(
        std::env::var_os("PULSE_SINK").is_some_and(|s| !s.is_empty()),
        "refusing to play test audio: set PULSE_SINK to a null sink"
    );
    let (host_room, ticket) = host().await;
    let host = Session::start(host_room, Output::Device(Some(device)))
        .await
        .unwrap();
    let guest_room = guest(&ticket, "g").await;
    let path = std::env::temp_dir().join(format!("mosh-self-{}.wav", std::process::id()));
    let guest = Session::start(guest_room, Output::Wav(path.clone()))
        .await
        .unwrap();

    host.listen(Listen::Solo(key(guest.room().me(), 0)));
    guest.listen(Listen::Solo(key(host.room().me(), 0)));
    host.publish(
        SourceId(0),
        info_for("everything"),
        SourceInput::Capture(CaptureTarget::EverythingExcept(default_exclusions())),
    )
    .await
    .unwrap();
    guest
        .publish(
            SourceId(0),
            info_for("tone"),
            SourceInput::Tone { hz: 1000.0 },
        )
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_secs(10)).await;
    let (host_stats, guest_stats) = (host.stats(), guest.stats());
    guest.close().await;
    host.close().await;

    assert!(
        host_stats.packets_received > 400,
        "the guest tone never reached the host"
    );
    assert!(
        guest_stats.packets_received > 400,
        "the host stream never reached the guest"
    );
    let amp = wavcheck::read(&path).amplitude_at(1000.0);
    std::fs::remove_file(path).unwrap();
    assert!(
        amp < 0.01,
        "the host stream holds the guest's own tone: amplitude {amp}"
    );
}

fn info_for(label: &str) -> mosh_core::room::SourceInfo {
    mosh_core::room::SourceInfo {
        label: label.into(),
        kind: mosh_core::room::SourceKind::System,
        remote: Default::default(),
    }
}
