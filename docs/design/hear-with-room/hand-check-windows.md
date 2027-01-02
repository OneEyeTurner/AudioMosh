# Hear it with the room: test silencing on Windows

For a friend with a Windows 11 PC. You need no programming tools, only AudioMosh and a music player. It takes about ten minutes, and the test itself takes 12 seconds.

We want AudioMosh to quiet your player while you share it, and still send the music to your friends at full level. On Windows that works only if AudioMosh hears the player after the slider in the Windows Volume Mixer. Microsoft does not say whether it does. This test finds out on your PC.

## Get the test build

1. Install AudioMosh from the [newest release](https://github.com/OneEyeTurner/AudioMosh/releases/latest). If you have it already, skip this step.
2. Open Settings with the gear, then About. Under Updates, tick **Get dev builds (from main)**.
3. Wait for the banner that says a new version is ready, then click **Restart to update**.
4. Open Settings, About again. Under About, App reads "AudioMosh · dev build", and below Show log there is a button **Test silencing on this PC**. If the button is missing, the build is too old. Choose Check for updates.

## Before you start

- Leave the AudioMosh room if you are in one.
- Stop any Discord screen share with audio, and any other one. Its viewers would hear the test.
- Close other apps that make sound, such as games and browser tabs.
- Play a song with a steady beat in your player, such as Spotify. Set a level you hear well.

## The steps

1. In Settings, About, click **Test silencing on this PC**. Read what it will do. Nothing has changed yet.
2. Pick your player from the list. If it is missing, start the music and click **Refresh**.
3. Click **Turn it down and test**. Keep the music playing and leave every volume alone.
   *Hear:* the music gets quieter for about a second and comes back. Then it is almost silent for about a second and comes back. Then both happen once more. At the end it is as loud as before.
4. Write down whether the almost silent part was silent, very faint, or still easy to hear.
5. Read the sentence AudioMosh shows.
6. Run the test a second time, with another song.

## What to send

- Your note from step 4.
- The log. In Settings, About, click **Show log** and send the file `audiomosh.log`.

The log holds the numbers of the test, your Windows version and the name of the player's program. For the other apps on your PC the test writes nothing down. If you shared sound in a room lately, the same file also names the apps you shared and the programs that had sound open then. It does not hold your user name, room links or song titles.

## If the player stays quiet

AudioMosh puts the volume back when the test ends, when you click Stop and when you close the app. If AudioMosh or the PC crashed in the middle, do this.

1. Start AudioMosh again and play something in the player. The volume comes back within half a minute.
2. If it does not, right-click the speaker icon in the taskbar, open the Volume Mixer and move the player's slider back up.
3. Tell us, and send the log.

Only this dev build puts the volume back. If you went back to the normal release before the volume was back, use the slider as in step 2.

## What the results mean for us

| AudioMosh says | What we do |
|---|---|
| Silencing works on this PC | We build Hear it with the room for Windows as planned. |
| Silencing looks right, but it could not measure your speakers | The same, if your note says the player went almost silent. |
| Your speakers did not go quiet | Another app played, or the volume does less than Windows says. Please test again with other apps closed. |
| Windows gives AudioMosh the sound before its volume is applied | The plan changes. Silencing gets simpler, but AudioMosh must stop undoing the volume, because today it would send this player too loud. If the log says "speakers not read", we first check the "read back" volumes: a player that sets its own volume back looks the same. |
| The player did not go quiet when AudioMosh turned it down | No answer. The player may set its own volume back, or another app played. The log says at each step which volume the player really had ("read back"). Please test again with other apps closed, or with another player. |
| It could not bring the player back to its full level | AudioMosh undoes the volume wrongly. We fix that first. |
| The music was too quiet or paused, or it changed too much | No answer. Please test again with a steadier song. |
| The numbers fit neither answer | We read the log. |

If AudioMosh refuses to start the test, it says why and what to do. It has changed nothing then.

## What this cannot tell us

- Windows 10. Sharing an app needs Windows 11.
- Muting the player instead of turning it down. The test never mutes it.
- Whether music this quiet still bothers you under a late copy of it. That needs the finished feature.
