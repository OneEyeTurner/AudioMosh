#!/bin/bash
# queue.sh <run> <guest_hold_ms> <owner: host|guest>
. /tmp/claude-0/s/575812583169/scratchpad/proto/env.sh
RUN=$1; GH=$2; OWNER=$3
cd $S/proto; rm -rf $RUN; mkdir $RUN; cd $RUN; ID=$S/proto/ids
HQ=; GQ=; [ $OWNER = host ] && HQ="--queue $S/proto/noise.wav" || GQ="--queue $S/proto/noise.wav"
../mosh-main host --mode queue $HQ --name host --output device --identity $ID/host.key --relays disabled --duration 50 > host.out 2> host.err &
for i in $(seq 50); do grep -q "^ticket: " host.out && break; sleep 0.2; done
TICKET=$(sed -n 's/^ticket: //p' host.out)
PIPEWIRE_NODE=guest-ears ../mosh-main join "$TICKET" $GQ --hold-ms $GH --name guest --listen stage --output device --identity $ID/guest.key --relays disabled --duration 45 > guest.out 2> guest.err &
sleep 4
pw-record --target 0 -P '{ node.name=rec }' --format f32 --rate 48000 --channels 2 rec.wav & REC=$!
sleep 1
pw-link speakers:monitor_FL rec:input_FL; pw-link guest-ears:monitor_FL rec:input_FR
sleep 34; kill $REC; wait 2>/dev/null
grep -h latency host.err | sort | uniq -c
