#!/bin/bash
# hear.sh <run> <host_hold_ms> <guest_hold_ms> [publish]  : the sharer hears its own share after a delay
. /tmp/claude-0/s/575812583169/scratchpad/proto/env.sh
RUN=$1; HH=$2; GH=$3; PUB=${4:-app:pw-cat}
cd $S/proto; rm -rf $RUN; mkdir $RUN; cd $RUN; ID=$S/proto/ids
pw-play ../noise.wav & PLAY=$!
sleep 1
MOSH_PROTO_HEAR=1 MOSH_PROTO_HOLD_MS=$HH ../mosh-proto host --name host --publish $PUB --output device --identity $ID/host.key --relays disabled --duration 50 > host.out 2> host.err &
for i in $(seq 50); do grep -q "^ticket: " host.out && break; sleep 0.2; done
TICKET=$(sed -n 's/^ticket: //p' host.out)
MOSH_PROTO_HEAR=1 PIPEWIRE_NODE=guest-ears ../mosh-proto join "$TICKET" --hold-ms $GH --name guest --listen stage --output device --identity $ID/guest.key --relays disabled --duration 45 > guest.out 2> guest.err &
sleep 3
node=$(pw-dump | jq -r '.[] | select(.info.props["application.name"]? == "pw-play" and .type=="PipeWire:Interface:Node") | .id')
pw-cli s $node Props '{ channelVolumes: [ 0.002, 0.002 ] }' >/dev/null
pw-record --target 0 -P '{ node.name=rec }' --format f32 --rate 48000 --channels 3 --channel-map FL,FR,FC rec.wav & REC=$!
sleep 1
pw-link pw-play:output_FL rec:input_FL; pw-link speakers:monitor_FL rec:input_FR; pw-link guest-ears:monitor_FL rec:input_FC
pw-link -l > links.txt
sleep 36
kill $REC $PLAY; wait 2>/dev/null
grep -h latency host.err guest.err | sort | uniq -c
