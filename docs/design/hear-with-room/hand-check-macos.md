# Hear it with the room: test silencing on a Mac

For the owner, with a Mac on macOS 14.2 or later. You need no programming tools, only AudioMosh and a music player. Both tests together take about ten minutes.

We want AudioMosh to silence your player at your speakers while you share it, and still send the music to your friends at full level. macOS has a mute for that. Two things are unproven. Does the player go silent while AudioMosh still hears it? And does the player come back by itself if AudioMosh crashes in the middle?

## Get the test build

1. Open AudioMosh. Run it from Applications, not from the disk image.
2. Open Settings with the gear, then About. Under Updates, tick **Get dev builds (from main)**.
3. Wait for the banner that says a new version is ready, then click **Restart to update**.
4. Open Settings, About again. App reads "AudioMosh · dev build". Below Show log there are two buttons, **Test silencing on this Mac** and **Test a crash while silenced**. If they are missing, the build is too old. Choose Check for updates.

If the first button is grey, your macOS is older than 14.2. The line below it says so. To see your version, open the Apple menu and choose About This Mac.

## Before you start

- Pick a time when you can do without sound on your Mac for a few minutes. Do not run the tests during a call. "If macOS's audio stops answering" below says why, and what to do.
- Leave the AudioMosh room if you are in one. You cannot host or join one while a test runs.
- Stop any Discord screen share with audio, and any other one. AudioMosh cannot see them on a Mac.
- Close other apps that make sound, such as games and browser tabs.
- Play a song with a steady beat in your player, such as Spotify. Set a level you hear well.

## The permission

macOS asks whether AudioMosh may record audio, the first time and maybe again after an update. Click Allow right away: while the question is open, other apps may have no sound, and after a minute macOS's audio system gives up on AudioMosh. AudioMosh needs the permission to hear the player. Without it, it hears nothing and says so, and it does not silence the player.

If you clicked Don't Allow, open System Settings, Privacy & Security, Screen & System Audio Recording, and turn AudioMosh on. Then run the test again.

## Test 1, the silence

1. In Settings, About, click **Test silencing on this Mac**. Read what it will do. Nothing has changed yet.
2. Pick your player from the list. If it is missing, start the music and click **Refresh**.
3. Click **Silence it and test**. Keep the music playing and leave every volume alone.
   *Hear:* the music plays on for about 2 seconds. Then it is silent for about 4 seconds. Then it comes back as loud as before. The whole test takes about 10 seconds.
4. AudioMosh asks whether the music went silent. Click the answer that fits.
5. Read the sentence AudioMosh shows.
6. If you answered "No, it played on", a button **Read about the second way** appears. macOS has two ways to silence a player. Click it, read what it says, click **Silence it and test** and answer the question again. It sounds the same as the first. It carries more risk, so the box says more. You can skip it, and the result of the first way still helps us.
7. Run the test a second time. If you have AirPods or other Bluetooth headphones, use them for this one.

## Test 2, the crash

In this test AudioMosh ends itself in the middle, on purpose. Do test 1 first, with the same player, and answer that the music went silent. Do not restart AudioMosh in between. This test refuses to run otherwise, because ending AudioMosh with nothing silenced would tell us nothing. After it ends, open the same dev build again, not the release: only the dev build asks the question.

1. Keep the music playing. In Settings, About, click **Test a crash while silenced** and read the warning. If you still see the result of test 1, click **Close** first.
2. Pick your player and click **Silence it and end AudioMosh**.
   *Hear:* the music plays on for about 2 seconds, then it is silent for about 4 seconds.
   *See:* the AudioMosh window disappears. No crash message should appear.
   If the window stays and a sentence says that AudioMosh did not end itself, nothing was tested and your player has its sound back. Do what the sentence says.
3. Do not touch anything. Listen for 10 seconds. We expect the music to come back at once.
4. Write down whether it came back, and after how long.
5. Open AudioMosh again. Settings opens and asks whether the music came back by itself before you opened AudioMosh again. Click Yes or No. If you did not listen, or are not sure, click **I don't know** and run test 2 again if you can.

