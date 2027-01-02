# Hear it with the room: hand check on Linux

For the owner, on CachyOS, with a real Spotify, real speakers or headphones, and a friend in the room and on a Discord call. Everything so far ran on null sinks in a private PipeWire, against test players. This is the first run with ears.

It takes about 25 minutes. Do the steps in order. Each says what you should hear. If a step fails, stop there and send back what the last section lists.

## Before you start

- A build from `main` that holds #370, for you and your friend. Step 10 needs it, and steps 14 to 17 read the figures #364 added. Your friend needs nothing special: nothing new goes over the network.
- Discord open, both in a voice call, **no screen share with audio** yet.
- Spotify playing a song with a clear beat, at full volume in Spotify itself.
- Write down `wireplumber --version` and `pipewire --version`. The tests ran WirePlumber 0.4.17 and 0.5.21 on PipeWire 1.0.5. Yours is likely newer.

## The steps

1. **Today's problem, as the baseline.** Host a room, let your friend join, share Spotify. Ask your friend to clap on the beat over Discord.
   *Hear:* their claps land clearly after your beat, about half a second late.

2. **Switch it on.** Settings, Network, **Hear it with the room**.
   *Hear:* for up to a second Spotify and a late copy of it play together. Then the direct sound stops and only the late copy plays. The line under the switch reads "You hear your music … ms late." with a number near 300 to 500.
   *Your friend hears:* one tiny skip, about 40 ms, at the moment it switches. More than that is a failure.

3. **Nothing else changed.** Look at Spotify: it still plays, and its own volume slider has not moved. Other apps (a browser video, a game) sound as before.

4. **The point of it.** Ask your friend to clap on the beat again.
   *Hear:* the claps are closer to your beat than in step 1, but still a little late. That rest is Discord's own delay.
   Now move **Nudge** later, a little at a time, until the claps land on your beat. Each move takes a while to arrive: the music slides at 5 ms a second, so 200 ms takes about 40 seconds. Write down where you end up. Somewhere from 150 to 350 ms is expected.

5. **Pause and resume.** Pause Spotify for five seconds, then play.
   *Hear:* silence, then the late copy alone. Never the direct sound, and never both at once.

6. **Next song.** Skip to the next track twice.
   *Hear:* each song starts late, with no burst of direct sound at its start.

7. **Switch it off.** Turn the switch off.
   *Hear:* Spotify plays directly again at once. **It is not paused.** (WirePlumber 0.5 paused the player here before #343.)

8. **Stop sharing while it is on.** Turn the switch on, wait for the late copy, then stop the share.
   *Hear:* Spotify plays directly again at once, not paused.

9. **Someone else on stage.** Share Spotify again with the switch on. Ask your friend to share something and take the stage, then give it back.
   *Hear:* while they are on stage, their music, and your Spotify as your "When someone else takes the stage" choice says (paused, muted or playing). When your share is back on stage, the late copy of Spotify again.

10. **A Discord screen share.** With the switch on and the late copy playing, start a Discord screen share with audio.
    *Hear:* Spotify plays directly again. The line under the switch says a Discord screen share with audio is on.
    Stop the screen share and leave the switch alone.
    *Hear:* Spotify plays directly for about five more seconds. Then a late copy joins it for a moment, the direct sound stops, and only the late copy plays. This happens once. If the copy comes and goes while the screen share is still on, that is a failure.

11. **A crash.** With the late copy playing, kill the app: `pkill -9 audiomosh-app`. If `pgrep -a audiomosh` still lists it, kill the process it names.
    *Hear:* Spotify plays directly within a second or two. On WirePlumber 0.5 it may be paused once: press play. That one pause is known. Anything else, such as Spotify silent while it shows as playing, is a failure.
    Start the app again and play a new song in Spotify.
    *Hear:* Spotify on the output you always use.

12. **The buffer.** Join as a listener this time: your friend shares, you listen. Settings, Network, Buffer, **Smooth**.
    *Hear:* the music slides later over about 30 seconds, with no click or skip. On your friend's screen your row in Everyone here reads about 150 ms more than before. Set it back to Balanced.

13. **Bluetooth, if you have it.** Repeat steps 2 and 4 on Bluetooth headphones and write down the Nudge you need. It should be larger. This is the number AudioMosh cannot see.

## The readout

Settings, Network, **Right now** shows what AudioMosh measures while you are in a room. These steps check that the figures match what you can see and hear. Nothing here changes the sound.

14. **As the host.** Host a room and share Spotify, with your friend listening.
    *See:* To the host and back reads "You host this room, so there is no trip to measure." Buffer reads "AudioMosh is not playing the stage to you right now.", or two figures while the late copy of step 2 plays. Output device reads a figure in ms, a few tens on wired speakers or headphones.

15. **As a listener, on a direct link.** Your friend hosts and shares, you listen on your usual network.
    *See:* To the host and back reads a figure and the word direct, such as "24 ms, direct". It should sit near what `ping` shows between you two and move by a few ms, not by tens. Packets lost and Packets late both read "none", or well under 1%. Buffer reads within about 20 ms of its target, such as "201 ms of 200 ms". Switch the buffer to Smooth and the target reads 350 ms at once, while the first figure climbs to it over about 30 seconds. Set it back to Balanced.

16. **On a relay.** A relay carries the room only when the two machines find no direct path, so you cannot switch it on. Try a phone hotspot, or a network that blocks UDP, on one side.
    *See:* the line reads "through the relay" and a name in place of "direct", such as "95 ms, through the relay euw1-1.relay.iroh.network". The figure is larger than in step 15. The music still plays, and the Buffer line still sits near its target. If the line still says direct, the two machines found a path and there is nothing to check: write that down and go on.

17. **Bluetooth headphones.** As a listener, switch your output to Bluetooth headphones.
    *See:* under Output device a line appears: "Bluetooth adds delay this number may not include. Use Nudge." Write down the Output device figure next to the Nudge from step 13. The gap between them is the delay AudioMosh cannot see. Switch back to wired and the line goes away. If the line never shows on Bluetooth, send `wpctl status` with the headphones connected: an effects sink such as EasyEffects in front of them hides the device from AudioMosh.

## If a step fails

Send back:

- The step's number, what you heard, and what you expected.
- The two version lines from "Before you start".
- The log: Settings, About, **Show log**, then the file `audiomosh.log`.
- If Spotify was silent or on the wrong output, run these **while it is still wrong** and send what they print:
  ```
  wpctl status
  pw-metadata -n default | grep -i target
  pw-link -l | grep -i -A3 spotify
  ```
- For step 4, the Nudge you ended on even if it worked. It is the first real measurement of Discord's delay.
- For steps 14 to 17, a screenshot of Right now, and for step 15 the `ping` time beside it.

## What this cannot tell us

- macOS and Windows. The switch is disabled there and says so.
- Whether your friend's delay figure is right when they are on Bluetooth: only their own Nudge shows that.
