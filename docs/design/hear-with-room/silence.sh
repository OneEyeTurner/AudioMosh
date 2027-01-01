#!/bin/bash
# Throwaway: can a captured app be silenced at the speakers while AudioMosh still captures it?
. /tmp/claude-0/s/575812583169/scratchpad/proto/env.sh
cd $S/proto; rm -rf runA; mkdir runA; cd runA; ID=$S/proto/ids; mkdir -p $ID
T0=$(date +%s.%N); mark(){ echo "$(echo "$(date +%s.%N) - $T0" | bc) $*" | tee -a marks.txt; }
pw-play ../tone.wav & PLAY=$!
sleep 1
../mosh-main host --name host --publish app:pw-play --output none --identity $ID/host.key --relays disabled --duration 70 > host.out 2> host.err & 
for i in $(seq 50); do grep -q "^ticket: " host.out && break; sleep 0.2; done
TICKET=$(sed -n 's/^ticket: //p' host.out)
mark guest-start
../mosh-main join "$TICKET" --name guest --listen stage --output wav:$PWD/guest.wav --identity $ID/guest.key --relays disabled --duration 60 > guest.out 2> guest.err &
mark rec-start
pw-record --target speakers -P '{ stream.capture.sink=true }' --format f32 --rate 48000 --channels 2 spk.wav & REC=$!
sleep 8
idx=$(pactl -f json list sink-inputs | jq -r '.[] | select(.properties["application.name"]=="pw-play") | .index')
node=$(pw-dump | jq -r '.[] | select(.info.props["application.name"]? == "pw-play" and .type=="PipeWire:Interface:Node") | .id')
mark "baseline done; sink-input $idx node $node"
pw-cli create-node adapter '{ factory.name=support.null-audio-sink node.name=mosh-park media.class=Audio/Sink audio.position=[FL FR] object.linger=true }' >/dev/null
sleep 0.5
mark move-to-park; pactl move-sink-input $idx mosh-park; sleep 8
pw-link -l | grep -A3 "^pw-play" > links-parked.txt
mark move-back; pactl move-sink-input $idx speakers; sleep 8
mark low-volume; pw-cli s $node Props '{ channelVolumes: [ 0.002, 0.002 ] }' >/dev/null; sleep 8
mark volume-restored; pw-cli s $node Props '{ channelVolumes: [ 1.0, 1.0 ] }' >/dev/null; sleep 8
mark move-to-park-2; pactl move-sink-input $idx mosh-park; sleep 4
park=$(pw-dump | jq -r '.[] | select(.info.props["node.name"]? == "mosh-park") | .id')
mark destroy-park; pw-cli destroy $park >/dev/null; sleep 6
pw-link -l | grep -A3 "^pw-play" > links-after-destroy.txt
pw-metadata -n default 2>/dev/null | grep -i target > metadata-after.txt
mark end
kill $REC $PLAY; wait 2>/dev/null