If the music came back only when you opened AudioMosh, that is a No. Please tell us that it did.

## What to send

- Your notes from test 2.
- The log. In Settings, About, click **Show log** and send the file `audiomosh.log`.

The log holds the numbers of the tests, whether macOS reported the player as muted, your macOS version, the name of the player's program, how your speakers are connected and your answers. It does not hold your user name, room links or song titles. If you shared sound in a room lately, the same file also names the apps you shared then.

## If the player stays silent

1. Quit AudioMosh. This should be enough, because the mute belongs to AudioMosh and Apple says it lasts only while AudioMosh reads the player.
2. If the player is still silent, or AudioMosh is gone already, pause the player and play again. One other project saw apps stay silent after such a crash until they started their sound again.
3. If that does not help, quit the player and open it again. We expect this to work in every case, because the player then starts with new sound that no mute knows.
4. Tell us which step helped, and send the log.

Nothing is saved on your Mac that could keep the player silent after that.

## If macOS's audio stops answering

On one test machine, macOS's audio system stopped answering every program we watched, for the two minutes until the machine was shut down. It happened when a test switched a running tap to muted, which is the second way. Nobody had allowed that machine to record audio, and we think the open question was the cause. We have not proven it. The first way does not make that switch, and it does ask for the permission.

You do not need to watch for it. AudioMosh gives macOS 10 seconds for each step, and 90 seconds for the first one, which waits for your answer about recording audio. After that it stops the test and says that macOS's audio system stopped answering. The list of apps has the same 10 seconds. AudioMosh then opens no room or share until macOS answers again, and no further test until you have quit it and opened it again.

1. Quit AudioMosh. If it does not close, force quit it (Option, Command, Escape).
2. Play something. Nobody knows how long the sound can take to come back, or whether it always does without a restart.
3. If it does not come back within a few minutes, restart the Mac. This is the sure way.
4. If you do not want to restart, open Terminal, type `sudo killall coreaudiod`, press Return and enter your password. It needs an administrator account. macOS starts its audio system again by itself. Sound in other apps stops for a moment, and some stay quiet until you quit them and open them again.
5. Open the same dev build again yourself. **Restart to update** only quits AudioMosh in this state. If the player was about to be silenced, AudioMosh cleans up and asks what happened to the music. Send the log either way: this is a result too.

**The worst case.** All sound on your Mac stops, in every app, and the microphone may stop too, until you do step 3 or 4. A call or a recording that runs then would lose its sound. We found one report where waiting did not help and a restart did. We know of no lasting damage: the tests change no sound setting and install nothing, and the tap they make lives in AudioMosh and in macOS's audio system, which both start fresh with the Mac.

## What the results mean for us

| You see | What we do |
|---|---|
| Silencing works on this Mac, and Yes after the crash | We build Hear it with the room for macOS as planned. |
| No after the crash | We build it, but AudioMosh must give the player its sound back even when it dies, with a small helper program for example. |
| The player went silent and did not come back | We do not build it this way until we know why. |
| You still heard the player, and the second way silenced it | We build it with the second way. |
| You still heard the player with both ways | The mute does not work for this player, or another app played. Please try another player. |
| You still heard the player, and macOS did not report it as muted | The mute may never have been applied. No answer about the mute itself. We read the log. |
| I don't know after the crash | No answer. Please run test 2 again. |
| AudioMosh stopped hearing the player while it was silenced | The plan does not work on this Mac. We look for another way. |
| AudioMosh heard nothing from that app | No answer. Check the permission and the music, then test again. |
| macOS's audio system stopped answering | No answer about the mute. We read the log for the step that hung, and do not build on that step until we know why. |
| The music was too quiet or paused, or it changed too much | No answer. Please test again with a steadier song. |
| The numbers fit no answer | We read the log. |
