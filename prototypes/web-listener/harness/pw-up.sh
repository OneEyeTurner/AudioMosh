#!/usr/bin/env bash
# pw-up.sh: starts a private PipeWire whose only sinks are null sinks, as the verify skill's ci.sh
# does, in the XDG_RUNTIME_DIR and D-Bus session the caller set. Nothing reaches a speaker.
#   mosh-null    the tone app plays here, and the host captures the app
#   mosh-native  the default sink: `mosh join --output device` plays here
#   mosh-web     Chromium plays here (PULSE_SINK=mosh-web)
# Refuses when XDG_RUNTIME_DIR already holds a PipeWire socket.
set -euo pipefail
[ -n "${XDG_RUNTIME_DIR:-}" ] && [ ! -e "$XDG_RUNTIME_DIR/pipewire-0" ] ||
  { echo "refusing: set XDG_RUNTIME_DIR to a new directory with no PipeWire socket" >&2; exit 2; }
LOG=${1:-/dev/null}
# WirePlumber's Bluetooth monitor needs systemd-logind; without one, WirePlumber disconnects.
WP=$XDG_RUNTIME_DIR/wpconf/wireplumber/bluetooth.lua.d
mkdir -p "$WP"
printf '%s\n' 'bluez_monitor.enabled = false' 'bluez_midi_monitor.enabled = false' \
  'bluez_monitor.properties["with-logind"] = false' 'bluez_midi_monitor.properties["with-logind"] = false' \
  >"$WP/80-no-bluetooth.lua"
pipewire >>"$LOG" 2>&1 &
for _ in $(seq 50); do pw-cli info 0 >/dev/null 2>&1 && break; sleep 0.2; done
XDG_CONFIG_HOME=$XDG_RUNTIME_DIR/wpconf wireplumber >>"$LOG" 2>&1 &
pipewire-pulse >>"$LOG" 2>&1 &
sink() {
  pw-cli create-node adapter "{ factory.name=support.null-audio-sink node.name=$1 media.class=Audio/Sink object.linger=true audio.position=[FL FR] }" >/dev/null
}
node_id() { pw-dump 2>/dev/null | jq -r --arg n "$1" '.[] | select(.info.props["node.name"]? == $n) | .id' | head -n1; }
for s in mosh-null mosh-native mosh-web; do sink "$s"; done
id=
for _ in $(seq 50); do id=$(node_id mosh-native); [ -n "$id" ] && break; sleep 0.2; done
for _ in $(seq 50); do
  wpctl set-default "$id" 2>/dev/null &&
    timeout 5 wpctl inspect @DEFAULT_AUDIO_SINK@ 2>/dev/null | grep -q 'node.name = "mosh-native"' && break
  sleep 0.2
done
wpctl status | sed -n '/^Audio/,/^Video/p'
