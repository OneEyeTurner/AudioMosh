//! The Discord guard fails closed: when PipeWire cannot be asked, it reports a share, so the
//! live tests that check it refuse to play sound.
#![cfg(target_os = "linux")]

#[test]
fn an_unreachable_pipewire_counts_as_a_share() {
    // SAFETY: the only test in this binary, so no other thread reads the environment.
    unsafe { std::env::set_var("PIPEWIRE_REMOTE", "mosh-test-no-such-remote") };
    assert!(mosh_audio::capture::discord_share_active());
}
