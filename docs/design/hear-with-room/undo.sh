#!/bin/bash
. /tmp/claude-0/s/575812583169/scratchpad/proto/env.sh
cd $S/proto; rm -rf runB; mkdir runB; cd runB
pw-play ../tone.wav & PLAY=$!
sleep 1
../rawcap pw-cat raw.f32 40 & 
pw-record --target speakers -P '{ stream.capture.sink=true }' --format f32 --rate 48000 --channels 2 spk.wav & REC=$!
sleep 6
node=$(pw-dump | jq -r '.[] | select(.info.props["application.name"]? == "pw-play" and .type=="PipeWire:Interface:Node") | .id')
idx=$(pactl -f json list sink-inputs | jq -r '.[] | select(.properties["application.name"]=="pw-play") | .index')
pw-cli s $node Props '{ channelVolumes: [ 0.002, 0.002 ] }' >/dev/null; sleep 6      # 6-12: -54 dB
pw-cli s $node Props '{ channelVolumes: [ 0.0011, 0.0011 ] }' >/dev/null; sleep 6    # 12-18: -59.2 dB
pw-cli s $node Props '{ channelVolumes: [ 1.0, 1.0 ] }' >/dev/null; sleep 6          # 18-24: full
pw-cli create-node adapter '{ factory.name=support.null-audio-sink node.name=mosh-park media.class=Audio/Sink audio.position=[FL FR] object.linger=true }' >/dev/null; sleep 0.5
pw-metadata $node target.object mosh-park >/dev/null; echo "metadata move rc=$?"; sleep 6   # 24.5-30.5 parked by metadata
pactl move-sink-input $idx speakers; echo "pactl move back rc=$?"; sleep 5        # 30.5-35.5 back
pw-metadata -n default | grep "id:$node" 
park=$(pw-dump | jq -r '.[] | select(.info.props["node.name"]? == "mosh-park") | .id'); pw-cli destroy $park >/dev/null
sleep 5; kill $REC $PLAY; wait 2>/dev/null
