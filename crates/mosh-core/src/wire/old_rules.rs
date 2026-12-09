//! A frozen copy of `validate_state` as AudioMosh 0.4.0 (`audiomosh/20`) and the dev builds up to
//! 0.4.1-dev.98 (`audiomosh/21`) wrote it, so a test reads a state by an older peer's rules and
//! not by this build's wider ones. `git diff v0.4.0 c12feca -- crates/mosh-core/src/wire.rs`
//! shows the function is the same in both. Never edit the body: a later step that widens what a
//! state may hold makes `state_for` hide it from the peers this function stands for.

use super::*;

/// What 0.4.0 and the dev builds up to 0.4.1-dev.98 check in every `State` and `Welcome` they read.
pub(crate) fn validate_state(state: &RoomState) -> Result<(), WireError> {
    use crate::room::Mode;
    if state.members.len() > MAX_MEMBERS {
        return Err(WireError::Limit("too many members"));
    }
    if [state.epoch, state.term, state.next_join]
        .into_iter()
        .any(|n| n > MAX_COUNT)
    {
        return Err(WireError::Limit("counter too large"));
    }
    if state.members.get(&state.host).is_none_or(|m| m.is_away()) {
        return Err(WireError::Limit("host is not a connected member"));
    }
    if state
        .heir
        .is_some_and(|h| h == state.host || !state.members.contains_key(&h))
    {
        return Err(WireError::Limit("heir is not another member"));
    }
    if state.queue.len() > MAX_QUEUE {
        return Err(WireError::Limit("queue too long"));
    }
    if state.former.len() > MAX_FORMER {
        return Err(WireError::Limit("too many former hosts"));
    }
    if let Mode::RoundRobin { turn_ms, .. } = state.mode {
        check_turn(turn_ms)?;
    }
    let mut names = std::collections::BTreeSet::new();
    for m in state.members.values() {
        check_name(&m.name)?;
        if !names.insert(name_key(&m.name)) {
            return Err(WireError::Limit("two members share a name"));
        }
        check_addr(&m.addr)?;
        if m.sources.len() > MAX_SOURCES_PER_MEMBER {
            return Err(WireError::Limit("too many sources"));
        }
        for info in m.sources.values() {
            check_info(info)?;
        }
        if m.vote.is_some_and(|v| !state.is_published(v)) {
            return Err(WireError::Limit("vote for unpublished stream"));
        }
    }
    for e in &state.queue {
        check_title(&e.title)?;
        check_repeat(e.repeat)?;
        check_effects(e.effects)?;
        if !state.members.contains_key(&e.owner) {
            return Err(WireError::Limit("queue entry without owner"));
        }
    }
    // In Open mode a member's own queue holds the stage while it has a track, before its owner
    // publishes the queue source.
    let queue_turn = |k: StreamKey| {
        state.mode == Mode::Open && k.source == SourceId::QUEUE && state.has_queued(k.member)
    };
    if state
        .first_seat()
        .is_some_and(|k| !state.is_published(k) && !queue_turn(k))
    {
        return Err(WireError::Limit("stage on unpublished stream"));
    }
    if state.claimable && (state.mode != Mode::Open || state.first_seat().is_some()) {
        return Err(WireError::Limit(
            "only an empty Open stage is free to claim",
        ));
    }
    if state.fallback.is_some_and(|k| {
        state.mode != Mode::Queue || k.source == SourceId::QUEUE || !state.is_published(k)
    }) {
        return Err(WireError::Limit(
            "fallback is not a live share in Queue mode",
        ));
    }
    Ok(())
}
