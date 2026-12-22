#!/usr/bin/env bash
set -euo pipefail
[ -n "${XDG_RUNTIME_DIR:-}" ] && [ ! -e "$XDG_RUNTIME_DIR/pipewire-0" ] ||
  { echo "refusing: set XDG_RUNTIME_DIR to a new directory with no PipeWire socket" >&2; exit 2; }
LOG=${1:-/dev/null}
# Only null sinks: no sound card. WirePlumber's Bluetooth monitor also needs systemd-logind; without
# one, WirePlumber disconnects.
WP=$XDG_RUNTIME_DIR/wpconf/wireplumber
mkdir -p "$WP/main.lua.d" "$WP/bluetooth.lua.d"
echo 'alsa_monitor.enabled = false' >"$WP/main.lua.d/80-no-alsa.lua"
printf '%s\n' 'bluez_monitor.enabled = false' 'bluez_midi_monitor.enabled = false' >"$WP/bluetooth.lua.d/80-no-bluetooth.lua"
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
